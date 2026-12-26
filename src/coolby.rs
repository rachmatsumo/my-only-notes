use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Frame, Id, Key, Margin, Pos2, Rect, RichText,
    Sense, Stroke, TextEdit, Vec2,
};

use crate::coolby_art::{draw_coolby_sprite, CoolbySprites};
use crate::i18n::{t, Lang};
use crate::model::{self, NotebookStore};
use crate::theme::{apply_theme, Palette};
use crate::ubuntu;

// Exact Coolby Design System colors matching rachmatsumo/coolby art.py
const LED_MINT: Color32 = Color32::from_rgb(41, 245, 158);
const AMBER: Color32 = Color32::from_rgb(250, 153, 31);
const SKY_CYAN: Color32 = Color32::from_rgb(56, 189, 248);

/// Authentic Coolby conversational phrases from `rachmatsumo/coolby/pet.py`.
const COOLBY_PHRASES_ID: &[&str] = &[
    "Halo, aku coolby.",
    "Waktunya istirahat sejenak.",
    "Mau lanjut fokus lagi nanti?",
    "Sudah minum air?",
    "Semangat ya, bos.",
    "Jangan lupa istirahat.",
    "Aku temani mejamu.",
    "Bip bop.",
    "Regangkan badan dulu yuk.",
    "Kamu hebat hari ini.",
];

const COOLBY_PHRASES_EN: &[&str] = &[
    "Hi, I'm Coolby.",
    "Time for a quick break?",
    "Ready for another focus session?",
    "Have you had some water?",
    "Keep going, boss!",
    "Don't forget to rest.",
    "Keeping your desk company.",
    "Beep boop.",
    "Let's stretch for a moment!",
    "You're doing great today.",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoolbyMood {
    Normal,
    Happy,
    Alert,
}

/// Authentic Coolby activity scenes from `rachmatsumo/coolby/pet.py`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoolbyScene {
    Stand,
    Work,
    Analyze,
    Coffee,
    Read,
    Game,
    Drone,
    Sleep,
}

pub const AUTO_SCENES: &[CoolbyScene] = &[
    CoolbyScene::Work,
    CoolbyScene::Analyze,
    CoolbyScene::Coffee,
    CoolbyScene::Read,
    CoolbyScene::Game,
    CoolbyScene::Drone,
];

pub const ALL_SCENES: &[CoolbyScene] = &[
    CoolbyScene::Stand,
    CoolbyScene::Work,
    CoolbyScene::Analyze,
    CoolbyScene::Coffee,
    CoolbyScene::Read,
    CoolbyScene::Game,
    CoolbyScene::Drone,
    CoolbyScene::Sleep,
];

