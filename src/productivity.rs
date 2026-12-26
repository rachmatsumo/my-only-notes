//! Productivity Suite Extensions for My Only Notes:
//! 1. **Note Templates** (Meeting Notes, Daily Journal, Project Brief, Sprint Retro, Checklist)
//! 2. **Wiki-Links & Backlinks** (`[[Note Title]]` outgoing links + incoming backlinks bar)
//! 3. **Command Palette (`Ctrl+K`)** for instant keyboard navigation across notes & commands.

use chrono::Local;
use eframe::egui::{
    self, Align, Color32, CornerRadius, Frame, Key, Layout, Margin, RichText, ScrollArea, Sense,
    Stroke, TextEdit, Vec2,
};

use crate::i18n::{t, Lang};
use crate::model::{NoteMeta, NotebookStore};
use crate::theme::Palette;

// ============================================================================
// 1. NOTE TEMPLATES
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoteTemplate {
    Meeting,
    DailyJournal,
    ProjectBrief,
    SprintRetro,
    Checklist,
}

impl NoteTemplate {
    pub const ALL: [NoteTemplate; 5] = [
        NoteTemplate::Meeting,
        NoteTemplate::DailyJournal,
        NoteTemplate::ProjectBrief,
        NoteTemplate::SprintRetro,
        NoteTemplate::Checklist,
    ];

