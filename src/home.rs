//! Modern Home Dashboard & built-in Productivity Tools for My Only Notes.
//!
//! Includes:
//! - Hero Greeting Banner with 4 KPI stat cards (Total Notes, Notebooks, Projects, Tags)
//!   and a live Clock + Date + Location & Weather card (Open-Meteo + IP geolocation via `curl`).
//! - Quick Tools grid launching built-in interactive tools:
//!   Stopwatch, Timer, Calculator, Pomodoro, Sound Recorder (with 1-click Whisper transcribe),
//!   and customizable cross-platform App Launcher / Shortcuts.
//! - Focus (Pomodoro) circular progress ring synced with Coolby's Pomodoro timer.
//! - Today's Notes card with quick `+ Catatan Baru`.
//! - Activity & Progress summary card (7-day activity, Gantt tasks, checklist progress).
//! - Recent Notes clickable list.
//! - Interactive Mini Calendar with note/reminder/deadline indicators.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use chrono::{Datelike, Local, NaiveDate, Timelike};
use eframe::egui::{
    self, Align, Align2, Color32, ColorImage, CornerRadius, FontId, Frame, Layout, Margin, Pos2,
    Rect, RichText, ScrollArea, Sense, Stroke, TextEdit, TextureHandle, TextureOptions, Vec2,
};

// Crisp minimalist Nano Banana icons embedded directly into the binary for cross-platform reliability.
const TOOL_ICON_STOPWATCH: &[u8] = include_bytes!("../assets/tools/stopwatch.png");
const TOOL_ICON_TIMER: &[u8] = include_bytes!("../assets/tools/timer.png");
const TOOL_ICON_ALARM: &[u8] = include_bytes!("../assets/tools/alarm.png");
const TOOL_ICON_CALCULATOR: &[u8] = include_bytes!("../assets/tools/calculator.png");
const TOOL_ICON_POMODORO: &[u8] = include_bytes!("../assets/tools/pomodoro.png");
const TOOL_ICON_RECORDER: &[u8] = include_bytes!("../assets/tools/recorder.png");
const TOOL_ICON_LAUNCHER: &[u8] = include_bytes!("../assets/tools/launcher.png");
const TOOL_ICON_AGENDA: &[u8] = include_bytes!("../assets/tools/agenda.png");

/// Lazily loaded GPU textures for the 8 Home Quick Tools icons.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct HeroBgConfig {
    pub image_path: Option<String>,
    /// 0.05..=1.0
    pub opacity: f32,
    /// 1.0..=3.0
    pub zoom: f32,
    /// 0.0..=1.0 (0.5 = centered)
    pub offset_x: f32,
    /// 0.0..=1.0 (0.5 = centered)
    pub offset_y: f32,
}

impl Default for HeroBgConfig {
    fn default() -> Self {
        Self {
            image_path: None,
            opacity: 0.45,
            zoom: 1.0,
            offset_x: 0.5,
            offset_y: 0.5,
        }
    }
}

impl HeroBgConfig {
    fn cfg_path() -> PathBuf {
        let base = dirs::data_local_dir().unwrap_or_else(|| PathBuf::from("."));
        base.join("catatan-notebook").join("hero_bg.json")
    }

    pub fn load() -> Self {
        let Ok(raw) = fs::read_to_string(Self::cfg_path()) else {
            return Self::default();
        };
        let mut cfg = serde_json::from_str::<Self>(&raw).unwrap_or_default();
        if let Some(ref p) = cfg.image_path {
            if !Path::new(p).is_file() {
                cfg.image_path = None;
            }
        }
        cfg.opacity = cfg.opacity.clamp(0.05, 1.0);
        cfg.zoom = cfg.zoom.clamp(1.0, 3.0);
        cfg.offset_x = cfg.offset_x.clamp(0.0, 1.0);
        cfg.offset_y = cfg.offset_y.clamp(0.0, 1.0);
        cfg
    }

    pub fn save(&self) {
        let path = Self::cfg_path();
        if let Some(p) = path.parent() {
            let _ = fs::create_dir_all(p);
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = fs::write(path, json);
        }
    }

    /// Copies a user-selected image safely into the app's media directory so it persists even
    /// if the original file is moved or deleted.
    pub fn import_image(&mut self, src: &Path) -> Result<PathBuf, String> {
        let bytes = fs::read(src).map_err(|e| format!("Gagal membaca gambar: {e}"))?;
        // Validate decodable image before saving
        let _ = image::load_from_memory(&bytes)
            .map_err(|e| format!("Format gambar tidak valid: {e}"))?;
        let ext = src
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_lowercase())
            .filter(|e| matches!(e.as_str(), "png" | "jpg" | "jpeg" | "webp"))
            .unwrap_or_else(|| "png".into());
        let media_dir = dirs::data_local_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("catatan-notebook")
            .join("media");
        fs::create_dir_all(&media_dir).map_err(|e| format!("Gagal membuat folder media: {e}"))?;
        let dest = media_dir.join(format!("hero_bg.{ext}"));
        fs::write(&dest, bytes).map_err(|e| format!("Gagal menyimpan gambar background: {e}"))?;
        self.image_path = Some(dest.to_string_lossy().to_string());
        self.zoom = 1.0;
        self.offset_x = 0.5;
        self.offset_y = 0.5;
        self.save();
        Ok(dest)
    }
}

/// Computes exact `object-fit: cover` UV crop coordinates for any image aspect ratio + zoom + pan.
fn compute_cover_uv(
    img_size: Vec2,
    target_size: Vec2,
    zoom: f32,
    offset_x: f32,
    offset_y: f32,
) -> Rect {
    let img_aspect = (img_size.x / img_size.y.max(1.0)).max(0.01);
    let tgt_aspect = (target_size.x / target_size.y.max(1.0)).max(0.01);
    let (base_u, base_v) = if img_aspect > tgt_aspect {
        (tgt_aspect / img_aspect, 1.0)
    } else {
        (1.0, img_aspect / tgt_aspect)
    };
    let z = zoom.clamp(1.0, 3.0);
    let u_span = (base_u / z).clamp(0.05, 1.0);
    let v_span = (base_v / z).clamp(0.05, 1.0);
    let u0 = (1.0 - u_span) * offset_x.clamp(0.0, 1.0);
    let v0 = (1.0 - v_span) * offset_y.clamp(0.0, 1.0);
    Rect::from_min_max(Pos2::new(u0, v0), Pos2::new(u0 + u_span, v0 + v_span))
}

#[derive(Default)]
pub struct ToolIconTextures {
    stopwatch: Option<TextureHandle>,
    timer: Option<TextureHandle>,
    alarm: Option<TextureHandle>,
    calculator: Option<TextureHandle>,
    pomodoro: Option<TextureHandle>,
    recorder: Option<TextureHandle>,
    launcher: Option<TextureHandle>,
    agenda: Option<TextureHandle>,
    custom_hero: Option<(String, TextureHandle, Vec2)>,
}

impl ToolIconTextures {
    fn load_png(ctx: &egui::Context, name: &str, bytes: &[u8]) -> Option<TextureHandle> {
        let img = image::load_from_memory(bytes).ok()?.into_rgba8();
        let (w, h) = img.dimensions();
        let ci = ColorImage::from_rgba_unmultiplied([w as usize, h as usize], img.as_raw());
        Some(ctx.load_texture(name, ci, TextureOptions::LINEAR))
    }

    pub fn custom_hero(&mut self, ctx: &egui::Context, path: &str) -> Option<(&TextureHandle, Vec2)> {
        let need_reload = self
            .custom_hero
            .as_ref()
            .map(|(p, _, _)| p != path)
            .unwrap_or(true);
        if need_reload {
            self.custom_hero = None;
            if let Ok(bytes) = fs::read(path) {
                if let Ok(dyn_img) = image::load_from_memory(&bytes) {
                    let rgba = dyn_img.into_rgba8();
                    let (w, h) = rgba.dimensions();
                    let ci =
                        ColorImage::from_rgba_unmultiplied([w as usize, h as usize], rgba.as_raw());
                    let tex = ctx.load_texture("home_custom_hero_bg", ci, TextureOptions::LINEAR);
                    self.custom_hero = Some((path.to_string(), tex, Vec2::new(w as f32, h as f32)));
                }
            }
        }
        self.custom_hero.as_ref().map(|(_, t, sz)| (t, *sz))
    }

    pub fn clear_custom_hero(&mut self) {
        self.custom_hero = None;
    }

    pub fn get(&mut self, ctx: &egui::Context, tool: ActiveTool) -> Option<&TextureHandle> {
        let (slot, name, bytes) = match tool {
            ActiveTool::Stopwatch => (&mut self.stopwatch, "tool_ic_stopwatch", TOOL_ICON_STOPWATCH),
            ActiveTool::Timer => (&mut self.timer, "tool_ic_timer", TOOL_ICON_TIMER),
            ActiveTool::Alarm => (&mut self.alarm, "tool_ic_alarm", TOOL_ICON_ALARM),
            ActiveTool::Calculator => (&mut self.calculator, "tool_ic_calculator", TOOL_ICON_CALCULATOR),
            ActiveTool::Pomodoro => (&mut self.pomodoro, "tool_ic_pomodoro", TOOL_ICON_POMODORO),
            ActiveTool::SoundRecord => (&mut self.recorder, "tool_ic_recorder", TOOL_ICON_RECORDER),
            ActiveTool::AppLauncher => (&mut self.launcher, "tool_ic_launcher", TOOL_ICON_LAUNCHER),
            ActiveTool::Agenda => (&mut self.agenda, "tool_ic_agenda", TOOL_ICON_AGENDA),
        };
        if slot.is_none() {
            *slot = Self::load_png(ctx, name, bytes);
        }
        slot.as_ref()
    }
}

fn paint_tool_icon_or_tex(
    ctx: &egui::Context,
    painter: &egui::Painter,
    rect: Rect,
    tool: ActiveTool,
    accent: Color32,
    _active: bool,
    icons: &mut ToolIconTextures,
) {
    if let Some(tex) = icons.get(ctx, tool) {
        painter.image(
            tex.id(),
            rect,
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            Color32::WHITE,
        );
    } else {
        painter.rect_filled(rect, CornerRadius::same(10), accent);
        draw_tool_icon(painter, rect.shrink(6.0), tool, Color32::WHITE);
    }
}

use crate::coolby::{CoolbyWeather, PomodoroState};
use crate::i18n::{t, Lang};
use crate::model::{self, AlarmItem, AppShortcut, CalendarAgenda, NotebookStore, SWATCH_COLORS};
use crate::theme::{parse_hex, Palette};
use crate::ubuntu;

/// Actions emitted by the Home Dashboard back to `CatatanApp`.
#[derive(Debug, Clone)]
pub enum HomeAction {
    OpenNote {
        book_id: String,
        section_id: String,
        page_id: String,
    },
    NewNote,
    ViewAllNotes,
    OpenGantt,
    TranscribeRecording {
        path: PathBuf,
    },
    StoreDirty,
    Toast {
        text: String,
        is_error: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveTool {
    Stopwatch,
    Timer,
    Alarm,
    Calculator,
    Pomodoro,
    SoundRecord,
    AppLauncher,
    Agenda,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WeatherIcon {
    Clear,
    PartlyCloudy,
    Cloudy,
    Rain,
    Storm,
}

impl WeatherIcon {
    pub fn to_coolby_weather(self) -> CoolbyWeather {
        match self {
            WeatherIcon::Clear | WeatherIcon::PartlyCloudy => CoolbyWeather::Clear,
            WeatherIcon::Cloudy => CoolbyWeather::Cloudy,
            WeatherIcon::Rain | WeatherIcon::Storm => CoolbyWeather::Rain,
        }
    }
}

#[derive(Debug, Clone)]
pub struct WeatherData {
    pub city: String,
    pub temp_c: f32,
    pub high_c: f32,
    pub low_c: f32,
    pub condition_id: String,
    pub condition_en: String,
    pub icon: WeatherIcon,
    pub is_live: bool,
}

impl WeatherData {
    fn demo_default() -> Self {
        Self {
            city: "Jakarta, ID".into(),
            temp_c: 29.0,
            high_c: 32.0,
            low_c: 25.0,
            condition_id: "Cerah Berawan".into(),
            condition_en: "Partly Cloudy".into(),
            icon: WeatherIcon::PartlyCloudy,
            is_live: false,
        }
    }
}

/// Stopwatch tool state.
#[derive(Debug, Clone, Default)]
pub struct StopwatchState {
    pub running: bool,
    pub accumulated: Duration,
    pub started_at: Option<Instant>,
    pub laps: Vec<Duration>,
}

impl StopwatchState {
    pub fn elapsed(&self) -> Duration {
        match (self.running, self.started_at) {
            (true, Some(t0)) => self.accumulated + t0.elapsed(),
            _ => self.accumulated,
        }
    }

    pub fn toggle(&mut self) {
        if self.running {
            if let Some(t0) = self.started_at.take() {
                self.accumulated += t0.elapsed();
            }
            self.running = false;
        } else {
            self.started_at = Some(Instant::now());
            self.running = true;
        }
    }

    pub fn lap(&mut self) {
        let el = self.elapsed();
        if el > Duration::ZERO {
            self.laps.insert(0, el);
            if self.laps.len() > 40 {
                self.laps.truncate(40);
            }
        }
    }

    pub fn reset(&mut self) {
        self.running = false;
        self.accumulated = Duration::ZERO;
        self.started_at = None;
        self.laps.clear();
    }
}

/// Countdown Timer tool state.
#[derive(Debug, Clone)]
pub struct CountdownTimerState {
    pub input_mins: u32,
    pub input_secs: u32,
    pub total_secs: u32,
    pub remaining_secs: u32,
    pub running: bool,
    pub last_tick: Instant,
}

impl Default for CountdownTimerState {
    fn default() -> Self {
        Self {
            input_mins: 5,
            input_secs: 0,
            total_secs: 5 * 60,
            remaining_secs: 5 * 60,
            running: false,
            last_tick: Instant::now(),
        }
    }
}

impl CountdownTimerState {
    pub fn set_duration(&mut self, mins: u32, secs: u32) {
        self.input_mins = mins.min(999);
        self.input_secs = secs.min(59);
        let total = self.input_mins * 60 + self.input_secs;
        self.total_secs = total.max(1);
        self.remaining_secs = self.total_secs;
        self.running = false;
        self.last_tick = Instant::now();
    }

    pub fn tick(&mut self, now: Instant) -> bool {
        if !self.running {
            self.last_tick = now;
            return false;
        }
        let elapsed = now.saturating_duration_since(self.last_tick).as_secs() as u32;
        if elapsed == 0 {
            return false;
        }
        self.last_tick = now;
        if elapsed >= self.remaining_secs {
            self.remaining_secs = 0;
            self.running = false;
            true
        } else {
            self.remaining_secs -= elapsed;
            false
        }
    }

    pub fn progress(&self) -> f32 {
        if self.total_secs == 0 {
            return 0.0;
        }
        1.0 - (self.remaining_secs as f32 / self.total_secs as f32)
    }
}

/// Built-in Calculator state.
#[derive(Debug, Clone)]
pub struct CalculatorState {
    pub expr: String,
    pub result_text: String,
    pub error: Option<String>,
}

impl Default for CalculatorState {
    fn default() -> Self {
        Self {
            expr: String::new(),
            result_text: "0".into(),
            error: None,
        }
    }
}

impl CalculatorState {
    pub fn push_token(&mut self, tok: &str) {
        self.error = None;
        self.expr.push_str(tok);
        self.update_live_preview();
    }

    pub fn backspace(&mut self) {
        self.error = None;
        self.expr.pop();
        self.update_live_preview();
    }

    pub fn clear(&mut self) {
        self.expr.clear();
        self.result_text = "0".into();
        self.error = None;
    }

    pub fn evaluate_commit(&mut self) {
        let trimmed = self.expr.trim();
        if trimmed.is_empty() {
            return;
        }
        match eval_expression(trimmed) {
            Ok(v) => {
                let formatted = format_calc_number(v);
                self.result_text = formatted.clone();
                self.expr = formatted;
                self.error = None;
            }
            Err(e) => {
                self.error = Some(e);
            }
        }
    }

    pub fn update_live_preview(&mut self) {
        let trimmed = self.expr.trim();
        if trimmed.is_empty() {
            self.result_text = "0".into();
            return;
        }
        if let Ok(v) = eval_expression(trimmed) {
            self.result_text = format_calc_number(v);
        }
    }
}

/// Saved voice recording metadata entry.
#[derive(Debug, Clone)]
pub struct SavedRecording {
    pub name: String,
    pub path: PathBuf,
    pub size_kb: u64,
}

/// Sound recorder tool state (records native `.wav` files without C dependencies).
pub struct SoundRecorderState {
    pub recording: bool,
    pub started_at: Option<Instant>,
    pub current_file: Option<PathBuf>,
    child: Option<Child>,
    pub recordings: Vec<SavedRecording>,
    pub status: Option<String>,
    pub loaded: bool,
}

impl Default for SoundRecorderState {
    fn default() -> Self {
        Self {
            recording: false,
            started_at: None,
            current_file: None,
            child: None,
            recordings: Vec::new(),
            status: None,
            loaded: false,
        }
    }
}

impl Drop for SoundRecorderState {
    fn drop(&mut self) {
        let _ = self.stop_recording();
    }
}

impl SoundRecorderState {
    pub fn recordings_dir() -> PathBuf {
        dirs::data_local_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("catatan-notebook")
            .join("recordings")
    }

    pub fn refresh_list(&mut self) {
        self.loaded = true;
        let dir = Self::recordings_dir();
        let mut items = Vec::new();
        if let Ok(entries) = fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_file() {
                    let ext = path
                        .extension()
                        .and_then(|e| e.to_str())
                        .unwrap_or("")
                        .to_ascii_lowercase();
                    if matches!(ext.as_str(), "wav" | "ogg" | "mp3" | "m4a" | "flac") {
                        let name = path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("rekaman.wav")
                            .to_string();
                        let size_kb = entry
                            .metadata()
                            .map(|m| (m.len() + 1023) / 1024)
                            .unwrap_or(0);
                        items.push(SavedRecording {
                            name,
                            path,
                            size_kb,
                        });
                    }
                }
            }
        }
        items.sort_by(|a, b| b.name.cmp(&a.name));
        items.truncate(20);
        self.recordings = items;
    }

    pub fn start_recording(&mut self) -> Result<PathBuf, String> {
        if self.recording {
            return Err("Sedang merekam.".into());
        }
        let dir = Self::recordings_dir();
        fs::create_dir_all(&dir).map_err(|e| format!("Gagal membuat folder rekaman: {e}"))?;
        let fname = format!("rec-{}.wav", Local::now().format("%Y%m%d-%H%M%S"));
        let out_path = dir.join(fname);

        let child = spawn_wav_recorder(&out_path)?;
        self.child = Some(child);
        self.current_file = Some(out_path.clone());
        self.started_at = Some(Instant::now());
        self.recording = true;
        self.status = None;
        Ok(out_path)
    }

    pub fn stop_recording(&mut self) -> Option<PathBuf> {
        if !self.recording {
            return None;
        }
        self.recording = false;
        self.started_at = None;
        if let Some(mut child) = self.child.take() {
            let pid = child.id();
            #[cfg(unix)]
            {
                let _ = Command::new("kill")
                    .args(["-INT", &pid.to_string()])
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
            }
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                let _ = Command::new("taskkill")
                    .args(["/PID", &pid.to_string(), "/F"])
                    .creation_flags(0x08000000)
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
            }
            // Wait briefly for WAV header flush
            for _ in 0..12 {
                if let Ok(Some(_)) = child.try_wait() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(35));
            }
            let _ = child.kill();
            let _ = child.wait();
        }
        let finished = self.current_file.take();
        self.refresh_list();
        finished
    }

    pub fn elapsed_secs(&self) -> u64 {
        self.started_at.map(|t| t.elapsed().as_secs()).unwrap_or(0)
    }
}

/// Complete live state for the Home Dashboard.
pub struct HomeDashboardState {
    pub active_tool: Option<ActiveTool>,
    pub stopwatch: StopwatchState,
    pub timer: CountdownTimerState,
    pub calc: CalculatorState,
    pub recorder: SoundRecorderState,

    // Alarm tool form & ringing banner state
    pub alarm_hour: u32,
    pub alarm_min: u32,
    pub alarm_label: String,
    pub alarm_repeat: bool,
    pub ringing_alarm: Option<(String, String, String)>, // (id, time, label)
    last_alarm_check: Instant,

    // App Launcher add-shortcut form
    pub adding_shortcut: bool,
    pub new_sc_name: String,
    pub new_sc_cmd: String,
    pub new_sc_color: String,

    // Calendar viewing month & selected agenda date
    pub cal_year: i32,
    pub cal_month: u32,
    pub selected_cal_date: NaiveDate,
    pub agenda_title: String,
    pub agenda_time: String,
    pub agenda_color: String,

    // Weather & Location state
    pub weather: WeatherData,
    pub weather_fetching: bool,
    pub weather_started_once: bool,
    pub editing_city: bool,
    pub city_input: String,
    pub last_weather_fetch: Option<Instant>,
    weather_rx: Option<Receiver<Result<WeatherData, String>>>,
    pub tool_icons: ToolIconTextures,
    pub hero_bg: HeroBgConfig,
    pub hero_bg_modal_open: bool,
    pub hero_bg_error: Option<String>,
}