impl CoolbyScene {
    pub fn label(self, lang: Lang) -> &'static str {
        match self {
            CoolbyScene::Stand => t(lang, "Normal", "Normal"),
            CoolbyScene::Work => t(lang, "Bekerja (Laptop)", "Working (Laptop)"),
            CoolbyScene::Analyze => t(lang, "Menganalisis Grafik", "Analyzing Charts"),
            CoolbyScene::Coffee => t(lang, "Istirahat Kopi", "Coffee Break"),
            CoolbyScene::Read => t(lang, "Membaca Buku", "Reading Book"),
            CoolbyScene::Game => t(lang, "Bermain Game", "Playing Game"),
            CoolbyScene::Drone => t(lang, "Main Mini Drone", "Flying Mini Drone"),
            CoolbyScene::Sleep => t(lang, "Tidur", "Sleeping"),
        }
    }

    pub fn remark(self, lang: Lang) -> &'static str {
        match self {
            CoolbyScene::Stand => t(lang, "Siap bekerja!", "Ready to work!"),
            CoolbyScene::Work => t(lang, "Lagi fokus ngetik di laptop.", "Typing away on my laptop."),
            CoolbyScene::Analyze => t(lang, "Menganalisis grafik data dulu.", "Analyzing some holographic charts."),
            CoolbyScene::Coffee => t(lang, "Saatnya istirahat kopi sebentar.", "Time for a quick coffee break."),
            CoolbyScene::Read => t(lang, "Lagi baca buku biar tambah wawasan.", "Reading a good book."),
            CoolbyScene::Game => t(lang, "Main game sebentar biar segar.", "Quick gaming break to recharge."),
            CoolbyScene::Drone => t(lang, "Lagi uji coba mini drone.", "Testing out my mini drone!"),
            CoolbyScene::Sleep => t(lang, "Zzz... tidur sebentar ya.", "Zzz... taking a quick nap."),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoolbyWeather {
    Clear,
    Cloudy,
    Rain,
}

impl CoolbyWeather {
    pub fn label(self, lang: Lang) -> &'static str {
        match self {
            CoolbyWeather::Clear => t(lang, "Cerah", "Clear"),
            CoolbyWeather::Cloudy => t(lang, "Berawan", "Cloudy"),
            CoolbyWeather::Rain => t(lang, "Hujan (Payung)", "Rain (Umbrella)"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoolbyPanelTab {
    Notes,
    Focus,
    Game,
    Activities,
}

/// Pomodoro focus timer matching `rachmatsumo/coolby` overlay widget.
#[derive(Debug, Clone)]
pub struct PomodoroState {
    pub total_secs: u32,
    pub remaining_secs: u32,
    pub running: bool,
    pub is_break: bool,
    pub completed_focus: u32,
    pub last_tick: Instant,
}

impl Default for PomodoroState {
    fn default() -> Self {
        Self {
            total_secs: 25 * 60,
            remaining_secs: 25 * 60,
            running: false,
            is_break: false,
            completed_focus: 0,
            last_tick: Instant::now(),
        }
    }
}

impl PomodoroState {
    pub fn set_preset(&mut self, mins: u32, is_break: bool) {
        self.total_secs = mins * 60;
        self.remaining_secs = mins * 60;
        self.running = false;
        self.is_break = is_break;
        self.last_tick = Instant::now();
    }

    /// Advances the timer by elapsed whole seconds; returns `true` on the tick it hits 0.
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
            if !self.is_break {
                self.completed_focus += 1;
            }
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

/// Live CPU / RAM / Disk percentages matching `rachmatsumo/coolby` System Monitor HUD.
#[derive(Debug, Clone)]
pub struct SystemMonitorState {
    pub cpu_pct: f32,
    pub ram_pct: f32,
    pub disk_pct: f32,
    last_sample: Instant,
    prev_cpu: Option<(u64, u64)>,
}

impl Default for SystemMonitorState {
    fn default() -> Self {
        let mut s = Self {
            cpu_pct: 0.0,
            ram_pct: 0.0,
            disk_pct: 0.0,
            last_sample: Instant::now() - Duration::from_secs(10),
            prev_cpu: None,
        };
        s.refresh_if_due();
        s
    }
}

impl SystemMonitorState {
    pub fn refresh_if_due(&mut self) {
        if self.last_sample.elapsed() < Duration::from_millis(2200) {
            return;
        }
        self.last_sample = Instant::now();
        #[cfg(target_os = "linux")]
        {
            // CPU from /proc/stat
            if let Ok(raw) = std::fs::read_to_string("/proc/stat") {
                if let Some(first) = raw.lines().next() {
                    let nums: Vec<u64> = first
                        .split_whitespace()
                        .skip(1)
                        .filter_map(|s| s.parse::<u64>().ok())
                        .collect();
                    if nums.len() >= 4 {
                        let idle = nums[3] + nums.get(4).copied().unwrap_or(0);
                        let total: u64 = nums.iter().sum();
                        if let Some((p_idle, p_total)) = self.prev_cpu {
                            let d_total = total.saturating_sub(p_total);
                            let d_idle = idle.saturating_sub(p_idle);
                            if d_total > 0 {
                                self.cpu_pct =
                                    ((d_total - d_idle) as f32 / d_total as f32 * 100.0)
                                        .clamp(0.0, 100.0);
                            }
                        }
                        self.prev_cpu = Some((idle, total));
                    }
                }
            }
            // RAM from /proc/meminfo
            if let Ok(raw) = std::fs::read_to_string("/proc/meminfo") {
                let mut total_kb = 0u64;
                let mut avail_kb = 0u64;
                for line in raw.lines() {
                    if let Some(rest) = line.strip_prefix("MemTotal:") {
                        total_kb = rest
                            .split_whitespace()
                            .next()
                            .and_then(|s| s.parse().ok())
                            .unwrap_or(0);
                    } else if let Some(rest) = line.strip_prefix("MemAvailable:") {
                        avail_kb = rest
                            .split_whitespace()
                            .next()
                            .and_then(|s| s.parse().ok())
                            .unwrap_or(0);
                    }
                }
                if total_kb > 0 {
                    let used = total_kb.saturating_sub(avail_kb);
                    self.ram_pct = (used as f32 / total_kb as f32 * 100.0).clamp(0.0, 100.0);
                }
            }
            // Root disk usage via `df -P /`
            if let Ok(out) = Command::new("df").args(["-P", "/"]).output() {
                if out.status.success() {
                    let txt = String::from_utf8_lossy(&out.stdout);
                    if let Some(line) = txt.lines().nth(1) {
                        for tok in line.split_whitespace() {
                            if let Some(pct) = tok.strip_suffix('%') {
                                if let Ok(v) = pct.parse::<f32>() {
                                    self.disk_pct = v.clamp(0.0, 100.0);
                                    break;
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Playable Tic-Tac-Toe mini-game vs Coolby (`rachmatsumo/coolby/tictactoe.py`).
#[derive(Debug, Clone, Default)]
pub struct TicTacToeState {
    /// 0 = empty, 1 = Player (X), 2 = Coolby (O)
    pub board: [u8; 9],
    pub winner: Option<u8>, // Some(1) player, Some(2) coolby, Some(0) draw
    pub player_wins: u32,
    pub coolby_wins: u32,
    pub draws: u32,
}

impl TicTacToeState {
    pub fn reset_board(&mut self) {
        self.board = [0; 9];
        self.winner = None;
    }

    pub fn play_player_move(&mut self, idx: usize) -> Option<u8> {
        if idx >= 9 || self.board[idx] != 0 || self.winner.is_some() {
            return None;
        }
        self.board[idx] = 1;
        if let Some(w) = Self::check_winner(&self.board) {
            self.record_outcome(w);
            return Some(w);
        }
        // Coolby AI move (smart: win -> block -> center -> corner -> side)
        if let Some(ai_idx) = Self::best_ai_move(&self.board) {
            self.board[ai_idx] = 2;
            if let Some(w) = Self::check_winner(&self.board) {
                self.record_outcome(w);
                return Some(w);
            }
        }
        None
    }

    fn record_outcome(&mut self, w: u8) {
        self.winner = Some(w);
        match w {
            1 => self.player_wins += 1,
            2 => self.coolby_wins += 1,
            _ => self.draws += 1,
        }
    }

    pub fn check_winner(b: &[u8; 9]) -> Option<u8> {
        const LINES: [[usize; 3]; 8] = [
            [0, 1, 2],
            [3, 4, 5],
            [6, 7, 8],
            [0, 3, 6],
            [1, 4, 7],
            [2, 5, 8],
            [0, 4, 8],
            [2, 4, 6],
        ];
        for [a, c, d] in LINES {
            if b[a] != 0 && b[a] == b[c] && b[c] == b[d] {
                return Some(b[a]);
            }
        }
        if b.iter().all(|&v| v != 0) {
            return Some(0); // draw
        }
        None
    }

    pub fn best_ai_move(b: &[u8; 9]) -> Option<usize> {
        // 1. Take winning move if available
        for i in 0..9 {
            if b[i] == 0 {
                let mut test = *b;
                test[i] = 2;
                if Self::check_winner(&test) == Some(2) {
                    return Some(i);
                }
            }
        }
        // 2. Block player's immediate winning move
        for i in 0..9 {
            if b[i] == 0 {
                let mut test = *b;
                test[i] = 1;
                if Self::check_winner(&test) == Some(1) {
                    return Some(i);
                }
            }
        }
        // 3. Center, corners, then sides
        for &pref in &[4, 0, 2, 6, 8, 1, 3, 5, 7] {
            if b[pref] == 0 {
                return Some(pref);
            }
        }
        None
    }
}

pub enum CoolbyEvent {
    CreateQuickNote { title: String, body: String },
    CreateQuickReminder { minutes: i64, text: String },
    OpenReminderPage { book_id: String, sec_id: String, page_id: String },
    OpenFullReminderModal,
    DetachToDesktop,
    ToggleFloatOnClose(bool),
    HideCoolby,
}

pub struct CoolbyPet {
    pub pos: Option<Pos2>,
    pub minimized: bool,
    pub panel_open: bool,
    pub panel_tab: CoolbyPanelTab,
    pub quick_title: String,
    pub quick_body: String,
    pub quick_rem_text: String,
    pub quick_rem_mins: i64,
    pub mood: CoolbyMood,
    pub mood_until: Instant,
    pub speech: String,
    pub speech_until: Instant,
    pub scene: CoolbyScene,
    pub weather: CoolbyWeather,
    pub auto_activity: bool,
    pub next_auto_scene_at: Instant,
    pub auto_scene_cursor: usize,
    pub phrase_cursor: usize,
    pub pomodoro: PomodoroState,
    pub sys_mon: SystemMonitorState,
    pub ttt: TicTacToeState,
    pub t0: Instant,
    pub next_blink: f32,
    pub blink_end: f32,
    pub hover_cool: f32,
    sprites: Option<CoolbySprites>,
}

impl Default for CoolbyPet {
    fn default() -> Self {
        let now = Instant::now();
        Self {
            pos: None,
            minimized: false,
            panel_open: false,
            panel_tab: CoolbyPanelTab::Notes,
            quick_title: String::new(),
            quick_body: String::new(),
            quick_rem_text: String::new(),
            quick_rem_mins: 15,
            mood: CoolbyMood::Normal,
            mood_until: now,
            speech: "Halo! Aku Coolby. Klik aku untuk catatan, Pomodoro & game.".into(),
            speech_until: now + Duration::from_secs(7),
            scene: CoolbyScene::Stand,
            weather: CoolbyWeather::Clear,
            auto_activity: true,
            next_auto_scene_at: now + Duration::from_secs(40),
            auto_scene_cursor: 0,
            phrase_cursor: 0,
            pomodoro: PomodoroState::default(),
            sys_mon: SystemMonitorState::default(),
            ttt: TicTacToeState::default(),
            t0: now,
            next_blink: 3.2,
            blink_end: 0.0,
            hover_cool: 0.0,
            sprites: None,
        }
    }
}

impl CoolbyPet {
    pub fn say(&mut self, text: impl Into<String>, mood: CoolbyMood, secs: u64) {
        let now = Instant::now();
        self.speech = text.into();
        self.speech_until = now + Duration::from_secs(secs);
        self.mood = mood;
        self.mood_until = now + Duration::from_secs(secs);
    }

    pub fn say_random_phrase(&mut self, lang: Lang) {
        let list = if lang == Lang::Id {
            COOLBY_PHRASES_ID
        } else {
            COOLBY_PHRASES_EN
        };
        let phrase = list[self.phrase_cursor % list.len()];
        self.phrase_cursor = self.phrase_cursor.wrapping_add(1);
        self.say(phrase, CoolbyMood::Happy, 4);
    }

    pub fn set_scene(&mut self, scene: CoolbyScene, lang: Lang) {
        self.scene = scene;
        self.next_auto_scene_at = Instant::now() + Duration::from_secs(60);
        self.say(scene.remark(lang), CoolbyMood::Happy, 4);
    }

    /// Updates Pomodoro timer, system monitor, and automatic 6-activity rotation.
    pub fn tick_companions(&mut self, lang: Lang, animate: bool) {
        let now = Instant::now();
        if self.pomodoro.tick(now) {
            let msg = if self.pomodoro.is_break {
                self.scene = CoolbyScene::Stand;
                t(
                    lang,
                    "Istirahat selesai! Siap fokus lagi, bos?",
                    "Break finished! Ready to focus again?",
                )
            } else {
                self.scene = CoolbyScene::Coffee;
                t(
                    lang,
                    "Pomodoro selesai! Saatnya istirahat kopi 5 menit.",
                    "Pomodoro done! Time for a 5-minute coffee break.",
                )
            };
            self.say(msg, CoolbyMood::Alert, 12);
            ubuntu::send_desktop_notification("Coolby Pomodoro", msg);
        }
        if self.panel_open && self.panel_tab == CoolbyPanelTab::Focus {
            self.sys_mon.refresh_if_due();
        }
        if animate && self.auto_activity && !self.pomodoro.running && now >= self.next_auto_scene_at {
            let next = AUTO_SCENES[self.auto_scene_cursor % AUTO_SCENES.len()];
            self.auto_scene_cursor = self.auto_scene_cursor.wrapping_add(1);
            self.scene = next;
            self.next_auto_scene_at = now + Duration::from_secs(50);
        }
    }

    /// Renders the live animated 3D Coolby pet docked neatly inside the Claude Terminal's
    /// dedicated bottom-right pocket (so it NEVER covers terminal output, tables, or the prompt).
    /// Works even when Coolby is toggled off outside the terminal.
    /// Returns `true` if the user clicked Coolby to toggle its quick panel.
    #[allow(clippy::too_many_arguments)]
    pub fn render_docked_in_terminal(
        &mut self,
        ctx: &egui::Context,
        ui: &mut egui::Ui,
        pal: &Palette,
        lang: Lang,
        claude_streaming: bool,
        animate: bool,
    ) -> bool {
        let now = Instant::now();
        let t_sec = self.t0.elapsed().as_secs_f32();
        self.tick_companions(lang, animate);
        if animate {
            ctx.request_repaint_after(Duration::from_millis(40));
        }

        if t_sec >= self.next_blink {
            self.blink_end = t_sec + 0.14;
            self.next_blink = t_sec + 3.4 + ((t_sec * 17.0).sin().abs() * 2.5);
        }
        let blinking = t_sec < self.blink_end;

        let sprites = self.sprites.get_or_insert_with(|| CoolbySprites::load(ctx));

        // Allocate the dedicated pocket column and pin Coolby snugly to the bottom-right
        let col_rect = ui.available_rect_before_wrap();
        let pet_w = (col_rect.width() - 8.0).clamp(64.0, 90.0);
        let pet_h = (pet_w * 1.30).min((col_rect.height() - 22.0).max(74.0));
        let label_h = 16.0;
        let pet_top = (col_rect.bottom() - pet_h - label_h - 4.0).max(col_rect.top() + 2.0);
        let pet_rect = Rect::from_min_size(
            Pos2::new(col_rect.center().x - pet_w * 0.5, pet_top),
            Vec2::new(pet_w, pet_h),
        );

        let resp = ui.interact(
            pet_rect,
            Id::new("coolby_terminal_docked_pet"),
            Sense::click(),
        );
        let target_hover = if resp.hovered() { 1.0 } else { 0.0 };
        self.hover_cool += (target_hover - self.hover_cool) * 0.25;

        let active_scene = if claude_streaming {
            CoolbyScene::Work
        } else {
            self.scene
        };
        let active_mood = if claude_streaming {
            CoolbyMood::Happy
        } else if now < self.mood_until {
            self.mood
        } else {
            CoolbyMood::Normal
        };

        draw_coolby_sprite(
            ui.painter(),
            sprites,
            pet_rect,
            t_sec,
            active_mood,
            blinking,
            self.hover_cool,
            false,
            active_scene,
            self.weather,
        );

        // Compact status pill right beneath Coolby
        let status_txt = if claude_streaming {
            t(lang, "Mengetik...", "Thinking...")
        } else if self.pomodoro.running {
            t(lang, "Fokus", "Focus")
        } else {
            "Coolby"
        };
        let status_col = if claude_streaming {
            LED_MINT
        } else if self.pomodoro.running {
            SKY_CYAN
        } else {
            pal.text_muted
        };
        ui.painter().text(
            Pos2::new(col_rect.center().x, pet_rect.bottom() + 8.0),
            Align2::CENTER_CENTER,
            status_txt,
            FontId::proportional(10.5),
            status_col,
        );

        let tip = if claude_streaming {
            t(
                lang,
                "Coolby menemani Claude menjawab... (klik untuk panel Coolby)",
                "Coolby is helping Claude respond... (click for Coolby panel)",
            )
        } else {
            t(
                lang,
                "Coolby di Terminal · Klik untuk panel Coolby, klik kanan untuk sapaan",
                "Coolby in Terminal · Click for Coolby panel, right-click to chat",
            )
        };
        let clicked = resp.clone().on_hover_text(tip).clicked();
        if resp.secondary_clicked() {
            self.say_random_phrase(lang);
        }
        clicked
    }

    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &mut self,
        ctx: &egui::Context,
        pal: &Palette,
        lang: Lang,
        float_on_close: bool,
        upcoming_reminders: &[(String, String, String, String, String)],
        fired_alert: Option<&(String, String, String, String, String)>,
        animate: bool,
        draw_avatar: bool,
    ) -> Option<CoolbyEvent> {
        let mut event = None;
        let screen = ctx.screen_rect();
        // Authentic 200x260 ratio scaled cleanly to 102x132 inside the main window
        let pet_size = Vec2::new(102.0, 132.0);

        let pos = self.pos.get_or_insert_with(|| {
            Pos2::new(
                (screen.right() - pet_size.x - 16.0).max(20.0),
                (screen.bottom() - pet_size.y - 44.0).max(80.0),
            )
        });
        pos.x = pos
            .x
            .clamp(screen.left() + 8.0, (screen.right() - pet_size.x - 8.0).max(8.0));
        pos.y = pos
            .y
            .clamp(screen.top() + 58.0, (screen.bottom() - pet_size.y - 40.0).max(58.0));
        let cur_pos = *pos;

        let now = Instant::now();
        let t_sec = self.t0.elapsed().as_secs_f32();
        self.tick_companions(lang, animate);
        if animate {
            ctx.request_repaint_after(Duration::from_millis(33));
        }

        if t_sec >= self.next_blink {
            self.blink_end = t_sec + 0.14;
            self.next_blink = t_sec + 3.4 + ((t_sec * 17.0).sin().abs() * 2.5);
        }
        let blinking = t_sec < self.blink_end;

        let active_mood = if fired_alert.is_some() {
            CoolbyMood::Alert
        } else if now < self.mood_until {
            self.mood
        } else {
            CoolbyMood::Normal
        };

        let bubble_text: Option<(String, bool)> = if let Some((_, _, _, title, msg)) = fired_alert {
            Some((
                format!("{}: {title}\n{msg}", t(lang, "Pengingat", "Reminder")),
                true,
            ))
        } else if now < self.speech_until && !self.speech.is_empty() {
            Some((self.speech.clone(), false))
        } else {
            None
        };

        // 1. Floating Speech Bubble above Coolby (skipped when Coolby is docked or minimized)
        if draw_avatar && !self.panel_open && !self.minimized {
            if let Some((text, is_alert)) = bubble_text {
                let bubble_w = 230.0_f32;
                let bx = (cur_pos.x + pet_size.x * 0.5 - bubble_w * 0.5)
                    .clamp(screen.left() + 12.0, (screen.right() - bubble_w - 12.0).max(12.0));
                let by = (cur_pos.y - 62.0).max(screen.top() + 60.0);

                egui::Area::new(Id::new("coolby_speech_bubble"))
                    .fixed_pos(Pos2::new(bx, by))
                    .order(egui::Order::Foreground)
                    .show(ctx, |ui| {
                        Frame::new()
                            .fill(pal.bg_modal)
                            .stroke(Stroke::new(
                                1.3_f32,
                                if is_alert {
                                    AMBER
                                } else {
                                    LED_MINT.linear_multiply(0.75)
                                },
                            ))
                            .corner_radius(CornerRadius::same(12))
                            .inner_margin(Margin::symmetric(12, 8))
                            .shadow(ctx.style().visuals.popup_shadow)
                            .show(ui, |ui| {
                                ui.set_width(bubble_w);
                                ui.label(
                                    RichText::new(text)
                                        .size(11.5)
                                        .color(if is_alert { AMBER } else { pal.text_primary }),
                                );
                                if let Some((bid, sid, pid, _, _)) = fired_alert {
                                    ui.add_space(4.0);
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new(t(lang, "Buka Catatan", "Open Note"))
                                                    .size(11.0)
                                                    .strong()
                                                    .color(Color32::WHITE),
                                            )
                                            .fill(AMBER)
                                            .corner_radius(CornerRadius::same(6)),
                                        )
                                        .clicked()
                                    {
                                        event = Some(CoolbyEvent::OpenReminderPage {
                                            book_id: bid.clone(),
                                            sec_id: sid.clone(),
                                            page_id: pid.clone(),
                                        });
                                    }
                                }
                            });
                    });
            }
        }

        // 2. Draggable Floating Coolby Avatar (skipped when docked inside Claude Terminal)
        if draw_avatar && self.minimized {
            let pill_pos = Pos2::new(
                (screen.right() - 102.0).max(16.0),
                (screen.bottom() - 62.0).max(60.0),
            );
            egui::Area::new(Id::new("coolby_minimized_pill"))
                .fixed_pos(pill_pos)
                .order(egui::Order::Foreground)
                .show(ctx, |ui| {
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("● Coolby ▴")
                                    .size(11.0)
                                    .strong()
                                    .color(LED_MINT),
                            )
                            .fill(pal.bg_modal)
                            .stroke(Stroke::new(1.0_f32, LED_MINT.linear_multiply(0.65)))
                            .corner_radius(CornerRadius::same(14))
                            .min_size(Vec2::new(86.0, 24.0)),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(t(lang, "Tampilkan kembali Coolby", "Restore Coolby"))
                        .clicked()
                    {
                        self.minimized = false;
                    }
                });
        } else if draw_avatar {
        egui::Area::new(Id::new("coolby_floating_pet"))
            .fixed_pos(cur_pos)
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                let (rect, resp) = ui.allocate_exact_size(pet_size, Sense::click_and_drag());
                if resp.dragged() {
                    if let Some(p) = self.pos.as_mut() {
                        *p += resp.drag_delta();
                    }
                    ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
                } else if resp.hovered() {
                    ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                if resp.clicked() {
                    self.panel_open = !self.panel_open;
                    if self.panel_open {
                        self.mood = CoolbyMood::Happy;
                        self.mood_until = Instant::now() + Duration::from_secs(2);
                    }
                }

                // Smooth cool-sunglasses slide animation on hover (just like coolby/art.py!)
                let target_cool = if resp.hovered() && !self.panel_open {
                    1.0
                } else {
                    0.0
                };
                self.hover_cool += (target_cool - self.hover_cool) * 0.22;

                let sprites = self
                    .sprites
                    .get_or_insert_with(|| CoolbySprites::load(ctx));
                draw_coolby_sprite(
                    ui.painter(),
                    sprites,
                    rect,
                    t_sec,
                    active_mood,
                    blinking,
                    self.hover_cool,
                    !upcoming_reminders.is_empty(),
                    self.scene,
                    self.weather,
                );

                // Quick minimize badge in top-right corner when hovered (so Coolby never blocks UI buttons)
                let min_rect = Rect::from_min_size(
                    Pos2::new(rect.right() - 20.0, rect.top() + 2.0),
                    Vec2::splat(18.0),
                );
                let pointer_near = ctx
                    .input(|i| i.pointer.hover_pos())
                    .map(|p| rect.expand(6.0).contains(p))
                    .unwrap_or(false);
                if pointer_near {
                    let min_resp = ui.interact(
                        min_rect,
                        Id::new("coolby_min_btn"),
                        Sense::click(),
                    );
                    ui.painter().circle_filled(
                        min_rect.center(),
                        8.5,
                        if min_resp.hovered() {
                            pal.accent
                        } else {
                            pal.bg_modal
                        },
                    );
                    ui.painter().circle_stroke(
                        min_rect.center(),
                        8.5,
                        Stroke::new(1.0_f32, pal.border_strong),
                    );
                    ui.painter().text(
                        min_rect.center(),
                        Align2::CENTER_CENTER,
                        "−",
                        FontId::proportional(12.0),
                        Color32::WHITE,
                    );
                    if min_resp
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(t(lang, "Perkecil Coolby (atau seret untuk geser)", "Minimize Coolby (or drag to move)"))
                        .clicked()
                    {
                        self.minimized = true;
                        self.panel_open = false;
                    }
                }

                // Authentic right-click Coolby context menu from rachmatsumo/coolby!
                resp.clone().context_menu(|ui| {
                    ui.set_min_width(210.0);
                    if ui
                        .button(t(lang, "Perkecil Coolby ke Sudut", "Minimize Coolby to Corner"))
                        .clicked()
                    {
                        self.minimized = true;
                        self.panel_open = false;
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui
                        .button(t(
                            lang,
                            "Catatan & Pengingat Cepat",
                            "Quick Note & Reminder",
                        ))
                        .clicked()
                    {
                        self.panel_tab = CoolbyPanelTab::Notes;
                        self.panel_open = true;
                        ui.close_menu();
                    }
                    if ui
                        .button(t(
                            lang,
                            "Pomodoro & Monitor Sistem",
                            "Pomodoro & System Monitor",
                        ))
                        .clicked()
                    {
                        self.panel_tab = CoolbyPanelTab::Focus;
                        self.panel_open = true;
                        ui.close_menu();
                    }
                    if ui
                        .button(t(lang, "Main Tic-Tac-Toe", "Play Tic-Tac-Toe"))
                        .clicked()
                    {
                        self.panel_tab = CoolbyPanelTab::Game;
                        self.panel_open = true;
                        ui.close_menu();
                    }
                    ui.separator();
                    ui.menu_button(t(lang, "Aktivitas Coolby", "Coolby Activities"), |ui| {
                        let mut auto = self.auto_activity;
                        if ui
                            .checkbox(
                                &mut auto,
                                t(
                                    lang,
                                    "Aktivitas otomatis (berganti sendiri)",
                                    "Auto-cycle activities",
                                ),
                            )
                            .changed()
                        {
                            self.auto_activity = auto;
                            ui.close_menu();
                        }
                        ui.separator();
                        for &sc in ALL_SCENES {
                            let active = self.scene == sc;
                            let lbl = if active {
                                format!("● {}", sc.label(lang))
                            } else {
                                sc.label(lang).to_string()
                            };
                            if ui.button(lbl).clicked() {
                                self.set_scene(sc, lang);
                                ui.close_menu();
                            }
                        }
                    });
                    ui.menu_button(t(lang, "Cuaca", "Weather"), |ui| {
                        for w in [CoolbyWeather::Clear, CoolbyWeather::Cloudy, CoolbyWeather::Rain]
                        {
                            let active = self.weather == w;
                            let lbl = if active {
                                format!("● {}", w.label(lang))
                            } else {
                                w.label(lang).to_string()
                            };
                            if ui.button(lbl).clicked() {
                                self.weather = w;
                                if w == CoolbyWeather::Rain {
                                    self.say(
                                        t(
                                            lang,
                                            "Hujan turun! Aku buka payung dulu ya.",
                                            "It's raining! Opening my umbrella.",
                                        ),
                                        CoolbyMood::Happy,
                                        4,
                                    );
                                }
                                ui.close_menu();
                            }
                        }
                    });
                    if ui.button(t(lang, "Ngobrol", "Chat with Coolby")).clicked() {
                        self.say_random_phrase(lang);
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui
                        .button(
                            RichText::new(t(
                                lang,
                                "Lepas Coolby ke Desktop",
                                "Detach Coolby to Desktop",
                            ))
                            .color(LED_MINT),
                        )
                        .clicked()
                    {
                        event = Some(CoolbyEvent::DetachToDesktop);
                        ui.close_menu();
                    }
                    if ui
                        .button(t(lang, "Sembunyikan Coolby", "Hide Coolby"))
                        .clicked()
                    {
                        self.panel_open = false;
                        event = Some(CoolbyEvent::HideCoolby);
                        ui.close_menu();
                    }
                });

                resp.on_hover_text(t(
                    lang,
                    "Coolby — Klik kiri untuk Panel Cepat (Catatan, Pomodoro, Game) • Klik kanan untuk Aktivitas & Cuaca",
                    "Coolby — Left-click for Quick Panel (Notes, Pomodoro, Game) • Right-click for Activities & Weather",
                ));
            });
        }

        // 3. Compact Quick-Note & Quick-Reminder Popover beside Coolby
        if self.panel_open {
            let panel_w = 330.0_f32;
            let panel_h_est = 415.0_f32;
            let px = if cur_pos.x - panel_w - 14.0 >= screen.left() + 10.0 {
                cur_pos.x - panel_w - 14.0
            } else {
                (cur_pos.x + pet_size.x + 14.0).min((screen.right() - panel_w - 12.0).max(12.0))
            };
            let py = (cur_pos.y + pet_size.y - panel_h_est)
                .clamp(screen.top() + 62.0, (screen.bottom() - 260.0).max(62.0));

            egui::Area::new(Id::new("coolby_quick_panel"))
                .fixed_pos(Pos2::new(px, py))
                .order(egui::Order::Foreground)
                .show(ctx, |ui| {
                    Frame::new()
                        .fill(pal.bg_modal)
                        .stroke(Stroke::new(1.2_f32, LED_MINT.linear_multiply(0.55)))
                        .corner_radius(CornerRadius::same(14))
                        .inner_margin(Margin::same(14))
                        .shadow(ctx.style().visuals.window_shadow)
                        .show(ui, |ui| {
                            ui.set_width(panel_w);
                            if let Some(ev) = self.render_panel_contents(
                                ui,
                                pal,
                                lang,
                                Some(float_on_close),
                                upcoming_reminders,
                                false,
                            ) {
                                event = Some(ev);
                            }
                        });
                });
        }

        event
    }

    fn render_panel_contents(
        &mut self,
        ui: &mut egui::Ui,
        pal: &Palette,
        lang: Lang,
        float_on_close_opt: Option<bool>,
        upcoming_reminders: &[(String, String, String, String, String)],
        is_standalone_desktop: bool,
    ) -> Option<CoolbyEvent> {
        let mut event = None;

        // Header
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(t(lang, "Coolby — Asisten Cepat", "Coolby — Quick Companion"))
                    .size(14.0)
                    .strong()
                    .color(pal.text_primary),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add(
                        egui::Button::new(RichText::new("×").size(15.0).color(pal.text_muted))
                            .frame(false),
                    )
                    .clicked()
                {
                    self.panel_open = false;
                }
                if !is_standalone_desktop
                    && ui
                        .add(
                            egui::Button::new(
                                RichText::new(t(lang, "Sembunyikan", "Hide"))
                                    .size(10.5)
                                    .color(pal.text_muted),
                            )
                            .frame(false),
                        )
                        .clicked()
                {
                    self.panel_open = false;
                    event = Some(CoolbyEvent::HideCoolby);
                }
            });
        });

        ui.add_space(6.0);

        // 4-tab Coolby Companion bar (Notes + Focus/HUD + Tic-Tac-Toe + Activities)
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for (tab, lbl) in [
                (CoolbyPanelTab::Notes, t(lang, "Catatan", "Notes")),
                (CoolbyPanelTab::Focus, t(lang, "Fokus", "Focus")),
                (CoolbyPanelTab::Game, "Game"),
                (CoolbyPanelTab::Activities, t(lang, "Aksi", "Scene")),
            ] {
                let active = self.panel_tab == tab;
                let btn = egui::Button::new(
                    RichText::new(lbl).size(11.0).strong().color(if active {
                        Color32::from_rgb(10, 18, 28)
                    } else {
                        pal.text_secondary
                    }),
                )
                .fill(if active { LED_MINT } else { pal.bg_card })
                .stroke(Stroke::new(
                    1.0_f32,
                    if active { LED_MINT } else { pal.border },
                ))
                .corner_radius(CornerRadius::same(7))
                .min_size(Vec2::new(72.0, 24.0));
                if ui.add(btn).clicked() {
                    self.panel_tab = tab;
                }
            }
        });

        ui.add_space(8.0);

        match self.panel_tab {
            CoolbyPanelTab::Focus => {
                self.render_focus_tab(ui, pal, lang);
                return event;
            }
            CoolbyPanelTab::Game => {
                self.render_game_tab(ui, pal, lang);
                return event;
            }
            CoolbyPanelTab::Activities => {
                self.render_activities_tab(ui, pal, lang);
                return event;
            }
            CoolbyPanelTab::Notes => {}
        }

        // --- QUICK NOTE ---
        ui.label(
            RichText::new(t(lang, "CATATAN CEPAT", "QUICK NOTE"))
                .size(10.5)
                .strong()
                .color(LED_MINT),
        );
        ui.add_space(4.0);
        Frame::new()
            .fill(pal.bg_input)
            .stroke(Stroke::new(1.0_f32, pal.border))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::symmetric(8, 6))
            .show(ui, |ui| {
                ui.add(
                    TextEdit::singleline(&mut self.quick_title)
                        .hint_text(t(lang, "Judul catatan cepat...", "Quick note title..."))
                        .frame(false)
                        .desired_width(f32::INFINITY),
                );
                ui.add(egui::Separator::default().spacing(4.0));
                ui.add(
                    TextEdit::multiline(&mut self.quick_body)
                        .hint_text(t(lang, "Tulis ide atau memo singkat...", "Write a quick memo..."))
                        .frame(false)
                        .desired_width(f32::INFINITY)
                        .desired_rows(3),
                );
            });
        ui.add_space(6.0);
        let can_save_note =
            !self.quick_title.trim().is_empty() || !self.quick_body.trim().is_empty();
        if ui
            .add_enabled(
                can_save_note,
                egui::Button::new(
                    RichText::new(t(lang, "+ Simpan Catatan Cepat", "+ Save Quick Note"))
                        .size(12.0)
                        .strong()
                        .color(Color32::WHITE),
                )
                .fill(if can_save_note {
                    pal.accent
                } else {
                    pal.border_strong
                })
                .stroke(Stroke::NONE)
                .corner_radius(CornerRadius::same(8))
                .min_size(Vec2::new(ui.available_width(), 30.0)),
            )
            .clicked()
        {
            let title = if self.quick_title.trim().is_empty() {
                t(lang, "Catatan Cepat Coolby", "Coolby Quick Note").to_string()
            } else {
                self.quick_title.trim().to_string()
            };
            let body = self.quick_body.trim().to_string();
            self.quick_title.clear();
            self.quick_body.clear();
            self.panel_open = false;
            self.say(
                t(lang, "Catatan cepat tersimpan! Bip bop.", "Quick note saved! Beep boop."),
                CoolbyMood::Happy,
                4,
            );
            event = Some(CoolbyEvent::CreateQuickNote { title, body });
        }

        ui.add_space(10.0);
        ui.add(egui::Separator::default().spacing(4.0));
        ui.add_space(6.0);

        // --- QUICK REMINDER ---
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(t(lang, "PENGINGAT CEPAT", "QUICK REMINDER"))
                    .size(10.5)
                    .strong()
                    .color(AMBER),
            );
            if !is_standalone_desktop {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new(t(lang, "Atur tanggal...", "Custom date..."))
                                    .size(10.5)
                                    .color(pal.accent),
                            )
                            .frame(false),
                        )
                        .clicked()
                    {
                        self.panel_open = false;
                        event = Some(CoolbyEvent::OpenFullReminderModal);
                    }
                });
            }
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            for (lbl, m) in [
                ("5m", 5i64),
                ("15m", 15),
                ("30m", 30),
                (t(lang, "1 Jam", "1 Hr"), 60),
            ] {
                let sel = self.quick_rem_mins == m;
                if ui
                    .add(
                        egui::Button::new(
                            RichText::new(lbl).size(11.0).color(if sel {
                                Color32::BLACK
                            } else {
                                pal.text_secondary
                            }),
                        )
                        .fill(if sel { AMBER } else { pal.bg_card })
                        .stroke(Stroke::new(1.0_f32, pal.border))
                        .corner_radius(CornerRadius::same(6)),
                    )
                    .clicked()
                {
                    self.quick_rem_mins = m;
                }
            }
        });
        ui.add_space(5.0);
        let mut submit_rem = false;
        Frame::new()
            .fill(pal.bg_input)
            .stroke(Stroke::new(1.0_f32, pal.border))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::symmetric(8, 5))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let te = ui.add(
                        TextEdit::singleline(&mut self.quick_rem_text)
                            .hint_text(t(lang, "Ingatkan aku tentang...", "Remind me about..."))
                            .frame(false)
                            .desired_width(220.0),
                    );
                    if te.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                        submit_rem = true;
                    }
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new(t(lang, "Pasang", "Set"))
                                    .size(11.5)
                                    .strong()
                                    .color(Color32::BLACK),
                            )
                            .fill(AMBER)
                            .stroke(Stroke::NONE)
                            .corner_radius(CornerRadius::same(6)),
                        )
                        .clicked()
                    {
                        submit_rem = true;
                    }
                });
            });
        if submit_rem {
            let txt = if self.quick_rem_text.trim().is_empty() {
                t(lang, "Pengingat cepat dari Coolby", "Quick reminder from Coolby").to_string()
            } else {
                self.quick_rem_text.trim().to_string()
            };
            let mins = self.quick_rem_mins;
            self.quick_rem_text.clear();
            self.panel_open = false;
            self.say(
                if lang == Lang::Id {
                    format!("Siap! Aku ingatkan {mins} menit lagi.")
                } else {
                    format!("Got it! I'll remind you in {mins} min.")
                },
                CoolbyMood::Happy,
                4,
            );
            event = Some(CoolbyEvent::CreateQuickReminder {
                minutes: mins,
                text: txt,
            });
        }

        // Active upcoming reminders
        if !upcoming_reminders.is_empty() {
            ui.add_space(8.0);
            ui.label(
                RichText::new(format!(
                    "{} ({})",
                    t(lang, "PENGINGAT AKTIF", "ACTIVE REMINDERS"),
                    upcoming_reminders.len()
                ))
                .size(10.0)
                .strong()
                .color(pal.text_muted),
            );
            ui.add_space(3.0);
            for (bid, sid, pid, title, at) in upcoming_reminders.iter().take(3) {
                // Truncate so a long title never pushes the pill past the popover's edge.
                let max_chars = ((ui.available_width() - 16.0) / 6.0).max(12.0) as usize;
                let label = crate::truncate_chars(&format!("{at}  •  {title}"), max_chars);
                let row = ui.add(
                    egui::Button::new(RichText::new(label).size(11.5).color(pal.text_primary))
                        .fill(pal.bg_card)
                        .stroke(Stroke::new(1.0_f32, pal.border))
                        .corner_radius(CornerRadius::same(6))
                        .min_size(Vec2::new(ui.available_width(), 24.0)),
                );
                if row.clicked() {
                    self.panel_open = false;
                    event = Some(CoolbyEvent::OpenReminderPage {
                        book_id: bid.clone(),
                        sec_id: sid.clone(),
                        page_id: pid.clone(),
                    });
                }
            }
        }

        // Desktop always-on-top floating controls (inside main app)
        if let Some(mut float_on_close) = float_on_close_opt {
            ui.add_space(8.0);
            ui.add(egui::Separator::default().spacing(4.0));
            ui.add_space(4.0);
            if ui
                .checkbox(
                    &mut float_on_close,
                    RichText::new(t(
                        lang,
                        "Tetap mengambang di desktop saat aplikasi ditutup",
                        "Keep floating on desktop when app closes",
                    ))
                    .size(11.5),
                )
                .changed()
            {
                event = Some(CoolbyEvent::ToggleFloatOnClose(float_on_close));
            }
            ui.add_space(4.0);
            if ui
                .add(
                    egui::Button::new(
                        RichText::new(t(
                            lang,
                            "Lepas Coolby ke Desktop (Always-on-Top)",
                            "Detach Coolby to Desktop (Always-on-Top)",
                        ))
                        .size(11.5)
                        .strong()
                        .color(LED_MINT),
                    )
                    .fill(pal.emerald_soft)
                    .stroke(Stroke::new(1.0_f32, LED_MINT.linear_multiply(0.45)))
                    .corner_radius(CornerRadius::same(8))
                    .min_size(Vec2::new(ui.available_width(), 28.0)),
                )
                .clicked()
            {
                self.panel_open = false;
                event = Some(CoolbyEvent::DetachToDesktop);
            }
        }

        event
    }

    fn render_focus_tab(&mut self, ui: &mut egui::Ui, pal: &Palette, lang: Lang) {
        // 1. Pomodoro Focus Timer (matching rachmatsumo/coolby)
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(t(lang, "POMODORO FOKUS", "POMODORO FOCUS"))
                    .size(10.5)
                    .strong()
                    .color(LED_MINT),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    RichText::new(format!(
                        "{}: {}",
                        t(lang, "Sesi", "Sessions"),
                        self.pomodoro.completed_focus
                    ))
                    .size(10.5)
                    .color(pal.text_muted),
                );
            });
        });
        ui.add_space(4.0);
        Frame::new()
            .fill(pal.bg_input)
            .stroke(Stroke::new(1.0_f32, pal.border))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::symmetric(12, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let mins = self.pomodoro.remaining_secs / 60;
                let secs = self.pomodoro.remaining_secs % 60;
                ui.vertical_centered(|ui| {
                    ui.label(
                        RichText::new(format!("{mins:02}:{secs:02}"))
                            .size(30.0)
                            .strong()
                            .color(if self.pomodoro.is_break {
                                SKY_CYAN
                            } else {
                                LED_MINT
                            }),
                    );
                });
                ui.add_space(4.0);
                // Vector progress bar
                let (bar_r, _) =
                    ui.allocate_exact_size(Vec2::new(ui.available_width(), 6.0), Sense::hover());
                ui.painter()
                    .rect_filled(bar_r, CornerRadius::same(3), pal.bg_card);
                let prog_w = bar_r.width() * self.pomodoro.progress().clamp(0.0, 1.0);
                if prog_w > 1.0 {
                    let fill_r =
                        Rect::from_min_size(bar_r.min, Vec2::new(prog_w, bar_r.height()));
                    ui.painter().rect_filled(
                        fill_r,
                        CornerRadius::same(3),
                        if self.pomodoro.is_break {
                            SKY_CYAN
                        } else {
                            LED_MINT
                        },
                    );
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let play_lbl = if self.pomodoro.running {
                        t(lang, "Jeda", "Pause")
                    } else {
                        t(lang, "Mulai Fokus", "Start")
                    };
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new(play_lbl)
                                    .size(11.5)
                                    .strong()
                                    .color(Color32::BLACK),
                            )
                            .fill(if self.pomodoro.running { AMBER } else { LED_MINT })
                            .corner_radius(CornerRadius::same(7))
                            .min_size(Vec2::new(98.0, 26.0)),
                        )
                        .clicked()
                    {
                        self.pomodoro.running = !self.pomodoro.running;
                        self.pomodoro.last_tick = Instant::now();
                        if self.pomodoro.running {
                            self.scene = if self.pomodoro.is_break {
                                CoolbyScene::Coffee
                            } else {
                                CoolbyScene::Work
                            };
                        }
                    }
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new(t(lang, "Reset", "Reset"))
                                    .size(11.5)
                                    .color(pal.text_secondary),
                            )
                            .fill(pal.bg_card)
                            .stroke(Stroke::new(1.0_f32, pal.border))
                            .corner_radius(CornerRadius::same(7))
                            .min_size(Vec2::new(58.0, 26.0)),
                        )
                        .clicked()
                    {
                        self.pomodoro.remaining_secs = self.pomodoro.total_secs;
                        self.pomodoro.running = false;
                    }
                });
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    for (lbl, mins, is_brk) in [
                        (t(lang, "Fokus 25m", "Focus 25m"), 25u32, false),
                        (t(lang, "Istirahat 5m", "Break 5m"), 5, true),
                        (t(lang, "Panjang 15m", "Long 15m"), 15, true),
                    ] {
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(lbl).size(10.5).color(pal.text_secondary),
                                )
                                .fill(pal.bg_card)
                                .stroke(Stroke::new(1.0_f32, pal.border))
                                .corner_radius(CornerRadius::same(6)),
                            )
                            .clicked()
                        {
                            self.pomodoro.set_preset(mins, is_brk);
                        }
                    }
                });
            });

        ui.add_space(10.0);

        // 2. Live System Monitor (CPU / RAM / Disk arc gauges matching rachmatsumo/coolby)
        ui.label(
            RichText::new(t(lang, "MONITOR SISTEM (LIVE)", "LIVE SYSTEM MONITOR"))
                .size(10.5)
                .strong()
                .color(SKY_CYAN),
        );
        ui.add_space(6.0);
        Frame::new()
            .fill(pal.bg_input)
            .stroke(Stroke::new(1.0_f32, pal.border))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::symmetric(10, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let w = (ui.available_width() - 16.0) / 3.0;
                    draw_arc_gauge(ui, pal, "CPU", self.sys_mon.cpu_pct, LED_MINT, w);
                    draw_arc_gauge(ui, pal, "RAM", self.sys_mon.ram_pct, SKY_CYAN, w);
                    draw_arc_gauge(ui, pal, "DISK", self.sys_mon.disk_pct, AMBER, w);
                });
            });
    }

    fn render_game_tab(&mut self, ui: &mut egui::Ui, pal: &Palette, lang: Lang) {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("TIC-TAC-TOE vs COOLBY")
                    .size(10.5)
                    .strong()
                    .color(LED_MINT),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add(
                        egui::Button::new(
                            RichText::new(t(lang, "Ulang", "Reset"))
                                .size(11.0)
                                .color(pal.text_secondary),
                        )
                        .fill(pal.bg_card)
                        .stroke(Stroke::new(1.0_f32, pal.border))
                        .corner_radius(CornerRadius::same(6)),
                    )
                    .clicked()
                {
                    self.ttt.reset_board();
                    self.scene = CoolbyScene::Game;
                }
            });
        });
        ui.add_space(6.0);
        ui.label(
            RichText::new(format!(
                "{}: {}   •   {}: {}   •   Coolby: {}",
                t(lang, "Anda (X)", "You (X)"),
                self.ttt.player_wins,
                t(lang, "Seri", "Draw"),
                self.ttt.draws,
                self.ttt.coolby_wins
            ))
            .size(11.5)
            .color(pal.text_secondary),
        );
        ui.add_space(8.0);

        let cell_sz = 64.0_f32;
        let mut clicked_cell = None;
        ui.vertical_centered(|ui| {
            for row in 0..3 {
                ui.horizontal(|ui| {
                    let pad = ((ui.available_width() - (cell_sz * 3.0 + 16.0)) * 0.5).max(0.0);
                    ui.add_space(pad);
                    for col in 0..3 {
                        let idx = row * 3 + col;
                        let val = self.ttt.board[idx];
                        let (sym, fg) = match val {
                            1 => ("X", LED_MINT),
                            2 => ("O", AMBER),
                            _ => ("", pal.text_muted),
                        };
                        let btn = egui::Button::new(RichText::new(sym).size(24.0).strong().color(fg))
                            .fill(pal.bg_input)
                            .stroke(Stroke::new(1.0_f32, pal.border_strong))
                            .corner_radius(CornerRadius::same(10))
                            .min_size(Vec2::splat(cell_sz));
                        if ui.add(btn).clicked() && val == 0 && self.ttt.winner.is_none() {
                            clicked_cell = Some(idx);
                        }
                    }
                });
                ui.add_space(4.0);
            }
        });

        if let Some(idx) = clicked_cell {
            self.scene = CoolbyScene::Game;
            if let Some(w) = self.ttt.play_player_move(idx) {
                let msg = match w {
                    1 => t(lang, "Keren! Kamu menang lawan Coolby!", "Awesome! You beat Coolby!"),
                    2 => t(lang, "Hehe, Coolby menang ronde ini! Bip bop.", "Hehe, Coolby wins this round! Beep boop."),
                    _ => t(lang, "Seri! Kita seimbang banget.", "It's a draw! Good match."),
                };
                self.say(msg, CoolbyMood::Happy, 5);
            }
        }

        if let Some(w) = self.ttt.winner {
            ui.add_space(6.0);
            let status_txt = match w {
                1 => t(lang, "Kamu menang!", "You win!"),
                2 => t(lang, "Coolby menang!", "Coolby wins!"),
                _ => t(lang, "Permainan seri!", "It's a draw!"),
            };
            ui.vertical_centered(|ui| {
                ui.label(
                    RichText::new(status_txt)
                        .size(13.0)
                        .strong()
                        .color(if w == 1 { LED_MINT } else { AMBER }),
                );
            });
        }
    }

    fn render_activities_tab(&mut self, ui: &mut egui::Ui, pal: &Palette, lang: Lang) {
        ui.label(
            RichText::new(t(lang, "6 AKTIVITAS OTOMATIS & GAYA", "AUTO ACTIVITIES & SCENES"))
                .size(10.5)
                .strong()
                .color(LED_MINT),
        );
        ui.add_space(4.0);
        ui.checkbox(
            &mut self.auto_activity,
            RichText::new(t(
                lang,
                "Aktivitas otomatis (berganti sendiri setiap ~50 detik)",
                "Auto-cycle activities every ~50s",
            ))
            .size(11.5),
        );
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            for &sc in ALL_SCENES {
                let active = self.scene == sc;
                let btn = egui::Button::new(
                    RichText::new(sc.label(lang)).size(11.0).color(if active {
                        Color32::BLACK
                    } else {
                        pal.text_secondary
                    }),
                )
                .fill(if active { LED_MINT } else { pal.bg_card })
                .stroke(Stroke::new(
                    1.0_f32,
                    if active { LED_MINT } else { pal.border },
                ))
                .corner_radius(CornerRadius::same(8));
                if ui.add(btn).clicked() {
                    self.set_scene(sc, lang);
                }
            }
        });

        ui.add_space(10.0);
        ui.label(
            RichText::new(t(lang, "EFEK CUACA COOLBY", "COOLBY WEATHER EFFECT"))
                .size(10.5)
                .strong()
                .color(SKY_CYAN),
        );
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            for w in [CoolbyWeather::Clear, CoolbyWeather::Cloudy, CoolbyWeather::Rain] {
                let active = self.weather == w;
                let btn = egui::Button::new(
                    RichText::new(w.label(lang)).size(11.0).color(if active {
                        Color32::BLACK
                    } else {
                        pal.text_secondary
                    }),
                )
                .fill(if active { SKY_CYAN } else { pal.bg_card })
                .stroke(Stroke::new(
                    1.0_f32,
                    if active { SKY_CYAN } else { pal.border },
                ))
                .corner_radius(CornerRadius::same(8));
                if ui.add(btn).clicked() {
                    self.weather = w;
                    if w == CoolbyWeather::Rain {
                        self.say(
                            t(
                                lang,
                                "Hujan turun! Payung Coolby sudah terbuka.",
                                "Rain mode on! Coolby's umbrella is up.",
                            ),
                            CoolbyMood::Happy,
                            4,
                        );
                    }
                }
            }
        });

        ui.add_space(10.0);
        if ui
            .add(
                egui::Button::new(
                    RichText::new(t(lang, "Ngobrol dengan Coolby", "Say hi to Coolby"))
                        .size(11.5)
                        .strong()
                        .color(pal.text_primary),
                )
                .fill(pal.bg_card)
                .stroke(Stroke::new(1.0_f32, pal.border_strong))
                .corner_radius(CornerRadius::same(8))
                .min_size(Vec2::new(ui.available_width(), 28.0)),
            )
            .clicked()
        {
            self.say_random_phrase(lang);
        }
    }
}