    pub fn label(self, lang: Lang) -> &'static str {
        match self {
            NoteTemplate::Meeting => t(lang, "Notulen Rapat (Meeting Notes)", "Meeting Notes"),
            NoteTemplate::DailyJournal => t(lang, "Catatan Harian (Daily Journal)", "Daily Journal"),
            NoteTemplate::ProjectBrief => t(lang, "Brief Proyek (Project Spec)", "Project Brief"),
            NoteTemplate::SprintRetro => t(lang, "Sprint Review & Retro", "Sprint Review & Retro"),
            NoteTemplate::Checklist => t(lang, "Daftar Tugas (Action Checklist)", "Action Checklist"),
        }
    }

    pub fn short_label(self, lang: Lang) -> &'static str {
        match self {
            NoteTemplate::Meeting => t(lang, "Notulen Rapat", "Meeting Notes"),
            NoteTemplate::DailyJournal => t(lang, "Catatan Harian", "Daily Journal"),
            NoteTemplate::ProjectBrief => t(lang, "Brief Proyek", "Project Brief"),
            NoteTemplate::SprintRetro => t(lang, "Sprint Retro", "Sprint Retro"),
            NoteTemplate::Checklist => t(lang, "Daftar Tugas", "Checklist"),
        }
    }

    /// Generates `(title, body, meta)` populated with today's date.
    pub fn build(self, lang: Lang) -> (String, String, Vec<NoteMeta>) {
        let today = Local::now().format("%Y-%m-%d").to_string();
        match self {
            NoteTemplate::Meeting => (
                format!("{} — {today}", t(lang, "Notulen Rapat", "Meeting Notes")),
                t(
                    lang,
                    "# Notulen Rapat\n\n\
                     ## Agenda\n\
                     1. Evaluasi progres minggu ini\n\
                     2. Kendala & solusi\n\
                     3. Langkah selanjutnya\n\n\
                     ## Poin Diskusi & Keputusan\n\
                     - \n\n\
                     ## Action Items (Klik '+ Board' untuk kirim ke Kanban)\n\
                     - [ ] Follow up hasil rapat\n\
                     - [ ] Bagikan ringkasan ke tim\n\n\
                     ## Catatan Terkait\n\
                     - [[Target Minggu Ini]]",
                    "# Meeting Notes\n\n\
                     ## Agenda\n\
                     1. Weekly progress review\n\
                     2. Blockers & decisions\n\
                     3. Next steps\n\n\
                     ## Discussion & Decisions\n\
                     - \n\n\
                     ## Action Items (Click '+ Board' to send to Kanban)\n\
                     - [ ] Follow up on action items\n\
                     - [ ] Share summary with team\n\n\
                     ## Related Notes\n\
                     - [[Target Minggu Ini]]",
                )
                .to_string(),
                vec![
                    NoteMeta { key: "Date".into(), value: today },
                    NoteMeta { key: "Lead By".into(), value: "".into() },
                    NoteMeta { key: "Tag".into(), value: "meeting".into() },
                ],
            ),
            NoteTemplate::DailyJournal => (
                format!("{} — {today}", t(lang, "Jurnal Harian", "Daily Journal")),
                t(
                    lang,
                    "# Fokus Hari Ini\n\n\
                     ## 3 Prioritas Utama\n\
                     - [ ] Prioritas 1\n\
                     - [ ] Prioritas 2\n\
                     - [ ] Prioritas 3\n\n\
                     ## Catatan & Ide Cepat\n\
                     - \n\n\
                     ## Refleksi Sore\n\
                     - Hal yang berjalan baik:\n\
                     - Yang perlu dilanjutkan besok:",
                    "# Today's Focus\n\n\
                     ## Top 3 Priorities\n\
                     - [ ] Priority 1\n\
                     - [ ] Priority 2\n\
                     - [ ] Priority 3\n\n\
                     ## Quick Notes & Ideas\n\
                     - \n\n\
                     ## End-of-Day Reflection\n\
                     - What went well:\n\
                     - Carry over to tomorrow:",
                )
                .to_string(),
                vec![
                    NoteMeta { key: "Date".into(), value: today },
                    NoteMeta { key: "Tag".into(), value: "daily".into() },
                ],
            ),
            NoteTemplate::ProjectBrief => (
                format!("{} — {today}", t(lang, "Brief Proyek", "Project Brief")),
                t(
                    lang,
                    "# Ringkasan Proyek\n\n\
                     ## Tujuan & Latar Belakang\n\
                     Jelaskan masalah yang ingin diselesaikan dan target utamanya.\n\n\
                     ## Ruang Lingkup (Scope)\n\
                     - **Termasuk:** \n\
                     - **Tidak termasuk:** \n\n\
                     ## Milestone & Deliverables\n\
                     - [ ] Riset & spesifikasi awal\n\
                     - [ ] Implementasi inti\n\
                     - [ ] Pengujian & rilis\n\n\
                     ## Risiko & Mitigasi\n\
                     - ",
                    "# Project Brief\n\n\
                     ## Objective & Background\n\
                     Describe the problem being solved and primary goals.\n\n\
                     ## Scope\n\
                     - **In scope:** \n\
                     - **Out of scope:** \n\n\
                     ## Milestones & Deliverables\n\
                     - [ ] Discovery & spec\n\
                     - [ ] Core implementation\n\
                     - [ ] Testing & release\n\n\
                     ## Risks & Mitigation\n\
                     - ",
                )
                .to_string(),
                vec![
                    NoteMeta { key: "Status".into(), value: "Draft".into() },
                    NoteMeta { key: "Tag".into(), value: "project".into() },
                ],
            ),
            NoteTemplate::SprintRetro => (
                format!("Sprint Retro — {today}"),
                t(
                    lang,
                    "# Sprint Review & Retrospective\n\n\
                     ## Yang Berjalan Baik (Keep)\n\
                     - \n\n\
                     ## Yang Perlu Diperbaiki (Improve)\n\
                     - \n\n\
                     ## Action Items Sprint Berikutnya\n\
                     - [ ] \n\
                     - [ ] ",
                    "# Sprint Review & Retrospective\n\n\
                     ## What Went Well (Keep)\n\
                     - \n\n\
                     ## What Can Be Improved\n\
                     - \n\n\
                     ## Action Items for Next Sprint\n\
                     - [ ] \n\
                     - [ ] ",
                )
                .to_string(),
                vec![
                    NoteMeta { key: "Date".into(), value: today },
                    NoteMeta { key: "Tag".into(), value: "sprint".into() },
                ],
            ),
            NoteTemplate::Checklist => (
                format!("{} — {today}", t(lang, "Daftar Tugas", "Action Checklist")),
                t(
                    lang,
                    "# Daftar Tugas\n\n\
                     - [ ] Tugas 1\n\
                     - [ ] Tugas 2\n\
                     - [ ] Tugas 3\n\n\
                     > Tip: Klik **+ Board** di atas untuk langsung mengubah ceklis ini menjadi kartu Kanban.",
                    "# Action Checklist\n\n\
                     - [ ] Task 1\n\
                     - [ ] Task 2\n\
                     - [ ] Task 3\n\n\
                     > Tip: Click **+ Board** above to convert these checklist items into Kanban cards.",
                )
                .to_string(),
                vec![NoteMeta { key: "Tag".into(), value: "tasks".into() }],
            ),
        }
    }
}

// ============================================================================
// 2. WIKI-LINKS & BACKLINKS (`[[Note Title]]`)
// ============================================================================

