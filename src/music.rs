//! Cross-platform Music Player with Local Seekable Playlist & System Media Controller.
//!
//! - Compact single-row bar with live **Timeline Seek Slider** (`01:12 / 03:45`), vector transport
//!   controls (no emoji), and a **`Playlist (N)`** button that opens a clean Playlist Modal.
//! - **Local Playlist Mode**: plays `.mp3`, `.wav`, `.flac`, `.ogg`, `.m4a`, `.aac`, `.opus` via
//!   `ffplay -ss <sec>` / `mpv --start=<sec>` (Linux), `afplay` (macOS), or PowerShell `MediaPlayer`
//!   (Windows), with `ffprobe` duration detection, auto-advance, repeat, and persistent `playlist.json`.
//! - **System Mode (Spotify / YouTube / VLC)**: controls active desktop media players via MPRIS
//!   D-Bus (Linux), AppleScript (macOS), and media keys (Windows).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align, Color32, CornerRadius, Frame, Layout, Margin, Pos2, Rect, RichText, ScrollArea,
    Sense, Stroke, Vec2,
};
use serde::{Deserialize, Serialize};

use crate::i18n::{t, Lang};
use crate::theme::Palette;
use crate::ubuntu;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MusicMode {
    Local,
    System,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlaybackStatus {
    Playing,
    Paused,
    Stopped,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaPlayerInfo {
    pub service: String,
    pub source: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub status: PlaybackStatus,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LocalTrack {
    pub path: PathBuf,
    pub title: String,
    #[serde(default)]
    pub duration_secs: Option<f32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaCommand {
    PlayPause,
    Next,
    Previous,
}

const AUDIO_EXTS: &[&str] = &["mp3", "wav", "flac", "ogg", "m4a", "aac", "opus", "wma"];

fn is_audio_file(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .map(|e| AUDIO_EXTS.contains(&e.to_lowercase().as_str()))
        .unwrap_or(false)
}

/// Strips emoji and unrenderable presentation glyphs (e.g. ligature boxes) so titles stay crisp.
fn clean_display_title(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|&c| {
            let u = c as u32;
            !(0x1F000..=0x1FAFF).contains(&u)
                && !(0x2600..=0x27BF).contains(&u)
                && !(0xFB50..=0xFDFF).contains(&u)
                && u != 0xFE0F
                && u != 0xFE0E
                && u != 0x200D
        })
        .collect();
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        "Track".to_string()
    } else {
        collapsed
    }
}

fn track_title_from_path(p: &Path) -> String {
    let stem = p
        .file_stem()
        .and_then(|s| s.to_str())
        .map(|s| s.replace('_', " "))
        .unwrap_or_else(|| "Track".into());
    clean_display_title(&stem)
}

fn probe_duration_secs(path: &Path) -> Option<f32> {
    let out = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=duration",
            "-of",
            "default=noprint_wrappers=1:nokey=1",
        ])
        .arg(path)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8_lossy(&out.stdout)
        .trim()
        .parse::<f32>()
        .ok()
        .filter(|d| d.is_finite() && *d > 0.5)
}

fn fmt_mm_ss(secs: f32) -> String {
    let s = secs.max(0.0).round() as u32;
    format!("{:02}:{:02}", s / 60, s % 60)
}

fn playlist_file_path() -> PathBuf {
    let base = dirs::data_local_dir().unwrap_or_else(|| PathBuf::from("."));
    base.join("catatan-notebook").join("playlist.json")
}

fn load_saved_playlist() -> Vec<LocalTrack> {
    let Ok(raw) = fs::read_to_string(playlist_file_path()) else {
        return Vec::new();
    };
    let Ok(tracks) = serde_json::from_str::<Vec<LocalTrack>>(&raw) else {
        return Vec::new();
    };
    tracks
        .into_iter()
        .filter(|t| t.path.is_file())
        .map(|mut t| {
            t.title = clean_display_title(&t.title);
            t
        })
        .collect()
}

fn save_playlist(tracks: &[LocalTrack]) {
    let path = playlist_file_path();
    if let Some(p) = path.parent() {
        let _ = fs::create_dir_all(p);
    }
    if let Ok(json) = serde_json::to_string_pretty(tracks) {
        let _ = fs::write(path, json);
    }
}

pub struct MusicPlayerState {
    pub mode: MusicMode,
    pub playlist_modal_open: bool,
    // --- System (Spotify/YouTube/VLC) state ---
    pub players: Vec<MediaPlayerInfo>,
    pub selected_idx: usize,
    last_poll: Instant,
    poll_rx: Option<Receiver<Vec<MediaPlayerInfo>>>,
    polling: bool,
    // --- Local Playlist + Timeline Seek state ---
    pub playlist: Vec<LocalTrack>,
    pub current_track_idx: Option<usize>,
    pub local_status: PlaybackStatus,
    pub repeat_all: bool,
    pub local_error: Option<String>,
    local_child: Option<Child>,
    /// Playback position tracking for the interactive seek slider.
    local_offset_secs: f32,
    local_started_at: Option<Instant>,
    duration_rx: Option<Receiver<(usize, f32)>>,
}

impl Default for MusicPlayerState {
    fn default() -> Self {
        let playlist = load_saved_playlist();
        let current_track_idx = if playlist.is_empty() { None } else { Some(0) };
        Self {
            mode: MusicMode::Local,
            playlist_modal_open: false,
            players: Vec::new(),
            selected_idx: 0,
            last_poll: Instant::now() - Duration::from_secs(10),
            poll_rx: None,
            polling: false,
            playlist,
            current_track_idx,
            local_status: PlaybackStatus::Stopped,
            repeat_all: true,
            local_error: None,
            local_child: None,
            local_offset_secs: 0.0,
            local_started_at: None,
            duration_rx: None,
        }
    }
}

impl MusicPlayerState {
    pub fn active_player(&self) -> Option<&MediaPlayerInfo> {
        if self.players.is_empty() {
            return None;
        }
        let idx = self.selected_idx.min(self.players.len() - 1);
        self.players.get(idx)
    }

    pub fn cycle_player(&mut self) {
        if self.players.len() > 1 {
            self.selected_idx = (self.selected_idx + 1) % self.players.len();
        }
    }

    pub fn current_local_pos_secs(&self) -> f32 {
        let base = self.local_offset_secs;
        let running_extra = if self.local_status == PlaybackStatus::Playing {
            self.local_started_at
                .map(|t0| t0.elapsed().as_secs_f32())
                .unwrap_or(0.0)
        } else {
            0.0
        };
        let raw = base + running_extra;
        if let Some(dur) = self.current_local_duration_secs() {
            raw.min(dur)
        } else {
            raw
        }
    }