fn draw_arc_gauge(
    ui: &mut egui::Ui,
    pal: &Palette,
    label: &str,
    pct: f32,
    accent: Color32,
    width: f32,
) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(width.max(70.0), 74.0), Sense::hover());
    let center = Pos2::new(r.center().x, r.top() + 31.0);
    let radius = 23.0_f32;
    let p = ui.painter();

    // Background circle track
    p.circle_stroke(center, radius, Stroke::new(5.0_f32, pal.bg_card));

    // Active progress arc starting from 12 o'clock (-PI/2)
    let frac = (pct / 100.0).clamp(0.0, 1.0);
    let segs = ((frac * 32.0).ceil() as usize).max(1);
    if frac > 0.005 {
        let mut pts = Vec::with_capacity(segs + 1);
        let start = -std::f32::consts::FRAC_PI_2;
        let span = std::f32::consts::TAU * frac;
        for i in 0..=segs {
            let a = start + span * (i as f32 / segs as f32);
            pts.push(Pos2::new(center.x + a.cos() * radius, center.y + a.sin() * radius));
        }
        p.add(egui::Shape::line(pts, Stroke::new(5.0_f32, accent)));
    }

    p.text(
        center,
        Align2::CENTER_CENTER,
        format!("{:.0}%", pct.clamp(0.0, 100.0)),
        FontId::proportional(11.5),
        pal.text_primary,
    );
    p.text(
        Pos2::new(center.x, r.bottom() - 8.0),
        Align2::CENTER_CENTER,
        label,
        FontId::proportional(10.5),
        pal.text_muted,
    );
}