/// Extracts unique `[[Target]]` (or `[[Target|Alias]]` -> `Target`) wiki-link targets from `body`.
pub fn extract_wiki_links(body: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = body;
    while let Some(start) = rest.find("[[") {
        let after = &rest[start + 2..];
        let Some(end) = after.find("]]") else {
            break;
        };
        let raw = &after[..end];
        if !raw.contains('\n') {
            let target = raw.split('|').next().unwrap_or("").trim();
            if !target.is_empty() && !out.iter().any(|x: &String| x.eq_ignore_ascii_case(target)) {
                out.push(target.to_string());
            }
        }
        rest = &after[end + 2..];
    }
    out
}

#[derive(Debug, Clone)]
pub struct NoteRef {
    pub book_id: String,
    pub section_id: String,
    pub page_id: String,
    pub title: String,
}

/// Finds a non-archived page matching `title` (case-insensitive).
pub fn resolve_wiki_link(store: &NotebookStore, target_title: &str) -> Option<NoteRef> {
    let needle = target_title.trim();
    if needle.is_empty() {
        return None;
    }
    for book in &store.books {
        for sec in &book.sections {
            if sec.is_divider {
                continue;
            }
            for page in &sec.pages {
                if !page.archived && page.title.trim().eq_ignore_ascii_case(needle) {
                    return Some(NoteRef {
                        book_id: book.id.clone(),
                        section_id: sec.id.clone(),
                        page_id: page.id.clone(),
                        title: page.title.clone(),
                    });
                }
            }
        }
    }
    None
}

/// Finds all pages in `store` whose body contains a `[[...]]` link pointing to `page_title`.
pub fn find_backlinks(
    store: &NotebookStore,
    current_page_id: &str,
    page_title: &str,
) -> Vec<NoteRef> {
    let needle = page_title.trim();
    if needle.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for book in &store.books {
        for sec in &book.sections {
            if sec.is_divider {
                continue;
            }
            for page in &sec.pages {
                if page.id == current_page_id || page.archived {
                    continue;
                }
                let text = if page.locked {
                    page.plain.as_deref().unwrap_or("")
                } else {
                    page.body.as_str()
                };
                if extract_wiki_links(text)
                    .iter()
                    .any(|t| t.eq_ignore_ascii_case(needle))
                {
                    out.push(NoteRef {
                        book_id: book.id.clone(),
                        section_id: sec.id.clone(),
                        page_id: page.id.clone(),
                        title: page.title.clone(),
                    });
                }
            }
        }
    }
    out
}

pub enum WikiLinkAction {
    OpenNote(NoteRef),
    CreateLinkedNote(String),
}

/// Renders a compact, high-contrast Wiki-Links & Backlinks strip below the editor whenever the
/// active page has outgoing `[[...]]` links or incoming backlinks.
pub fn render_wikilinks_bar(
    ui: &mut egui::Ui,
    pal: &Palette,
    lang: Lang,
    store: &NotebookStore,
    current_page_id: &str,
    current_title: &str,
    current_body: &str,
) -> Option<WikiLinkAction> {
    let outgoing = extract_wiki_links(current_body);
    let backlinks = find_backlinks(store, current_page_id, current_title);
    if outgoing.is_empty() && backlinks.is_empty() {
        return None;
    }

    let mut action = None;
    ui.add_space(6.0);
    Frame::new()
        .fill(pal.bg_card)
        .stroke(Stroke::new(1.0_f32, pal.border))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(10, 7))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(6.0, 5.0);
                if !outgoing.is_empty() {
                    ui.label(
                        RichText::new(t(lang, "Tautan:", "Links:"))
                            .size(11.0)
                            .strong()
                            .color(pal.text_secondary),
                    );
                    for target in &outgoing {
                        if let Some(nr) = resolve_wiki_link(store, target) {
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(format!("↗ {}", nr.title))
                                            .size(11.0)
                                            .strong()
                                            .color(pal.accent),
                                    )
                                    .fill(pal.accent_soft)
                                    .stroke(Stroke::new(1.0_f32, pal.accent.linear_multiply(0.5)))
                                    .corner_radius(CornerRadius::same(6))
                                    .min_size(Vec2::new(0.0, 22.0)),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                action = Some(WikiLinkAction::OpenNote(nr));
                            }
                        } else if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(format!("+ [[{target}]]"))
                                        .size(11.0)
                                        .color(pal.text_secondary),
                                )
                                .fill(pal.bg_input)
                                .stroke(Stroke::new(1.0_f32, pal.border_strong))
                                .corner_radius(CornerRadius::same(6))
                                .min_size(Vec2::new(0.0, 22.0)),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(t(
                                lang,
                                "Catatan belum ada — klik untuk membuatnya",
                                "Note does not exist yet — click to create it",
                            ))
                            .clicked()
                        {
                            action = Some(WikiLinkAction::CreateLinkedNote(target.clone()));
                        }
                    }
                }

                if !backlinks.is_empty() {
                    if !outgoing.is_empty() {
                        ui.label(RichText::new("│").color(pal.border_strong));
                    }
                    ui.label(
                        RichText::new(t(lang, "Ditautkan dari:", "Backlinks:"))
                            .size(11.0)
                            .strong()
                            .color(pal.emerald),
                    );
                    for bl in &backlinks {
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(format!("↙ {}", bl.title))
                                        .size(11.0)
                                        .strong()
                                        .color(pal.emerald),
                                )
                                .fill(pal.emerald_soft)
                                .stroke(Stroke::new(1.0_f32, pal.emerald.linear_multiply(0.5)))
                                .corner_radius(CornerRadius::same(6))
                                .min_size(Vec2::new(0.0, 22.0)),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                        {
                            action = Some(WikiLinkAction::OpenNote(bl.clone()));
                        }
                    }
                }
            });
        });

    action
}