    pub fn current_local_duration_secs(&self) -> Option<f32> {
        self.current_track_idx
            .and_then(|i| self.playlist.get(i))
            .and_then(|t| t.duration_secs)
    }

    fn probe_current_duration_async(&mut self, ctx: &egui::Context) {
        let Some(idx) = self.current_track_idx else {
            return;
        };
        let Some(track) = self.playlist.get(idx) else {
            return;
        };
        if track.duration_secs.is_some() {
            return;
        }
        let path = track.path.clone();
        let (tx, rx) = mpsc::channel();
        self.duration_rx = Some(rx);
        let ctx_c = ctx.clone();
        std::thread::spawn(move || {
            if let Some(dur) = probe_duration_secs(&path) {
                let _ = tx.send((idx, dur));
                ctx_c.request_repaint();
            }
        });
    }

    pub fn add_local_files(&mut self, files: Vec<PathBuf>) -> usize {
        let mut added = 0;
        for f in files {
            if !f.is_file() || !is_audio_file(&f) {
                continue;
            }
            if self.playlist.iter().any(|t| t.path == f) {
                continue;
            }
            let title = track_title_from_path(&f);
            self.playlist.push(LocalTrack {
                path: f,
                title,
                duration_secs: None,
            });
            added += 1;
        }
        if added > 0 {
            if self.current_track_idx.is_none() {
                self.current_track_idx = Some(0);
            }
            save_playlist(&self.playlist);
        }
        added
    }

    pub fn add_local_folder(&mut self, dir: &Path) -> usize {
        let mut found = Vec::new();
        if let Ok(entries) = fs::read_dir(dir) {
            for ent in entries.flatten() {
                let p = ent.path();
                if p.is_file() && is_audio_file(&p) {
                    found.push(p);
                }
            }
        }
        found.sort();
        self.add_local_files(found)
    }

    pub fn remove_track(&mut self, idx: usize) {
        if idx >= self.playlist.len() {
            return;
        }
        if self.current_track_idx == Some(idx) {
            self.stop_local();
        }
        self.playlist.remove(idx);
        if self.playlist.is_empty() {
            self.current_track_idx = None;
        } else if let Some(cur) = self.current_track_idx {
            if cur >= self.playlist.len() {
                self.current_track_idx = Some(self.playlist.len() - 1);
            } else if idx < cur {
                self.current_track_idx = Some(cur - 1);
            }
        }
        save_playlist(&self.playlist);
    }

    pub fn stop_local(&mut self) {
        if let Some(mut child) = self.local_child.take() {
            #[cfg(unix)]
            {
                let pid = child.id().to_string();
                let _ = Command::new("kill").args(["-CONT", &pid]).status();
                let _ = Command::new("kill").args(["-TERM", &pid]).status();
            }
            let _ = child.kill();
            let _ = child.wait();
        }
        self.local_status = PlaybackStatus::Stopped;
        self.local_offset_secs = 0.0;
        self.local_started_at = None;
    }

    pub fn play_local_index_at(&mut self, ctx: &egui::Context, idx: usize, start_secs: f32) {
        if idx >= self.playlist.len() {
            return;
        }
        self.stop_local();
        let path = self.playlist[idx].path.clone();
        self.current_track_idx = Some(idx);
        let seek_pos = start_secs.max(0.0);
        match spawn_local_audio_player(&path, seek_pos) {
            Ok(child) => {
                self.local_child = Some(child);
                self.local_status = PlaybackStatus::Playing;
                self.local_offset_secs = seek_pos;
                self.local_started_at = Some(Instant::now());
                self.local_error = None;
                self.probe_current_duration_async(ctx);
            }
            Err(e) => {
                self.local_status = PlaybackStatus::Stopped;
                self.local_error = Some(e);
            }
        }
    }

    pub fn play_local_index(&mut self, ctx: &egui::Context, idx: usize) {
        self.play_local_index_at(ctx, idx, 0.0);
    }

    pub fn seek_local(&mut self, ctx: &egui::Context, target_secs: f32) {
        let Some(idx) = self.current_track_idx else {
            return;
        };
        let clamped = if let Some(dur) = self.current_local_duration_secs() {
            target_secs.clamp(0.0, (dur - 0.5).max(0.0))
        } else {
            target_secs.max(0.0)
        };
        if self.local_status == PlaybackStatus::Playing {
            self.play_local_index_at(ctx, idx, clamped);
        } else {
            // Update paused/stopped position so hitting Play starts right here
            self.stop_local();
            self.local_offset_secs = clamped;
            self.local_status = PlaybackStatus::Paused;
        }
    }

    pub fn toggle_local_play_pause(&mut self, ctx: &egui::Context) {
        if self.playlist.is_empty() {
            return;
        }
        match self.local_status {
            PlaybackStatus::Playing => {
                let elapsed = self.current_local_pos_secs();
                #[cfg(unix)]
                if let Some(child) = &self.local_child {
                    let _ = Command::new("kill")
                        .args(["-STOP", &child.id().to_string()])
                        .status();
                    self.local_offset_secs = elapsed;
                    self.local_started_at = None;
                    self.local_status = PlaybackStatus::Paused;
                    return;
                }
                self.stop_local();
                self.local_offset_secs = elapsed;
                self.local_status = PlaybackStatus::Paused;
            }
            PlaybackStatus::Paused => {
                #[cfg(unix)]
                if let Some(child) = &self.local_child {
                    let _ = Command::new("kill")
                        .args(["-CONT", &child.id().to_string()])
                        .status();
                    self.local_started_at = Some(Instant::now());
                    self.local_status = PlaybackStatus::Playing;
                    return;
                }
                let idx = self.current_track_idx.unwrap_or(0);
                let pos = self.local_offset_secs;
                self.play_local_index_at(ctx, idx, pos);
            }
            PlaybackStatus::Stopped => {
                let idx = self.current_track_idx.unwrap_or(0);
                self.play_local_index_at(ctx, idx, 0.0);
            }
        }
    }

    pub fn local_next(&mut self, ctx: &egui::Context) {
        if self.playlist.is_empty() {
            return;
        }
        let next = match self.current_track_idx {
            Some(i) if i + 1 < self.playlist.len() => i + 1,
            _ => 0,
        };
        self.play_local_index(ctx, next);
    }

    pub fn local_prev(&mut self, ctx: &egui::Context) {
        if self.playlist.is_empty() {
            return;
        }
        let prev = match self.current_track_idx {
            Some(0) | None => self.playlist.len() - 1,
            Some(i) => i - 1,
        };
        self.play_local_index(ctx, prev);
    }