fn floating_pid_file() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("catatan-notebook")
        .join("coolby_float.pid")
}

fn write_floating_pid() {
    let path = floating_pid_file();
    if let Some(p) = path.parent() {
        let _ = std::fs::create_dir_all(p);
    }
    let _ = std::fs::write(path, std::process::id().to_string());
}

fn clear_floating_pid() {
    let _ = std::fs::remove_file(floating_pid_file());
}

/// Returns true if an independent Always-on-Top floating Coolby process is currently alive.
pub fn is_floating_desktop_running() -> bool {
    let path = floating_pid_file();
    let Ok(raw) = std::fs::read_to_string(&path) else {
        return false;
    };
    let Ok(pid) = raw.trim().parse::<u32>() else {
        return false;
    };
    if pid == std::process::id() {
        return false;
    }
    #[cfg(target_os = "linux")]
    let alive = PathBuf::from(format!("/proc/{pid}")).exists();
    #[cfg(all(unix, not(target_os = "linux")))]
    let alive = Command::new("kill")
        .args(["-0", &pid.to_string()])
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    #[cfg(windows)]
    let alive = Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/NH"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).contains(&pid.to_string()))
        .unwrap_or(false);
    if alive {
        true
    } else {
        let _ = std::fs::remove_file(path);
        false
    }
}