// ============================================================================
// 3. COMMAND PALETTE (`Ctrl+K`)
// ============================================================================

#[derive(Default)]
pub struct CommandPaletteState {
    pub open: bool,
    pub query: String,
    pub selected_idx: usize,
    pub focus_input: bool,
}

impl CommandPaletteState {
    pub fn toggle(&mut self) {
        self.open = !self.open;
        if self.open {
            self.query.clear();
            self.selected_idx = 0;
            self.focus_input = true;
        }
    }
}

#[derive(Debug, Clone)]
pub enum PaletteAction {
    OpenHome,
    OpenBoard,
    OpenGantt,
    ToggleClaudeTerminal,
    NewBlankNote,
    NewFromTemplate(NoteTemplate),
    ToggleTheme,
    LockAllVault,
    OpenVersionHistory,
    OpenBackupRestore,
    OpenSyncFolderSettings,
    OpenNote(NoteRef),
}

struct PaletteEntry {
    category: &'static str,
    title: String,
    subtitle: String,
    action: PaletteAction,
}

pub fn render_command_palette(
    ctx: &egui::Context,
    pal: &Palette,
    lang: Lang,
    store: &NotebookStore,
    state: &mut CommandPaletteState,
) -> Option<PaletteAction> {
    if !state.open {
        return None;
    }

    if ctx.input(|i| i.key_pressed(Key::Escape)) {
        state.open = false;
        return None;
    }

    let mut entries: Vec<PaletteEntry> = vec![
        PaletteEntry {
            category: "Navigasi",
            title: t(lang, "Buka Home Dashboard", "Go to Home Dashboard").into(),
            subtitle: t(lang, "Ringkasan, alat produktivitas & kalender", "Overview, tools & mini calendar").into(),
            action: PaletteAction::OpenHome,
        },
        PaletteEntry {
            category: "Navigasi",
            title: t(lang, "Buka Task Board (Kanban)", "Open Task Board (Kanban)").into(),
            subtitle: t(lang, "Kelola tugas dalam 4 kolom Kanban", "Manage tasks across 4 Kanban columns").into(),
            action: PaletteAction::OpenBoard,
        },
        PaletteEntry {
            category: "Navigasi",
            title: t(lang, "Buka Timeline / Gantt Chart", "Open Timeline / Gantt Chart").into(),
            subtitle: t(lang, "Jadwal proyek lintas buku catatan", "Cross-notebook project schedule").into(),
            action: PaletteAction::OpenGantt,
        },
        PaletteEntry {
            category: "Navigasi",
            title: t(lang, "Buka / Tutup Claude Terminal (Ctrl+`)", "Toggle Claude Terminal (Ctrl+`)").into(),
            subtitle: t(lang, "Asisten AI terminal terintegrasi", "Integrated AI terminal chat").into(),
            action: PaletteAction::ToggleClaudeTerminal,
        },
        PaletteEntry {
            category: "Catatan",
            title: t(lang, "Buat Catatan Baru (Ctrl+N)", "New Blank Note (Ctrl+N)").into(),
            subtitle: t(lang, "Tambah halaman kosong di bagian aktif", "Create an empty page in active section").into(),
            action: PaletteAction::NewBlankNote,
        },
        PaletteEntry {
            category: "Catatan",
            title: t(lang, "Riwayat Versi Halaman (Snapshots)", "Page Version History (Snapshots)").into(),
            subtitle: t(lang, "Lihat & pulihkan revisi sebelumnya", "Inspect & restore previous revisions").into(),
            action: PaletteAction::OpenVersionHistory,
        },
        PaletteEntry {
            category: "Aksi",
            title: t(lang, "Ganti Mode Gelap / Terang (Ctrl+Shift+D)", "Toggle Dark / Light Mode (Ctrl+Shift+D)").into(),
            subtitle: t(lang, "Ubah tema tampilan aplikasi", "Switch visual theme").into(),
            action: PaletteAction::ToggleTheme,
        },
        PaletteEntry {
            category: "Keamanan",
            title: t(lang, "Kunci Semua Catatan Terenkripsi", "Lock All Encrypted Notes Now").into(),
            subtitle: t(lang, "Tutup semua brankas yang sedang terbuka", "Re-lock all currently unlocked vault pages").into(),
            action: PaletteAction::LockAllVault,
        },
        PaletteEntry {
            category: "Data",
            title: t(lang, "Backup & Restore Data", "Backup & Restore Data").into(),
            subtitle: t(lang, "Cadangkan atau pulihkan seluruh buku catatan", "Export or restore full notebook archive").into(),
            action: PaletteAction::OpenBackupRestore,
        },
        PaletteEntry {
            category: "Data",
            title: t(lang, "Atur Folder Sync / Lokasi Data Kustom", "Configure Custom Sync / Data Folder").into(),
            subtitle: t(lang, "Sinkronkan lewat Google Drive, Syncthing, Nextcloud, atau Git", "Sync via Google Drive, Syncthing, Nextcloud, or Git").into(),
            action: PaletteAction::OpenSyncFolderSettings,
        },
    ];

    for tpl in NoteTemplate::ALL {
        entries.push(PaletteEntry {
            category: "Template",
            title: format!("{} — {}", t(lang, "Template", "Template"), tpl.label(lang)),
            subtitle: t(lang, "Buat halaman baru dari template siap pakai", "Create a new note from template").into(),
            action: PaletteAction::NewFromTemplate(tpl),
        });
    }

    for book in &store.books {
        for sec in &book.sections {
            if sec.is_divider {
                continue;
            }
            for page in &sec.pages {
                if page.archived {
                    continue;
                }
                entries.push(PaletteEntry {
                    category: "Catatan",
                    title: page.title.clone(),
                    subtitle: format!("{} › {}", book.name, sec.name),
                    action: PaletteAction::OpenNote(NoteRef {
                        book_id: book.id.clone(),
                        section_id: sec.id.clone(),
                        page_id: page.id.clone(),
                        title: page.title.clone(),
                    }),
                });
            }
        }
    }

    let q = state.query.trim().to_lowercase();
    let filtered: Vec<&PaletteEntry> = entries
        .iter()
        .filter(|e| {
            if q.is_empty() {
                true
            } else {
                e.title.to_lowercase().contains(&q)
                    || e.subtitle.to_lowercase().contains(&q)
                    || e.category.to_lowercase().contains(&q)
            }
        })
        .take(18)
        .collect();

    if !filtered.is_empty() {
        state.selected_idx = state.selected_idx.min(filtered.len() - 1);
    } else {
        state.selected_idx = 0;
    }

    let mut chosen: Option<PaletteAction> = None;
    let (up, down, enter) = ctx.input(|i| {
        (
            i.key_pressed(Key::ArrowUp),
            i.key_pressed(Key::ArrowDown),
            i.key_pressed(Key::Enter),
        )
    });
    if up && state.selected_idx > 0 {
        state.selected_idx -= 1;
    }
    if down && !filtered.is_empty() && state.selected_idx + 1 < filtered.len() {
        state.selected_idx += 1;
    }
    if enter {
        if let Some(entry) = filtered.get(state.selected_idx) {
            chosen = Some(entry.action.clone());
            state.open = false;
        }
    }

    // Dim backdrop
    let screen = ctx.screen_rect();
    egui::Area::new(egui::Id::new("command_palette_backdrop"))
        .fixed_pos(screen.min)
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            let resp = ui.allocate_response(screen.size(), Sense::click());
            ui.painter()
                .rect_filled(screen, 0.0, Color32::from_black_alpha(if pal.dark { 130 } else { 70 }));
            if resp.clicked() {
                state.open = false;
            }
        });

    let win_w = 560.0_f32.min(screen.width() - 32.0);
    egui::Window::new("command_palette_win")
        .title_bar(false)
        .collapsible(false)
        .resizable(false)
        .fixed_size(Vec2::new(win_w, 420.0))
        .anchor(egui::Align2::CENTER_TOP, Vec2::new(0.0, 68.0))
        .order(egui::Order::Tooltip)
        .frame(
            Frame::new()
                .fill(pal.bg_modal)
                .stroke(Stroke::new(1.2_f32, pal.border_strong))
                .corner_radius(CornerRadius::same(14))
                .inner_margin(Margin::same(14))
                .shadow(ctx.style().visuals.window_shadow),
        )
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("⌘").size(15.0).strong().color(pal.accent));
                let resp = ui.add(
                    TextEdit::singleline(&mut state.query)
                        .hint_text(t(
                            lang,
                            "Cari catatan, template, atau perintah... (↑↓ Enter, Esc tutup)",
                            "Search notes, templates, or commands... (↑↓ Enter, Esc to close)",
                        ))
                        .desired_width(ui.available_width() - 40.0)
                        .margin(Margin::symmetric(8, 7)),
                );
                if state.focus_input {
                    resp.request_focus();
                    state.focus_input = false;
                }
                if resp.changed() {
                    state.selected_idx = 0;
                }
                if ui
                    .add(
                        egui::Button::new(RichText::new("Esc").size(10.5).color(pal.text_secondary))
                            .fill(pal.bg_card)
                            .corner_radius(CornerRadius::same(6)),
                    )
                    .clicked()
                {
                    state.open = false;
                }
            });

            ui.add_space(8.0);
            ui.separator();
            ui.add_space(6.0);

            ScrollArea::vertical()
                .max_height(330.0)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if filtered.is_empty() {
                        ui.add_space(24.0);
                        ui.vertical_centered(|ui| {
                            ui.label(
                                RichText::new(t(lang, "Tidak ada hasil yang cocok.", "No matching results."))
                                    .size(12.5)
                                    .color(pal.text_secondary),
                            );
                        });
                    }
                    for (idx, entry) in filtered.iter().enumerate() {
                        let is_sel = idx == state.selected_idx;
                        let row_fill = if is_sel { pal.accent_soft } else { Color32::TRANSPARENT };
                        let row_stroke = if is_sel {
                            Stroke::new(1.0_f32, pal.accent)
                        } else {
                            Stroke::NONE
                        };
                        let resp = Frame::new()
                            .fill(row_fill)
                            .stroke(row_stroke)
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(Margin::symmetric(10, 7))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    ui.vertical(|ui| {
                                        ui.spacing_mut().item_spacing.y = 1.0;
                                        ui.label(
                                            RichText::new(&entry.title)
                                                .size(12.8)
                                                .strong()
                                                .color(pal.text_primary),
                                        );
                                        ui.label(
                                            RichText::new(&entry.subtitle)
                                                .size(10.8)
                                                .color(pal.text_secondary),
                                        );
                                    });
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        Frame::new()
                                            .fill(pal.bg_card)
                                            .corner_radius(CornerRadius::same(6))
                                            .inner_margin(Margin::symmetric(7, 2))
                                            .show(ui, |ui| {
                                                ui.label(
                                                    RichText::new(entry.category)
                                                        .size(10.0)
                                                        .color(pal.text_secondary),
                                                );
                                            });
                                    });
                                });
                            })
                            .response
                            .interact(Sense::click());
                        if resp.hovered() {
                            state.selected_idx = idx;
                            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        if resp.clicked() {
                            chosen = Some(entry.action.clone());
                            state.open = false;
                        }
                    }
                });
        });

    chosen
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_wikilinks_with_aliases_and_dedupes() {
        let body = "Lihat [[Target Minggu Ini]] dan [[Daftar Belanja|Belanja]] lalu [[target minggu ini]].";
        let links = extract_wiki_links(body);
        assert_eq!(links, vec!["Target Minggu Ini", "Daftar Belanja"]);
    }

    #[test]
    fn templates_generate_non_empty_content() {
        for tpl in NoteTemplate::ALL {
            let (title, body, meta) = tpl.build(Lang::Id);
            assert!(!title.is_empty());
            assert!(!body.is_empty());
            assert!(!meta.is_empty());
        }
    }
}