impl Default for HomeDashboardState {
    fn default() -> Self {
        let now = Local::now();
        let today = now.date_naive();
        Self {
            active_tool: None,
            stopwatch: StopwatchState::default(),
            timer: CountdownTimerState::default(),
            calc: CalculatorState::default(),
            recorder: SoundRecorderState::default(),
            alarm_hour: (now.hour() + 1) % 24,
            alarm_min: 0,
            alarm_label: String::new(),
            alarm_repeat: true,
            ringing_alarm: None,
            last_alarm_check: Instant::now() - Duration::from_secs(5),
            adding_shortcut: false,
            new_sc_name: String::new(),
            new_sc_cmd: String::new(),
            new_sc_color: "#38BDF8".into(),
            cal_year: today.year(),
            cal_month: today.month(),
            selected_cal_date: today,
            agenda_title: String::new(),
            agenda_time: String::new(),
            agenda_color: "#38BDF8".into(),
            weather: WeatherData::demo_default(),
            weather_fetching: false,
            weather_started_once: false,
            editing_city: false,
            city_input: String::new(),
            last_weather_fetch: None,
            weather_rx: None,
            tool_icons: ToolIconTextures::default(),
            hero_bg: HeroBgConfig::load(),
            hero_bg_modal_open: false,
            hero_bg_error: None,
        }
    }
}

impl HomeDashboardState {
    /// Stops any active background recorder cleanly on app exit.
    pub fn shutdown(&mut self) {
        let _ = self.recorder.stop_recording();
    }

    /// Triggers an asynchronous weather fetch via `curl` (Open-Meteo + optional IP geolocation).
    pub fn trigger_weather_fetch(&mut self, city_override: &str) {
        if self.weather_fetching {
            return;
        }
        self.weather_fetching = true;
        self.weather_started_once = true;
        self.last_weather_fetch = Some(Instant::now());
        let city = city_override.trim().to_string();
        let (tx, rx) = mpsc::channel();
        self.weather_rx = Some(rx);
        std::thread::spawn(move || {
            let res = fetch_weather_blocking(&city);
            let _ = tx.send(res);
        });
    }

    /// Advances active timers/stopwatch, checks due alarms, polls async weather results,
    /// and requests smooth repaints.
    /// Returns `(synced_coolby_weather, optional_toast, store_dirty)`.
    #[allow(clippy::too_many_arguments)]
    pub fn tick(
        &mut self,
        ctx: &egui::Context,
        pomodoro: &mut PomodoroState,
        alarms: &mut [AlarmItem],
        weather_city: &str,
        lang: Lang,
        read_only_demo: bool,
        home_visible: bool,
    ) -> (Option<CoolbyWeather>, Option<(String, bool)>, bool) {
        let mut toast = None;
        let mut synced_weather = None;
        let mut store_dirty = false;

        // Kick off initial weather fetch once (or refresh every 30 minutes)
        if !read_only_demo {
            let should_fetch = !self.weather_started_once
                || self
                    .last_weather_fetch
                    .map(|t| t.elapsed() >= Duration::from_secs(1800))
                    .unwrap_or(false);
            if should_fetch && !self.weather_fetching {
                self.trigger_weather_fetch(weather_city);
            }
        }

        // Poll async weather result
        if let Some(rx) = &self.weather_rx {
            if let Ok(res) = rx.try_recv() {
                self.weather_fetching = false;
                self.weather_rx = None;
                if let Ok(data) = res {
                    synced_weather = Some(data.icon.to_coolby_weather());
                    self.weather = data;
                }
            }
        }

        // Tick countdown timer
        let now = Instant::now();
        if self.timer.tick(now) {
            let title = t(lang, "Timer Selesai!", "Timer Finished!");
            let body = t(
                lang,
                "Hitung mundur timer di Home Dashboard telah selesai.",
                "Your Home Dashboard countdown timer has finished.",
            );
            ubuntu::play_alarm_sound();
            ubuntu::send_desktop_notification(title, body);
            toast = Some((title.to_string(), false));
        }

        // Tick shared Pomodoro timer
        if pomodoro.tick(now) {
            let title = if pomodoro.is_break {
                t(lang, "Istirahat Selesai!", "Break Finished!")
            } else {
                t(lang, "Sesi Fokus Selesai!", "Focus Session Complete!")
            };
            let body = if pomodoro.is_break {
                t(
                    lang,
                    "Waktunya kembali fokus menulis catatan.",
                    "Time to get back to focused work!",
                )
            } else {
                t(
                    lang,
                    "Kerja bagus! Ambil istirahat sejenak.",
                    "Great job! Take a short break.",
                )
            };
            ubuntu::play_alarm_sound();
            ubuntu::send_desktop_notification(title, body);
            toast = Some((title.to_string(), false));
        }

        // Check due alarms every second (even when browsing Notes!)
        let has_enabled_alarm = alarms.iter().any(|a| a.enabled);
        if !read_only_demo && has_enabled_alarm && self.last_alarm_check.elapsed() >= Duration::from_secs(1) {
            self.last_alarm_check = Instant::now();
            let local_now = Local::now();
            let hhmm = local_now.format("%H:%M").to_string();
            let stamp = local_now.format("%Y-%m-%d %H:%M").to_string();
            if let Some((id, time, label)) = trigger_due_alarms(alarms, &hhmm, &stamp) {
                store_dirty = true;
                let msg = if label.trim().is_empty() {
                    format!("Alarm {time}")
                } else {
                    format!("Alarm {time} — {label}")
                };
                ubuntu::play_alarm_sound();
                ubuntu::send_desktop_notification(t(lang, "Alarm Berbunyi!", "Alarm Ringing!"), &msg);
                self.ringing_alarm = Some((id, time, label));
                toast = Some((msg, false));
            }
        }

        // Request smooth repaint rates when dynamic tools or live clock are visible
        if self.stopwatch.running {
            ctx.request_repaint_after(Duration::from_millis(50));
        } else if self.timer.running
            || pomodoro.running
            || self.recorder.recording
            || home_visible
            || has_enabled_alarm
        {
            ctx.request_repaint_after(Duration::from_millis(500));
        }

        (synced_weather, toast, store_dirty)
    }
}

/// Checks `alarms` for any enabled alarm whose `time` matches `now_hhmm` and hasn't fired
/// for `minute_stamp` yet. Returns the first triggered `(id, time, label)`.
pub fn trigger_due_alarms(
    alarms: &mut [AlarmItem],
    now_hhmm: &str,
    minute_stamp: &str,
) -> Option<(String, String, String)> {
    let mut fired = None;
    for alarm in alarms.iter_mut() {
        if alarm.enabled && alarm.time == now_hhmm && alarm.last_triggered != minute_stamp {
            alarm.last_triggered = minute_stamp.to_string();
            if !alarm.repeat_daily {
                alarm.enabled = false;
            }
            if fired.is_none() {
                fired = Some((alarm.id.clone(), alarm.time.clone(), alarm.label.clone()));
            }
        }
    }
    fired
}

/// Renders the floating Alarm Ringing alert banner/modal anywhere in the app (Notes or Home).
/// Returns `true` if `alarms` was modified (e.g., snoozed).
pub fn render_ringing_alarm_dialog(
    ctx: &egui::Context,
    pal: &Palette,
    state: &mut HomeDashboardState,
    alarms: &mut Vec<AlarmItem>,
    lang: Lang,
) -> bool {
    let Some((_aid, time, label)) = state.ringing_alarm.clone() else {
        return false;
    };
    let mut dirty = false;
    let mut dismiss = false;
    let mut snooze = false;

    egui::Window::new("alarm_ringing_dialog")
        .title_bar(false)
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::RIGHT_TOP, Vec2::new(-18.0, 66.0))
        .min_width(310.0)
        .max_width(310.0)
        .frame(
            Frame::new()
                .fill(pal.bg_modal)
                .stroke(Stroke::new(1.5_f32, pal.amber))
                .corner_radius(CornerRadius::same(14))
                .inner_margin(Margin::symmetric(16, 14)),
        )
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                let (ir, _) = ui.allocate_exact_size(Vec2::splat(26.0), Sense::hover());
                ui.painter()
                    .rect_filled(ir, CornerRadius::same(8), pal.amber);
                draw_tool_icon(ui.painter(), ir.shrink(5.0), ActiveTool::Alarm, Color32::WHITE);
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new(format!("{} · {time}", t(lang, "Alarm Berbunyi!", "Alarm Ringing!")))
                            .size(14.0)
                            .strong()
                            .color(pal.amber),
                    );
                    if !label.trim().is_empty() {
                        ui.label(
                            RichText::new(&label)
                                .size(12.5)
                                .color(pal.text_primary),
                        );
                    }
                });
            });
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui
                    .add(
                        egui::Button::new(
                            RichText::new(t(lang, "Tunda 5 Menit", "Snooze 5m"))
                                .size(12.0)
                                .color(pal.text_primary),
                        )
                        .fill(pal.bg_input)
                        .corner_radius(CornerRadius::same(8))
                        .min_size(Vec2::new(124.0, 30.0)),
                    )
                    .clicked()
                {
                    snooze = true;
                }
                if ui
                    .add(
                        egui::Button::new(
                            RichText::new(t(lang, "Matikan", "Dismiss"))
                                .size(12.0)
                                .strong()
                                .color(Color32::WHITE),
                        )
                        .fill(pal.amber)
                        .corner_radius(CornerRadius::same(8))
                        .min_size(Vec2::new(118.0, 30.0)),
                    )
                    .clicked()
                {
                    dismiss = true;
                }
            });
        });

    if snooze {
        let snooze_dt = Local::now() + chrono::Duration::minutes(5);
        let snooze_time = snooze_dt.format("%H:%M").to_string();
        alarms.push(AlarmItem {
            id: model::new_id(),
            time: snooze_time,
            label: if label.trim().is_empty() {
                t(lang, "Snooze Alarm", "Snoozed Alarm").into()
            } else {
                format!("{label} (Snooze)")
            },
            enabled: true,
            repeat_daily: false,
            last_triggered: String::new(),
        });
        state.ringing_alarm = None;
        dirty = true;
    } else if dismiss {
        state.ringing_alarm = None;
    }
    dirty
}

// ============================================================================
// DASHBOARD METRICS SNAPSHOT
// ============================================================================

#[derive(Debug, Clone)]
pub struct DashboardMetrics {
    pub total_notes: usize,
    pub total_books: usize,
    pub total_projects: usize,
    pub total_tags: usize,
    pub created_7d: usize,
    pub updated_7d: usize,
    pub gantt_tasks: usize,
    pub checklist_done: usize,
    pub checklist_total: usize,
    pub today_notes: Vec<NoteSummary>,
    pub recent_notes: Vec<NoteSummary>,
    /// Calendar cell markers: `(total_items, has_reminder, has_agenda)`.
    pub calendar_marks: HashMap<NaiveDate, (usize, bool, bool)>,
    pub agenda_count_today: usize,
}

#[derive(Debug, Clone)]
pub struct NoteSummary {
    pub book_id: String,
    pub book_name: String,
    pub section_id: String,
    pub section_name: String,
    pub section_color: String,
    pub page_id: String,
    pub title: String,
    pub snippet: String,
    pub stamp: String,
    pub pinned: bool,
    pub locked: bool,
}

pub fn collect_dashboard_metrics(store: &NotebookStore, today: NaiveDate) -> DashboardMetrics {
    let mut total_notes = 0usize;
    let total_books = store.books.len();
    let mut gantt_notes = 0usize;
    let mut non_divider_sections = 0usize;
    let mut tags_set: HashSet<String> = HashSet::new();
    let mut created_7d = 0usize;
    let mut updated_7d = 0usize;
    let mut gantt_tasks = 0usize;
    let mut checklist_done = 0usize;
    let mut checklist_total = 0usize;
    let mut today_notes = Vec::new();
    let mut all_recent: Vec<(String, NoteSummary)> = Vec::new();
    let mut calendar_marks: HashMap<NaiveDate, (usize, bool, bool)> = HashMap::new();
    let mut agenda_count_today = 0usize;

    for ag in &store.agendas {
        if let Some(d) = parse_stamp_date(&ag.date) {
            let entry = calendar_marks.entry(d).or_insert((0, false, false));
            entry.0 += 1;
            entry.2 = true;
            if d == today && !ag.done {
                agenda_count_today += 1;
            }
        }
    }

    let seven_days_ago = today - chrono::Duration::days(7);

    for book in &store.books {
        for sec in &book.sections {
            if sec.is_divider {
                continue;
            }
            non_divider_sections += 1;
            for page in &sec.pages {
                if page.archived {
                    continue;
                }
                total_notes += 1;

                if !page.gantt_tasks.is_empty() {
                    gantt_notes += 1;
                    gantt_tasks += page.gantt_tasks.len();
                    for gt in &page.gantt_tasks {
                        if let Ok(d) = NaiveDate::parse_from_str(gt.end.trim(), "%Y-%m-%d") {
                            let entry = calendar_marks.entry(d).or_insert((0, false, false));
                            entry.0 += 1;
                        }
                    }
                }

                // Collect unique tags/meta values + hashtags
                for m in &page.meta {
                    let v = m.value.trim();
                    if !v.is_empty() {
                        if m.key.eq_ignore_ascii_case("tag") || m.key.eq_ignore_ascii_case("tags") {
                            for part in v.split(',') {
                                let p = part.trim().trim_start_matches('#').to_lowercase();
                                if !p.is_empty() {
                                    tags_set.insert(p);
                                }
                            }
                        } else {
                            tags_set.insert(format!("{}:{}", m.key.trim().to_lowercase(), v.to_lowercase()));
                        }
                    }
                }

                // Parse created & updated dates
                let created_date = parse_stamp_date(&page.created);
                let updated_date = page.updated.as_deref().and_then(parse_stamp_date);

                if let Some(cd) = created_date {
                    if cd >= seven_days_ago {
                        created_7d += 1;
                    }
                    let entry = calendar_marks.entry(cd).or_insert((0, false, false));
                    entry.0 += 1;
                }
                if let Some(ud) = updated_date {
                    if ud >= seven_days_ago {
                        updated_7d += 1;
                    }
                }
                if let Some(rem) = &page.reminder {
                    if let Some(rd) = parse_stamp_date(&rem.at) {
                        let entry = calendar_marks.entry(rd).or_insert((0, false, false));
                        entry.0 += 1;
                        entry.1 = true;
                    }
                }

                // Count checklist progress on unlocked/plain notes
                let body_ref = if page.locked {
                    page.plain.as_deref().unwrap_or("")
                } else {
                    page.body.as_str()
                };
                for line in body_ref.lines() {
                    let tr = line.trim_start();
                    if tr.starts_with("- [x]")
                        || tr.starts_with("- [X]")
                        || tr.starts_with("* [x]")
                        || tr.starts_with("* [X]")
                    {
                        checklist_done += 1;
                        checklist_total += 1;
                    } else if tr.starts_with("- [ ]") || tr.starts_with("* [ ]") {
                        checklist_total += 1;
                    }
                }

                let eff_stamp = page
                    .updated
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(&page.created)
                    .to_string();

                let snippet = if page.locked && page.plain.is_none() {
                    "Catatan terenkripsi".to_string()
                } else {
                    extract_clean_snippet(body_ref, 78)
                };

                let summary = NoteSummary {
                    book_id: book.id.clone(),
                    book_name: book.name.clone(),
                    section_id: sec.id.clone(),
                    section_name: sec.name.clone(),
                    section_color: sec.color.clone(),
                    page_id: page.id.clone(),
                    title: if page.title.trim().is_empty() {
                        "Tanpa Judul".into()
                    } else {
                        page.title.clone()
                    },
                    snippet,
                    stamp: eff_stamp.clone(),
                    pinned: page.pinned,
                    locked: page.locked,
                };

                let is_today = created_date == Some(today) || updated_date == Some(today);
                if is_today {
                    today_notes.push(summary.clone());
                }
                all_recent.push((eff_stamp, summary));
            }
        }
    }

    all_recent.sort_by(|a, b| b.0.cmp(&a.0));
    let recent_notes: Vec<NoteSummary> = all_recent.into_iter().take(6).map(|(_, s)| s).collect();
    today_notes.sort_by(|a, b| b.stamp.cmp(&a.stamp));

    let total_projects = if gantt_notes > 0 {
        gantt_notes
    } else {
        non_divider_sections
    };

    DashboardMetrics {
        total_notes,
        total_books,
        total_projects,
        total_tags: tags_set.len(),
        created_7d,
        updated_7d,
        gantt_tasks,
        checklist_done,
        checklist_total,
        today_notes,
        recent_notes,
        calendar_marks,
        agenda_count_today,
    }
}

fn parse_stamp_date(stamp: &str) -> Option<NaiveDate> {
    let prefix = stamp.trim().get(0..10)?;
    NaiveDate::parse_from_str(prefix, "%Y-%m-%d").ok()
}

fn extract_clean_snippet(body: &str, max_chars: usize) -> String {
    for line in body.lines() {
        let cleaned = line
            .trim()
            .trim_start_matches('#')
            .trim_start_matches("- [ ]")
            .trim_start_matches("- [x]")
            .trim_start_matches("- [X]")
            .trim_start_matches('•')
            .trim_start_matches('-')
            .trim()
            .replace("**", "")
            .replace("__", "")
            .replace('`', "");
        if !cleaned.is_empty() && !cleaned.starts_with("![") {
            let mut out: String = cleaned.chars().take(max_chars).collect();
            if cleaned.chars().count() > max_chars {
                out.push('…');
            }
            return out;
        }
    }
    String::new()
}

// ============================================================================
// MAIN RENDER ENTRYPOINT
// ============================================================================

pub fn render_home_dashboard(
    ctx: &egui::Context,
    pal: &Palette,
    store: &mut NotebookStore,
    state: &mut HomeDashboardState,
    pomodoro: &mut PomodoroState,
    music: &mut crate::music::MusicPlayerState,
    lang: Lang,
) -> Vec<HomeAction> {
    let mut actions: Vec<HomeAction> = Vec::new();
    let today = Local::now().date_naive();
    let metrics = collect_dashboard_metrics(store, today);

    let bg_dash = if pal.dark {
        Color32::from_rgb(19, 20, 22)
    } else {
        Color32::from_rgb(242, 245, 249)
    };

    egui::CentralPanel::default()
        .frame(
            Frame::new()
                .fill(bg_dash)
                .inner_margin(Margin::symmetric(22, 18)),
        )
        .show(ctx, |ui| {
            ScrollArea::vertical()
                .id_salt("home_dashboard_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let avail_w = ui.available_width();

                    // 1. HERO BANNER (Welcome + 4 KPI Cards + Clock/Location/Weather)
                    render_hero_banner(
                        ui,
                        pal,
                        &metrics,
                        state,
                        &mut store.weather_city,
                        lang,
                        avail_w,
                        &mut actions,
                    );

                    ui.add_space(10.0);

                    // 1b. COMPACT TOP MUSIC BAR (with seekable Timeline Slider + Playlist Modal trigger)
                    crate::music::render_compact_music_bar(ui, ctx, pal, lang, music);

                    ui.add_space(14.0);

                    // 2. MIDDLE ROW (3 balanced Bento Cards: Quick Tools | Focus Pomodoro | Today's Notes)
                    let gap = 14.0;
                    let usable_3 = (avail_w - gap * 2.0).max(660.0);
                    let w_tools = (usable_3 * 0.375).max(260.0);
                    let w_focus = (usable_3 * 0.295).max(210.0);
                    let w_today = (usable_3 - w_tools - w_focus).max(210.0);
                    let mid_h = 266.0;

                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        ui.allocate_ui_with_layout(
                            Vec2::new(w_tools, mid_h),
                            Layout::top_down(Align::LEFT),
                            |ui| {
                                render_quick_tools_card(
                                    ui,
                                    pal,
                                    state,
                                    pomodoro,
                                    &store.alarms,
                                    metrics.agenda_count_today,
                                    lang,
                                    w_tools,
                                    mid_h,
                                );
                            },
                        );
                        ui.allocate_ui_with_layout(
                            Vec2::new(w_focus, mid_h),
                            Layout::top_down(Align::LEFT),
                            |ui| {
                                render_focus_pomodoro_card(ui, pal, pomodoro, lang, w_focus, mid_h);
                            },
                        );
                        ui.allocate_ui_with_layout(
                            Vec2::new(w_today, mid_h),
                            Layout::top_down(Align::LEFT),
                            |ui| {
                                render_today_notes_card(
                                    ui,
                                    pal,
                                    &metrics,
                                    lang,
                                    w_today,
                                    mid_h,
                                    &mut actions,
                                );
                            },
                        );
                    });

                    ui.add_space(14.0);

                    // 3. BOTTOM ROW (3 equal-width Bento Cards: Activity & Progress | Recent Notes | Mini Calendar)
                    let col3_w = (usable_3 / 3.0).max(210.0);
                    let bot_h = 274.0;
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        ui.allocate_ui_with_layout(
                            Vec2::new(col3_w, bot_h),
                            Layout::top_down(Align::LEFT),
                            |ui| {
                                render_activity_card(
                                    ui,
                                    pal,
                                    &metrics,
                                    lang,
                                    col3_w,
                                    bot_h,
                                    &mut actions,
                                );
                            },
                        );
                        ui.allocate_ui_with_layout(
                            Vec2::new(col3_w, bot_h),
                            Layout::top_down(Align::LEFT),
                            |ui| {
                                render_recent_notes_card(
                                    ui,
                                    pal,
                                    &metrics,
                                    lang,
                                    col3_w,
                                    bot_h,
                                    &mut actions,
                                );
                            },
                        );
                        ui.allocate_ui_with_layout(
                            Vec2::new(col3_w, bot_h),
                            Layout::top_down(Align::LEFT),
                            |ui| {
                                render_calendar_card(
                                    ui,
                                    pal,
                                    &metrics,
                                    &store.agendas,
                                    state,
                                    today,
                                    lang,
                                    col3_w,
                                    bot_h,
                                );
                            },
                        );
                    });

                    ui.add_space(16.0);
                });
        });

    // 4. FLOATING COMPACT TOOL POPUP (never pushes or distorts the bento grid!)
    if let Some(tool) = state.active_tool {
        render_active_tool_window(
            ctx,
            pal,
            tool,
            state,
            pomodoro,
            store,
            lang,
            &mut actions,
        );
    }

    // 5. CUSTOM HERO BACKGROUND STUDIO MODAL (Import, Crop/Pan/Zoom, Opacity)
    render_hero_bg_modal(ctx, pal, state, lang);

    actions
}