/// Spawns Coolby as an independent always-on-top transparent desktop pet process
/// (`catatan --coolby-float`) that stays alive even after My Only Notes closes!
pub fn spawn_floating_desktop_pet() {
    if is_floating_desktop_running() {
        return;
    }
    if let Ok(exe) = std::env::current_exe() {
        let _ = Command::new(exe).arg("--coolby-float").spawn();
    }
}

/// Stops the independent floating Coolby process started by [`spawn_floating_desktop_pet`],
/// so clicking "Float Coolby" again actually turns it back off instead of doing nothing.
pub fn stop_floating_desktop_pet() {
    let path = floating_pid_file();
    if let Ok(raw) = std::fs::read_to_string(&path) {
        if let Ok(pid) = raw.trim().parse::<u32>() {
            #[cfg(unix)]
            let _ = Command::new("kill").arg("-TERM").arg(pid.to_string()).status();
            #[cfg(windows)]
            let _ = Command::new("taskkill")
                .args(["/PID", &pid.to_string(), "/F"])
                .status();
        }
    }
    clear_floating_pid();
}

/// What the main app should do with the floating Coolby process when the main window closes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FloatingExitAction {
    /// Leave everything as-is (do NOT spawn Coolby if floating is off; keep it alive if floating
    /// is on and `keep_floating_on_close` is enabled).
    None,
    /// Stop the already-running floating Coolby so it closes together with the main app.
    StopFloating,
}