    pub fn tick(&mut self, ctx: &egui::Context, read_only_demo: bool) {
        if read_only_demo {
            return;
        }

        // 0. Drain async ffprobe duration result
        if let Some(rx) = &self.duration_rx {
            if let Ok((idx, dur)) = rx.try_recv() {
                if let Some(t) = self.playlist.get_mut(idx) {
                    t.duration_secs = Some(dur);
                    save_playlist(&self.playlist);
                }
                self.duration_rx = None;
            }
        }

        // 1. Check if current local track finished -> auto-advance
        if self.local_status == PlaybackStatus::Playing {
            let finished = self
                .local_child
                .as_mut()
                .and_then(|c| c.try_wait().ok().flatten())
                .is_some();
            if finished {
                self.local_child = None;
                self.local_status = PlaybackStatus::Stopped;
                self.local_offset_secs = 0.0;
                self.local_started_at = None;
                if let Some(cur) = self.current_track_idx {
                    if cur + 1 < self.playlist.len() {
                        self.play_local_index(ctx, cur + 1);
                    } else if self.repeat_all && !self.playlist.is_empty() {
                        self.play_local_index(ctx, 0);
                    }
                }
                ctx.request_repaint();
            } else {
                // Smoothly update timeline slider every 250ms while playing
                ctx.request_repaint_after(Duration::from_millis(250));
            }
        }

        // 2. Poll system media players (MPRIS / AppleScript)
        if let Some(rx) = &self.poll_rx {
            if let Ok(list) = rx.try_recv() {
                let prev_service = self.active_player().map(|p| p.service.clone());
                self.players = list;
                if let Some(prev) = prev_service {
                    if let Some(pos) = self.players.iter().position(|p| p.service == prev) {
                        self.selected_idx = pos;
                    } else {
                        self.selected_idx = self
                            .players
                            .iter()
                            .position(|p| p.status == PlaybackStatus::Playing)
                            .unwrap_or(0);
                    }
                } else {
                    self.selected_idx = self
                        .players
                        .iter()
                        .position(|p| p.status == PlaybackStatus::Playing)
                        .unwrap_or(0);
                }
                self.polling = false;
                self.poll_rx = None;
                self.last_poll = Instant::now();
            }
        }

        if !self.polling && self.last_poll.elapsed() >= Duration::from_millis(2500) {
            self.trigger_poll(ctx);
        }
    }

    pub fn trigger_poll(&mut self, ctx: &egui::Context) {
        if self.polling {
            return;
        }
        self.polling = true;
        let (tx, rx) = mpsc::channel();
        self.poll_rx = Some(rx);
        let ctx_c = ctx.clone();
        std::thread::spawn(move || {
            let list = query_system_players();
            let _ = tx.send(list);
            ctx_c.request_repaint();
        });
    }

    pub fn send_system_command(&mut self, ctx: &egui::Context, cmd: MediaCommand) {
        let target_service = self
            .active_player()
            .map(|p| p.service.clone())
            .unwrap_or_default();
        if cmd == MediaCommand::PlayPause {
            if let Some(p) = self.players.get_mut(self.selected_idx) {
                p.status = match p.status {
                    PlaybackStatus::Playing => PlaybackStatus::Paused,
                    _ => PlaybackStatus::Playing,
                };
            }
        }
        let ctx_c = ctx.clone();
        std::thread::spawn(move || {
            dispatch_media_command(&target_service, cmd);
            std::thread::sleep(Duration::from_millis(250));
            ctx_c.request_repaint();
        });
        self.last_poll = Instant::now() - Duration::from_secs(2);
    }
}

fn spawn_local_audio_player(path: &Path, start_secs: f32) -> Result<Child, String> {
    #[cfg(target_os = "linux")]
    {
        let ss = format!("{:.2}", start_secs.max(0.0));
        let mut ff_args = vec![
            "-nodisp".into(),
            "-autoexit".into(),
            "-loglevel".into(),
            "quiet".into(),
        ];
        if start_secs > 0.2 {
            ff_args.push("-ss".into());
            ff_args.push(ss.clone());
        }
        ff_args.push(path.to_string_lossy().into());

        let mut mpv_args = vec!["--no-video".into(), "--really-quiet".into()];
        if start_secs > 0.2 {
            mpv_args.push(format!("--start={ss}"));
        }
        mpv_args.push(path.to_string_lossy().into());

        let candidates: &[(&str, Vec<String>)] = &[
            ("ffplay", ff_args),
            ("mpv", mpv_args),
            (
                "cvlc",
                vec![
                    "--intf".into(),
                    "dummy".into(),
                    "--play-and-exit".into(),
                    path.to_string_lossy().into(),
                ],
            ),
            ("paplay", vec![path.to_string_lossy().into()]),
        ];
        for (bin, args) in candidates {
            if let Ok(child) = Command::new(bin)
                .args(args)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
            {
                return Ok(child);
            }
        }
        Err("Pemutar audio tidak ditemukan (pasang ffmpeg atau mpv).".into())
    }

    #[cfg(target_os = "macos")]
    {
        let _ = start_secs;
        Command::new("afplay")
            .arg(path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("Gagal memutar audio (afplay): {e}"))
    }

    #[cfg(target_os = "windows")]
    {
        let escaped = path.to_string_lossy().replace('\'', "''");
        let ps = format!(
            "Add-Type -AssemblyName presentationCore; \
             $p = New-Object System.Windows.Media.MediaPlayer; \
             $p.Open([uri]'{}'); $p.Position = [TimeSpan]::FromSeconds({:.2}); $p.Play(); \
             Start-Sleep -Milliseconds 600; \
             while ($p.Position -lt $p.NaturalDuration.TimeSpan) {{ Start-Sleep -Milliseconds 400 }}",
            escaped,
            start_secs.max(0.0)
        );
        Command::new("powershell")
            .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &ps])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("Gagal memutar audio di Windows: {e}"))
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        let _ = (path, start_secs);
        Err("Pemutar audio lokal tidak didukung di OS ini.".into())
    }
}

// ============================================================================
// CRISP VECTOR ICONS (ZERO EMOJI!)
// ============================================================================

fn draw_prev_icon(p: &egui::Painter, r: Rect, c: Color32) {
    let cx = r.center().x;
    let cy = r.center().y;
    let s = r.height() * 0.28;
    p.rect_filled(
        Rect::from_min_max(Pos2::new(cx - s - 2.0, cy - s), Pos2::new(cx - s, cy + s)),
        CornerRadius::same(1),
        c,
    );
    p.add(egui::Shape::convex_polygon(
        vec![
            Pos2::new(cx - s + 1.0, cy),
            Pos2::new(cx + s + 1.0, cy - s),
            Pos2::new(cx + s + 1.0, cy + s),
        ],
        c,
        Stroke::NONE,
    ));
}