fn render_hero_bg_modal(
    ctx: &egui::Context,
    pal: &Palette,
    state: &mut HomeDashboardState,
    lang: Lang,
) {
    if !state.hero_bg_modal_open {
        return;
    }

    let mut open = true;
    let mut dirty = false;

    egui::Window::new(t(lang, "Atur Background Banner", "Customize Banner Background"))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .fixed_size(Vec2::new(500.0, 410.0))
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
            ui.label(
                RichText::new(t(
                    lang,
                    "Impor foto Anda sendiri, seret pratinjau untuk mengatur crop, lalu sesuaikan zoom & opacity.",
                    "Import your own photo, drag the preview to crop/pan, and adjust zoom & opacity.",
                ))
                .size(11.5)
                .color(pal.text_secondary),
            );
            ui.add_space(10.0);

            // Live rounded 16:4 crop preview
            let prev_w = ui.available_width();
            let prev_h = 128.0_f32;
            let (prev_rect, prev_resp) =
                ui.allocate_exact_size(Vec2::new(prev_w, prev_h), Sense::drag());

            // Base sky gradient inside rounded preview
            paint_hero_sky_backdrop(ui.painter(), prev_rect, pal.dark, state.weather.icon);

            if let Some(path) = state.hero_bg.image_path.clone() {
                if let Some((tex, img_sz)) = state.tool_icons.custom_hero(ctx, &path) {
                    let uv = compute_cover_uv(
                        img_sz,
                        prev_rect.size(),
                        state.hero_bg.zoom,
                        state.hero_bg.offset_x,
                        state.hero_bg.offset_y,
                    );
                    let alpha = (state.hero_bg.opacity.clamp(0.05, 1.0) * 255.0) as u8;
                    ui.painter().add(
                        egui::epaint::RectShape::filled(
                            prev_rect,
                            CornerRadius::same(14),
                            Color32::from_white_alpha(alpha),
                        )
                        .with_texture(tex.id(), uv),
                    );
                }
                if prev_resp.dragged() {
                    let d = prev_resp.drag_delta();
                    let scale = 1.0 / (state.hero_bg.zoom * prev_rect.width().max(1.0));
                    state.hero_bg.offset_x = (state.hero_bg.offset_x - d.x * scale * 2.2).clamp(0.0, 1.0);
                    state.hero_bg.offset_y = (state.hero_bg.offset_y - d.y * scale * 3.0).clamp(0.0, 1.0);
                    dirty = true;
                    ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
                } else if prev_resp.hovered() {
                    ctx.set_cursor_icon(egui::CursorIcon::Grab);
                }
            } else {
                ui.painter().text(
                    prev_rect.center(),
                    Align2::CENTER_CENTER,
                    t(lang, "Belum ada foto — klik 'Import Foto'", "No photo selected — click 'Import Photo'"),
                    FontId::proportional(12.0),
                    Color32::from_white_alpha(200),
                );
            }

            ui.painter().rect_stroke(
                prev_rect,
                CornerRadius::same(14),
                Stroke::new(1.0_f32, Color32::from_white_alpha(70)),
                egui::StrokeKind::Inside,
            );

            ui.add_space(10.0);

            // Action buttons: Import Photo, Reset Crop, Remove Background
            ui.horizontal(|ui| {
                if ui
                    .add(
                        egui::Button::new(
                            RichText::new(t(lang, "Import Foto...", "Import Photo..."))
                                .size(12.0)
                                .strong()
                                .color(Color32::WHITE),
                        )
                        .fill(pal.accent)
                        .corner_radius(CornerRadius::same(8)),
                    )
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    if let Some(src) = crate::ubuntu::pick_image_file() {
                        match state.hero_bg.import_image(&src) {
                            Ok(_) => {
                                state.tool_icons.clear_custom_hero();
                                state.hero_bg_error = None;
                            }
                            Err(e) => state.hero_bg_error = Some(e),
                        }
                    }
                }
                if state.hero_bg.image_path.is_some() {
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new(t(lang, "Reset Crop", "Reset Crop"))
                                    .size(11.5)
                                    .color(pal.text_primary),
                            )
                            .fill(pal.bg_card)
                            .stroke(Stroke::new(1.0_f32, pal.border))
                            .corner_radius(CornerRadius::same(8)),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                    {
                        state.hero_bg.zoom = 1.0;
                        state.hero_bg.offset_x = 0.5;
                        state.hero_bg.offset_y = 0.5;
                        dirty = true;
                    }
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new(t(lang, "Hapus Background", "Remove Background"))
                                    .size(11.5)
                                    .color(pal.danger),
                            )
                            .fill(pal.danger_soft)
                            .corner_radius(CornerRadius::same(8)),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                    {
                        state.hero_bg.image_path = None;
                        state.tool_icons.clear_custom_hero();
                        state.hero_bg.save();
                    }
                }
            });

            if let Some(err) = state.hero_bg_error.as_deref() {
                ui.add_space(4.0);
                ui.label(RichText::new(err).size(11.0).color(pal.danger));
            }

            ui.add_space(10.0);
            ui.separator();
            ui.add_space(8.0);

            // Opacity, Zoom & Crop Position sliders
            let has_img = state.hero_bg.image_path.is_some();
            ui.add_enabled_ui(has_img, |ui| {
                egui::Grid::new("hero_bg_sliders")
                    .num_columns(2)
                    .spacing(Vec2::new(12.0, 8.0))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(format!(
                                "{} ({:.0}%)",
                                t(lang, "Opacity", "Opacity"),
                                state.hero_bg.opacity * 100.0
                            ))
                            .size(11.8)
                            .color(pal.text_primary),
                        );
                        if ui
                            .add(
                                egui::Slider::new(&mut state.hero_bg.opacity, 0.05..=1.0)
                                    .show_value(false),
                            )
                            .changed()
                        {
                            dirty = true;
                        }
                        ui.end_row();

                        ui.label(
                            RichText::new(format!("Zoom ({:.1}x)", state.hero_bg.zoom))
                                .size(11.8)
                                .color(pal.text_primary),
                        );
                        if ui
                            .add(
                                egui::Slider::new(&mut state.hero_bg.zoom, 1.0..=3.0)
                                    .show_value(false),
                            )
                            .changed()
                        {
                            dirty = true;
                        }
                        ui.end_row();

                        ui.label(
                            RichText::new(t(lang, "Posisi Horizontal", "Horizontal Crop"))
                                .size(11.8)
                                .color(pal.text_primary),
                        );
                        if ui
                            .add(
                                egui::Slider::new(&mut state.hero_bg.offset_x, 0.0..=1.0)
                                    .show_value(false),
                            )
                            .changed()
                        {
                            dirty = true;
                        }
                        ui.end_row();

                        ui.label(
                            RichText::new(t(lang, "Posisi Vertikal", "Vertical Crop"))
                                .size(11.8)
                                .color(pal.text_primary),
                        );
                        if ui
                            .add(
                                egui::Slider::new(&mut state.hero_bg.offset_y, 0.0..=1.0)
                                    .show_value(false),
                            )
                            .changed()
                        {
                            dirty = true;
                        }
                        ui.end_row();
                    });
            });
        });

    if dirty {
        state.hero_bg.save();
    }
    if !open {
        state.hero_bg_modal_open = false;
    }
}

// ============================================================================
// 1. HERO GREETING BANNER
// ============================================================================

#[allow(clippy::too_many_arguments)]
fn render_hero_banner(
    ui: &mut egui::Ui,
    pal: &Palette,
    metrics: &DashboardMetrics,
    state: &mut HomeDashboardState,
    weather_city: &mut String,
    lang: Lang,
    avail_w: f32,
    actions: &mut Vec<HomeAction>,
) {
    let hero_h = 196.0;
    let (hero_rect, _) = ui.allocate_exact_size(Vec2::new(avail_w, hero_h), Sense::hover());

    // Paint clean-room atmospheric sky gradient base (always true rounded corners)
    paint_hero_sky_backdrop(ui.painter(), hero_rect, pal.dark, state.weather.icon);

    // Optional user-imported custom background photo with true rounded corners, crop/pan/zoom & opacity!
    if let Some(path) = state.hero_bg.image_path.clone() {
        if let Some((tex, img_sz)) = state.tool_icons.custom_hero(ui.ctx(), &path) {
            let uv = compute_cover_uv(
                img_sz,
                hero_rect.size(),
                state.hero_bg.zoom,
                state.hero_bg.offset_x,
                state.hero_bg.offset_y,
            );
            let alpha = (state.hero_bg.opacity.clamp(0.05, 1.0) * 255.0) as u8;
            ui.painter().add(
                egui::epaint::RectShape::filled(
                    hero_rect,
                    CornerRadius::same(18),
                    Color32::from_white_alpha(alpha),
                )
                .with_texture(tex.id(), uv),
            );
            // Soft rounded scrim overlay so white text always remains crisp
            ui.painter().rect_filled(
                hero_rect,
                CornerRadius::same(18),
                Color32::from_rgba_unmultiplied(15, 20, 40, if pal.dark { 72 } else { 42 }),
            );
        }
    }

    // Subtle crisp border
    ui.painter().rect_stroke(
        hero_rect,
        CornerRadius::same(18),
        Stroke::new(1.0_f32, Color32::from_white_alpha(if pal.dark { 34 } else { 78 })),
        egui::StrokeKind::Inside,
    );

    // Overlay content inside hero_rect
    let inner = hero_rect.shrink2(Vec2::new(24.0, 18.0));
    let right_w = 278.0_f32.min(inner.width() * 0.36).max(228.0);
    let left_rect = Rect::from_min_max(
        inner.min,
        Pos2::new((inner.max.x - right_w - 18.0).max(inner.min.x + 260.0), inner.max.y),
    );
    let right_rect = Rect::from_min_max(
        Pos2::new(inner.max.x - right_w, inner.min.y),
        inner.max,
    );

    // --- Left: Greeting + Subtitle + Frosted Glass 4-KPI Dock (inspired by reference, zero emoji!) ---
    let now = Local::now();
    let greeting = greeting_for_hour(now.hour(), lang);

    ui.painter().text(
        Pos2::new(left_rect.left(), left_rect.top() + 4.0),
        Align2::LEFT_TOP,
        greeting,
        FontId::proportional(26.0),
        Color32::WHITE,
    );
    ui.painter().text(
        Pos2::new(left_rect.left(), left_rect.top() + 38.0),
        Align2::LEFT_TOP,
        t(
            lang,
            "Catat, rencanakan, dan selesaikan ide-ide penting hari ini.",
            "Manage your notes, schedule, and daily productivity.",
        ),
        FontId::proportional(13.0),
        Color32::from_rgba_unmultiplied(238, 244, 255, 225),
    );

    // 4 KPI Glass Stat Cards inside a sleek frosted dock
    let kpis = [
        (
            metrics.total_notes,
            t(lang, "Total Catatan", "Total Notes"),
            Color32::from_rgb(139, 92, 246),
        ),
        (
            metrics.total_books,
            t(lang, "Notebook", "Notebooks"),
            Color32::from_rgb(56, 189, 248),
        ),
        (
            metrics.total_projects,
            t(lang, "Proyek", "Projects"),
            Color32::from_rgb(245, 158, 11),
        ),
        (
            metrics.total_tags,
            t(lang, "Tag", "Tags"),
            Color32::from_rgb(192, 132, 252),
        ),
    ];

    let kpi_gap = 9.0;
    let dock_h = 74.0;
    let dock_rect = Rect::from_min_size(
        Pos2::new(left_rect.left(), left_rect.bottom() - dock_h),
        Vec2::new(left_rect.width().min(620.0), dock_h),
    );
    ui.painter().rect_filled(
        dock_rect,
        CornerRadius::same(16),
        Color32::from_rgba_unmultiplied(15, 20, 38, if pal.dark { 135 } else { 90 }),
    );
    ui.painter().rect_stroke(
        dock_rect,
        CornerRadius::same(16),
        Stroke::new(1.0_f32, Color32::from_white_alpha(52)),
        egui::StrokeKind::Inside,
    );

    let dock_inner = dock_rect.shrink2(Vec2::new(8.0, 8.0));
    let kpi_w = ((dock_inner.width() - kpi_gap * 3.0) / 4.0).max(74.0);
    let kpi_h = dock_inner.height();

    for (i, (val, label, accent_col)) in kpis.iter().enumerate() {
        let x = dock_inner.left() + i as f32 * (kpi_w + kpi_gap);
        let r = Rect::from_min_size(Pos2::new(x, dock_inner.top()), Vec2::new(kpi_w, kpi_h));
        ui.painter().rect_filled(
            r,
            CornerRadius::same(12),
            Color32::from_rgba_unmultiplied(24, 30, 52, if pal.dark { 170 } else { 115 }),
        );
        ui.painter().rect_stroke(
            r,
            CornerRadius::same(12),
            Stroke::new(1.0_f32, Color32::from_white_alpha(40)),
            egui::StrokeKind::Inside,
        );

        // Crisp vector icon badge on left (no emoji!)
        let ic_box = Rect::from_min_size(Pos2::new(r.left() + 9.0, r.center().y - 14.0), Vec2::splat(28.0));
        ui.painter().rect_filled(
            ic_box,
            CornerRadius::same(8),
            Color32::from_rgba_unmultiplied(accent_col.r(), accent_col.g(), accent_col.b(), 48),
        );
        let ic_p = ui.painter();
        let c = *accent_col;
        match i {
            0 => {
                // Notes document lines icon
                let ir = ic_box.shrink(7.0);
                ic_p.rect_stroke(ir, CornerRadius::same(2), Stroke::new(1.4_f32, c), egui::StrokeKind::Inside);
                ic_p.line_segment([Pos2::new(ir.left() + 3.0, ir.top() + 5.0), Pos2::new(ir.right() - 3.0, ir.top() + 5.0)], Stroke::new(1.2_f32, c));
                ic_p.line_segment([Pos2::new(ir.left() + 3.0, ir.top() + 8.5), Pos2::new(ir.right() - 4.5, ir.top() + 8.5)], Stroke::new(1.2_f32, c));
            }
            1 => {
                // Notebook spine + cover icon
                let ir = ic_box.shrink(7.0);
                ic_p.rect_stroke(ir, CornerRadius::same(2), Stroke::new(1.4_f32, c), egui::StrokeKind::Inside);
                ic_p.line_segment([Pos2::new(ir.left() + 4.0, ir.top()), Pos2::new(ir.left() + 4.0, ir.bottom())], Stroke::new(1.4_f32, c));
            }
            2 => {
                // Folder / Project icon
                let ir = ic_box.shrink(6.5);
                let tab = Rect::from_min_max(ir.min, Pos2::new(ir.left() + 7.0, ir.top() + 4.0));
                ic_p.rect_filled(tab, CornerRadius::same(1), c);
                let body = Rect::from_min_max(Pos2::new(ir.left(), ir.top() + 3.0), ir.max);
                ic_p.rect_stroke(body, CornerRadius::same(2), Stroke::new(1.4_f32, c), egui::StrokeKind::Inside);
            }
            _ => {
                // Tag diamond/badge icon
                let ctr = ic_box.center();
                ic_p.circle_stroke(ctr, 5.5, Stroke::new(1.4_f32, c));
                ic_p.circle_filled(ctr, 2.0, c);
            }
        }

        let tx = ic_box.right() + 8.0;
        ui.painter().text(
            Pos2::new(tx, r.top() + 9.0),
            Align2::LEFT_TOP,
            *label,
            FontId::proportional(10.5),
            Color32::from_rgba_unmultiplied(220, 230, 250, 215),
        );
        ui.painter().text(
            Pos2::new(tx, r.bottom() - 8.0),
            Align2::LEFT_BOTTOM,
            val.to_string(),
            FontId::proportional(20.0),
            Color32::WHITE,
        );
    }

    // --- Right: Frosted Glass Clock + Date + Weather + Location Card ---
    ui.painter().rect_filled(
        right_rect,
        CornerRadius::same(15),
        Color32::from_rgba_unmultiplied(12, 19, 36, if pal.dark { 148 } else { 102 }),
    );
    ui.painter().rect_stroke(
        right_rect,
        CornerRadius::same(15),
        Stroke::new(1.0_f32, Color32::from_white_alpha(58)),
        egui::StrokeKind::Inside,
    );

    let time_hm = now.format("%H:%M").to_string();
    let time_sec = now.format(":%S").to_string();
    let date_str = format_localized_date(now.date_naive(), lang);

    // Big Clock + small seconds
    ui.painter().text(
        Pos2::new(right_rect.left() + 18.0, right_rect.top() + 14.0),
        Align2::LEFT_TOP,
        &time_hm,
        FontId::proportional(40.0),
        Color32::WHITE,
    );
    ui.painter().text(
        Pos2::new(right_rect.left() + 126.0, right_rect.top() + 34.0),
        Align2::LEFT_TOP,
        &time_sec,
        FontId::proportional(14.0),
        Color32::from_rgba_unmultiplied(210, 226, 255, 185),
    );
    ui.painter().text(
        Pos2::new(right_rect.left() + 18.0, right_rect.top() + 60.0),
        Align2::LEFT_TOP,
        &date_str,
        FontId::proportional(12.2),
        Color32::from_rgba_unmultiplied(226, 236, 255, 225),
    );

    // Thin divider line inside glass card
    let div_y = right_rect.top() + 86.0;
    ui.painter().line_segment(
        [
            Pos2::new(right_rect.left() + 16.0, div_y),
            Pos2::new(right_rect.right() - 16.0, div_y),
        ],
        Stroke::new(1.0_f32, Color32::from_white_alpha(38)),
    );

    // Weather Icon + Temp + Condition + High/Low
    let w_icon_rect = Rect::from_min_size(
        Pos2::new(right_rect.left() + 18.0, div_y + 10.0),
        Vec2::splat(30.0),
    );
    draw_weather_icon(ui.painter(), w_icon_rect, state.weather.icon);

    let temp_str = format!("{}°C", state.weather.temp_c.round() as i32);
    ui.painter().text(
        Pos2::new(w_icon_rect.right() + 10.0, div_y + 8.0),
        Align2::LEFT_TOP,
        &temp_str,
        FontId::proportional(20.0),
        Color32::WHITE,
    );
    let cond_str = match lang {
        Lang::Id => state.weather.condition_id.as_str(),
        Lang::En => state.weather.condition_en.as_str(),
    };
    ui.painter().text(
        Pos2::new(w_icon_rect.right() + 68.0, div_y + 11.0),
        Align2::LEFT_TOP,
        cond_str,
        FontId::proportional(11.8),
        Color32::from_rgba_unmultiplied(230, 240, 255, 230),
    );
    let hl_str = format!(
        "H: {}°  L: {}°",
        state.weather.high_c.round() as i32,
        state.weather.low_c.round() as i32
    );
    ui.painter().text(
        Pos2::new(w_icon_rect.right() + 68.0, div_y + 27.0),
        Align2::LEFT_TOP,
        &hl_str,
        FontId::proportional(10.8),
        Color32::from_rgba_unmultiplied(200, 218, 248, 200),
    );

    // Interactive Location & Refresh bar at bottom of glass card (comfortable bottom breathing room)
    let loc_rect = Rect::from_min_max(
        Pos2::new(right_rect.left() + 14.0, right_rect.bottom() - 34.0),
        Pos2::new(right_rect.right() - 12.0, right_rect.bottom() - 10.0),
    );
    let mut loc_ui = ui.new_child(egui::UiBuilder::new().max_rect(loc_rect));
    loc_ui.horizontal_centered(|ui| {
        if state.editing_city {
            let te = ui.add(
                TextEdit::singleline(&mut state.city_input)
                    .hint_text(t(lang, "Kota (kosong=otomatis)", "City (blank=auto)"))
                    .desired_width(loc_rect.width() - 62.0)
                    .font(FontId::proportional(11.5)),
            );
            let commit = te.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if ui
                .small_button(RichText::new("OK").size(10.5).color(Color32::WHITE))
                .clicked()
                || commit
            {
                *weather_city = state.city_input.trim().to_string();
                state.editing_city = false;
                state.trigger_weather_fetch(weather_city);
                actions.push(HomeAction::StoreDirty);
            }
            if ui
                .small_button(RichText::new("×").size(11.0).color(Color32::WHITE))
                .clicked()
            {
                state.editing_city = false;
            }
        } else {
            // Location pin vector icon
            let (pin_r, _) = ui.allocate_exact_size(Vec2::splat(12.0), Sense::hover());
            draw_pin_icon(ui.painter(), pin_r, Color32::from_rgb(125, 211, 252));

            let loc_label = if state.weather_fetching {
                t(lang, "Memperbarui cuaca...", "Updating weather...").to_string()
            } else {
                state.weather.city.clone()
            };
            let loc_btn = ui.add(
                egui::Label::new(
                    RichText::new(&loc_label)
                        .size(11.5)
                        .color(Color32::from_rgba_unmultiplied(230, 240, 255, 235)),
                )
                .sense(Sense::click()),
            );
            let loc_hover = if state.weather.is_live {
                t(lang, "Cuaca live · Klik untuk ubah kota", "Live weather · Click to change city")
            } else {
                t(lang, "Klik untuk atur kota cuaca", "Click to set weather city")
            };
            if loc_btn.on_hover_text(loc_hover).clicked() {
                state.city_input = weather_city.clone();
                state.editing_city = true;
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let (ref_r, ref_resp) =
                    ui.allocate_exact_size(Vec2::new(24.0, 22.0), Sense::click());
                ui.painter().rect_filled(
                    ref_r,
                    CornerRadius::same(6),
                    Color32::from_white_alpha(if ref_resp.hovered() { 48 } else { 26 }),
                );
                ui.painter().text(
                    ref_r.center(),
                    Align2::CENTER_CENTER,
                    "↻",
                    FontId::proportional(12.5),
                    Color32::WHITE,
                );
                if ref_resp
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(t(lang, "Segarkan cuaca", "Refresh weather"))
                    .clicked()
                {
                    state.trigger_weather_fetch(weather_city);
                }
            });
        }
    });
}