/// Decides how `on_exit` handles floating Coolby.
/// Crucially, closing the main app must NEVER spawn a floating Coolby when floating is off —
/// otherwise a Coolby icon unexpectedly appears in the Ubuntu dock on exit.
pub fn floating_exit_action(
    read_only_demo: bool,
    floating_running: bool,
    keep_floating_on_close: bool,
) -> FloatingExitAction {
    if read_only_demo || !floating_running {
        return FloatingExitAction::None;
    }
    if keep_floating_on_close {
        FloatingExitAction::None
    } else {
        FloatingExitAction::StopFloating
    }
}

/// Toggles the floating pet on or off, returning `true` if it is now running.
pub fn toggle_floating_desktop_pet() -> bool {
    if is_floating_desktop_running() {
        stop_floating_desktop_pet();
        false
    } else {
        spawn_floating_desktop_pet();
        true
    }
}

/// Standalone always-on-top transparent desktop Coolby window (`--coolby-float`).
pub struct CoolbyDesktopApp {
    pet: CoolbyPet,
    store: NotebookStore,
    data_file: std::path::PathBuf,
    last_check: Instant,
    fired_alert: Option<(String, String, String, String, String)>,
    expanded: bool,
    tray: std::sync::Arc<crate::tray::TrayShared>,
    shown: bool,
    size_idx: u8,
    last_scale: f32,
}