fn draw_next_icon(p: &egui::Painter, r: Rect, c: Color32) {
    let cx = r.center().x;
    let cy = r.center().y;
    let s = r.height() * 0.28;
    p.add(egui::Shape::convex_polygon(
        vec![
            Pos2::new(cx - s - 1.0, cy - s),
            Pos2::new(cx + s - 1.0, cy),
            Pos2::new(cx - s - 1.0, cy + s),
        ],
        c,
        Stroke::NONE,
    ));
    p.rect_filled(
        Rect::from_min_max(Pos2::new(cx + s, cy - s), Pos2::new(cx + s + 2.0, cy + s)),
        CornerRadius::same(1),
        c,
    );
}

fn draw_play_icon(p: &egui::Painter, r: Rect, c: Color32) {
    let cx = r.center().x;
    let cy = r.center().y;
    let s = r.height() * 0.30;
    p.add(egui::Shape::convex_polygon(
        vec![
            Pos2::new(cx - s * 0.7, cy - s),
            Pos2::new(cx + s, cy),
            Pos2::new(cx - s * 0.7, cy + s),
        ],
        c,
        Stroke::NONE,
    ));
}

fn draw_pause_icon(p: &egui::Painter, r: Rect, c: Color32) {
    let cx = r.center().x;
    let cy = r.center().y;
    let h = r.height() * 0.30;
    let w = 2.6;
    p.rect_filled(
        Rect::from_min_max(Pos2::new(cx - w - 1.8, cy - h), Pos2::new(cx - 1.8, cy + h)),
        CornerRadius::same(1),
        c,
    );
    p.rect_filled(
        Rect::from_min_max(Pos2::new(cx + 1.8, cy - h), Pos2::new(cx + 1.8 + w, cy + h)),
        CornerRadius::same(1),
        c,
    );
}

fn draw_music_note_icon(p: &egui::Painter, r: Rect, c: Color32) {
    let x1 = r.left() + r.width() * 0.28;
    let x2 = r.left() + r.width() * 0.74;
    let top = r.top() + r.height() * 0.20;
    let bot = r.bottom() - r.height() * 0.22;
    p.line_segment([Pos2::new(x1, bot), Pos2::new(x1, top + 2.0)], Stroke::new(1.6_f32, c));
    p.line_segment([Pos2::new(x2, bot - 2.0), Pos2::new(x2, top)], Stroke::new(1.6_f32, c));
    p.line_segment([Pos2::new(x1, top + 2.0), Pos2::new(x2, top)], Stroke::new(2.2_f32, c));
    p.circle_filled(Pos2::new(x1 - 1.5, bot), 2.5, c);
    p.circle_filled(Pos2::new(x2 - 1.5, bot - 2.0), 2.5, c);
}

fn draw_playlist_icon(p: &egui::Painter, r: Rect, c: Color32) {
    let l = r.left() + 2.0;
    let rt = r.right() - 2.0;
    for dy in [-3.5_f32, 0.0, 3.5] {
        let y = r.center().y + dy;
        p.line_segment([Pos2::new(l, y), Pos2::new(rt, y)], Stroke::new(1.5_f32, c));
    }
}

fn vec_icon_btn(
    ui: &mut egui::Ui,
    size: Vec2,
    fill: Color32,
    stroke: Stroke,
    icon_col: Color32,
    tip: &str,
    draw_fn: impl FnOnce(&egui::Painter, Rect, Color32),
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let bg = if resp.hovered() {
        fill.linear_multiply(1.15)
    } else {
        fill
    };
    ui.painter().rect_filled(rect, CornerRadius::same(7), bg);
    if stroke.width > 0.0 {
        ui.painter()
            .rect_stroke(rect, CornerRadius::same(7), stroke, egui::StrokeKind::Inside);
    }
    draw_fn(ui.painter(), rect, icon_col);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tip)
}

// ============================================================================
// SYSTEM MEDIA QUERIES (MPRIS / AppleScript / Windows)
// ============================================================================

fn friendly_source_name(service: &str, identity: &str) -> String {
    let low_s = service.to_lowercase();
    let low_i = identity.to_lowercase();
    if low_s.contains("spotify") || low_i.contains("spotify") {
        "Spotify".into()
    } else if low_s.contains("chromium")
        || low_s.contains("chrome")
        || low_i.contains("chrome")
        || low_i.contains("chromium")
    {
        "Chrome / YouTube".into()
    } else if low_s.contains("firefox") || low_i.contains("firefox") {
        "Firefox / YouTube".into()
    } else if low_s.contains("brave") || low_i.contains("brave") {
        "Brave / YouTube".into()
    } else if low_s.contains("vlc") || low_i.contains("vlc") {
        "VLC".into()
    } else if !identity.trim().is_empty() {
        identity.trim().to_string()
    } else {
        service
            .trim_start_matches("org.mpris.MediaPlayer2.")
            .split('.')
            .next()
            .unwrap_or("Media")
            .to_string()
    }
}

#[cfg(target_os = "linux")]
fn query_system_players() -> Vec<MediaPlayerInfo> {
    let script = r#"
import json, sys
try:
    from gi.repository import Gio, GLib
except Exception:
    print("[]")
    sys.exit(0)

bus = Gio.bus_get_sync(Gio.BusType.SESSION, None)
names = bus.call_sync(
    "org.freedesktop.DBus",
    "/org/freedesktop/DBus",
    "org.freedesktop.DBus",
    "ListNames",
    None,
    None,
    Gio.DBusCallFlags.NONE,
    800,
    None,
).unpack()[0]

out = []
for svc in names:
    if not svc.startswith("org.mpris.MediaPlayer2."):
        continue
    try:
        props = Gio.DBusProxy.new_sync(
            bus, Gio.DBusProxyFlags.NONE, None,
            svc, "/org/mpris/MediaPlayer2", "org.freedesktop.DBus.Properties", None
        )
        status_v = props.call_sync(
            "Get", GLib.Variant("(ss)", ("org.mpris.MediaPlayer2.Player", "PlaybackStatus")),
            Gio.DBusCallFlags.NONE, 500, None
        ).unpack()[0]
        meta_v = props.call_sync(
            "Get", GLib.Variant("(ss)", ("org.mpris.MediaPlayer2.Player", "Metadata")),
            Gio.DBusCallFlags.NONE, 500, None
        ).unpack()[0]
        try:
            ident_v = props.call_sync(
                "Get", GLib.Variant("(ss)", ("org.mpris.MediaPlayer2", "Identity")),
                Gio.DBusCallFlags.NONE, 400, None
            ).unpack()[0]
        except Exception:
            ident_v = ""
        title = str(meta_v.get("xesam:title", "") or "").strip()
        artists = meta_v.get("xesam:artist", [])
        if isinstance(artists, (list, tuple)):
            artist = ", ".join(str(a) for a in artists if a).strip()
        else:
            artist = str(artists or "").strip()
        album = str(meta_v.get("xesam:album", "") or "").strip()
        out.append({
            "service": svc,
            "identity": str(ident_v or ""),
            "status": str(status_v or "Stopped"),
            "title": title,
            "artist": artist,
            "album": album,
        })
    except Exception:
        continue

print(json.dumps(out))
"#;

    let Ok(out) = Command::new("python3").args(["-c", script]).output() else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    let raw = String::from_utf8_lossy(&out.stdout);
    let Ok(vals) = serde_json::from_str::<Vec<serde_json::Value>>(raw.trim()) else {
        return Vec::new();
    };

    vals.into_iter()
        .map(|v| {
            let service = v["service"].as_str().unwrap_or("").to_string();
            let identity = v["identity"].as_str().unwrap_or("");
            let source = friendly_source_name(&service, identity);
            let status = match v["status"].as_str().unwrap_or("Stopped") {
                "Playing" => PlaybackStatus::Playing,
                "Paused" => PlaybackStatus::Paused,
                _ => PlaybackStatus::Stopped,
            };
            MediaPlayerInfo {
                service,
                source,
                title: clean_display_title(v["title"].as_str().unwrap_or("")),
                artist: v["artist"].as_str().unwrap_or("").to_string(),
                album: v["album"].as_str().unwrap_or("").to_string(),
                status,
            }
        })
        .collect()
}