fn paint_hero_sky_backdrop(
    painter: &egui::Painter,
    rect: Rect,
    dark: bool,
    weather_icon: WeatherIcon,
) {
    // Base atmospheric colors (shift subtly with weather & theme)
    let (top_c, mid_c, bot_c) = match (dark, weather_icon) {
        (true, WeatherIcon::Rain | WeatherIcon::Storm) => (
            Color32::from_rgb(24, 38, 66),
            Color32::from_rgb(33, 56, 94),
            Color32::from_rgb(19, 32, 54),
        ),
        (true, _) => (
            Color32::from_rgb(24, 72, 138),
            Color32::from_rgb(38, 102, 174),
            Color32::from_rgb(22, 48, 92),
        ),
        (false, WeatherIcon::Rain | WeatherIcon::Storm) => (
            Color32::from_rgb(59, 98, 152),
            Color32::from_rgb(84, 126, 178),
            Color32::from_rgb(56, 86, 132),
        ),
        (false, _) => (
            Color32::from_rgb(38, 114, 212),
            Color32::from_rgb(66, 150, 232),
            Color32::from_rgb(36, 94, 178),
        ),
    };

    let highlight_c = if dark {
        Color32::from_rgb(64, 142, 224)
    } else {
        Color32::from_rgb(104, 184, 250)
    };

    // Build a true rounded-rectangle gradient mesh so all 4 corners follow the exact 18px
    // circular arc with zero square corner bleed outside the rounded border.
    let r = 18.0_f32.min(rect.width() * 0.5).min(rect.height() * 0.5);
    let mut ys: Vec<f32> = Vec::with_capacity(32);
    let arc_steps = 12usize;
    for i in 0..=arc_steps {
        let a = (i as f32 / arc_steps as f32) * std::f32::consts::FRAC_PI_2;
        ys.push(rect.top() + r * (1.0 - a.cos()));
    }
    ys.push(rect.center().y);
    for i in 0..=arc_steps {
        let a = (i as f32 / arc_steps as f32) * std::f32::consts::FRAC_PI_2;
        ys.push(rect.bottom() - r + r * a.sin());
    }
    ys.sort_by(|a, b| a.total_cmp(b));
    ys.dedup_by(|a, b| (*a - *b).abs() < 0.05);

    let corner_inset = |y: f32| -> f32 {
        if y < rect.top() + r {
            let dy = (rect.top() + r) - y;
            r - (r * r - dy * dy).max(0.0).sqrt()
        } else if y > rect.bottom() - r {
            let dy = y - (rect.bottom() - r);
            r - (r * r - dy * dy).max(0.0).sqrt()
        } else {
            0.0
        }
    };

    let mut mesh = egui::Mesh::default();
    let h = rect.height().max(1.0);
    for &y in &ys {
        let f = ((y - rect.top()) / h).clamp(0.0, 1.0);
        let base_c = if f < 0.5 {
            lerp_color(top_c, mid_c, f * 2.0)
        } else {
            lerp_color(mid_c, bot_c, (f - 0.5) * 2.0)
        };
        // Subtle diagonal sunlit sheen toward the upper-right sky
        let right_sheen = ((1.0 - f) * 0.28).clamp(0.0, 0.28);
        let left_c = base_c;
        let right_c = lerp_color(base_c, highlight_c, right_sheen);
        let ins = corner_inset(y);
        mesh.vertices.push(egui::epaint::Vertex {
            pos: Pos2::new(rect.left() + ins, y),
            uv: egui::epaint::WHITE_UV,
            color: left_c,
        });
        mesh.vertices.push(egui::epaint::Vertex {
            pos: Pos2::new(rect.right() - ins, y),
            uv: egui::epaint::WHITE_UV,
            color: right_c,
        });
    }
    for i in 0..ys.len().saturating_sub(1) {
        let base = (i * 2) as u32;
        mesh.indices
            .extend_from_slice(&[base, base + 1, base + 3, base, base + 3, base + 2]);
    }
    painter.add(egui::Shape::mesh(mesh));

    // Soft rounded-bottom horizon wave clipped strictly inside the rounded corners
    let wave_col = Color32::from_rgba_unmultiplied(12, 22, 42, if dark { 42 } else { 32 });
    let mut wave_mesh = egui::Mesh::default();
    let cols = 28usize;
    let w = rect.width().max(1.0);
    for i in 0..=cols {
        let u = i as f32 / cols as f32;
        let x = rect.left() + u * w;
        // Exact bottom boundary y(x) of the rounded rectangle at horizontal coordinate x
        let bot_y = if x < rect.left() + r {
            let dx = (rect.left() + r) - x;
            (rect.bottom() - r) + (r * r - dx * dx).max(0.0).sqrt()
        } else if x > rect.right() - r {
            let dx = x - (rect.right() - r);
            (rect.bottom() - r) + (r * r - dx * dx).max(0.0).sqrt()
        } else {
            rect.bottom()
        };
        // Gentle horizon crest that smoothly stays below the top edge and inside rounded corners
        let hill_h = 20.0
            + 12.0 * (u * std::f32::consts::TAU - 0.6).sin()
            + 8.0 * (u * std::f32::consts::PI * 3.0).cos();
        let top_y = (rect.bottom() - hill_h.max(12.0)).min(bot_y);
        wave_mesh.vertices.push(egui::epaint::Vertex {
            pos: Pos2::new(x, top_y),
            uv: egui::epaint::WHITE_UV,
            color: wave_col,
        });
        wave_mesh.vertices.push(egui::epaint::Vertex {
            pos: Pos2::new(x, bot_y),
            uv: egui::epaint::WHITE_UV,
            color: wave_col,
        });
    }
    for i in 0..cols {
        let base = (i * 2) as u32;
        wave_mesh
            .indices
            .extend_from_slice(&[base, base + 1, base + 3, base, base + 3, base + 2]);
    }
    painter.add(egui::Shape::mesh(wave_mesh));
}

// ============================================================================
// 2. FLOATING COMPACT TOOL POPUP WINDOW (NEVER PUSHES OR DISTORTS DASHBOARD!)
// ============================================================================

#[allow(clippy::too_many_arguments)]
fn render_active_tool_window(
    ctx: &egui::Context,
    pal: &Palette,
    tool: ActiveTool,
    state: &mut HomeDashboardState,
    pomodoro: &mut PomodoroState,
    store: &mut NotebookStore,
    lang: Lang,
    actions: &mut Vec<HomeAction>,
) {
    let (title, accent, win_w) = match tool {
        ActiveTool::Stopwatch => ("Stopwatch", Color32::from_rgb(56, 189, 248), 350.0),
        ActiveTool::Timer => ("Timer", Color32::from_rgb(251, 146, 60), 360.0),
        ActiveTool::Alarm => ("Alarm", Color32::from_rgb(245, 158, 11), 390.0),
        ActiveTool::Calculator => (
            t(lang, "Kalkulator", "Calculator"),
            Color32::from_rgb(129, 140, 248),
            310.0,
        ),
        ActiveTool::Pomodoro => ("Pomodoro Focus", Color32::from_rgb(251, 113, 133), 360.0),
        ActiveTool::SoundRecord => (
            t(lang, "Perekam Suara", "Sound Recorder"),
            Color32::from_rgb(45, 212, 191),
            440.0,
        ),
        ActiveTool::AppLauncher => (
            t(lang, "App Launcher & Shortcut", "App Launcher & Shortcuts"),
            Color32::from_rgb(167, 139, 250),
            440.0,
        ),
        ActiveTool::Agenda => (
            t(lang, "Agenda Kalender", "Calendar Agenda"),
            Color32::from_rgb(56, 189, 248),
            420.0,
        ),
    };

    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        state.active_tool = None;
        return;
    }

    // Subtle dim backdrop click-outside to close cleanly
    let screen = ctx.screen_rect();
    egui::Area::new(egui::Id::new("home_tool_backdrop"))
        .order(egui::Order::Middle)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            let (r, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
            ui.painter().rect_filled(
                r,
                CornerRadius::ZERO,
                Color32::from_black_alpha(if pal.dark { 110 } else { 55 }),
            );
            if resp.clicked() {
                state.active_tool = None;
            }
        });

    let mut close_now = false;
    egui::Window::new("home_active_tool_popup")
        .title_bar(false)
        .collapsible(false)
        .resizable(false)
        .order(egui::Order::Foreground)
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .min_width(win_w)
        .max_width(win_w)
        .frame(
            Frame::new()
                .fill(pal.bg_modal)
                .stroke(Stroke::new(1.2_f32, accent.linear_multiply(0.75)))
                .corner_radius(CornerRadius::same(16))
                .inner_margin(Margin::symmetric(18, 16)),
        )
        .show(ctx, |ui| {
            ui.set_min_width(win_w);
            ui.set_max_width(win_w);

            // Header row locked strictly to `win_w` so the × close button is ALWAYS in the top-right corner!
            ui.allocate_ui_with_layout(
                Vec2::new(win_w, 32.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    let (ir, _) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::hover());
                    paint_tool_icon_or_tex(
                        ctx,
                        ui.painter(),
                        ir,
                        tool,
                        accent,
                        false,
                        &mut state.tool_icons,
                    );
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(title)
                            .size(15.5)
                            .strong()
                            .color(pal.text_primary),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("×").size(14.5).color(pal.text_secondary),
                                )
                                .fill(pal.bg_input)
                                .stroke(Stroke::new(1.0_f32, pal.border))
                                .corner_radius(CornerRadius::same(8))
                                .min_size(Vec2::new(28.0, 26.0)),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                        {
                            close_now = true;
                        }
                    });
                },
            );

            ui.add_space(12.0);

            match tool {
                ActiveTool::Stopwatch => {
                    render_stopwatch_tool(ui, pal, &mut state.stopwatch, lang, accent)
                }
                ActiveTool::Timer => render_timer_tool(ui, pal, &mut state.timer, lang, accent),
                ActiveTool::Alarm => {
                    render_alarm_tool(ui, pal, state, &mut store.alarms, lang, accent, actions)
                }
                ActiveTool::Calculator => {
                    render_calculator_tool(ui, pal, &mut state.calc, lang, accent)
                }
                ActiveTool::Pomodoro => {
                    render_pomodoro_tool_strip(ui, pal, pomodoro, lang, accent)
                }
                ActiveTool::SoundRecord => {
                    render_sound_recorder_tool(ui, pal, &mut state.recorder, lang, accent, actions)
                }
                ActiveTool::AppLauncher => render_app_launcher_tool(
                    ui,
                    pal,
                    state,
                    &mut store.app_shortcuts,
                    lang,
                    accent,
                    actions,
                ),
                ActiveTool::Agenda => {
                    render_calendar_agenda_tool(ui, pal, state, store, lang, accent, actions)
                }
            }
        });

    if close_now {
        state.active_tool = None;
    }
}

fn render_stopwatch_tool(
    ui: &mut egui::Ui,
    pal: &Palette,
    sw: &mut StopwatchState,
    lang: Lang,
    accent: Color32,
) {
    let elapsed = sw.elapsed();
    let total_ms = elapsed.as_millis();
    let mins = (total_ms / 60_000) % 100;
    let secs = (total_ms / 1_000) % 60;
    let cs = (total_ms / 10) % 100;
    let display = format!("{mins:02}:{secs:02}.{cs:02}");

    Frame::new()
        .fill(pal.bg_input)
        .stroke(Stroke::new(1.0_f32, pal.border))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::symmetric(16, 14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.vertical_centered(|ui| {
                ui.label(
                    RichText::new(&display)
                        .size(36.0)
                        .monospace()
                        .strong()
                        .color(if sw.running { accent } else { pal.text_primary }),
                );
            });
        });

    ui.add_space(10.0);
    ui.horizontal(|ui| {
        let btn_w = (ui.available_width() - 16.0) / 3.0;
        let btn_lbl = if sw.running {
            t(lang, "Jeda", "Pause")
        } else if elapsed > Duration::ZERO {
            t(lang, "Lanjut", "Resume")
        } else {
            t(lang, "Mulai", "Start")
        };
        if ui
            .add(
                egui::Button::new(RichText::new(btn_lbl).strong().color(Color32::WHITE))
                    .fill(if sw.running { pal.amber } else { accent })
                    .corner_radius(CornerRadius::same(9))
                    .min_size(Vec2::new(btn_w, 34.0)),
            )
            .clicked()
        {
            sw.toggle();
        }
        if ui
            .add_enabled(
                elapsed > Duration::ZERO,
                egui::Button::new(t(lang, "Lap", "Lap"))
                    .corner_radius(CornerRadius::same(9))
                    .min_size(Vec2::new(btn_w, 34.0)),
            )
            .clicked()
        {
            sw.lap();
        }
        if ui
            .add(
                egui::Button::new(t(lang, "Reset", "Reset"))
                    .corner_radius(CornerRadius::same(9))
                    .min_size(Vec2::new(btn_w, 34.0)),
            )
            .clicked()
        {
            sw.reset();
        }
    });

    if !sw.laps.is_empty() {
        ui.add_space(10.0);
        ui.label(
            RichText::new(format!(
                "{} ({})",
                t(lang, "Catatan Lap", "Recorded Laps"),
                sw.laps.len()
            ))
            .size(12.0)
            .strong()
            .color(pal.text_secondary),
        );
        ui.add_space(4.0);
        ScrollArea::vertical()
            .id_salt("sw_laps_scroll")
            .max_height(110.0)
            .show(ui, |ui| {
                let total = sw.laps.len();
                for (idx, lap) in sw.laps.iter().enumerate() {
                    let ms = lap.as_millis();
                    let m = (ms / 60_000) % 100;
                    let s = (ms / 1_000) % 60;
                    let c = (ms / 10) % 100;
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!("#{}", total - idx))
                                .size(12.0)
                                .color(pal.text_muted),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(
                                RichText::new(format!("{m:02}:{s:02}.{c:02}"))
                                    .size(12.5)
                                    .monospace()
                                    .color(pal.text_primary),
                            );
                        });
                    });
                }
            });
    }
}

fn render_timer_tool(
    ui: &mut egui::Ui,
    pal: &Palette,
    timer: &mut CountdownTimerState,
    lang: Lang,
    accent: Color32,
) {
    let mins = timer.remaining_secs / 60;
    let secs = timer.remaining_secs % 60;
    let display = format!("{mins:02}:{secs:02}");

    Frame::new()
        .fill(pal.bg_input)
        .stroke(Stroke::new(1.0_f32, pal.border))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::symmetric(16, 14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.vertical_centered(|ui| {
                ui.label(
                    RichText::new(&display)
                        .size(36.0)
                        .monospace()
                        .strong()
                        .color(if timer.running { accent } else { pal.text_primary }),
                );
            });
            ui.add_space(8.0);
            let (bar_r, _) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), 6.0), Sense::hover());
            ui.painter()
                .rect_filled(bar_r, CornerRadius::same(3), pal.border);
            let fill_w = bar_r.width() * (1.0 - timer.progress()).clamp(0.0, 1.0);
            if fill_w > 1.0 {
                let fr = Rect::from_min_size(bar_r.min, Vec2::new(fill_w, bar_r.height()));
                ui.painter().rect_filled(fr, CornerRadius::same(3), accent);
            }
        });

    ui.add_space(10.0);
    ui.horizontal(|ui| {
        let half = (ui.available_width() - 8.0) * 0.5;
        let lbl = if timer.running {
            t(lang, "Jeda", "Pause")
        } else {
            t(lang, "Mulai", "Start")
        };
        if ui
            .add(
                egui::Button::new(RichText::new(lbl).strong().color(Color32::WHITE))
                    .fill(accent)
                    .corner_radius(CornerRadius::same(9))
                    .min_size(Vec2::new(half, 34.0)),
            )
            .clicked()
        {
            if timer.remaining_secs == 0 {
                timer.set_duration(timer.input_mins, timer.input_secs);
            }
            timer.running = !timer.running;
            timer.last_tick = Instant::now();
        }
        if ui
            .add(
                egui::Button::new(t(lang, "Reset", "Reset"))
                    .corner_radius(CornerRadius::same(9))
                    .min_size(Vec2::new(half, 34.0)),
            )
            .clicked()
        {
            timer.set_duration(timer.input_mins, timer.input_secs);
        }
    });

    ui.add_space(10.0);
    ui.label(
        RichText::new(t(lang, "Preset Cepat", "Quick Presets"))
            .size(11.5)
            .strong()
            .color(pal.text_secondary),
    );
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        let pw = (ui.available_width() - 30.0) / 6.0;
        ui.spacing_mut().item_spacing.x = 6.0;
        for m in [1u32, 3, 5, 10, 15, 30] {
            if ui
                .add(
                    egui::Button::new(format!("{m}m"))
                        .corner_radius(CornerRadius::same(8))
                        .min_size(Vec2::new(pw, 28.0)),
                )
                .clicked()
            {
                timer.set_duration(m, 0);
            }
        }
    });

    ui.add_space(10.0);
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(t(lang, "Atur manual:", "Custom:"))
                .size(12.0)
                .color(pal.text_secondary),
        );
        if ui.small_button("−").clicked() && timer.input_mins > 0 {
            timer.set_duration(timer.input_mins - 1, timer.input_secs);
        }
        ui.label(
            RichText::new(format!("{} m", timer.input_mins))
                .monospace()
                .strong(),
        );
        if ui.small_button("+").clicked() {
            timer.set_duration(timer.input_mins + 1, timer.input_secs);
        }
        ui.add_space(8.0);
        if ui.small_button("−").clicked() {
            let s = if timer.input_secs >= 10 {
                timer.input_secs - 10
            } else {
                0
            };
            timer.set_duration(timer.input_mins, s);
        }
        ui.label(
            RichText::new(format!("{} s", timer.input_secs))
                .monospace()
                .strong(),
        );
        if ui.small_button("+").clicked() {
            let s = (timer.input_secs + 10) % 60;
            timer.set_duration(timer.input_mins, s);
        }
    });
}