impl CoolbyDesktopApp {
    pub fn run() -> eframe::Result<()> {
        write_floating_pid();
        let data_file = model::default_data_file();
        let store = NotebookStore::load(&data_file);
        let tray = crate::tray::TrayShared::new(store.coolby_size);
        crate::tray::spawn_tray(tray.clone(), data_file.clone(), store.lang);

        let scale = crate::tray::size_scale(store.coolby_size);
        let mut viewport = egui::ViewportBuilder::default()
            .with_title("Coolby — My Only Notes")
            .with_app_id("coolby-pet")
            .with_inner_size([190.0 * scale, 240.0 * scale])
            .with_decorations(false)
            .with_transparent(true)
            .with_resizable(false)
            .with_window_level(egui::WindowLevel::AlwaysOnTop);

        if let Some(icon) = ubuntu::load_window_icon() {
            viewport = viewport.with_icon(std::sync::Arc::new(icon));
        }

        let options = eframe::NativeOptions {
            viewport,
            ..Default::default()
        };

        eframe::run_native(
            "Coolby",
            options,
            Box::new(move |cc| {
                apply_theme(&cc.egui_ctx, store.dark_mode);
                let mut pet = CoolbyPet::default();
                pet.say(
                    t(
                        store.lang,
                        "Aku tetap mengambang di desktop! Klik aku, atau pakai ikon di system tray.",
                        "Floating on your desktop! Click me, or use the system tray icon.",
                    ),
                    CoolbyMood::Happy,
                    5,
                );
                let size_idx = store.coolby_size;
                Ok(Box::new(Self {
                    pet,
                    store,
                    data_file,
                    last_check: Instant::now(),
                    fired_alert: None,
                    expanded: false,
                    tray,
                    shown: true,
                    size_idx,
                    last_scale: scale,
                }))
            }),
        )
    }

    fn reload_and_check_reminders(&mut self) {
        if self.last_check.elapsed() < Duration::from_secs(8) {
            return;
        }
        self.last_check = Instant::now();
        self.store = NotebookStore::load(&self.data_file);
        let now_str = chrono::Local::now().format("%Y-%m-%d %H:%M").to_string();
        let mut fired = None;
        'scan: for b in &mut self.store.books {
            for s in &mut b.sections {
                for p in &mut s.pages {
                    if let Some(r) = p.reminder.as_mut() {
                        if !r.fired && r.at.as_str() <= now_str.as_str() {
                            r.fired = true;
                            let msg = if r.note.trim().is_empty() {
                                p.title.clone()
                            } else {
                                r.note.clone()
                            };
                            fired = Some((
                                b.id.clone(),
                                s.id.clone(),
                                p.id.clone(),
                                p.title.clone(),
                                msg,
                            ));
                            break 'scan;
                        }
                    }
                }
            }
        }
        if let Some((bid, sid, pid, title, msg)) = fired {
            let _ = self.store.save(&self.data_file);
            ubuntu::send_desktop_notification(&format!("Pengingat: {title}"), &msg);
            self.pet.say(format!("{title}: {msg}"), CoolbyMood::Alert, 20);
            self.fired_alert = Some((bid, sid, pid, title, msg));
        }
    }
}