#[cfg(target_os = "macos")]
fn query_system_players() -> Vec<MediaPlayerInfo> {
    let mut out = Vec::new();
    for (app, label) in [("Spotify", "Spotify"), ("Music", "Apple Music")] {
        let script = format!(
            "if application \"{app}\" is running then\n\
               tell application \"{app}\"\n\
                 set st to player state as string\n\
                 if st is \"playing\" or st is \"paused\" then\n\
                   return st & \"||\" & (name of current track) & \"||\" & (artist of current track) & \"||\" & (album of current track)\n\
                 end if\n\
               end tell\n\
             end if"
        );
        if let Ok(res) = Command::new("osascript").args(["-e", &script]).output() {
            if res.status.success() {
                let s = String::from_utf8_lossy(&res.stdout).trim().to_string();
                let parts: Vec<&str> = s.split("||").collect();
                if parts.len() >= 3 {
                    out.push(MediaPlayerInfo {
                        service: app.into(),
                        source: label.into(),
                        title: clean_display_title(parts[1].trim()),
                        artist: parts[2].trim().into(),
                        album: parts.get(3).copied().unwrap_or("").trim().into(),
                        status: if parts[0].eq_ignore_ascii_case("playing") {
                            PlaybackStatus::Playing
                        } else {
                            PlaybackStatus::Paused
                        },
                    });
                }
            }
        }
    }
    out
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn query_system_players() -> Vec<MediaPlayerInfo> {
    Vec::new()
}

fn dispatch_media_command(service: &str, cmd: MediaCommand) {
    #[cfg(target_os = "linux")]
    {
        if service.is_empty() {
            return;
        }
        let method = match cmd {
            MediaCommand::PlayPause => "PlayPause",
            MediaCommand::Next => "Next",
            MediaCommand::Previous => "Previous",
        };
        let _ = Command::new("gdbus")
            .args([
                "call",
                "--session",
                "--dest",
                service,
                "--object-path",
                "/org/mpris/MediaPlayer2",
                "--method",
                &format!("org.mpris.MediaPlayer2.Player.{method}"),
            ])
            .output();
    }

    #[cfg(target_os = "macos")]
    {
        let app = if service.is_empty() { "Spotify" } else { service };
        let action = match cmd {
            MediaCommand::PlayPause => "playpause",
            MediaCommand::Next => "next track",
            MediaCommand::Previous => "previous track",
        };
        let _ = Command::new("osascript")
            .args(["-e", &format!("tell application \"{app}\" to {action}")])
            .output();
    }

    #[cfg(target_os = "windows")]
    {
        let _ = service;
        let vk = match cmd {
            MediaCommand::PlayPause => "0xB3",
            MediaCommand::Next => "0xB0",
            MediaCommand::Previous => "0xB1",
        };
        let ps = format!(
            "Add-Type -MemberDefinition '[DllImport(\"user32.dll\")] public static extern void keybd_event(byte bVk, byte bScan, uint dwFlags, UIntPtr dwExtraInfo);' -Name K -Namespace W; \
             [W.K]::keybd_event({vk}, 0, 0, [UIntPtr]::Zero); \
             [W.K]::keybd_event({vk}, 0, 2, [UIntPtr]::Zero);"
        );
        let _ = Command::new("powershell")
            .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &ps])
            .output();
    }
}

pub fn open_music_url(url: &str) {
    #[cfg(target_os = "linux")]
    let _ = Command::new("xdg-open").arg(url).spawn();
    #[cfg(target_os = "macos")]
    let _ = Command::new("open").arg(url).spawn();
    #[cfg(target_os = "windows")]
    let _ = Command::new("cmd").args(["/C", "start", "", url]).spawn();
}

// ============================================================================
// 1. BOTTOM STATUS BAR MINI-PLAYER (ZERO EMOJI)
// ============================================================================