fn render_alarm_tool(
    ui: &mut egui::Ui,
    pal: &Palette,
    state: &mut HomeDashboardState,
    alarms: &mut Vec<AlarmItem>,
    lang: Lang,
    accent: Color32,
    actions: &mut Vec<HomeAction>,
) {
    // New Alarm Composer Card
    Frame::new()
        .fill(pal.bg_input)
        .stroke(Stroke::new(1.0_f32, pal.border))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            // Time steppers row
            ui.horizontal(|ui| {
                ui.spacing_mut().interact_size.y = 28.0;
                let step_btn = |ui: &mut egui::Ui, sym: &str| {
                    ui.add(
                        egui::Button::new(RichText::new(sym).size(13.0).strong())
                            .corner_radius(CornerRadius::same(6))
                            .min_size(Vec2::new(24.0, 24.0)),
                    )
                    .clicked()
                };
                if step_btn(ui, "−") {
                    state.alarm_hour = (state.alarm_hour + 23) % 24;
                }
                ui.label(
                    RichText::new(format!("{:02}", state.alarm_hour))
                        .size(26.0)
                        .monospace()
                        .strong()
                        .color(accent),
                );
                if step_btn(ui, "+") {
                    state.alarm_hour = (state.alarm_hour + 1) % 24;
                }
                ui.label(
                    RichText::new(":")
                        .size(24.0)
                        .monospace()
                        .strong()
                        .color(pal.text_muted),
                );
                if step_btn(ui, "−") {
                    state.alarm_min = (state.alarm_min + 55) % 60;
                }
                ui.label(
                    RichText::new(format!("{:02}", state.alarm_min))
                        .size(26.0)
                        .monospace()
                        .strong()
                        .color(accent),
                );
                if step_btn(ui, "+") {
                    state.alarm_min = (state.alarm_min + 5) % 60;
                }

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.checkbox(
                        &mut state.alarm_repeat,
                        RichText::new(t(lang, "Harian", "Daily"))
                            .size(12.0)
                            .color(pal.text_secondary),
                    );
                });
            });

            ui.add_space(6.0);
            // Quick time presets
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(5.0, 4.0);
                for (h, m) in [(6, 0), (7, 0), (9, 0), (13, 0), (17, 0), (21, 0)] {
                    if ui.small_button(format!("{h:02}:{m:02}")).clicked() {
                        state.alarm_hour = h;
                        state.alarm_min = m;
                    }
                }
            });

            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let te = ui.add(
                    TextEdit::singleline(&mut state.alarm_label)
                        .hint_text(t(lang, "Label alarm (mis. Meeting pagi)", "Alarm label (e.g. Morning standup)"))
                        .desired_width(ui.available_width() - 92.0),
                );
                let enter = te.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if ui
                    .add(
                        egui::Button::new(
                            RichText::new(t(lang, "+ Tambah", "+ Add"))
                                .strong()
                                .color(Color32::WHITE),
                        )
                        .fill(accent)
                        .corner_radius(CornerRadius::same(8))
                        .min_size(Vec2::new(82.0, 28.0)),
                    )
                    .clicked()
                    || enter
                {
                    let time_str = format!("{:02}:{:02}", state.alarm_hour, state.alarm_min);
                    alarms.push(AlarmItem {
                        id: model::new_id(),
                        time: time_str.clone(),
                        label: state.alarm_label.trim().to_string(),
                        enabled: true,
                        repeat_daily: state.alarm_repeat,
                        last_triggered: String::new(),
                    });
                    alarms.sort_by(|a, b| a.time.cmp(&b.time));
                    state.alarm_label.clear();
                    actions.push(HomeAction::StoreDirty);
                    actions.push(HomeAction::Toast {
                        text: format!(
                            "{} {time_str}",
                            t(lang, "Alarm ditambahkan untuk", "Alarm set for")
                        ),
                        is_error: false,
                    });
                }
            });
        });

    ui.add_space(10.0);
    ui.label(
        RichText::new(format!(
            "{} ({})",
            t(lang, "Daftar Alarm", "Saved Alarms"),
            alarms.len()
        ))
        .size(12.0)
        .strong()
        .color(pal.text_secondary),
    );
    ui.add_space(6.0);

    if alarms.is_empty() {
        ui.label(
            RichText::new(t(
                lang,
                "Belum ada alarm. Atur jam di atas lalu klik '+ Tambah'.",
                "No alarms yet. Pick a time above and click '+ Add'.",
            ))
            .size(12.0)
            .color(pal.text_muted),
        );
    } else {
        let mut remove_id: Option<String> = None;
        let mut changed = false;
        ScrollArea::vertical()
            .id_salt("home_alarms_scroll")
            .max_height(185.0)
            .show(ui, |ui| {
                for alarm in alarms.iter_mut() {
                    Frame::new()
                        .fill(pal.bg_input)
                        .stroke(Stroke::new(
                            1.0_f32,
                            if alarm.enabled {
                                accent.linear_multiply(0.45)
                            } else {
                                pal.border
                            },
                        ))
                        .corner_radius(CornerRadius::same(10))
                        .inner_margin(Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.vertical(|ui| {
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(&alarm.time)
                                                .size(18.0)
                                                .monospace()
                                                .strong()
                                                .color(if alarm.enabled {
                                                    pal.text_primary
                                                } else {
                                                    pal.text_muted
                                                }),
                                        );
                                        ui.label(
                                            RichText::new(if alarm.repeat_daily {
                                                t(lang, "Harian", "Daily")
                                            } else {
                                                t(lang, "Sekali", "Once")
                                            })
                                            .size(10.5)
                                            .color(pal.text_muted),
                                        );
                                    });
                                    if !alarm.label.is_empty() {
                                        ui.label(
                                            RichText::new(&alarm.label)
                                                .size(11.8)
                                                .color(pal.text_secondary),
                                        );
                                    }
                                });

                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new("×").size(13.0).color(pal.danger),
                                            )
                                            .frame(false),
                                        )
                                        .clicked()
                                    {
                                        remove_id = Some(alarm.id.clone());
                                    }
                                    ui.add_space(4.0);
                                    // Pill ON/OFF switch
                                    let (tr, resp) = ui.allocate_exact_size(
                                        Vec2::new(34.0, 18.0),
                                        Sense::click(),
                                    );
                                    let tcol = if alarm.enabled {
                                        accent
                                    } else {
                                        pal.border_strong
                                    };
                                    ui.painter().rect_filled(tr, CornerRadius::same(9), tcol);
                                    let kx = if alarm.enabled {
                                        tr.right() - 9.0
                                    } else {
                                        tr.left() + 9.0
                                    };
                                    ui.painter().circle_filled(
                                        Pos2::new(kx, tr.center().y),
                                        6.5,
                                        Color32::WHITE,
                                    );
                                    if resp.clicked() {
                                        alarm.enabled = !alarm.enabled;
                                        changed = true;
                                    }
                                });
                            });
                        });
                    ui.add_space(5.0);
                }
            });
        if let Some(rid) = remove_id {
            alarms.retain(|a| a.id != rid);
            changed = true;
        }
        if changed {
            actions.push(HomeAction::StoreDirty);
        }
    }
}

fn render_calculator_tool(
    ui: &mut egui::Ui,
    pal: &Palette,
    calc: &mut CalculatorState,
    lang: Lang,
    accent: Color32,
) {
    // Compact vertical native-calculator layout (display on top, 4x5 keypad right below)
    Frame::new()
        .fill(pal.bg_input)
        .stroke(Stroke::new(1.0_f32, pal.border))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let te = ui.add(
                TextEdit::singleline(&mut calc.expr)
                    .hint_text(t(lang, "Ketik ekspresi (mis. 125*2)", "Type expression (e.g. 125*2)"))
                    .frame(false)
                    .font(FontId::monospace(14.5))
                    .desired_width(ui.available_width()),
            );
            if te.changed() {
                calc.error = None;
                calc.update_live_preview();
            }
            if te.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                calc.evaluate_commit();
                te.request_focus();
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new(format!("= {}", calc.result_text))
                            .size(26.0)
                            .monospace()
                            .strong()
                            .color(accent),
                    );
                });
            });
        });

    if let Some(err) = &calc.error {
        ui.add_space(4.0);
        ui.label(RichText::new(err).size(11.5).color(pal.danger));
    }

    ui.add_space(10.0);

    let rows: [[(&str, &str, bool); 4]; 5] = [
        [("C", "C", true), ("⌫", "BS", true), ("(", "(", true), (")", ")", true)],
        [("7", "7", false), ("8", "8", false), ("9", "9", false), ("÷", "/", true)],
        [("4", "4", false), ("5", "5", false), ("6", "6", false), ("×", "*", true)],
        [("1", "1", false), ("2", "2", false), ("3", "3", false), ("−", "-", true)],
        [("0", "0", false), (".", ".", false), ("%", "%", true), ("=", "=", true)],
    ];
    let gap = 6.0;
    let key_w = ((ui.available_width() - gap * 3.0) / 4.0).floor();
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(gap, gap);
        for row in rows {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for (label, tok, is_op) in row {
                    let is_eq = tok == "=";
                    let is_clr = tok == "C";
                    let fill = if is_eq {
                        accent
                    } else if is_clr {
                        pal.danger_soft
                    } else if is_op {
                        pal.bg_card_hover
                    } else {
                        pal.bg_input
                    };
                    let fg = if is_eq {
                        Color32::WHITE
                    } else if is_clr {
                        pal.danger
                    } else {
                        pal.text_primary
                    };
                    if ui
                        .add(
                            egui::Button::new(RichText::new(label).size(14.5).strong().color(fg))
                                .fill(fill)
                                .corner_radius(CornerRadius::same(8))
                                .min_size(Vec2::new(key_w, 34.0)),
                        )
                        .clicked()
                    {
                        match tok {
                            "C" => calc.clear(),
                            "BS" => calc.backspace(),
                            "=" => calc.evaluate_commit(),
                            other => calc.push_token(other),
                        }
                    }
                }
            });
        }
    });
}

fn render_pomodoro_tool_strip(
    ui: &mut egui::Ui,
    pal: &Palette,
    pomodoro: &mut PomodoroState,
    lang: Lang,
    accent: Color32,
) {
    let mins = pomodoro.remaining_secs / 60;
    let secs = pomodoro.remaining_secs % 60;
    Frame::new()
        .fill(pal.bg_input)
        .stroke(Stroke::new(1.0_f32, pal.border))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::symmetric(16, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.vertical_centered(|ui| {
                ui.label(
                    RichText::new(format!("{mins:02}:{secs:02}"))
                        .size(34.0)
                        .monospace()
                        .strong()
                        .color(accent),
                );
                ui.label(
                    RichText::new(format!(
                        "{}: {} {}",
                        t(lang, "Tersinkron dengan Coolby", "Synced with Coolby"),
                        pomodoro.completed_focus,
                        t(lang, "sesi selesai", "sessions done")
                    ))
                    .size(11.5)
                    .color(pal.text_muted),
                );
            });
        });

    ui.add_space(10.0);
    let lbl = if pomodoro.running {
        t(lang, "⏸ Jeda Fokus", "⏸ Pause Focus")
    } else {
        t(lang, "▶ Mulai Fokus", "▶ Start Focus")
    };
    if ui
        .add(
            egui::Button::new(RichText::new(lbl).strong().color(Color32::WHITE))
                .fill(accent)
                .corner_radius(CornerRadius::same(9))
                .min_size(Vec2::new(ui.available_width(), 34.0)),
        )
        .clicked()
    {
        if pomodoro.remaining_secs == 0 {
            pomodoro.set_preset(25, false);
        }
        pomodoro.running = !pomodoro.running;
        pomodoro.last_tick = Instant::now();
    }
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        let bw = (ui.available_width() - 12.0) / 3.0;
        for (name, m, brk) in [
            ("Focus 25m", 25, false),
            ("Short 5m", 5, true),
            ("Long 15m", 15, true),
        ] {
            if ui
                .add(
                    egui::Button::new(name)
                        .corner_radius(CornerRadius::same(8))
                        .min_size(Vec2::new(bw, 28.0)),
                )
                .clicked()
            {
                pomodoro.set_preset(m, brk);
            }
        }
    });
}

fn render_calendar_agenda_tool(
    ui: &mut egui::Ui,
    pal: &Palette,
    state: &mut HomeDashboardState,
    store: &mut NotebookStore,
    lang: Lang,
    accent: Color32,
    actions: &mut Vec<HomeAction>,
) {
    let today = Local::now().date_naive();
    let sel = state.selected_cal_date;
    let sel_iso = sel.format("%Y-%m-%d").to_string();

    // Date switcher header
    ui.horizontal(|ui| {
        if ui.small_button("‹").clicked() {
            if let Some(prev) = sel.pred_opt() {
                state.selected_cal_date = prev;
                state.cal_year = prev.year();
                state.cal_month = prev.month();
            }
        }
        ui.label(
            RichText::new(format_localized_date(sel, lang))
                .size(13.5)
                .strong()
                .color(pal.text_primary),
        );
        if ui.small_button("›").clicked() {
            if let Some(next) = sel.succ_opt() {
                state.selected_cal_date = next;
                state.cal_year = next.year();
                state.cal_month = next.month();
            }
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if sel != today
                && ui
                    .small_button(RichText::new(t(lang, "Hari ini", "Today")).color(accent))
                    .clicked()
            {
                state.selected_cal_date = today;
                state.cal_year = today.year();
                state.cal_month = today.month();
            }
        });
    });

    ui.add_space(8.0);

    // Add Agenda composer
    Frame::new()
        .fill(pal.bg_input)
        .stroke(Stroke::new(1.0_f32, pal.border))
        .corner_radius(CornerRadius::same(11))
        .inner_margin(Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let te = ui.add(
                TextEdit::singleline(&mut state.agenda_title)
                    .hint_text(t(lang, "Tulis judul agenda baru...", "Write a new agenda item..."))
                    .desired_width(ui.available_width()),
            );
            ui.add_space(6.0);
            let enter = te.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            ui.horizontal(|ui| {
                // Interactive Time Picker dropdown (select time cleanly — no manual HH:MM typing!)
                render_agenda_time_picker(ui, pal, lang, &mut state.agenda_time);

                for (_, hex) in SWATCH_COLORS.iter().take(5) {
                    let c = parse_hex(hex);
                    let picked = state.agenda_color == *hex;
                    let (r, resp) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::click());
                    ui.painter().circle_filled(r.center(), 6.0, c);
                    if picked {
                        ui.painter().circle_stroke(
                            r.center(),
                            7.5,
                            Stroke::new(1.4_f32, pal.text_primary),
                        );
                    }
                    if resp
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                    {
                        state.agenda_color = (*hex).to_string();
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new(t(lang, "+ Tambah Agenda", "+ Add Agenda"))
                                    .size(12.0)
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(accent)
                            .corner_radius(CornerRadius::same(8)),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                        || enter
                    {
                        let title = state.agenda_title.trim().to_string();
                        if !title.is_empty() {
                            store.agendas.push(CalendarAgenda {
                                id: model::new_id(),
                                date: sel_iso.clone(),
                                time: state.agenda_time.trim().to_string(),
                                title,
                                done: false,
                                color: state.agenda_color.clone(),
                            });
                            store.agendas.sort_by(|a, b| a.date.cmp(&b.date).then(a.time.cmp(&b.time)));
                            state.agenda_title.clear();
                            state.agenda_time.clear();
                            actions.push(HomeAction::StoreDirty);
                        }
                    }
                });
            });
        });

    ui.add_space(10.0);

    // List agendas on the selected date
    let mut remove_id: Option<String> = None;
    let mut dirty = false;
    let day_count = store.agendas.iter().filter(|a| a.date == sel_iso).count();
    ui.label(
        RichText::new(format!(
            "{} ({day_count})",
            t(lang, "Agenda Tanggal Ini", "Agendas on This Date")
        ))
        .size(12.0)
        .strong()
        .color(pal.text_secondary),
    );
    ui.add_space(4.0);

    if day_count == 0 {
        ui.label(
            RichText::new(t(
                lang,
                "Belum ada agenda untuk tanggal ini. Tambahkan di atas.",
                "No agendas for this date yet. Add one above.",
            ))
            .size(12.0)
            .color(pal.text_muted),
        );
    } else {
        ScrollArea::vertical()
            .id_salt("home_day_agendas_scroll")
            .max_height(190.0)
            .show(ui, |ui| {
                for ag in store.agendas.iter_mut().filter(|a| a.date == sel_iso) {
                    let col = parse_hex(&ag.color);
                    Frame::new()
                        .fill(pal.bg_input)
                        .stroke(Stroke::new(1.0_f32, pal.border))
                        .corner_radius(CornerRadius::same(9))
                        .inner_margin(Margin::symmetric(10, 7))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                if ui.checkbox(&mut ag.done, "").changed() {
                                    dirty = true;
                                }
                                let (dr, _) = ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
                                ui.painter().circle_filled(dr.center(), 3.8, col);
                                if !ag.time.is_empty() {
                                    ui.label(
                                        RichText::new(&ag.time)
                                            .size(11.5)
                                            .monospace()
                                            .strong()
                                            .color(col),
                                    );
                                }
                                let mut rt = RichText::new(&ag.title).size(12.5);
                                if ag.done {
                                    rt = rt.strikethrough().color(pal.text_muted);
                                } else {
                                    rt = rt.color(pal.text_primary);
                                }
                                ui.label(rt);
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new("×").size(12.5).color(pal.danger),
                                            )
                                            .frame(false),
                                        )
                                        .clicked()
                                    {
                                        remove_id = Some(ag.id.clone());
                                    }
                                });
                            });
                        });
                    ui.add_space(4.0);
                }
            });
    }

    if let Some(rid) = remove_id {
        store.agendas.retain(|a| a.id != rid);
        dirty = true;
    }
    if dirty {
        actions.push(HomeAction::StoreDirty);
    }
}

fn render_sound_recorder_tool(
    ui: &mut egui::Ui,
    pal: &Palette,
    rec: &mut SoundRecorderState,
    lang: Lang,
    accent: Color32,
    actions: &mut Vec<HomeAction>,
) {
    if !rec.loaded {
        rec.refresh_list();
    }

    // Compact vertical recorder card on top, saved recordings list directly underneath
    let el = rec.elapsed_secs();
    let timer_txt = format!("{:02}:{:02}", el / 60, el % 60);
    Frame::new()
        .fill(pal.bg_input)
        .stroke(Stroke::new(
            1.0_f32,
            if rec.recording { pal.danger } else { pal.border },
        ))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::symmetric(14, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (dot_r, _) = ui.allocate_exact_size(Vec2::splat(12.0), Sense::hover());
                ui.painter().circle_filled(
                    dot_r.center(),
                    5.0,
                    if rec.recording {
                        pal.danger
                    } else {
                        pal.text_muted
                    },
                );
                ui.label(
                    RichText::new(&timer_txt)
                        .size(24.0)
                        .monospace()
                        .strong()
                        .color(if rec.recording {
                            pal.danger
                        } else {
                            pal.text_primary
                        }),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add(
                            egui::Button::new(t(lang, "Folder", "Folder"))
                                .corner_radius(CornerRadius::same(8))
                                .min_size(Vec2::new(66.0, 30.0)),
                        )
                        .clicked()
                    {
                        let dir = SoundRecorderState::recordings_dir();
                        let _ = fs::create_dir_all(&dir);
                        if let Err(e) = ubuntu::open_path_in_os(&dir) {
                            actions.push(HomeAction::Toast {
                                text: e,
                                is_error: true,
                            });
                        }
                    }
                    let btn_fill = if rec.recording { pal.danger } else { accent };
                    let btn_lbl = if rec.recording {
                        t(lang, "■ Berhenti", "■ Stop")
                    } else {
                        t(lang, "● Rekam", "● Record")
                    };
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new(btn_lbl).strong().color(Color32::WHITE),
                            )
                            .fill(btn_fill)
                            .corner_radius(CornerRadius::same(8))
                            .min_size(Vec2::new(102.0, 30.0)),
                        )
                        .clicked()
                    {
                        if rec.recording {
                            if let Some(path) = rec.stop_recording() {
                                actions.push(HomeAction::Toast {
                                    text: format!(
                                        "{}: {}",
                                        t(lang, "Rekaman tersimpan", "Recording saved"),
                                        path.file_name()
                                            .and_then(|s| s.to_str())
                                            .unwrap_or("rec.wav")
                                    ),
                                    is_error: false,
                                });
                            }
                        } else if let Err(e) = rec.start_recording() {
                            rec.status = Some(e.clone());
                            actions.push(HomeAction::Toast {
                                text: e,
                                is_error: true,
                            });
                        }
                    }
                });
            });
            if let Some(st) = &rec.status {
                ui.add_space(4.0);
                ui.label(RichText::new(st).size(11.0).color(pal.danger));
            }
        });

    ui.add_space(10.0);
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(format!(
                "{} ({})",
                t(lang, "Rekaman Tersimpan", "Saved Recordings"),
                rec.recordings.len()
            ))
            .size(12.0)
            .strong()
            .color(pal.text_secondary),
        );
        if ui.small_button("↻").clicked() {
            rec.refresh_list();
        }
    });
    ui.add_space(4.0);
    if rec.recordings.is_empty() {
        ui.label(
            RichText::new(t(
                lang,
                "Belum ada rekaman. Klik 'Rekam' untuk membuat memo suara.",
                "No recordings yet. Click 'Record' to create a voice memo.",
            ))
            .size(12.0)
            .color(pal.text_muted),
        );
    } else {
        let mut delete_path: Option<PathBuf> = None;
        ScrollArea::vertical()
            .id_salt("home_recordings_scroll")
            .max_height(155.0)
            .show(ui, |ui| {
                for item in &rec.recordings {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(&item.name)
                                .size(11.8)
                                .color(pal.text_primary),
                        );
                        ui.label(
                            RichText::new(format!("{} KB", item.size_kb))
                                .size(10.5)
                                .color(pal.text_muted),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui
                                .small_button(RichText::new("×").color(pal.danger))
                                .clicked()
                            {
                                delete_path = Some(item.path.clone());
                            }
                            if ui
                                .small_button(
                                    RichText::new(t(lang, "Transkrip", "Transcribe"))
                                        .color(pal.accent),
                                )
                                .clicked()
                            {
                                actions.push(HomeAction::TranscribeRecording {
                                    path: item.path.clone(),
                                });
                            }
                            if ui.small_button(t(lang, "Putar", "Play")).clicked() {
                                if let Err(e) = ubuntu::open_path_in_os(&item.path) {
                                    actions.push(HomeAction::Toast {
                                        text: e,
                                        is_error: true,
                                    });
                                }
                            }
                        });
                    });
                }
            });
        if let Some(p) = delete_path {
            let _ = fs::remove_file(p);
            rec.refresh_list();
        }
    }
}