impl eframe::App for CoolbyDesktopApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        use std::sync::atomic::Ordering;

        self.reload_and_check_reminders();
        ctx.request_repaint_after(Duration::from_millis(33));

        // React to the system tray icon: Quit, Show/Hide, and size changes all come from a
        // background thread via shared atomics, polled here every frame.
        if self.tray.quit.load(Ordering::Relaxed) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        let want_shown = self.tray.visible.load(Ordering::Relaxed);
        if want_shown != self.shown {
            self.shown = want_shown;
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(want_shown));
        }
        // The tray menu and the main app's Settings can both change the size; whichever wins,
        // keep both sides (and the next launch's persisted value) in sync.
        let tray_size = self.tray.size_idx.load(Ordering::Relaxed);
        if tray_size != self.size_idx {
            self.size_idx = tray_size;
        } else if self.store.coolby_size != self.size_idx {
            self.size_idx = self.store.coolby_size;
            self.tray.size_idx.store(self.size_idx, Ordering::Relaxed);
        }
        let scale = crate::tray::size_scale(self.size_idx);

        let pal = apply_theme(ctx, self.store.dark_mode);
        let lang = self.store.lang;

        // Dynamically resize transparent viewport when the quick panel opens/closes or the
        // size changes.
        let want_expanded = self.pet.panel_open;
        if want_expanded != self.expanded || scale != self.last_scale {
            self.expanded = want_expanded;
            self.last_scale = scale;
            let sz = if want_expanded {
                Vec2::new(540.0, 420.0) * scale
            } else {
                Vec2::new(190.0, 240.0) * scale
            };
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(sz));
        }

        let mut upcoming = Vec::new();
        for b in &self.store.books {
            for s in &b.sections {
                for p in &s.pages {
                    if let Some(r) = &p.reminder {
                        if !r.fired {
                            upcoming.push((
                                b.id.clone(),
                                s.id.clone(),
                                p.id.clone(),
                                p.title.clone(),
                                r.at.clone(),
                            ));
                        }
                    }
                }
            }
        }
        upcoming.sort_by(|a, b| a.4.cmp(&b.4));

        let t_sec = self.pet.t0.elapsed().as_secs_f32();
        self.pet.tick_companions(lang, true);
        if t_sec >= self.pet.next_blink {
            self.pet.blink_end = t_sec + 0.14;
            self.pet.next_blink = t_sec + 3.4 + ((t_sec * 17.0).sin().abs() * 2.5);
        }
        let blinking = t_sec < self.pet.blink_end;
        let active_mood = if self.fired_alert.is_some() {
            CoolbyMood::Alert
        } else if Instant::now() < self.pet.mood_until {
            self.pet.mood
        } else {
            CoolbyMood::Normal
        };

        let mut reopen_main = false;
        let mut close_pet = false;
        let mut event = None;

        egui::CentralPanel::default()
            .frame(Frame::NONE.fill(Color32::TRANSPARENT))
            .show(ctx, |ui| {
                ui.horizontal_top(|ui| {
                    // Quick panel on the left when expanded
                    if self.pet.panel_open {
                        Frame::new()
                            .fill(pal.bg_modal)
                            .stroke(Stroke::new(1.2_f32, LED_MINT.linear_multiply(0.6)))
                            .corner_radius(CornerRadius::same(14))
                            .inner_margin(Margin::same(14))
                            .show(ui, |ui| {
                                ui.set_width(325.0 * scale);
                                event = self.pet.render_panel_contents(
                                    ui,
                                    &pal,
                                    lang,
                                    None,
                                    &upcoming,
                                    true,
                                );
                                ui.add_space(8.0);
                                ui.horizontal(|ui| {
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new(t(
                                                    lang,
                                                    "Buka My Only Notes",
                                                    "Open My Only Notes",
                                                ))
                                                .size(12.0)
                                                .strong()
                                                .color(Color32::WHITE),
                                            )
                                            .fill(pal.accent)
                                            .corner_radius(CornerRadius::same(8)),
                                        )
                                        .clicked()
                                    {
                                        reopen_main = true;
                                    }
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new(t(lang, "Tutup Coolby", "Quit Coolby"))
                                                    .size(11.5)
                                                    .color(pal.danger),
                                            )
                                            .fill(pal.danger_soft)
                                            .corner_radius(CornerRadius::same(8)),
                                        )
                                        .clicked()
                                    {
                                        close_pet = true;
                                    }
                                });
                            });
                        ui.add_space(8.0);
                    }

                    // Coolby robot column (drag moves the entire desktop window!)
                    ui.vertical(|ui| {
                        let (rect, resp) = ui.allocate_exact_size(
                            Vec2::new(172.0, 224.0) * scale,
                            Sense::click_and_drag(),
                        );
                        if resp.drag_started() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                        }
                        if resp.clicked() {
                            self.pet.panel_open = !self.pet.panel_open;
                            self.fired_alert = None;
                        }
                        let target_cool = if resp.hovered() && !self.pet.panel_open {
                            1.0
                        } else {
                            0.0
                        };
                        self.pet.hover_cool += (target_cool - self.pet.hover_cool) * 0.22;

                        let sprites = self
                            .pet
                            .sprites
                            .get_or_insert_with(|| CoolbySprites::load(ctx));
                        draw_coolby_sprite(
                            ui.painter(),
                            sprites,
                            rect,
                            t_sec,
                            active_mood,
                            blinking,
                            self.pet.hover_cool,
                            !upcoming.is_empty(),
                            self.pet.scene,
                            self.pet.weather,
                        );
                    });
                });
            });

        if let Some(ev) = event {
            self.store = NotebookStore::load(&self.data_file);
            match ev {
                CoolbyEvent::CreateQuickNote { title, body } => {
                    if let Some(b) = self.store.books.first_mut() {
                        if let Some(s) = b.sections.first_mut() {
                            s.pages.insert(0, model::new_page(title, body));
                            let _ = self.store.save(&self.data_file);
                        }
                    }
                }
                CoolbyEvent::CreateQuickReminder { minutes, text } => {
                    let due = (chrono::Local::now() + chrono::Duration::minutes(minutes))
                        .format("%Y-%m-%d %H:%M")
                        .to_string();
                    if let Some(b) = self.store.books.first_mut() {
                        if let Some(s) = b.sections.first_mut() {
                            let mut p = model::new_page(format!("Pengingat: {text}"), &text);
                            p.reminder = Some(model::PageReminder {
                                at: due,
                                note: text,
                                fired: false,
                            });
                            s.pages.insert(0, p);
                            let _ = self.store.save(&self.data_file);
                        }
                    }
                }
                CoolbyEvent::OpenReminderPage { .. } => {
                    reopen_main = true;
                }
                _ => {}
            }
        }

        if reopen_main {
            if let Ok(exe) = std::env::current_exe() {
                let _ = Command::new(exe).spawn();
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if close_pet {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        clear_floating_pid();
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coolby_default_state_and_speech() {
        let mut pet = CoolbyPet::default();
        assert_eq!(pet.mood, CoolbyMood::Normal);
        pet.say("Pengingat rapat!", CoolbyMood::Alert, 5);
        assert_eq!(pet.mood, CoolbyMood::Alert);
        assert_eq!(pet.speech, "Pengingat rapat!");
    }

    #[test]
    fn exit_never_spawns_coolby_when_floating_is_off() {
        // Even if keep_floating_on_close was previously enabled, closing the app while
        // floating is OFF must do nothing (never spawn Coolby into the dock).
        assert_eq!(
            floating_exit_action(false, false, true),
            FloatingExitAction::None
        );
        assert_eq!(
            floating_exit_action(false, false, false),
            FloatingExitAction::None
        );
        // When floating IS running, honor the keep_floating_on_close preference.
        assert_eq!(
            floating_exit_action(false, true, true),
            FloatingExitAction::None
        );
        assert_eq!(
            floating_exit_action(false, true, false),
            FloatingExitAction::StopFloating
        );
        // Demo / screenshot mode never touches any external floating process.
        assert_eq!(
            floating_exit_action(true, true, false),
            FloatingExitAction::None
        );
    }

    #[test]
    fn tictactoe_ai_blocks_player_and_detects_winners() {
        // Player threatens row 0 (0 and 1); AI must block at index 2!
        let board = [1, 1, 0, 0, 2, 0, 0, 0, 0];
        assert_eq!(TicTacToeState::best_ai_move(&board), Some(2));

        // AI has winning move on row 1 (3 and 4); AI must take 5!
        let board2 = [1, 0, 1, 2, 2, 0, 0, 0, 0];
        assert_eq!(TicTacToeState::best_ai_move(&board2), Some(5));

        let mut game = TicTacToeState::default();
        assert_eq!(game.play_player_move(4), None);
        assert_eq!(game.board[4], 1);
        assert!(game.board.iter().any(|&v| v == 2));
    }

    #[test]
    fn pomodoro_counts_down_and_increments_sessions() {
        let mut p = PomodoroState::default();
        p.set_preset(1, false);
        p.running = true;
        let start = p.last_tick;
        assert!(!p.tick(start + Duration::from_secs(20)));
        assert_eq!(p.remaining_secs, 40);
        assert!(p.tick(start + Duration::from_secs(65)));
        assert_eq!(p.remaining_secs, 0);
        assert!(!p.running);
        assert_eq!(p.completed_focus, 1);
    }
}