pub fn render_bottom_mini_player(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    pal: &Palette,
    lang: Lang,
    state: &mut MusicPlayerState,
) {
    let use_local = state.local_status != PlaybackStatus::Stopped
        || (state.mode == MusicMode::Local && !state.playlist.is_empty());

    let (title_full, source, is_playing, accent) = if use_local {
        let Some(idx) = state.current_track_idx else {
            return;
        };
        let Some(tr) = state.playlist.get(idx) else {
            return;
        };
        (
            tr.title.clone(),
            t(lang, "Playlist Lokal", "Local Playlist").to_string(),
            state.local_status == PlaybackStatus::Playing,
            pal.emerald,
        )
    } else if let Some(p) = state.active_player() {
        let raw = if !p.title.is_empty() && !p.artist.is_empty() {
            format!("{} — {}", p.title, p.artist)
        } else if !p.title.is_empty() {
            p.title.clone()
        } else {
            p.source.clone()
        };
        let acc = if p.source == "Spotify" {
            Color32::from_rgb(30, 215, 96)
        } else if p.source.contains("YouTube") {
            Color32::from_rgb(248, 113, 113)
        } else {
            pal.accent
        };
        (raw, p.source.clone(), p.status == PlaybackStatus::Playing, acc)
    } else {
        return;
    };

    ui.label(RichText::new("•").size(10.0).color(pal.text_muted));
    let (nr, _) = ui.allocate_exact_size(Vec2::splat(13.0), Sense::hover());
    draw_music_note_icon(ui.painter(), nr, accent);

    let short: String = if title_full.chars().count() > 24 {
        format!("{}…", title_full.chars().take(23).collect::<String>())
    } else {
        title_full.clone()
    };
    let lbl = ui
        .add(
            egui::Label::new(RichText::new(short).size(11.0).color(pal.text_primary))
                .selectable(false)
                .sense(Sense::click()),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(format!("{source} — {title_full}\n{}", t(lang, "Klik untuk buka Playlist", "Click to open Playlist")));
    if lbl.clicked() {
        state.playlist_modal_open = true;
    }

    if vec_icon_btn(
        ui,
        Vec2::new(18.0, 18.0),
        Color32::TRANSPARENT,
        Stroke::NONE,
        pal.text_secondary,
        t(lang, "Sebelumnya", "Previous"),
        draw_prev_icon,
    )
    .clicked()
    {
        if use_local {
            state.local_prev(ctx);
        } else {
            state.send_system_command(ctx, MediaCommand::Previous);
        }
    }
    if vec_icon_btn(
        ui,
        Vec2::new(20.0, 18.0),
        Color32::TRANSPARENT,
        Stroke::NONE,
        accent,
        if is_playing { "Pause" } else { "Play" },
        if is_playing { draw_pause_icon } else { draw_play_icon },
    )
    .clicked()
    {
        if use_local {
            state.toggle_local_play_pause(ctx);
        } else {
            state.send_system_command(ctx, MediaCommand::PlayPause);
        }
    }
    if vec_icon_btn(
        ui,
        Vec2::new(18.0, 18.0),
        Color32::TRANSPARENT,
        Stroke::NONE,
        pal.text_secondary,
        t(lang, "Berikutnya", "Next"),
        draw_next_icon,
    )
    .clicked()
    {
        if use_local {
            state.local_next(ctx);
        } else {
            state.send_system_command(ctx, MediaCommand::Next);
        }
    }
}

// ============================================================================
// 2. SLEEK COMPACT TOP MUSIC BAR (WITH TIMELINE SEEK SLIDER + PLAYLIST MODAL TRIGGER)
// ============================================================================

pub fn render_compact_music_bar(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    pal: &Palette,
    lang: Lang,
    state: &mut MusicPlayerState,
) {
    let is_local = state.mode == MusicMode::Local;
    let is_playing = if is_local {
        state.local_status == PlaybackStatus::Playing
    } else {
        state
            .active_player()
            .map(|p| p.status == PlaybackStatus::Playing)
            .unwrap_or(false)
    };
    let accent = if is_local {
        pal.emerald
    } else {
        pal.accent
    };

    let mut seek_req: Option<f32> = None;
    let mut sys_cmd: Option<MediaCommand> = None;

    Frame::new()
        .fill(pal.bg_card)
        .stroke(Stroke::new(1.0_f32, pal.border))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::symmetric(14, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;

                // Left: Vector music icon + Track title
                let (icon_r, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                draw_music_note_icon(ui.painter(), icon_r, accent);

                let track_title = if is_local {
                    state
                        .current_track_idx
                        .and_then(|i| state.playlist.get(i))
                        .map(|t| t.title.clone())
                        .unwrap_or_else(|| t(lang, "Belum ada lagu di playlist", "No tracks in playlist").into())
                } else {
                    state
                        .active_player()
                        .map(|p| {
                            if !p.title.is_empty() {
                                format!("{} — {}", p.title, p.source)
                            } else {
                                p.source.clone()
                            }
                        })
                        .unwrap_or_else(|| t(lang, "Tidak ada pemutar aktif", "No active system player").into())
                };
                let short: String = if track_title.chars().count() > 28 {
                    format!("{}…", track_title.chars().take(27).collect::<String>())
                } else {
                    track_title.clone()
                };
                ui.add_sized(
                    Vec2::new(185.0, 20.0),
                    egui::Label::new(
                        RichText::new(short)
                            .size(12.0)
                            .strong()
                            .color(pal.text_primary),
                    )
                    .truncate()
                    .selectable(false),
                )
                .on_hover_text(&track_title);

                // Transport buttons (Prev, Play/Pause, Next)
                if vec_icon_btn(
                    ui,
                    Vec2::new(26.0, 26.0),
                    pal.bg_input,
                    Stroke::new(1.0_f32, pal.border),
                    pal.text_primary,
                    t(lang, "Lagu sebelumnya", "Previous"),
                    draw_prev_icon,
                )
                .clicked()
                {
                    if is_local {
                        state.local_prev(ctx);
                    } else {
                        sys_cmd = Some(MediaCommand::Previous);
                    }
                }
                if vec_icon_btn(
                    ui,
                    Vec2::new(32.0, 26.0),
                    accent,
                    Stroke::NONE,
                    Color32::WHITE,
                    if is_playing { "Pause" } else { "Play" },
                    if is_playing { draw_pause_icon } else { draw_play_icon },
                )
                .clicked()
                {
                    if is_local {
                        if state.playlist.is_empty() {
                            state.playlist_modal_open = true;
                        } else {
                            state.toggle_local_play_pause(ctx);
                        }
                    } else {
                        sys_cmd = Some(MediaCommand::PlayPause);
                    }
                }
                if vec_icon_btn(
                    ui,
                    Vec2::new(26.0, 26.0),
                    pal.bg_input,
                    Stroke::new(1.0_f32, pal.border),
                    pal.text_primary,
                    t(lang, "Lagu berikutnya", "Next"),
                    draw_next_icon,
                )
                .clicked()
                {
                    if is_local {
                        state.local_next(ctx);
                    } else {
                        sys_cmd = Some(MediaCommand::Next);
                    }
                }

                // Middle: Interactive Seekable Timeline Slider (fills remaining horizontal space cleanly!)
                let right_reserve = 112.0_f32;
                let slider_block_w = (ui.available_width() - right_reserve).max(90.0);
                if is_local {
                    let cur_pos = state.current_local_pos_secs();
                    let total_dur = state.current_local_duration_secs().unwrap_or(180.0).max(1.0);
                    let mut slider_val = cur_pos.min(total_dur);

                    ui.label(
                        RichText::new(fmt_mm_ss(cur_pos))
                            .size(10.5)
                            .monospace()
                            .color(pal.text_secondary),
                    );
                    let track_w = (slider_block_w - 86.0).max(50.0);
                    ui.scope(|ui| {
                        ui.spacing_mut().slider_width = track_w;
                        let s_resp = ui.add_enabled(
                            !state.playlist.is_empty(),
                            egui::Slider::new(&mut slider_val, 0.0..=total_dur)
                                .show_value(false)
                                .trailing_fill(true),
                        );
                        if s_resp.drag_stopped() || (s_resp.clicked() && !s_resp.dragged()) {
                            seek_req = Some(slider_val);
                        }
                    });
                    let dur_label = state
                        .current_local_duration_secs()
                        .map(fmt_mm_ss)
                        .unwrap_or_else(|| "--:--".into());
                    ui.label(
                        RichText::new(dur_label)
                            .size(10.5)
                            .monospace()
                            .color(pal.text_muted),
                    );
                } else {
                    ui.add_sized(
                        Vec2::new(slider_block_w, 20.0),
                        egui::Label::new(
                            RichText::new(t(
                                lang,
                                "Mode Kontrol Sistem (Spotify / YouTube / VLC)",
                                "System Control Mode (Spotify / YouTube / VLC)",
                            ))
                            .size(11.0)
                            .color(pal.text_muted),
                        )
                        .truncate()
                        .selectable(false),
                    );
                }

                // Right: Playlist button (opens clean modal)
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let pl_label = format!(
                        "{} ({})",
                        t(lang, "Playlist", "Playlist"),
                        state.playlist.len()
                    );
                    let (btn_r, btn_resp) =
                        ui.allocate_exact_size(Vec2::new(96.0, 26.0), Sense::click());
                    let bg = if state.playlist_modal_open {
                        pal.accent_soft
                    } else if btn_resp.hovered() {
                        pal.bg_card_hover
                    } else {
                        pal.bg_input
                    };
                    let fg = if state.playlist_modal_open {
                        pal.accent
                    } else {
                        pal.text_primary
                    };
                    ui.painter().rect_filled(btn_r, CornerRadius::same(7), bg);
                    ui.painter().rect_stroke(
                        btn_r,
                        CornerRadius::same(7),
                        Stroke::new(
                            1.0_f32,
                            if state.playlist_modal_open {
                                pal.accent
                            } else {
                                pal.border
                            },
                        ),
                        egui::StrokeKind::Inside,
                    );
                    draw_playlist_icon(
                        ui.painter(),
                        Rect::from_min_size(Pos2::new(btn_r.left() + 8.0, btn_r.top() + 5.0), Vec2::splat(16.0)),
                        fg,
                    );
                    ui.painter().text(
                        Pos2::new(btn_r.left() + 28.0, btn_r.center().y),
                        egui::Align2::LEFT_CENTER,
                        pl_label,
                        egui::FontId::proportional(11.2),
                        fg,
                    );
                    if btn_resp
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(t(lang, "Buka daftar playlist & pengaturan musik", "Open playlist & music sources"))
                        .clicked()
                    {
                        state.playlist_modal_open = !state.playlist_modal_open;
                    }
                });
            });
        });

    if let Some(pos) = seek_req {
        state.seek_local(ctx, pos);
    }
    if let Some(cmd) = sys_cmd {
        state.send_system_command(ctx, cmd);
    }
}