fn render_agenda_time_picker(
    ui: &mut egui::Ui,
    pal: &Palette,
    lang: Lang,
    time_str: &mut String,
) {
    let popup_id = ui.make_persistent_id("agenda_time_picker_popup");
    let display = if time_str.trim().is_empty() {
        t(lang, "🕒 Semua jam", "🕒 All day").to_string()
    } else {
        format!("🕒 {}", time_str.trim())
    };
    let btn_resp = ui
        .add(
            egui::Button::new(
                RichText::new(&display)
                    .size(11.5)
                    .color(if time_str.trim().is_empty() {
                        pal.text_secondary
                    } else {
                        pal.text_primary
                    }),
            )
            .fill(pal.bg_card)
            .stroke(Stroke::new(1.0_f32, pal.border))
            .corner_radius(CornerRadius::same(7))
            .min_size(Vec2::new(96.0, 26.0)),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(t(lang, "Pilih jam agenda", "Select agenda time"));

    if btn_resp.clicked() {
        ui.memory_mut(|m| m.toggle_popup(popup_id));
    }

    egui::popup_above_or_below_widget(
        ui,
        popup_id,
        &btn_resp,
        egui::AboveOrBelow::Below,
        egui::PopupCloseBehavior::CloseOnClickOutside,
        |ui| {
            ui.set_min_width(176.0);
            ui.set_max_width(176.0);
            // All-day option
            let all_day_sel = time_str.trim().is_empty();
            if ui
                .add(
                    egui::Button::new(
                        RichText::new(t(lang, "Sepanjang hari", "All day"))
                            .size(11.8)
                            .color(if all_day_sel {
                                Color32::WHITE
                            } else {
                                pal.text_primary
                            }),
                    )
                    .fill(if all_day_sel {
                        pal.accent
                    } else {
                        pal.bg_input
                    })
                    .corner_radius(CornerRadius::same(6))
                    .min_size(Vec2::new(166.0, 24.0)),
                )
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
            {
                time_str.clear();
                ui.memory_mut(|m| m.close_popup());
            }
            ui.add_space(4.0);
            ScrollArea::vertical()
                .id_salt("agenda_time_slots_scroll")
                .max_height(190.0)
                .show(ui, |ui| {
                    // Clean 2-column grid of 30-minute time slots (06:00..23:30, then 00:00..05:30)
                    let mut slots: Vec<String> = Vec::with_capacity(48);
                    for h in (6..24).chain(0..6) {
                        slots.push(format!("{h:02}:00"));
                        slots.push(format!("{h:02}:30"));
                    }
                    for pair in slots.chunks(2) {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 5.0;
                            for slot in pair {
                                let sel = time_str.trim() == slot;
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new(slot)
                                                .size(11.5)
                                                .monospace()
                                                .color(if sel {
                                                    Color32::WHITE
                                                } else {
                                                    pal.text_primary
                                                }),
                                        )
                                        .fill(if sel { pal.accent } else { pal.bg_input })
                                        .corner_radius(CornerRadius::same(6))
                                        .min_size(Vec2::new(72.0, 24.0)),
                                    )
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .clicked()
                                {
                                    *time_str = slot.clone();
                                    ui.memory_mut(|m| m.close_popup());
                                }
                            }
                        });
                    }
                });
        },
    );
}

fn render_app_launcher_tool(
    ui: &mut egui::Ui,
    pal: &Palette,
    state: &mut HomeDashboardState,
    shortcuts: &mut Vec<AppShortcut>,
    lang: Lang,
    accent: Color32,
    actions: &mut Vec<HomeAction>,
) {
    let mut remove_id: Option<String> = None;
    let avail_w = ui.available_width();
    let cols = 3usize;
    let gap = 8.0_f32;
    let card_w = ((avail_w - gap * (cols as f32 - 1.0)) / cols as f32).floor().max(118.0);
    let card_h = 40.0_f32;

    // Strict 3-column grid so cards wrap cleanly inside `win_w` (never stretching the dialog!)
    // and every card uses a true pointing-hand cursor (never a text I-beam cursor!).
    for chunk in shortcuts.chunks(cols) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for sc in chunk {
                let col = parse_hex(&sc.color);
                let (rect, resp) =
                    ui.allocate_exact_size(Vec2::new(card_w, card_h), Sense::click());
                let x_rect = Rect::from_center_size(
                    Pos2::new(rect.right() - 14.0, rect.center().y),
                    Vec2::splat(18.0),
                );
                let pointer_pos = ui.input(|i| i.pointer.hover_pos());
                let over_x = pointer_pos.map(|p| x_rect.contains(p)).unwrap_or(false);

                let bg = if resp.hovered() && !over_x {
                    pal.bg_card_hover
                } else {
                    pal.bg_input
                };
                let stroke = if resp.hovered() && !over_x {
                    Stroke::new(1.0_f32, col.linear_multiply(0.75))
                } else {
                    Stroke::new(1.0_f32, pal.border)
                };
                ui.painter().rect_filled(rect, CornerRadius::same(10), bg);
                ui.painter().rect_stroke(
                    rect,
                    CornerRadius::same(10),
                    stroke,
                    egui::StrokeKind::Inside,
                );

                // Colored icon badge on left
                let br = Rect::from_center_size(
                    Pos2::new(rect.left() + 20.0, rect.center().y),
                    Vec2::splat(24.0),
                );
                ui.painter().rect_filled(
                    br,
                    CornerRadius::same(7),
                    Color32::from_rgba_unmultiplied(
                        col.r(),
                        col.g(),
                        col.b(),
                        if pal.dark { 52 } else { 40 },
                    ),
                );
                let initial = sc
                    .name
                    .chars()
                    .next()
                    .unwrap_or('A')
                    .to_uppercase()
                    .to_string();
                ui.painter().text(
                    br.center(),
                    Align2::CENTER_CENTER,
                    &initial,
                    FontId::proportional(12.5),
                    col,
                );

                // Shortcut name
                let short_name = truncate_str(&sc.name, 12);
                ui.painter().text(
                    Pos2::new(br.right() + 8.0, rect.center().y),
                    Align2::LEFT_CENTER,
                    &short_name,
                    FontId::proportional(12.2),
                    pal.text_primary,
                );

                // Delete × button on right of card
                if over_x {
                    ui.painter()
                        .rect_filled(x_rect, CornerRadius::same(5), pal.danger_soft);
                }
                ui.painter().text(
                    x_rect.center(),
                    Align2::CENTER_CENTER,
                    "×",
                    FontId::proportional(12.0),
                    if over_x { pal.danger } else { pal.text_muted },
                );

                let tip = if over_x {
                    t(lang, "Hapus shortcut", "Remove shortcut").to_string()
                } else {
                    format!("{} → {}", sc.name, sc.command)
                };
                let clicked = resp
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(tip)
                    .clicked();
                if clicked {
                    if over_x {
                        remove_id = Some(sc.id.clone());
                    } else {
                        match ubuntu::launch_external_target(&sc.command) {
                            Ok(()) => actions.push(HomeAction::Toast {
                                text: format!("{} {}", t(lang, "Membuka", "Launching"), sc.name),
                                is_error: false,
                            }),
                            Err(e) => actions.push(HomeAction::Toast {
                                text: e,
                                is_error: true,
                            }),
                        }
                    }
                }
            }
        });
        ui.add_space(gap);
    }

    if ui
        .add(
            egui::Button::new(
                RichText::new(t(lang, "+ Tambah Shortcut", "+ Add Shortcut"))
                    .size(12.0)
                    .strong()
                    .color(accent),
            )
            .fill(pal.accent_soft)
            .stroke(Stroke::new(1.0_f32, accent.linear_multiply(0.5)))
            .corner_radius(CornerRadius::same(10))
            .min_size(Vec2::new(136.0, 34.0)),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
    {
        state.adding_shortcut = !state.adding_shortcut;
    }

    if let Some(rid) = remove_id {
        shortcuts.retain(|s| s.id != rid);
        actions.push(HomeAction::StoreDirty);
    }

    if state.adding_shortcut {
        ui.add_space(10.0);
        Frame::new()
            .fill(pal.bg_input)
            .stroke(Stroke::new(1.0_f32, pal.border))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::symmetric(12, 8))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.add(
                        TextEdit::singleline(&mut state.new_sc_name)
                            .hint_text(t(lang, "Nama (mis. Spotify)", "Name (e.g. Spotify)"))
                            .desired_width(145.0),
                    );
                    ui.add(
                        TextEdit::singleline(&mut state.new_sc_cmd)
                            .hint_text(t(
                                lang,
                                "Perintah atau URL (mis. https://... / code)",
                                "Command or URL (e.g. https://... / code)",
                            ))
                            .desired_width(240.0),
                    );
                    for (_, hex) in SWATCH_COLORS.iter().take(6) {
                        let c = parse_hex(hex);
                        let sel = state.new_sc_color == *hex;
                        let (r, resp) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::click());
                        ui.painter().circle_filled(r.center(), 7.0, c);
                        if sel {
                            ui.painter().circle_stroke(
                                r.center(),
                                8.5,
                                Stroke::new(1.5_f32, pal.text_primary),
                            );
                        }
                        if resp.clicked() {
                            state.new_sc_color = (*hex).to_string();
                        }
                    }
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new(t(lang, "Simpan", "Save"))
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(accent)
                            .corner_radius(CornerRadius::same(7)),
                        )
                        .clicked()
                    {
                        let name = state.new_sc_name.trim().to_string();
                        let cmd = state.new_sc_cmd.trim().to_string();
                        if !name.is_empty() && !cmd.is_empty() {
                            shortcuts.push(AppShortcut {
                                id: model::new_id(),
                                name,
                                command: cmd,
                                color: state.new_sc_color.clone(),
                            });
                            state.new_sc_name.clear();
                            state.new_sc_cmd.clear();
                            state.adding_shortcut = false;
                            actions.push(HomeAction::StoreDirty);
                        }
                    }
                });
            });
    }
}

// ============================================================================
// 3. MIDDLE ROW CARDS
// ============================================================================

#[allow(clippy::too_many_arguments)]
fn render_quick_tools_card(
    ui: &mut egui::Ui,
    pal: &Palette,
    state: &mut HomeDashboardState,
    pomodoro: &PomodoroState,
    alarms: &[AlarmItem],
    agenda_today: usize,
    lang: Lang,
    card_w: f32,
    card_h: f32,
) {
    bento_card_frame(pal).show(ui, |ui| {
        ui.set_min_size(Vec2::new(card_w - 28.0, card_h - 24.0));
        ui.set_max_size(Vec2::new(card_w - 28.0, card_h - 24.0));

        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Quick Tools")
                    .size(14.5)
                    .strong()
                    .color(pal.text_primary),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new(t(lang, "Klik untuk buka", "Click to open"))
                        .size(11.0)
                        .color(pal.text_muted),
                );
            });
        });

        ui.add_space(10.0);

        let next_alarm_badge = alarms
            .iter()
            .filter(|a| a.enabled)
            .map(|a| a.time.clone())
            .min();

        let tools: [(ActiveTool, &str, Color32, Option<String>); 8] = [
            (
                ActiveTool::Stopwatch,
                "Stopwatch",
                Color32::from_rgb(56, 189, 248),
                if state.stopwatch.running {
                    let s = state.stopwatch.elapsed().as_secs();
                    Some(format!("{:02}:{:02}", s / 60, s % 60))
                } else {
                    None
                },
            ),
            (
                ActiveTool::Timer,
                "Timer",
                Color32::from_rgb(251, 146, 60),
                if state.timer.running {
                    Some(format!(
                        "{:02}:{:02}",
                        state.timer.remaining_secs / 60,
                        state.timer.remaining_secs % 60
                    ))
                } else {
                    None
                },
            ),
            (
                ActiveTool::Alarm,
                "Alarm",
                Color32::from_rgb(245, 158, 11),
                next_alarm_badge,
            ),
            (
                ActiveTool::Calculator,
                t(lang, "Kalkulator", "Calculator"),
                Color32::from_rgb(129, 140, 248),
                None,
            ),
            (
                ActiveTool::Pomodoro,
                "Pomodoro",
                Color32::from_rgb(251, 113, 133),
                if pomodoro.running {
                    Some(format!(
                        "{:02}:{:02}",
                        pomodoro.remaining_secs / 60,
                        pomodoro.remaining_secs % 60
                    ))
                } else {
                    None
                },
            ),
            (
                ActiveTool::SoundRecord,
                "Recorder",
                Color32::from_rgb(45, 212, 191),
                if state.recorder.recording {
                    let s = state.recorder.elapsed_secs();
                    Some(format!("REC {:02}:{:02}", s / 60, s % 60))
                } else {
                    None
                },
            ),
            (
                ActiveTool::AppLauncher,
                "Launcher",
                Color32::from_rgb(167, 139, 250),
                None,
            ),
            (
                ActiveTool::Agenda,
                "Agenda",
                Color32::from_rgb(14, 165, 233),
                if agenda_today > 0 {
                    Some(format!("{agenda_today} {}", t(lang, "hari ini", "today")))
                } else {
                    None
                },
            ),
        ];

        let tile_gap = 7.0;
        let inner_w = card_w - 28.0;
        let tile_w = ((inner_w - tile_gap * 3.0) / 4.0).max(58.0);
        let tile_h = 94.0;

        for row in 0..2 {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = tile_gap;
                for col in 0..4 {
                    let (tool, label, color, live_badge) = &tools[row * 4 + col];
                    let active = state.active_tool == Some(*tool);
                    let (rect, resp) =
                        ui.allocate_exact_size(Vec2::new(tile_w, tile_h), Sense::click());

                    let bg = if active {
                        Color32::from_rgba_unmultiplied(
                            color.r(),
                            color.g(),
                            color.b(),
                            if pal.dark { 38 } else { 28 },
                        )
                    } else if resp.hovered() {
                        pal.bg_card_hover
                    } else {
                        pal.bg_input
                    };
                    let stroke = if active {
                        Stroke::new(1.5_f32, *color)
                    } else if resp.hovered() {
                        Stroke::new(1.0_f32, pal.border_strong)
                    } else {
                        Stroke::new(1.0_f32, pal.border)
                    };
                    ui.painter().rect_filled(rect, CornerRadius::same(12), bg);
                    ui.painter().rect_stroke(
                        rect,
                        CornerRadius::same(12),
                        stroke,
                        egui::StrokeKind::Inside,
                    );

                    // Crisp minimalist Nano Banana squircle app icon!
                    let icon_bg_r = Rect::from_center_size(
                        Pos2::new(rect.center().x, rect.top() + 34.0),
                        Vec2::splat(40.0),
                    );
                    paint_tool_icon_or_tex(
                        ui.ctx(),
                        ui.painter(),
                        icon_bg_r,
                        *tool,
                        *color,
                        active,
                        &mut state.tool_icons,
                    );

                    // Label
                    ui.painter().text(
                        Pos2::new(rect.center().x, rect.bottom() - 21.0),
                        Align2::CENTER_CENTER,
                        *label,
                        FontId::proportional(10.8),
                        pal.text_primary,
                    );

                    // Optional live running badge
                    if let Some(badge) = live_badge {
                        ui.painter().text(
                            Pos2::new(rect.center().x, rect.bottom() - 8.0),
                            Align2::CENTER_CENTER,
                            badge,
                            FontId::monospace(9.2),
                            *color,
                        );
                    }

                    if resp
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                    {
                        if *tool == ActiveTool::Agenda {
                            state.selected_cal_date = Local::now().date_naive();
                        }
                        state.active_tool = if active { None } else { Some(*tool) };
                    }
                }
            });
            if row == 0 {
                ui.add_space(tile_gap);
            }
        }
    });
}

fn render_focus_pomodoro_card(
    ui: &mut egui::Ui,
    pal: &Palette,
    pomodoro: &mut PomodoroState,
    lang: Lang,
    card_w: f32,
    card_h: f32,
) {
    bento_card_frame(pal).show(ui, |ui| {
        ui.set_min_size(Vec2::new(card_w - 28.0, card_h - 24.0));
        ui.set_max_size(Vec2::new(card_w - 28.0, card_h - 24.0));

        let ring_color = if pomodoro.is_break {
            pal.emerald
        } else {
            pal.accent
        };

        // Header
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(t(lang, "Focus (Pomodoro)", "Focus (Pomodoro)"))
                    .size(14.5)
                    .strong()
                    .color(pal.text_primary),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new(format!(
                        "{} {}",
                        pomodoro.completed_focus,
                        t(lang, "sesi", "done")
                    ))
                    .size(11.5)
                    .color(ring_color),
                );
            });
        });

        ui.add_space(6.0);

        // Circular Progress Ring centered
        let avail_inner_w = card_w - 28.0;
        let ring_size = 148.0;
        let (ring_area, ring_resp) = ui.allocate_exact_size(
            Vec2::new(avail_inner_w, ring_size),
            Sense::click(),
        );
        let center = ring_area.center();
        let radius = 64.0;

        // Track circle
        ui.painter().circle_stroke(
            center,
            radius,
            Stroke::new(8.5_f32, pal.bg_input),
        );
        ui.painter().circle_stroke(
            center,
            radius,
            Stroke::new(1.0_f32, pal.border),
        );

        // Active progress arc (remaining fraction)
        let remaining_frac = (1.0 - pomodoro.progress()).clamp(0.0, 1.0);
        paint_progress_arc(ui.painter(), center, radius, remaining_frac, ring_color, 8.5);

        // Center countdown readout
        let mins = pomodoro.remaining_secs / 60;
        let secs = pomodoro.remaining_secs % 60;
        ui.painter().text(
            Pos2::new(center.x, center.y - 12.0),
            Align2::CENTER_CENTER,
            format!("{mins:02}:{secs:02}"),
            FontId::monospace(25.0),
            pal.text_primary,
        );

        // Play/Pause pill inside ring
        let play_r = Rect::from_center_size(Pos2::new(center.x, center.y + 20.0), Vec2::new(66.0, 24.0));
        let play_fill = if ring_resp.hovered() {
            ring_color
        } else {
            ring_color.linear_multiply(if pal.dark { 0.85 } else { 0.92 })
        };
        ui.painter()
            .rect_filled(play_r, CornerRadius::same(12), play_fill);
        ui.painter().text(
            play_r.center(),
            Align2::CENTER_CENTER,
            if pomodoro.running {
                t(lang, "⏸ Jeda", "⏸ Pause")
            } else {
                t(lang, "▶ Mulai", "▶ Start")
            },
            FontId::proportional(11.5),
            Color32::WHITE,
        );
        if ring_resp.clicked() {
            if pomodoro.remaining_secs == 0 {
                pomodoro.set_preset(25, false);
            }
            pomodoro.running = !pomodoro.running;
            pomodoro.last_tick = Instant::now();
        }

        ui.add_space(10.0);

        // 3 Preset pills centered at bottom
        ui.horizontal(|ui| {
            let p_gap = 6.0;
            let btn_w = ((avail_inner_w - p_gap * 2.0) / 3.0).max(58.0);
            ui.spacing_mut().item_spacing.x = p_gap;
            for (lbl, mins_p, is_brk) in [
                ("Focus 25m", 25u32, false),
                ("Break 5m", 5u32, true),
                ("Long 15m", 15u32, true),
            ] {
                let selected = pomodoro.total_secs == mins_p * 60 && pomodoro.is_break == is_brk;
                let fill = if selected {
                    pal.accent_soft
                } else {
                    pal.bg_input
                };
                let stroke = if selected {
                    Stroke::new(1.0_f32, ring_color)
                } else {
                    Stroke::new(1.0_f32, pal.border)
                };
                if ui
                    .add(
                        egui::Button::new(
                            RichText::new(lbl)
                                .size(11.2)
                                .color(if selected { ring_color } else { pal.text_secondary }),
                        )
                        .fill(fill)
                        .stroke(stroke)
                        .corner_radius(CornerRadius::same(8))
                        .min_size(Vec2::new(btn_w, 28.0)),
                    )
                    .clicked()
                {
                    pomodoro.set_preset(mins_p, is_brk);
                }
            }
        });
    });
}

fn render_today_notes_card(
    ui: &mut egui::Ui,
    pal: &Palette,
    metrics: &DashboardMetrics,
    lang: Lang,
    card_w: f32,
    card_h: f32,
    actions: &mut Vec<HomeAction>,
) {
    bento_card_frame(pal).show(ui, |ui| {
        ui.set_min_size(Vec2::new(card_w - 28.0, card_h - 24.0));
        ui.set_max_size(Vec2::new(card_w - 28.0, card_h - 24.0));

        ui.horizontal(|ui| {
            ui.label(
                RichText::new(t(lang, "Catatan Hari Ini", "Today's Notes"))
                    .size(14.5)
                    .strong()
                    .color(pal.text_primary),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add(
                        egui::Button::new(
                            RichText::new(t(lang, "+ Catatan Baru", "+ New Note"))
                                .size(11.5)
                                .strong()
                                .color(Color32::WHITE),
                        )
                        .fill(pal.accent)
                        .corner_radius(CornerRadius::same(8))
                        .min_size(Vec2::new(98.0, 26.0)),
                    )
                    .clicked()
                {
                    actions.push(HomeAction::NewNote);
                }
            });
        });

        ui.add_space(8.0);

        let list_h = card_h - 92.0;
        ScrollArea::vertical()
            .id_salt("home_today_notes_scroll")
            .max_height(list_h)
            .show(ui, |ui| {
                let items: Vec<&NoteSummary> = if !metrics.today_notes.is_empty() {
                    metrics.today_notes.iter().take(5).collect()
                } else {
                    // Fallback: show pinned notes when none created today
                    metrics
                        .recent_notes
                        .iter()
                        .filter(|n| n.pinned)
                        .take(4)
                        .collect()
                };

                if items.is_empty() {
                    ui.add_space(18.0);
                    ui.vertical_centered(|ui| {
                        ui.label(
                            RichText::new(t(
                                lang,
                                "Belum ada catatan hari ini",
                                "No notes created today yet",
                            ))
                            .size(12.5)
                            .color(pal.text_secondary),
                        );
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(t(
                                lang,
                                "Klik '+ Catatan Baru' untuk mulai menulis.",
                                "Click '+ New Note' to start writing.",
                            ))
                            .size(11.5)
                            .color(pal.text_muted),
                        );
                    });
                } else {
                    if metrics.today_notes.is_empty() {
                        ui.label(
                            RichText::new(t(lang, "Catatan Disematkan", "Pinned Notes"))
                                .size(11.0)
                                .color(pal.text_muted),
                        );
                        ui.add_space(4.0);
                    }
                    for note in items {
                        if clickable_note_row(ui, pal, note, card_w - 34.0) {
                            actions.push(HomeAction::OpenNote {
                                book_id: note.book_id.clone(),
                                section_id: note.section_id.clone(),
                                page_id: note.page_id.clone(),
                            });
                        }
                        ui.add_space(4.0);
                    }
                }
            });

        ui.with_layout(Layout::bottom_up(Align::RIGHT), |ui| {
            if ui
                .add(
                    egui::Label::new(
                        RichText::new(t(lang, "Lihat Semua →", "View All →"))
                            .size(12.0)
                            .strong()
                            .color(pal.accent),
                    )
                    .sense(Sense::click()),
                )
                .clicked()
            {
                actions.push(HomeAction::ViewAllNotes);
            }
        });
    });
}

