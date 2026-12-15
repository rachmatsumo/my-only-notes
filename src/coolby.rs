use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Color32, CornerRadius, Frame, Id, Key, Margin, Pos2, RichText, Sense, Stroke, TextEdit,
    Vec2,
};

use crate::coolby_art::{draw_coolby_sprite, CoolbySprites};
use crate::i18n::{t, Lang};
use crate::model::{self, NotebookStore};
use crate::theme::{apply_theme, Palette};
use crate::ubuntu;

// Exact Coolby Design System colors matching coolby_preview.png / art.py
const LED_MINT: Color32 = Color32::from_rgb(41, 245, 158);
const AMBER: Color32 = Color32::from_rgb(250, 153, 31);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoolbyMood {
    Normal,
    Happy,
    Alert,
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
    pub panel_open: bool,
    pub quick_title: String,
    pub quick_body: String,
    pub quick_rem_text: String,
    pub quick_rem_mins: i64,
    pub mood: CoolbyMood,
    pub mood_until: Instant,
    pub speech: String,
    pub speech_until: Instant,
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
            panel_open: false,
            quick_title: String::new(),
            quick_body: String::new(),
            quick_rem_text: String::new(),
            quick_rem_mins: 15,
            mood: CoolbyMood::Normal,
            mood_until: now,
            speech: "Halo! Aku Coolby. Klik aku untuk catatan & pengingat cepat.".into(),
            speech_until: now + Duration::from_secs(7),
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
    ) -> Option<CoolbyEvent> {
        let mut event = None;
        let screen = ctx.screen_rect();
        // Authentic 200x260 ratio scaled cleanly to 102x132 inside the main window
        let pet_size = Vec2::new(102.0, 132.0);

        let pos = self.pos.get_or_insert_with(|| {
            Pos2::new(
                (screen.right() - pet_size.x - 16.0).max(20.0),
                (screen.bottom() - pet_size.y - 10.0).max(80.0),
            )
        });
        pos.x = pos
            .x
            .clamp(screen.left() + 8.0, (screen.right() - pet_size.x - 8.0).max(8.0));
        pos.y = pos
            .y
            .clamp(screen.top() + 58.0, (screen.bottom() - pet_size.y - 8.0).max(58.0));
        let cur_pos = *pos;

        let now = Instant::now();
        let t_sec = self.t0.elapsed().as_secs_f32();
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

        // 1. Floating Speech Bubble above Coolby
        if !self.panel_open {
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

        // 2. Draggable Floating Coolby Avatar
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
                );

                resp.on_hover_text(t(
                    lang,
                    "Coolby — Klik untuk Catatan Cepat, Pengingat, atau Lepas ke Desktop",
                    "Coolby — Click for Quick Note, Reminder, or Detach to Desktop",
                ));
            });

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

        ui.add_space(8.0);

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
}