// ============================================================================
// 3. PLAYLIST MODAL POPUP (OPENED ON CLICKING "Playlist (N)")
// ============================================================================

pub fn render_playlist_modal(
    ctx: &egui::Context,
    pal: &Palette,
    lang: Lang,
    state: &mut MusicPlayerState,
) {
    if !state.playlist_modal_open {
        return;
    }

    let mut open = true;
    let mut play_idx: Option<usize> = None;
    let mut remove_idx: Option<usize> = None;

    egui::Window::new(t(lang, "Playlist & Sumber Musik", "Music Playlist & Sources"))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
        .fixed_size(Vec2::new(470.0, 390.0))
        .order(egui::Order::Foreground)
        .frame(
            Frame::new()
                .fill(pal.bg_modal)
                .stroke(Stroke::new(1.2_f32, pal.border_strong))
                .corner_radius(CornerRadius::same(14))
                .inner_margin(Margin::same(16))
                .shadow(ctx.style().visuals.window_shadow),
        )
        .show(ctx, |ui| {
            // Mode Tabs: Local Playlist | System (Spotify / YouTube)
            ui.horizontal(|ui| {
                for (m, lbl) in [
                    (MusicMode::Local, t(lang, "Playlist Lokal", "Local Playlist")),
                    (MusicMode::System, t(lang, "Sistem (Spotify / YouTube)", "System (Spotify / YouTube)")),
                ] {
                    let sel = state.mode == m;
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new(lbl)
                                    .size(11.8)
                                    .strong()
                                    .color(if sel { Color32::WHITE } else { pal.text_primary }),
                            )
                            .fill(if sel { pal.accent } else { pal.bg_card })
                            .stroke(Stroke::new(1.0_f32, pal.border))
                            .corner_radius(CornerRadius::same(8))
                            .min_size(Vec2::new(0.0, 28.0)),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                    {
                        state.mode = m;
                    }
                }
            });

            ui.add_space(10.0);

            match state.mode {
                MusicMode::Local => {
                    ui.horizontal(|ui| {
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(t(lang, "+ Tambah Lagu", "+ Add Files"))
                                        .size(11.5)
                                        .strong()
                                        .color(Color32::WHITE),
                                )
                                .fill(pal.accent)
                                .corner_radius(CornerRadius::same(7)),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                        {
                            let files = ubuntu::pick_music_files();
                            state.add_local_files(files);
                        }
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(t(lang, "+ Folder Musik", "+ Add Folder"))
                                        .size(11.5)
                                        .color(pal.text_primary),
                                )
                                .fill(pal.bg_card)
                                .stroke(Stroke::new(1.0_f32, pal.border))
                                .corner_radius(CornerRadius::same(7)),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                        {
                            if let Some(dir) = ubuntu::pick_import_folder() {
                                state.add_local_folder(&dir);
                            }
                        }
                        ui.checkbox(&mut state.repeat_all, t(lang, "Ulangi", "Repeat"));
                        if !state.playlist.is_empty() {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new(t(lang, "Kosongkan", "Clear"))
                                                .size(11.0)
                                                .color(pal.danger),
                                        )
                                        .fill(pal.danger_soft)
                                        .corner_radius(CornerRadius::same(6)),
                                    )
                                    .clicked()
                                {
                                    state.stop_local();
                                    state.playlist.clear();
                                    state.current_track_idx = None;
                                    save_playlist(&state.playlist);
                                }
                            });
                        }
                    });

                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(6.0);

                    let is_playing = state.local_status == PlaybackStatus::Playing;
                    ScrollArea::vertical()
                        .id_salt("modal_music_playlist_scroll")
                        .max_height(260.0)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            if state.playlist.is_empty() {
                                ui.add_space(40.0);
                                ui.vertical_centered(|ui| {
                                    ui.label(
                                        RichText::new(t(
                                            lang,
                                            "Playlist kosong. Klik '+ Tambah Lagu' atau '+ Folder Musik' untuk memuat file MP3/WAV/FLAC/OGG.",
                                            "Playlist is empty. Click '+ Add Files' or '+ Add Folder' to load local MP3/WAV/FLAC/OGG audio.",
                                        ))
                                        .size(12.0)
                                        .color(pal.text_secondary),
                                    );
                                });
                            } else {
                                ui.spacing_mut().item_spacing.y = 4.0;
                                for (idx, track) in state.playlist.iter().enumerate() {
                                    let is_cur = state.current_track_idx == Some(idx);
                                    Frame::new()
                                        .fill(if is_cur { pal.emerald_soft } else { pal.bg_card })
                                        .stroke(Stroke::new(
                                            1.0_f32,
                                            if is_cur { pal.emerald } else { pal.border },
                                        ))
                                        .corner_radius(CornerRadius::same(8))
                                        .inner_margin(Margin::symmetric(10, 6))
                                        .show(ui, |ui| {
                                            ui.horizontal(|ui| {
                                                let tag = if is_cur && is_playing {
                                                    "PLAY"
                                                } else {
                                                    ""
                                                };
                                                let lbl_text = if tag.is_empty() {
                                                    format!("{}. {}", idx + 1, track.title)
                                                } else {
                                                    format!("[{tag}] {}", track.title)
                                                };
                                                let right_cols_w = if track.duration_secs.is_some() {
                                                    84.0
                                                } else {
                                                    34.0
                                                };
                                                let title_w =
                                                    (ui.available_width() - right_cols_w).max(120.0);
                                                let r = ui
                                                    .add_sized(
                                                        Vec2::new(title_w, 20.0),
                                                        egui::Label::new(
                                                            RichText::new(&lbl_text)
                                                                .size(12.0)
                                                                .strong()
                                                                .color(if is_cur {
                                                                    pal.emerald
                                                                } else {
                                                                    pal.text_primary
                                                                }),
                                                        )
                                                        .truncate()
                                                        .selectable(false)
                                                        .sense(Sense::click()),
                                                    )
                                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                                    .on_hover_text(&track.title);
                                                if r.clicked() {
                                                    play_idx = Some(idx);
                                                }
                                                ui.with_layout(
                                                    Layout::right_to_left(Align::Center),
                                                    |ui| {
                                                        ui.spacing_mut().item_spacing.x = 6.0;
                                                        let (xr, xresp) = ui.allocate_exact_size(
                                                            Vec2::new(20.0, 20.0),
                                                            Sense::click(),
                                                        );
                                                        if xresp.hovered() {
                                                            ui.painter().rect_filled(
                                                                xr,
                                                                CornerRadius::same(5),
                                                                pal.danger_soft,
                                                            );
                                                        }
                                                        ui.painter().text(
                                                            xr.center(),
                                                            egui::Align2::CENTER_CENTER,
                                                            "×",
                                                            egui::FontId::proportional(13.0),
                                                            if xresp.hovered() {
                                                                pal.danger
                                                            } else {
                                                                pal.text_secondary
                                                            },
                                                        );
                                                        if xresp
                                                            .on_hover_cursor(
                                                                egui::CursorIcon::PointingHand,
                                                            )
                                                            .on_hover_text(t(
                                                                lang,
                                                                "Hapus dari playlist",
                                                                "Remove from playlist",
                                                            ))
                                                            .clicked()
                                                        {
                                                            remove_idx = Some(idx);
                                                        }
                                                        if let Some(dur) = track.duration_secs {
                                                            ui.label(
                                                                RichText::new(fmt_mm_ss(dur))
                                                                    .size(10.5)
                                                                    .monospace()
                                                                    .color(pal.text_muted),
                                                            );
                                                        }
                                                    },
                                                );
                                            });
                                        });
                                }
                            }
                        });
                }

                MusicMode::System => {
                    ui.label(
                        RichText::new(t(
                            lang,
                            "Pemutar media desktop yang terdeteksi (Spotify, YouTube/Chrome, VLC):",
                            "Detected desktop media players (Spotify, YouTube/Chrome, VLC):",
                        ))
                        .size(12.0)
                        .color(pal.text_secondary),
                    );
                    ui.add_space(8.0);
                    if state.players.is_empty() {
                        ui.label(
                            RichText::new(t(
                                lang,
                                "Belum ada pemutar media aktif. Buka Spotify atau YouTube Music di browser:",
                                "No active media players detected. Open Spotify or YouTube Music:",
                            ))
                            .size(11.8)
                            .color(pal.text_muted),
                        );
                    } else {
                        for (i, p) in state.players.iter().enumerate() {
                            let sel = state.selected_idx == i;
                            if ui
                                .selectable_label(
                                    sel,
                                    format!(
                                        "{} — {}",
                                        p.source,
                                        if p.title.is_empty() { "Idle" } else { &p.title }
                                    ),
                                )
                                .clicked()
                            {
                                state.selected_idx = i;
                            }
                        }
                    }
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        if ui.button("Buka Spotify Web").clicked() {
                            open_music_url("https://open.spotify.com");
                        }
                        if ui.button("Buka YouTube Music").clicked() {
                            open_music_url("https://music.youtube.com");
                        }
                        if ui.button(t(lang, "Segarkan", "Refresh")).clicked() {
                            state.trigger_poll(ctx);
                        }
                    });
                }
            }
        });

    if !open {
        state.playlist_modal_open = false;
    }
    if let Some(idx) = play_idx {
        state.play_local_index(ctx, idx);
    }
    if let Some(idx) = remove_idx {
        state.remove_track(idx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_mpris_services_to_friendly_names() {
        assert_eq!(
            friendly_source_name("org.mpris.MediaPlayer2.spotify", "Spotify"),
            "Spotify"
        );
        assert_eq!(
            friendly_source_name("org.mpris.MediaPlayer2.chromium.instance123", "Chromium"),
            "Chrome / YouTube"
        );
        assert_eq!(
            friendly_source_name("org.mpris.MediaPlayer2.vlc", "VLC media player"),
            "VLC"
        );
    }

    #[test]
    fn recognizes_common_local_audio_extensions() {
        assert!(is_audio_file(Path::new("/music/lofi_beats.mp3")));
        assert!(is_audio_file(Path::new("/music/ambient.FLAC")));
        assert!(!is_audio_file(Path::new("/notes/readme.md")));
    }

    #[test]
    fn strips_emoji_from_track_titles_cleanly() {
        assert_eq!(clean_display_title("Ya Muhammad ❤️ Beautiful"), "Ya Muhammad Beautiful");
        assert_eq!(fmt_mm_ss(125.4), "02:05");
    }
}