// ============================================================================
// 4. BOTTOM ROW CARDS
// ============================================================================

fn render_activity_card(
    ui: &mut egui::Ui,
    pal: &Palette,
    metrics: &DashboardMetrics,
    lang: Lang,
    card_w: f32,
    card_h: f32,
    actions: &mut Vec<HomeAction>,
) {
    bento_card_frame(pal).show(ui, |ui| {
        ui.set_min_size(Vec2::new(card_w - 28.0, card_h - 24.0));
        ui.set_max_size(Vec2::new(card_w - 28.0, card_h - 24.0));

        ui.label(
            RichText::new(t(lang, "Aktivitas & Progres", "Activity & Progress"))
                .size(14.5)
                .strong()
                .color(pal.text_primary),
        );
        ui.add_space(12.0);

        let rows = [
            (
                t(lang, "Catatan dibuat (7 hari)", "Notes created (7 days)"),
                metrics.created_7d.to_string(),
                Color32::from_rgb(56, 189, 248),
                false,
            ),
            (
                t(lang, "Catatan diperbarui", "Notes updated (7 days)"),
                metrics.updated_7d.to_string(),
                Color32::from_rgb(52, 211, 153),
                false,
            ),
            (
                t(lang, "Tugas Timeline / Gantt", "Gantt / Timeline tasks"),
                metrics.gantt_tasks.to_string(),
                Color32::from_rgb(251, 191, 36),
                true,
            ),
        ];

        for (label, val, dot_col, clickable_gantt) in rows {
            let row_w = card_w - 30.0;
            let (r, resp) = ui.allocate_exact_size(Vec2::new(row_w, 34.0), Sense::click());
            let bg = if clickable_gantt && resp.hovered() {
                pal.bg_card_hover
            } else {
                pal.bg_input
            };
            ui.painter().rect_filled(r, CornerRadius::same(9), bg);
            ui.painter()
                .circle_filled(Pos2::new(r.left() + 14.0, r.center().y), 4.0, dot_col);
            ui.painter().text(
                Pos2::new(r.left() + 26.0, r.center().y),
                Align2::LEFT_CENTER,
                label,
                FontId::proportional(12.2),
                pal.text_secondary,
            );
            ui.painter().text(
                Pos2::new(r.right() - 12.0, r.center().y),
                Align2::RIGHT_CENTER,
                &val,
                FontId::proportional(13.5),
                pal.text_primary,
            );
            if clickable_gantt && resp.clicked() {
                actions.push(HomeAction::OpenGantt);
            }
            ui.add_space(6.0);
        }

        // Checklist completion bar
        ui.add_space(4.0);
        let pct = if metrics.checklist_total > 0 {
            metrics.checklist_done as f32 / metrics.checklist_total as f32
        } else {
            0.0
        };
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(t(lang, "Tugas ceklis selesai", "Checklist progress"))
                    .size(12.0)
                    .color(pal.text_secondary),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new(format!(
                        "{} / {} ({}%)",
                        metrics.checklist_done,
                        metrics.checklist_total,
                        (pct * 100.0).round() as u32
                    ))
                    .size(12.0)
                    .strong()
                    .color(pal.emerald),
                );
            });
        });
        ui.add_space(6.0);
        let (bar_r, _) = ui.allocate_exact_size(Vec2::new(card_w - 30.0, 8.0), Sense::hover());
        ui.painter()
            .rect_filled(bar_r, CornerRadius::same(4), pal.bg_input);
        if pct > 0.0 {
            let fw = (bar_r.width() * pct).max(8.0);
            let fr = Rect::from_min_size(bar_r.min, Vec2::new(fw, bar_r.height()));
            ui.painter()
                .rect_filled(fr, CornerRadius::same(4), pal.emerald);
        }
    });
}

fn render_recent_notes_card(
    ui: &mut egui::Ui,
    pal: &Palette,
    metrics: &DashboardMetrics,
    lang: Lang,
    card_w: f32,
    card_h: f32,
    actions: &mut Vec<HomeAction>,
) {
    bento_card_frame(pal).show(ui, |ui| {
        ui.set_min_size(Vec2::new(card_w - 28.0, card_h - 24.0));
        ui.set_max_size(Vec2::new(card_w - 28.0, card_h - 24.0));

        ui.horizontal(|ui| {
            ui.label(
                RichText::new(t(lang, "Catatan Terakhir", "Recent Notes"))
                    .size(14.5)
                    .strong()
                    .color(pal.text_primary),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add(
                        egui::Label::new(
                            RichText::new(t(lang, "Lihat Semua →", "View All →"))
                                .size(11.8)
                                .strong()
                                .color(pal.accent),
                        )
                        .sense(Sense::click()),
                    )
                    .clicked()
                {
                    actions.push(HomeAction::ViewAllNotes);
                }
            });
        });

        ui.add_space(8.0);

        ScrollArea::vertical()
            .id_salt("home_recent_notes_scroll")
            .max_height(card_h - 68.0)
            .show(ui, |ui| {
                if metrics.recent_notes.is_empty() {
                    ui.label(
                        RichText::new(t(lang, "Belum ada catatan.", "No notes yet."))
                            .size(12.0)
                            .color(pal.text_muted),
                    );
                } else {
                    for note in metrics.recent_notes.iter().take(5) {
                        if clickable_note_row(ui, pal, note, card_w - 34.0) {
                            actions.push(HomeAction::OpenNote {
                                book_id: note.book_id.clone(),
                                section_id: note.section_id.clone(),
                                page_id: note.page_id.clone(),
                            });
                        }
                        ui.add_space(4.0);
                    }
                }
            });
    });
}

#[allow(clippy::too_many_arguments)]
fn render_calendar_card(
    ui: &mut egui::Ui,
    pal: &Palette,
    metrics: &DashboardMetrics,
    agendas: &[CalendarAgenda],
    state: &mut HomeDashboardState,
    today: NaiveDate,
    lang: Lang,
    card_w: f32,
    card_h: f32,
) {
    bento_card_frame(pal).show(ui, |ui| {
        ui.set_min_size(Vec2::new(card_w - 28.0, card_h - 24.0));
        ui.set_max_size(Vec2::new(card_w - 28.0, card_h - 24.0));

        // Month Header + + Agenda + < > navigation
        ui.horizontal(|ui| {
            let month_title = format!(
                "{} {}",
                month_name(state.cal_month, lang),
                state.cal_year
            );
            ui.label(
                RichText::new(month_title)
                    .size(14.0)
                    .strong()
                    .color(pal.text_primary),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add(
                        egui::Button::new("›")
                            .fill(pal.bg_input)
                            .corner_radius(CornerRadius::same(6))
                            .min_size(Vec2::new(22.0, 22.0)),
                    )
                    .clicked()
                {
                    if state.cal_month == 12 {
                        state.cal_month = 1;
                        state.cal_year += 1;
                    } else {
                        state.cal_month += 1;
                    }
                }
                if ui
                    .add(
                        egui::Button::new("‹")
                            .fill(pal.bg_input)
                            .corner_radius(CornerRadius::same(6))
                            .min_size(Vec2::new(22.0, 22.0)),
                    )
                    .clicked()
                {
                    if state.cal_month == 1 {
                        state.cal_month = 12;
                        state.cal_year -= 1;
                    } else {
                        state.cal_month -= 1;
                    }
                }
                if ui
                    .add(
                        egui::Button::new(
                            RichText::new(t(lang, "+ Agenda", "+ Agenda"))
                                .size(10.8)
                                .strong()
                                .color(Color32::WHITE),
                        )
                        .fill(pal.accent)
                        .corner_radius(CornerRadius::same(6))
                        .min_size(Vec2::new(62.0, 22.0)),
                    )
                    .on_hover_text(t(
                        lang,
                        "Tambah atau kelola agenda kalender (bisa juga klik tanggal)",
                        "Add or manage calendar agendas (or click any date)",
                    ))
                    .clicked()
                {
                    state.active_tool = Some(ActiveTool::Agenda);
                }
            });
        });

        ui.add_space(6.0);

        let inner_w = card_w - 30.0;
        let cell_w = (inner_w / 7.0).floor();
        let cell_h = 28.0;

        // Weekday headers
        let weekdays = match lang {
            Lang::Id => ["Sen", "Sel", "Rab", "Kam", "Jum", "Sab", "Min"],
            Lang::En => ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"],
        };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            for wd in weekdays {
                let (r, _) = ui.allocate_exact_size(Vec2::new(cell_w, 20.0), Sense::hover());
                ui.painter().text(
                    r.center(),
                    Align2::CENTER_CENTER,
                    wd,
                    FontId::proportional(11.0),
                    pal.text_muted,
                );
            }
        });

        ui.add_space(2.0);

        let grid = build_calendar_grid(state.cal_year, state.cal_month);
        for week in grid.chunks(7) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                for cell in week {
                    let (r, resp) =
                        ui.allocate_exact_size(Vec2::new(cell_w, cell_h), Sense::click());
                    if let Some(date) = *cell {
                        let is_today = date == today;
                        let is_sel = date == state.selected_cal_date
                            && state.active_tool == Some(ActiveTool::Agenda);
                        let mark = metrics.calendar_marks.get(&date).copied();

                        let pill = Rect::from_center_size(r.center(), Vec2::new(26.0, 24.0));
                        if is_today {
                            ui.painter()
                                .rect_filled(pill, CornerRadius::same(8), pal.accent);
                        } else if is_sel {
                            ui.painter()
                                .rect_filled(pill, CornerRadius::same(8), pal.accent_soft);
                            ui.painter().rect_stroke(
                                pill,
                                CornerRadius::same(8),
                                Stroke::new(1.0_f32, pal.accent),
                                egui::StrokeKind::Inside,
                            );
                        } else if resp.hovered() {
                            ui.painter()
                                .rect_filled(pill, CornerRadius::same(8), pal.bg_card_hover);
                        }

                        let txt_col = if is_today {
                            Color32::WHITE
                        } else {
                            pal.text_primary
                        };
                        ui.painter().text(
                            Pos2::new(
                                r.center().x,
                                r.center().y - if mark.is_some() { 2.0 } else { 0.0 },
                            ),
                            Align2::CENTER_CENTER,
                            date.day().to_string(),
                            FontId::proportional(11.8),
                            txt_col,
                        );

                        if let Some((cnt, has_rem, has_agenda)) = mark {
                            let dot_c = if is_today {
                                Color32::WHITE
                            } else if has_agenda {
                                Color32::from_rgb(56, 189, 248)
                            } else if has_rem {
                                pal.amber
                            } else {
                                pal.emerald
                            };
                            ui.painter().circle_filled(
                                Pos2::new(r.center().x, r.bottom() - 4.0),
                                2.4,
                                dot_c,
                            );

                            let iso = date.format("%Y-%m-%d").to_string();
                            let ag_titles: Vec<&str> = agendas
                                .iter()
                                .filter(|a| a.date == iso)
                                .take(3)
                                .map(|a| a.title.as_str())
                                .collect();
                            let tip = if ag_titles.is_empty() {
                                format!(
                                    "{}: {} {} ({})",
                                    date.format("%d %b %Y"),
                                    cnt,
                                    t(lang, "catatan/jadwal", "notes/events"),
                                    t(lang, "klik untuk tambah agenda", "click to add agenda")
                                )
                            } else {
                                format!(
                                    "{}\n• {}",
                                    date.format("%d %b %Y"),
                                    ag_titles.join("\n• ")
                                )
                            };
                            if resp.on_hover_text(tip).clicked() {
                                state.selected_cal_date = date;
                                state.active_tool = Some(ActiveTool::Agenda);
                            }
                        } else if resp
                            .on_hover_text(format!(
                                "{} — {}",
                                date.format("%d %b %Y"),
                                t(lang, "Klik untuk tambah agenda", "Click to add agenda")
                            ))
                            .clicked()
                        {
                            state.selected_cal_date = date;
                            state.active_tool = Some(ActiveTool::Agenda);
                        }
                    }
                }
            });
        }
    });
}

// ============================================================================
// SHARED UI HELPERS & VECTOR ICONS
// ============================================================================

fn bento_card_frame(pal: &Palette) -> Frame {
    Frame::new()
        .fill(pal.bg_card)
        .stroke(Stroke::new(1.0_f32, pal.border))
        .corner_radius(CornerRadius::same(14))
        .inner_margin(Margin::symmetric(14, 12))
}

fn clickable_note_row(ui: &mut egui::Ui, pal: &Palette, note: &NoteSummary, width: f32) -> bool {
    let (r, resp) = ui.allocate_exact_size(Vec2::new(width, 40.0), Sense::click());
    let bg = if resp.hovered() {
        pal.bg_card_hover
    } else {
        pal.bg_input
    };
    ui.painter().rect_filled(r, CornerRadius::same(9), bg);

    let sec_col = parse_hex(&note.section_color);
    ui.painter()
        .rect_filled(
            Rect::from_min_size(Pos2::new(r.left() + 6.0, r.top() + 8.0), Vec2::new(3.0, 24.0)),
            CornerRadius::same(2),
            sec_col,
        );

    let title_disp = if note.locked {
        format!("🔒 {}", truncate_str(&note.title, 25))
    } else {
        truncate_str(&note.title, 28)
    };
    ui.painter().text(
        Pos2::new(r.left() + 16.0, r.top() + 7.0),
        Align2::LEFT_TOP,
        &title_disp,
        FontId::proportional(12.2),
        pal.text_primary,
    );

    let sub = if note.snippet.is_empty() {
        format!("{} · {}", note.book_name, note.section_name)
    } else {
        truncate_str(&note.snippet, 34)
    };
    ui.painter().text(
        Pos2::new(r.left() + 16.0, r.bottom() - 7.0),
        Align2::LEFT_BOTTOM,
        &sub,
        FontId::proportional(10.5),
        pal.text_muted,
    );

    let short_date = note.stamp.get(5..10).unwrap_or(&note.stamp);
    ui.painter().text(
        Pos2::new(r.right() - 10.0, r.top() + 8.0),
        Align2::RIGHT_TOP,
        short_date,
        FontId::proportional(10.2),
        pal.text_muted,
    );

    resp.clicked()
}

fn paint_progress_arc(
    painter: &egui::Painter,
    center: Pos2,
    radius: f32,
    fraction: f32,
    color: Color32,
    width: f32,
) {
    let frac = fraction.clamp(0.0, 1.0);
    if frac <= 0.001 {
        return;
    }
    let segments = ((frac * 64.0).ceil() as usize).max(2);
    let start_ang = -std::f32::consts::FRAC_PI_2;
    let sweep = frac * std::f32::consts::TAU;
    let mut pts = Vec::with_capacity(segments + 1);
    for i in 0..=segments {
        let a = start_ang + sweep * (i as f32 / segments as f32);
        pts.push(Pos2::new(center.x + radius * a.cos(), center.y + radius * a.sin()));
    }
    painter.add(egui::Shape::line(pts, Stroke::new(width, color)));
}

fn draw_tool_icon(painter: &egui::Painter, rect: Rect, tool: ActiveTool, color: Color32) {
    let c = rect.center();
    let r = rect.width().min(rect.height()) * 0.44;
    let st = Stroke::new(1.7_f32, color);

    match tool {
        ActiveTool::Stopwatch => {
            painter.circle_stroke(Pos2::new(c.x, c.y + 1.5), r * 0.88, st);
            painter.line_segment([Pos2::new(c.x - 3.0, rect.top()), Pos2::new(c.x + 3.0, rect.top())], st);
            painter.line_segment([Pos2::new(c.x, c.y + 1.5), Pos2::new(c.x + r * 0.45, c.y - r * 0.35)], st);
        }
        ActiveTool::Timer => {
            // Hourglass icon
            let top_l = Pos2::new(rect.left() + 3.0, rect.top() + 1.5);
            let top_r = Pos2::new(rect.right() - 3.0, rect.top() + 1.5);
            let bot_l = Pos2::new(rect.left() + 3.0, rect.bottom() - 1.5);
            let bot_r = Pos2::new(rect.right() - 3.0, rect.bottom() - 1.5);
            painter.line_segment([top_l, top_r], st);
            painter.line_segment([bot_l, bot_r], st);
            painter.line_segment([top_l, bot_r], st);
            painter.line_segment([top_r, bot_l], st);
        }
        ActiveTool::Alarm => {
            // Classic alarm clock with twin top bells & hands
            let face_c = Pos2::new(c.x, c.y + 1.5);
            painter.circle_stroke(face_c, r * 0.80, st);
            painter.line_segment(
                [Pos2::new(rect.left() + 1.5, rect.top() + 3.0), Pos2::new(rect.left() + 5.5, rect.top() + 0.5)],
                st,
            );
            painter.line_segment(
                [Pos2::new(rect.right() - 1.5, rect.top() + 3.0), Pos2::new(rect.right() - 5.5, rect.top() + 0.5)],
                st,
            );
            painter.line_segment([face_c, Pos2::new(face_c.x, face_c.y - r * 0.45)], st);
            painter.line_segment([face_c, Pos2::new(face_c.x + r * 0.38, face_c.y + 1.0)], st);
        }
        ActiveTool::Agenda => {
            // Calendar with header bar & checkmark/dots
            let box_r = rect.shrink(1.2);
            painter.rect_stroke(box_r, CornerRadius::same(3), st, egui::StrokeKind::Inside);
            painter.line_segment(
                [Pos2::new(box_r.left() + 1.0, box_r.top() + 5.5), Pos2::new(box_r.right() - 1.0, box_r.top() + 5.5)],
                st,
            );
            painter.line_segment(
                [Pos2::new(box_r.left() + 4.0, rect.top() - 0.5), Pos2::new(box_r.left() + 4.0, box_r.top() + 2.5)],
                st,
            );
            painter.line_segment(
                [Pos2::new(box_r.right() - 4.0, rect.top() - 0.5), Pos2::new(box_r.right() - 4.0, box_r.top() + 2.5)],
                st,
            );
            painter.line_segment(
                [Pos2::new(box_r.left() + 4.0, box_r.bottom() - 5.0), Pos2::new(box_r.right() - 4.0, box_r.bottom() - 5.0)],
                st,
            );
        }
        ActiveTool::Calculator => {
            let box_r = rect.shrink(1.5);
            painter.rect_stroke(box_r, CornerRadius::same(3), st, egui::StrokeKind::Inside);
            let disp = Rect::from_min_max(
                Pos2::new(box_r.left() + 3.0, box_r.top() + 3.0),
                Pos2::new(box_r.right() - 3.0, box_r.top() + 7.5),
            );
            painter.rect_filled(disp, CornerRadius::same(1), color);
            for gy in [0.58, 0.80] {
                for gx in [0.28, 0.50, 0.72] {
                    painter.circle_filled(
                        Pos2::new(box_r.left() + box_r.width() * gx, box_r.top() + box_r.height() * gy),
                        1.4,
                        color,
                    );
                }
            }
        }
        ActiveTool::Pomodoro => {
            painter.circle_stroke(Pos2::new(c.x, c.y + 1.5), r * 0.85, st);
            painter.line_segment(
                [Pos2::new(c.x, rect.top() + 1.0), Pos2::new(c.x + 3.5, rect.top() + 3.5)],
                st,
            );
            painter.circle_filled(Pos2::new(c.x, c.y + 1.5), 2.2, color);
        }
        ActiveTool::SoundRecord => {
            // Microphone capsule
            let cap = Rect::from_center_size(Pos2::new(c.x, c.y - 2.0), Vec2::new(7.5, 11.0));
            painter.rect_stroke(cap, CornerRadius::same(4), st, egui::StrokeKind::Inside);
            painter.line_segment(
                [Pos2::new(c.x, cap.bottom() + 2.5), Pos2::new(c.x, rect.bottom() - 1.0)],
                st,
            );
            painter.line_segment(
                [Pos2::new(c.x - 4.0, rect.bottom() - 1.0), Pos2::new(c.x + 4.0, rect.bottom() - 1.0)],
                st,
            );
        }
        ActiveTool::AppLauncher => {
            // 2x2 grid squares
            let sz = (rect.width() - 5.0) * 0.5;
            for (ix, iy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let qr = Rect::from_min_size(
                    Pos2::new(rect.left() + 1.0 + ix as f32 * (sz + 3.0), rect.top() + 1.0 + iy as f32 * (sz + 3.0)),
                    Vec2::splat(sz),
                );
                painter.rect_stroke(qr, CornerRadius::same(2), st, egui::StrokeKind::Inside);
            }
        }
    }
}

fn draw_weather_icon(painter: &egui::Painter, rect: Rect, kind: WeatherIcon) {
    let c = rect.center();
    let sun_c = Color32::from_rgb(253, 224, 71);
    let cloud_c = Color32::from_rgb(241, 245, 249);
    let rain_c = Color32::from_rgb(125, 211, 252);

    match kind {
        WeatherIcon::Clear => {
            painter.circle_filled(c, 7.5, sun_c);
            for i in 0..8 {
                let a = i as f32 * std::f32::consts::FRAC_PI_4;
                let p1 = Pos2::new(c.x + 10.0 * a.cos(), c.y + 10.0 * a.sin());
                let p2 = Pos2::new(c.x + 13.0 * a.cos(), c.y + 13.0 * a.sin());
                painter.line_segment([p1, p2], Stroke::new(1.8_f32, sun_c));
            }
        }
        WeatherIcon::PartlyCloudy => {
            let sc = Pos2::new(c.x - 4.0, c.y - 4.0);
            painter.circle_filled(sc, 6.0, sun_c);
            painter.circle_filled(Pos2::new(c.x + 1.0, c.y + 3.0), 6.5, cloud_c);
            painter.circle_filled(Pos2::new(c.x + 7.0, c.y + 4.5), 5.0, cloud_c);
            painter.circle_filled(Pos2::new(c.x - 4.5, c.y + 5.0), 4.8, cloud_c);
        }
        WeatherIcon::Cloudy => {
            painter.circle_filled(Pos2::new(c.x - 1.0, c.y + 1.0), 7.0, cloud_c);
            painter.circle_filled(Pos2::new(c.x + 6.5, c.y + 3.0), 5.5, cloud_c);
            painter.circle_filled(Pos2::new(c.x - 6.5, c.y + 3.5), 5.2, cloud_c);
        }
        WeatherIcon::Rain | WeatherIcon::Storm => {
            painter.circle_filled(Pos2::new(c.x - 1.0, c.y - 2.0), 6.8, cloud_c);
            painter.circle_filled(Pos2::new(c.x + 6.0, c.y), 5.2, cloud_c);
            painter.circle_filled(Pos2::new(c.x - 6.5, c.y + 0.5), 4.8, cloud_c);
            let drop_col = if kind == WeatherIcon::Storm { sun_c } else { rain_c };
            for dx in [-4.5, 0.5, 5.5] {
                painter.line_segment(
                    [Pos2::new(c.x + dx, c.y + 7.0), Pos2::new(c.x + dx - 1.5, c.y + 12.0)],
                    Stroke::new(1.8_f32, drop_col),
                );
            }
        }
    }
}

fn draw_pin_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let c = rect.center();
    painter.circle_stroke(Pos2::new(c.x, c.y - 1.5), 3.2, Stroke::new(1.4_f32, color));
    painter.line_segment(
        [Pos2::new(c.x - 2.4, c.y + 0.8), Pos2::new(c.x, rect.bottom() - 0.5)],
        Stroke::new(1.4_f32, color),
    );
    painter.line_segment(
        [Pos2::new(c.x + 2.4, c.y + 0.8), Pos2::new(c.x, rect.bottom() - 0.5)],
        Stroke::new(1.4_f32, color),
    );
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    Color32::from_rgb(
        (a.r() as f32 + (b.r() as f32 - a.r() as f32) * t).round() as u8,
        (a.g() as f32 + (b.g() as f32 - a.g() as f32) * t).round() as u8,
        (a.b() as f32 + (b.b() as f32 - a.b() as f32) * t).round() as u8,
    )
}

fn truncate_str(s: &str, max_chars: usize) -> String {
    let mut out: String = s.chars().take(max_chars).collect();
    if s.chars().count() > max_chars {
        out.push('…');
    }
    out
}

fn greeting_for_hour(hour: u32, lang: Lang) -> &'static str {
    match lang {
        Lang::Id => match hour {
            4..=10 => "Selamat pagi",
            11..=14 => "Selamat siang",
            15..=17 => "Selamat sore",
            _ => "Selamat malam",
        },
        Lang::En => match hour {
            4..=11 => "Good morning",
            12..=17 => "Good afternoon",
            _ => "Good evening",
        },
    }
}

fn month_name(month: u32, lang: Lang) -> &'static str {
    match (lang, month) {
        (Lang::Id, 1) => "Januari",
        (Lang::Id, 2) => "Februari",
        (Lang::Id, 3) => "Maret",
        (Lang::Id, 4) => "April",
        (Lang::Id, 5) => "Mei",
        (Lang::Id, 6) => "Juni",
        (Lang::Id, 7) => "Juli",
        (Lang::Id, 8) => "Agustus",
        (Lang::Id, 9) => "September",
        (Lang::Id, 10) => "Oktober",
        (Lang::Id, 11) => "November",
        (Lang::Id, 12) => "Desember",
        (Lang::En, 1) => "January",
        (Lang::En, 2) => "February",
        (Lang::En, 3) => "March",
        (Lang::En, 4) => "April",
        (Lang::En, 5) => "May",
        (Lang::En, 6) => "June",
        (Lang::En, 7) => "July",
        (Lang::En, 8) => "August",
        (Lang::En, 9) => "September",
        (Lang::En, 10) => "October",
        (Lang::En, 11) => "November",
        (Lang::En, 12) => "December",
        _ => "",
    }
}

fn format_localized_date(date: NaiveDate, lang: Lang) -> String {
    let wd = match (lang, date.weekday()) {
        (Lang::Id, chrono::Weekday::Mon) => "Senin",
        (Lang::Id, chrono::Weekday::Tue) => "Selasa",
        (Lang::Id, chrono::Weekday::Wed) => "Rabu",
        (Lang::Id, chrono::Weekday::Thu) => "Kamis",
        (Lang::Id, chrono::Weekday::Fri) => "Jumat",
        (Lang::Id, chrono::Weekday::Sat) => "Sabtu",
        (Lang::Id, chrono::Weekday::Sun) => "Minggu",
        (Lang::En, chrono::Weekday::Mon) => "Monday",
        (Lang::En, chrono::Weekday::Tue) => "Tuesday",
        (Lang::En, chrono::Weekday::Wed) => "Wednesday",
        (Lang::En, chrono::Weekday::Thu) => "Thursday",
        (Lang::En, chrono::Weekday::Fri) => "Friday",
        (Lang::En, chrono::Weekday::Sat) => "Saturday",
        (Lang::En, chrono::Weekday::Sun) => "Sunday",
    };
    format!(
        "{wd}, {} {} {}",
        date.day(),
        month_name(date.month(), lang),
        date.year()
    )
}

/// Generates a 35- or 42-slot Monday-first calendar grid for `(year, month)`.
pub fn build_calendar_grid(year: i32, month: u32) -> Vec<Option<NaiveDate>> {
    let Some(first) = NaiveDate::from_ymd_opt(year, month, 1) else {
        return Vec::new();
    };
    let next_month_first = if month == 12 {
        NaiveDate::from_ymd_opt(year + 1, 1, 1)
    } else {
        NaiveDate::from_ymd_opt(year, month + 1, 1)
    };
    let days_in_month = next_month_first
        .map(|n| n.signed_duration_since(first).num_days() as u32)
        .unwrap_or(30);

    let lead = first.weekday().num_days_from_monday() as usize;
    let total_cells = if lead + days_in_month as usize > 35 {
        42
    } else {
        35
    };

    let mut out = vec![None; total_cells];
    for d in 1..=days_in_month {
        if let Some(date) = NaiveDate::from_ymd_opt(year, month, d) {
            out[lead + (d as usize - 1)] = Some(date);
        }
    }
    out
}

// ============================================================================
// WEATHER FETCHER (OPEN-METEO + IP GEOLOCATION VIA `curl`, ZERO NEW CRATES)
// ============================================================================

fn curl_get_json(url: &str) -> Result<serde_json::Value, String> {
    let mut cmd = Command::new("curl");
    cmd.args(["-fsSL", "--max-time", "6", url]);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let out = cmd
        .output()
        .map_err(|e| format!("curl tidak tersedia: {e}"))?;
    if !out.status.success() {
        return Err("Gagal menghubungi layanan cuaca.".into());
    }
    serde_json::from_slice(&out.stdout).map_err(|e| format!("Format JSON cuaca tidak valid: {e}"))
}

fn url_encode_simple(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.' {
            out.push(b as char);
        } else if b == b' ' {
            out.push_str("%20");
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn fetch_weather_blocking(city_override: &str) -> Result<WeatherData, String> {
    let (lat, lon, city_label) = if !city_override.trim().is_empty() {
        let q = url_encode_simple(city_override.trim());
        let geo_url =
            format!("https://geocoding-api.open-meteo.com/v1/search?name={q}&count=1&format=json");
        let v = curl_get_json(&geo_url)?;
        let first = v
            .get("results")
            .and_then(|r| r.as_array())
            .and_then(|a| a.first())
            .ok_or_else(|| format!("Kota '{city_override}' tidak ditemukan"))?;
        let lat = first
            .get("latitude")
            .and_then(|n| n.as_f64())
            .ok_or("Koordinat tidak ditemukan")?;
        let lon = first
            .get("longitude")
            .and_then(|n| n.as_f64())
            .ok_or("Koordinat tidak ditemukan")?;
        let name = first
            .get("name")
            .and_then(|s| s.as_str())
            .unwrap_or(city_override);
        let cc = first
            .get("country_code")
            .and_then(|s| s.as_str())
            .unwrap_or("");
        let label = if cc.is_empty() {
            name.to_string()
        } else {
            format!("{name}, {cc}")
        };
        (lat, lon, label)
    } else if let Ok(ip) = curl_get_json("https://ipwho.is/") {
        let lat = ip.get("latitude").and_then(|n| n.as_f64()).unwrap_or(-6.2088);
        let lon = ip.get("longitude").and_then(|n| n.as_f64()).unwrap_or(106.8456);
        let city = ip.get("city").and_then(|s| s.as_str()).unwrap_or("Jakarta");
        let cc = ip.get("country_code").and_then(|s| s.as_str()).unwrap_or("ID");
        (lat, lon, format!("{city}, {cc}"))
    } else {
        (-6.2088, 106.8456, "Jakarta, ID".into())
    };

    let forecast_url = format!(
        "https://api.open-meteo.com/v1/forecast?latitude={lat:.4}&longitude={lon:.4}&current=temperature_2m,weather_code&daily=temperature_2m_max,temperature_2m_min&timezone=auto&forecast_days=1"
    );
    let wv = curl_get_json(&forecast_url)?;
    let temp_c = wv
        .pointer("/current/temperature_2m")
        .and_then(|n| n.as_f64())
        .unwrap_or(28.0) as f32;
    let code = wv
        .pointer("/current/weather_code")
        .and_then(|n| n.as_i64())
        .unwrap_or(1);
    let high_c = wv
        .pointer("/daily/temperature_2m_max/0")
        .and_then(|n| n.as_f64())
        .unwrap_or(temp_c as f64 + 3.0) as f32;
    let low_c = wv
        .pointer("/daily/temperature_2m_min/0")
        .and_then(|n| n.as_f64())
        .unwrap_or(temp_c as f64 - 4.0) as f32;

    let (icon, cond_id, cond_en) = map_wmo_code(code);
    Ok(WeatherData {
        city: city_label,
        temp_c,
        high_c,
        low_c,
        condition_id: cond_id.into(),
        condition_en: cond_en.into(),
        icon,
        is_live: true,
    })
}

fn map_wmo_code(code: i64) -> (WeatherIcon, &'static str, &'static str) {
    match code {
        0 => (WeatherIcon::Clear, "Cerah", "Clear Sky"),
        1 | 2 => (WeatherIcon::PartlyCloudy, "Cerah Berawan", "Partly Cloudy"),
        3 | 45 | 48 => (WeatherIcon::Cloudy, "Berawan", "Cloudy"),
        51..=67 | 80..=82 => (WeatherIcon::Rain, "Hujan", "Rain"),
        95..=99 => (WeatherIcon::Storm, "Badai Petir", "Thunderstorm"),
        _ => (WeatherIcon::PartlyCloudy, "Berawan", "Cloudy"),
    }
}

// ============================================================================
// WAV MICROPHONE RECORDER (CROSS-PLATFORM, ZERO C BUILD DEPS)
// ============================================================================

fn find_bin_in_path(name: &str) -> bool {
    let Some(path_var) = std::env::var_os("PATH") else {
        return false;
    };
    for dir in std::env::split_paths(&path_var) {
        if dir.join(name).is_file() {
            return true;
        }
        #[cfg(target_os = "windows")]
        if dir.join(format!("{name}.exe")).is_file() {
            return true;
        }
    }
    false
}

fn spawn_wav_recorder(out_path: &Path) -> Result<Child, String> {
    #[cfg(target_os = "linux")]
    {
        if find_bin_in_path("pw-record") {
            return Command::new("pw-record")
                .args(["--format=s16", "--rate=16000", "--channels=1"])
                .arg(out_path)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| format!("Gagal menjalankan pw-record: {e}"));
        }
        if find_bin_in_path("arecord") {
            return Command::new("arecord")
                .args(["-q", "-f", "S16_LE", "-r", "16000", "-c", "1", "-t", "wav"])
                .arg(out_path)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| format!("Gagal menjalankan arecord: {e}"));
        }
        if find_bin_in_path("ffmpeg") {
            return Command::new("ffmpeg")
                .args(["-y", "-v", "error", "-f", "pulse", "-i", "default", "-ar", "16000", "-ac", "1"])
                .arg(out_path)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| format!("Gagal menjalankan ffmpeg: {e}"));
        }
        Err("Perekam audio Linux (pw-record / arecord / ffmpeg) tidak ditemukan.".into())
    }
    #[cfg(target_os = "macos")]
    {
        if find_bin_in_path("ffmpeg") {
            return Command::new("ffmpeg")
                .args(["-y", "-v", "error", "-f", "avfoundation", "-i", ":0", "-ar", "16000", "-ac", "1"])
                .arg(out_path)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| format!("Gagal menjalankan ffmpeg di macOS: {e}"));
        }
        Err("Perekam audio macOS membutuhkan ffmpeg (`brew install ffmpeg`).".into())
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        if find_bin_in_path("ffmpeg") {
            return Command::new("ffmpeg")
                .args(["-y", "-v", "error", "-f", "dshow", "-i", "audio=default", "-ar", "16000", "-ac", "1"])
                .arg(out_path)
                .creation_flags(0x08000000)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| format!("Gagal menjalankan ffmpeg di Windows: {e}"));
        }
        Err("Perekam audio Windows membutuhkan ffmpeg di PATH.".into())
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    {
        let _ = out_path;
        Err("Perekam audio tidak didukung di OS ini.".into())
    }
}

// ============================================================================
// SAFE ARITHMETIC EXPRESSION EVALUATOR FOR BUILT-IN CALCULATOR
// ============================================================================

pub fn format_calc_number(v: f64) -> String {
    if !v.is_finite() {
        return "Error".into();
    }
    if (v - v.round()).abs() < 1e-10 && v.abs() < 1e15 {
        format!("{}", v.round() as i64)
    } else {
        let s = format!("{v:.8}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

pub fn eval_expression(input: &str) -> Result<f64, String> {
    let normalized = input
        .replace('×', "*")
        .replace('÷', "/")
        .replace('−', "-")
        .replace(',', ".");
    let bytes: Vec<char> = normalized.chars().filter(|c| !c.is_whitespace()).collect();
    if bytes.is_empty() {
        return Ok(0.0);
    }
    let mut pos = 0usize;
    let val = parse_add_sub(&bytes, &mut pos)?;
    if pos != bytes.len() {
        return Err("Sintaks ekspresi tidak valid".into());
    }
    if !val.is_finite() {
        return Err("Pembagian dengan nol".into());
    }
    Ok(val)
}

fn parse_add_sub(chars: &[char], pos: &mut usize) -> Result<f64, String> {
    let mut left = parse_mul_div(chars, pos)?;
    while *pos < chars.len() {
        match chars[*pos] {
            '+' => {
                *pos += 1;
                left += parse_mul_div(chars, pos)?;
            }
            '-' => {
                *pos += 1;
                left -= parse_mul_div(chars, pos)?;
            }
            _ => break,
        }
    }
    Ok(left)
}

fn parse_mul_div(chars: &[char], pos: &mut usize) -> Result<f64, String> {
    let mut left = parse_unary(chars, pos)?;
    while *pos < chars.len() {
        match chars[*pos] {
            '*' => {
                *pos += 1;
                left *= parse_unary(chars, pos)?;
            }
            '/' => {
                *pos += 1;
                let right = parse_unary(chars, pos)?;
                if right == 0.0 {
                    return Err("Tidak dapat membagi dengan nol".into());
                }
                left /= right;
            }
            '%' => {
                *pos += 1;
                left *= 0.01;
            }
            _ => break,
        }
    }
    Ok(left)
}

fn parse_unary(chars: &[char], pos: &mut usize) -> Result<f64, String> {
    if *pos < chars.len() {
        if chars[*pos] == '-' {
            *pos += 1;
            return Ok(-parse_unary(chars, pos)?);
        }
        if chars[*pos] == '+' {
            *pos += 1;
            return parse_unary(chars, pos);
        }
    }
    parse_primary(chars, pos)
}

fn parse_primary(chars: &[char], pos: &mut usize) -> Result<f64, String> {
    if *pos >= chars.len() {
        return Err("Ekspresi belum lengkap".into());
    }
    if chars[*pos] == '(' {
        *pos += 1;
        let val = parse_add_sub(chars, pos)?;
        if *pos >= chars.len() || chars[*pos] != ')' {
            return Err("Tanda kurung tutup ')' hilang".into());
        }
        *pos += 1;
        return Ok(val);
    }
    let start = *pos;
    let mut seen_dot = false;
    while *pos < chars.len() {
        let ch = chars[*pos];
        if ch.is_ascii_digit() {
            *pos += 1;
        } else if ch == '.' && !seen_dot {
            seen_dot = true;
            *pos += 1;
        } else {
            break;
        }
    }
    if start == *pos {
        return Err(format!("Karakter tidak dikenal '{}'", chars[*pos]));
    }
    let num_str: String = chars[start..*pos].iter().collect();
    num_str
        .parse::<f64>()
        .map_err(|_| "Angka tidak valid".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calculator_evaluates_precedence_parens_and_percent() {
        assert!((eval_expression("2 + 3 * 4").unwrap() - 14.0).abs() < 1e-9);
        assert!((eval_expression("(2 + 3) * 4").unwrap() - 20.0).abs() < 1e-9);
        assert!((eval_expression("200 * 15%").unwrap() - 30.0).abs() < 1e-9);
        assert!((eval_expression("-10 + 4.5 × 2").unwrap() + 1.0).abs() < 1e-9);
        assert!(eval_expression("5 / 0").is_err());
        assert_eq!(format_calc_number(12.0), "12");
        assert_eq!(format_calc_number(3.25), "3.25");
    }

    #[test]
    fn calendar_grid_aligns_days_and_month_length() {
        // December 2026 starts on Tuesday (weekday index 1) and has 31 days
        let grid = build_calendar_grid(2026, 12);
        assert_eq!(grid.len(), 35);
        assert_eq!(grid[0], None);
        assert_eq!(grid[1], NaiveDate::from_ymd_opt(2026, 12, 1));
        assert_eq!(grid[31], NaiveDate::from_ymd_opt(2026, 12, 31));
        assert_eq!(grid[32], None);
    }

    #[test]
    fn dashboard_metrics_counts_notes_books_and_checklists() {
        let store = model::sample_data();
        let today = Local::now().date_naive();
        let m = collect_dashboard_metrics(&store, today);
        assert!(m.total_notes >= 5);
        assert_eq!(m.total_books, 2);
        assert!(m.checklist_total >= 5);
        assert!(m.checklist_done >= 2);
        assert!(!m.recent_notes.is_empty());
    }

    #[test]
    fn alarms_trigger_once_per_minute_and_disable_one_shot() {
        let mut alarms = vec![
            AlarmItem {
                id: "a1".into(),
                time: "07:30".into(),
                label: "Standup".into(),
                enabled: true,
                repeat_daily: false,
                last_triggered: String::new(),
            },
            AlarmItem {
                id: "a2".into(),
                time: "08:00".into(),
                label: "Daily".into(),
                enabled: true,
                repeat_daily: true,
                last_triggered: String::new(),
            },
        ];

        assert!(trigger_due_alarms(&mut alarms, "07:29", "2026-12-25 07:29").is_none());
        let hit = trigger_due_alarms(&mut alarms, "07:30", "2026-12-25 07:30");
        assert!(hit.is_some());
        assert!(!alarms[0].enabled, "one-shot alarm should disable after ringing");
        // Same minute must not re-trigger
        assert!(trigger_due_alarms(&mut alarms, "07:30", "2026-12-25 07:30").is_none());

        let daily_hit = trigger_due_alarms(&mut alarms, "08:00", "2026-12-25 08:00");
        assert!(daily_hit.is_some());
        assert!(alarms[1].enabled, "daily alarm stays enabled");
        assert!(trigger_due_alarms(&mut alarms, "08:00", "2026-12-25 08:00").is_none());
        assert!(trigger_due_alarms(&mut alarms, "08:00", "2026-12-26 08:00").is_some());
    }

    #[test]
    fn calendar_agendas_appear_in_dashboard_marks_and_today_count() {
        let mut store = model::sample_data();
        let today = NaiveDate::from_ymd_opt(2026, 12, 25).unwrap();
        store.agendas.push(CalendarAgenda {
            id: "ag1".into(),
            date: "2026-12-25".into(),
            time: "09:30".into(),
            title: "Review Sprint".into(),
            done: false,
            color: "#38BDF8".into(),
        });
        let m = collect_dashboard_metrics(&store, today);
        assert_eq!(m.agenda_count_today, 1);
        let mark = m.calendar_marks.get(&today).copied().unwrap();
        assert!(mark.2, "calendar mark should flag has_agenda");
    }
}
