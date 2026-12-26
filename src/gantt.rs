//! Interactive Gantt Chart & Timeline Scheduler for My Only Notes.
//!
//! Supports:
//! - **Per-note Gantt schedules** (`Page::gantt_tasks`) displayed inline or in dedicated view
//! - **Global Cross-Notebook Timeline** aggregating all Gantt tasks plus notes that have a
//!   `Deadline` metadata field or an active `Reminder`
//! - **Interactive bar drag-to-reschedule**, **right-edge drag-to-resize**, **progress slider**,
//!   **milestone diamonds**, **Today vertical indicator**, **Day / Week / Month zoom**, and
//!   **book filtering**.

use chrono::{Datelike, Duration, Local, NaiveDate, Weekday};
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontId, Frame, Layout, Margin, Pos2, Rect,
    RichText, ScrollArea, Sense, Stroke, TextEdit, Vec2,
};

use crate::i18n::{t, Lang};
use crate::model::{self, GanttTask, NotebookStore, SWATCH_COLORS};
use crate::theme::{parse_hex, Palette};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GanttZoom {
    Day,
    Week,
    Month,
}

impl GanttZoom {
    pub fn day_width(self) -> f32 {
        match self {
            GanttZoom::Day => 34.0,
            GanttZoom::Week => 16.0,
            GanttZoom::Month => 7.5,
        }
    }

    pub fn label(self, lang: Lang) -> &'static str {
        match self {
            GanttZoom::Day => t(lang, "Harian", "Day"),
            GanttZoom::Week => t(lang, "Mingguan", "Week"),
            GanttZoom::Month => t(lang, "Bulanan", "Month"),
        }
    }
}

/// Interactive state for the Gantt chart / Timeline UI (reused for both inline note Gantt and
/// the Global Timeline modal).
pub struct GanttUiState {
    pub zoom: GanttZoom,
    pub filter_book_id: Option<String>,
    pub selected_task_id: Option<String>,
    pub drag_accum_px: f32,
    pub new_title: String,
    pub new_start: String,
    pub new_end: String,
    pub new_owner: String,
    pub new_color: String,
    pub new_milestone: bool,
    pub form_error: Option<String>,
}

impl Default for GanttUiState {
    fn default() -> Self {
        let today = Local::now().date_naive();
        let end = today + Duration::days(3);
        Self {
            zoom: GanttZoom::Day,
            filter_book_id: None,
            selected_task_id: None,
            drag_accum_px: 0.0,
            new_title: String::new(),
            new_start: fmt_date(today),
            new_end: fmt_date(end),
            new_owner: String::new(),
            new_color: "#38BDF8".to_string(),
            new_milestone: false,
            form_error: None,
        }
    }
}

pub fn fmt_date(d: NaiveDate) -> String {
    d.format("%Y-%m-%d").to_string()
}

pub fn parse_date_loose(raw: &str) -> Option<NaiveDate> {
    let trimmed = raw.trim();
    if trimmed.len() >= 10 {
        if let Ok(d) = NaiveDate::parse_from_str(&trimmed[..10], "%Y-%m-%d") {
            return Some(d);
        }
    }
    NaiveDate::parse_from_str(trimmed, "%Y-%m-%d")
        .or_else(|_| NaiveDate::parse_from_str(trimmed, "%d-%m-%Y"))
        .or_else(|_| NaiveDate::parse_from_str(trimmed, "%d/%m/%Y"))
        .ok()
}

/// Inclusive duration in days (minimum 1 day).
pub fn task_duration_days(start: NaiveDate, end: NaiveDate) -> i64 {
    (end - start).num_days().max(0) + 1
}

/// Shifts a task's start & end dates by `delta_days`.
pub fn shift_task_days(task: &mut GanttTask, delta_days: i64) -> bool {
    if delta_days == 0 {
        return false;
    }
    let Some(s) = parse_date_loose(&task.start) else {
        return false;
    };
    let e = parse_date_loose(&task.end).unwrap_or(s).max(s);
    task.start = fmt_date(s + Duration::days(delta_days));
    task.end = fmt_date(e + Duration::days(delta_days));
    true
}

/// Resizes a task's end date by `delta_days`, clamped so `end >= start`.
pub fn resize_task_end_days(task: &mut GanttTask, delta_days: i64) -> bool {
    if delta_days == 0 {
        return false;
    }
    let Some(s) = parse_date_loose(&task.start) else {
        return false;
    };
    let e = parse_date_loose(&task.end).unwrap_or(s).max(s);
    let new_e = (e + Duration::days(delta_days)).max(s);
    if new_e == e {
        return false;
    }
    task.end = fmt_date(new_e);
    true
}

/// Counts total scheduled items across the entire notebook store (Gantt tasks + deadline/reminder notes).
pub fn count_global_timeline_items(store: &NotebookStore) -> usize {
    let mut n = 0usize;
    for b in &store.books {
        for s in &b.sections {
            if s.is_divider {
                continue;
            }
            for p in &s.pages {
                if p.archived {
                    continue;
                }
                n += p.gantt_tasks.len();
                if note_auto_deadline(p).is_some() {
                    n += 1;
                }
            }
        }
    }
    n
}

fn note_auto_deadline(page: &model::Page) -> Option<NaiveDate> {
    for m in &page.meta {
        let k = m.key.trim().to_lowercase();
        if k == "deadline" || k == "due" || k == "tenggat" {
            if let Some(d) = parse_date_loose(&m.value) {
                return Some(d);
            }
        }
    }
    if let Some(rem) = &page.reminder {
        if !rem.fired {
            if let Some(d) = parse_date_loose(&rem.at) {
                return Some(d);
            }
        }
    }
    None
}

/// Action returned by the Global Timeline view (e.g. jump to the owning note).
pub enum GlobalGanttAction {
    JumpToPage {
        book_id: String,
        sec_id: String,
        page_id: String,
    },
}

/// Result returned by [`render_note_gantt`].
pub struct NoteGanttOutcome {
    pub changed: bool,
    pub close_panel: bool,
}

/// Renders an inline interactive Gantt chart for a single note's `gantt_tasks`.
pub fn render_note_gantt(
    ui: &mut egui::Ui,
    pal: &Palette,
    lang: Lang,
    state: &mut GanttUiState,
    tasks: &mut Vec<GanttTask>,
    default_color: &str,
) -> NoteGanttOutcome {
    let mut changed = false;
    let mut close_panel = false;

    Frame::new()
        .fill(pal.bg_card)
        .stroke(Stroke::new(1.0_f32, pal.border_strong))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());

            // Header bar with delete/close actions + zoom controls
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(t(
                        lang,
                        "Jadwal & Timeline (Gantt Chart)",
                        "Schedule & Timeline (Gantt Chart)",
                    ))
                    .size(13.0)
                    .strong()
                    .color(pal.text_primary),
                );
                ui.label(
                    RichText::new(format!("({})", tasks.len()))
                        .size(11.5)
                        .color(pal.text_muted),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    // Close panel button
                    let close_btn = egui::Button::new(
                        RichText::new("×").size(13.0).color(pal.text_muted),
                    )
                    .fill(pal.bg_input)
                    .stroke(Stroke::new(1.0_f32, pal.border))
                    .corner_radius(CornerRadius::same(6));
                    if ui
                        .add(close_btn)
                        .on_hover_text(t(lang, "Tutup panel Gantt", "Hide Gantt panel"))
                        .clicked()
                    {
                        close_panel = true;
                    }

                    // 1-Click Delete entire Gantt Chart from this note
                    if !tasks.is_empty() {
                        let del_all_btn = egui::Button::new(
                            RichText::new(t(lang, "Hapus Gantt", "Delete Gantt"))
                                .size(11.0)
                                .color(pal.danger),
                        )
                        .fill(pal.danger_soft)
                        .stroke(Stroke::new(1.0_f32, pal.danger.linear_multiply(0.45)))
                        .corner_radius(CornerRadius::same(6));
                        if ui
                            .add(del_all_btn)
                            .on_hover_text(t(
                                lang,
                                "Hapus seluruh jadwal Gantt Chart dari catatan ini",
                                "Remove the entire Gantt Chart schedule from this note",
                            ))
                            .clicked()
                        {
                            tasks.clear();
                            state.selected_task_id = None;
                            changed = true;
                            close_panel = true;
                        }
                    }

                    ui.add_space(4.0);
                    for z in [GanttZoom::Month, GanttZoom::Week, GanttZoom::Day] {
                        let active = state.zoom == z;
                        let btn = egui::Button::new(
                            RichText::new(z.label(lang)).size(11.0).color(if active {
                                Color32::WHITE
                            } else {
                                pal.text_secondary
                            }),
                        )
                        .fill(if active { pal.accent } else { pal.bg_input })
                        .stroke(Stroke::new(
                            1.0_f32,
                            if active { pal.accent } else { pal.border },
                        ))
                        .corner_radius(CornerRadius::same(6));
                        if ui.add(btn).clicked() {
                            state.zoom = z;
                        }
                    }
                });
            });

            ui.add_space(8.0);

            // Visual Gantt chart canvas
            if tasks.is_empty() {
                ui.label(
                    RichText::new(t(
                        lang,
                        "Belum ada tugas jadwal. Tambahkan tugas pertama di bawah untuk melihat Gantt chart.",
                        "No schedule tasks yet. Add your first task below to view the Gantt chart.",
                    ))
                    .size(12.0)
                    .color(pal.text_muted),
                );
            } else {
                let mut rows: Vec<DisplayRow> = tasks
                    .iter()
                    .enumerate()
                    .map(|(i, tk)| DisplayRow {
                        row_idx: i,
                        task_id: tk.id.clone(),
                        title: tk.title.clone(),
                        subtitle: tk.owner.clone(),
                        start: parse_date_loose(&tk.start)
                            .unwrap_or_else(|| Local::now().date_naive()),
                        end: parse_date_loose(&tk.end)
                            .unwrap_or_else(|| Local::now().date_naive()),
                        progress: tk.progress,
                        color: parse_hex(&tk.color),
                        milestone: tk.milestone,
                        editable: true,
                        jump: None,
                    })
                    .collect();

                if let Some(ev) = render_timeline_grid(ui, pal, lang, state, &mut rows, 240.0) {
                    match ev {
                        GridEvent::Shift { idx, delta_days } => {
                            if let Some(tk) = tasks.get_mut(idx) {
                                if shift_task_days(tk, delta_days) {
                                    changed = true;
                                }
                            }
                        }
                        GridEvent::ResizeEnd { idx, delta_days } => {
                            if let Some(tk) = tasks.get_mut(idx) {
                                if resize_task_end_days(tk, delta_days) {
                                    changed = true;
                                }
                            }
                        }
                        GridEvent::Select { task_id } => {
                            if state.selected_task_id.as_deref() == Some(task_id.as_str()) {
                                state.selected_task_id = None;
                            } else {
                                state.selected_task_id = Some(task_id);
                            }
                        }
                        GridEvent::Delete { idx } => {
                            if idx < tasks.len() {
                                let removed = tasks.remove(idx);
                                if state.selected_task_id.as_deref() == Some(removed.id.as_str()) {
                                    state.selected_task_id = None;
                                }
                                changed = true;
                            }
                        }
                        GridEvent::Jump { .. } => {}
                    }
                }

                // Inline Quick-Edit Drawer for the selected task
                if let Some(sel_id) = state.selected_task_id.clone() {
                    if let Some(pos) = tasks.iter().position(|t| t.id == sel_id) {
                        ui.add_space(8.0);
                        let mut remove_selected = false;
                        Frame::new()
                            .fill(pal.bg_input)
                            .stroke(Stroke::new(1.0_f32, pal.accent.linear_multiply(0.55)))
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(Margin::symmetric(10, 8))
                            .show(ui, |ui| {
                                let tk = &mut tasks[pos];
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(
                                        RichText::new(t(lang, "Edit Tugas:", "Edit Task:"))
                                            .size(11.5)
                                            .strong()
                                            .color(pal.accent),
                                    );
                                    if ui
                                        .add(
                                            TextEdit::singleline(&mut tk.title)
                                                .desired_width(160.0),
                                        )
                                        .changed()
                                    {
                                        changed = true;
                                    }
                                    ui.label(RichText::new(t(lang, "Mulai:", "Start:")).size(11.0).color(pal.text_muted));
                                    if render_date_picker_button(
                                        ui,
                                        pal,
                                        lang,
                                        ui.make_persistent_id(("gantt_edit_start", &tk.id)),
                                        &mut tk.start,
                                    ) {
                                        if let (Some(s), Some(e)) =
                                            (parse_date_loose(&tk.start), parse_date_loose(&tk.end))
                                        {
                                            if e < s {
                                                tk.end = fmt_date(s);
                                            }
                                        }
                                        changed = true;
                                    }
                                    ui.label(RichText::new(t(lang, "Selesai:", "End:")).size(11.0).color(pal.text_muted));
                                    if render_date_picker_button(
                                        ui,
                                        pal,
                                        lang,
                                        ui.make_persistent_id(("gantt_edit_end", &tk.id)),
                                        &mut tk.end,
                                    ) {
                                        if let (Some(s), Some(e)) =
                                            (parse_date_loose(&tk.start), parse_date_loose(&tk.end))
                                        {
                                            if e < s {
                                                tk.end = fmt_date(s);
                                            }
                                        }
                                        changed = true;
                                    }
                                    ui.label(RichText::new("PIC:").size(11.0).color(pal.text_muted));
                                    if ui
                                        .add(
                                            TextEdit::singleline(&mut tk.owner)
                                                .desired_width(86.0),
                                        )
                                        .changed()
                                    {
                                        changed = true;
                                    }
                                });
                                ui.add_space(4.0);
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(
                                        RichText::new(format!(
                                            "{}: {}%",
                                            t(lang, "Progres", "Progress"),
                                            tk.progress
                                        ))
                                        .size(11.0)
                                        .color(pal.text_secondary),
                                    );
                                    let mut prog = tk.progress as u32;
                                    if ui
                                        .add(egui::Slider::new(&mut prog, 0..=100).show_value(false))
                                        .changed()
                                    {
                                        tk.progress = prog as u8;
                                        changed = true;
                                    }
                                    if ui
                                        .checkbox(
                                            &mut tk.milestone,
                                            RichText::new("Milestone ◆").size(11.0),
                                        )
                                        .changed()
                                    {
                                        changed = true;
                                    }
                                    for (_name, hex) in SWATCH_COLORS.iter().take(6) {
                                        let c = parse_hex(hex);
                                        let (r, resp) =
                                            ui.allocate_exact_size(Vec2::splat(16.0), Sense::click());
                                        ui.painter().circle_filled(r.center(), 6.0, c);
                                        if tk.color.eq_ignore_ascii_case(hex) {
                                            ui.painter().circle_stroke(
                                                r.center(),
                                                7.5,
                                                Stroke::new(1.5_f32, pal.text_primary),
                                            );
                                        }
                                        if resp.clicked() {
                                            tk.color = (*hex).to_string();
                                            changed = true;
                                        }
                                    }
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if ui
                                            .add(
                                                egui::Button::new(
                                                    RichText::new(t(lang, "Hapus", "Delete"))
                                                        .size(11.0)
                                                        .color(pal.danger),
                                                )
                                                .fill(pal.danger_soft)
                                                .corner_radius(CornerRadius::same(6)),
                                            )
                                            .clicked()
                                        {
                                            remove_selected = true;
                                        }
                                        if ui
                                            .add(
                                                egui::Button::new(
                                                    RichText::new(t(lang, "Tutup", "Done"))
                                                        .size(11.0)
                                                        .color(pal.text_secondary),
                                                )
                                                .fill(pal.bg_card)
                                                .corner_radius(CornerRadius::same(6)),
                                            )
                                            .clicked()
                                        {
                                            state.selected_task_id = None;
                                        }
                                    });
                                });
                            });
                        if remove_selected {
                            tasks.remove(pos);
                            state.selected_task_id = None;
                            changed = true;
                        }
                    }
                }
            }

            ui.add_space(8.0);
            ui.add(egui::Separator::default().spacing(4.0));
            ui.add_space(6.0);

            // Quick Add Task Form
            if state.new_color.is_empty() {
                state.new_color = default_color.to_string();
            }
            ui.horizontal_wrapped(|ui| {
                ui.add(
                    TextEdit::singleline(&mut state.new_title)
                        .hint_text(t(lang, "Nama tugas / jadwal baru...", "New task / schedule item..."))
                        .desired_width(185.0),
                );
                if render_date_picker_button(
                    ui,
                    pal,
                    lang,
                    ui.make_persistent_id("gantt_new_start_dp"),
                    &mut state.new_start,
                ) {
                    if let (Some(s), Some(e)) = (
                        parse_date_loose(&state.new_start),
                        parse_date_loose(&state.new_end),
                    ) {
                        if e < s {
                            state.new_end = fmt_date(s);
                        }
                    }
                }
                ui.label(RichText::new("→").color(pal.text_muted));
                if render_date_picker_button(
                    ui,
                    pal,
                    lang,
                    ui.make_persistent_id("gantt_new_end_dp"),
                    &mut state.new_end,
                ) {
                    if let (Some(s), Some(e)) = (
                        parse_date_loose(&state.new_start),
                        parse_date_loose(&state.new_end),
                    ) {
                        if e < s {
                            state.new_end = fmt_date(s);
                        }
                    }
                }
                ui.add(
                    TextEdit::singleline(&mut state.new_owner)
                        .hint_text(t(lang, "PIC (opsional)", "Owner (opt)"))
                        .desired_width(92.0),
                );
                ui.checkbox(
                    &mut state.new_milestone,
                    RichText::new("◆").size(12.0),
                )
                .on_hover_text(t(lang, "Tandai sebagai Milestone", "Mark as Milestone"));

                let can_add = !state.new_title.trim().is_empty();
                if ui
                    .add_enabled(
                        can_add,
                        egui::Button::new(
                            RichText::new(t(lang, "+ Tambah", "+ Add"))
                                .size(11.5)
                                .strong()
                                .color(if can_add { Color32::WHITE } else { pal.text_muted }),
                        )
                        .fill(if can_add { pal.accent } else { pal.bg_input })
                        .corner_radius(CornerRadius::same(7)),
                    )
                    .clicked()
                {
                    match (
                        parse_date_loose(&state.new_start),
                        parse_date_loose(&state.new_end),
                    ) {
                        (Some(s), Some(e)) => {
                            let end_d = if state.new_milestone { s } else { e.max(s) };
                            let col = SWATCH_COLORS[tasks.len() % SWATCH_COLORS.len()].1;
                            tasks.push(GanttTask {
                                id: model::new_id(),
                                title: state.new_title.trim().to_string(),
                                start: fmt_date(s),
                                end: fmt_date(end_d),
                                progress: 0,
                                owner: state.new_owner.trim().to_string(),
                                color: col.to_string(),
                                milestone: state.new_milestone,
                            });
                            state.new_title.clear();
                            state.new_owner.clear();
                            state.new_milestone = false;
                            state.form_error = None;
                            changed = true;
                        }
                        _ => {
                            state.form_error = Some(
                                t(
                                    lang,
                                    "Gunakan format tanggal YYYY-MM-DD (mis. 2026-12-20).",
                                    "Please use YYYY-MM-DD dates (e.g. 2026-12-20).",
                                )
                                .to_string(),
                            );
                        }
                    }
                }
            });
            if let Some(err) = &state.form_error {
                ui.add_space(4.0);
                ui.label(RichText::new(err).size(11.0).color(pal.danger));
            }
        });

    NoteGanttOutcome {
        changed,
        close_panel,
    }
}

/// Renders the Global Cross-Notebook Gantt Timeline Modal aggregating every note's Gantt tasks
/// plus any note that has a `Deadline` metadata field or active `Reminder`.
pub fn render_global_gantt_modal(
    ui: &mut egui::Ui,
    pal: &Palette,
    lang: Lang,
    store: &mut NotebookStore,
    state: &mut GanttUiState,
) -> (bool, Option<GlobalGanttAction>) {
    let mut store_changed = false;
    let mut action = None;

    ui.horizontal(|ui| {
        ui.label(
            RichText::new(t(
                lang,
                "Timeline & Gantt Chart Proyek",
                "Project Timeline & Gantt Chart",
            ))
            .size(18.0)
            .strong()
            .color(pal.text_primary),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            for z in [GanttZoom::Month, GanttZoom::Week, GanttZoom::Day] {
                let active = state.zoom == z;
                let btn = egui::Button::new(
                    RichText::new(z.label(lang)).size(11.5).color(if active {
                        Color32::WHITE
                    } else {
                        pal.text_secondary
                    }),
                )
                .fill(if active { pal.accent } else { pal.bg_card })
                .stroke(Stroke::new(
                    1.0_f32,
                    if active { pal.accent } else { pal.border },
                ))
                .corner_radius(CornerRadius::same(7));
                if ui.add(btn).clicked() {
                    state.zoom = z;
                }
            }
        });
    });
    ui.add_space(4.0);
    ui.label(
        RichText::new(t(
            lang,
            "Menampilkan seluruh jadwal Gantt di catatan Anda, termasuk catatan dengan metadata Deadline atau Pengingat aktif. Seret batang untuk menggeser tanggal, atau klik untuk membuka catatan.",
            "Displays all Gantt tasks across your notes plus notes with Deadline metadata or active Reminders. Drag bars to reschedule, or click to jump to the note.",
        ))
        .size(12.0)
        .color(pal.text_muted),
    );
    ui.add_space(8.0);

    // Book filter pills
    ui.horizontal_wrapped(|ui| {
        let all_active = state.filter_book_id.is_none();
        if ui
            .add(
                egui::Button::new(
                    RichText::new(t(lang, "Semua Buku", "All Books"))
                        .size(11.5)
                        .color(if all_active {
                            Color32::WHITE
                        } else {
                            pal.text_secondary
                        }),
                )
                .fill(if all_active { pal.accent } else { pal.bg_card })
                .corner_radius(CornerRadius::same(8)),
            )
            .clicked()
        {
            state.filter_book_id = None;
        }
        for book in &store.books {
            let active = state.filter_book_id.as_deref() == Some(book.id.as_str());
            if ui
                .add(
                    egui::Button::new(RichText::new(&book.name).size(11.5).color(if active {
                        Color32::WHITE
                    } else {
                        pal.text_secondary
                    }))
                    .fill(if active {
                        parse_hex(&book.color)
                    } else {
                        pal.bg_card
                    })
                    .corner_radius(CornerRadius::same(8)),
                )
                .clicked()
            {
                state.filter_book_id = Some(book.id.clone());
            }
        }
    });

    ui.add_space(10.0);

    // Collect rows across books/sections/pages
    struct RowLocator {
        book_idx: usize,
        sec_idx: usize,
        page_idx: usize,
        task_idx: Option<usize>,
    }
    let mut locators = Vec::new();
    let mut rows = Vec::new();
    for (bi, book) in store.books.iter().enumerate() {
        if let Some(ref fid) = state.filter_book_id {
            if book.id != *fid {
                continue;
            }
        }
        for (si, sec) in book.sections.iter().enumerate() {
            if sec.is_divider {
                continue;
            }
            for (pi, page) in sec.pages.iter().enumerate() {
                if page.archived {
                    continue;
                }
                for (ti, tk) in page.gantt_tasks.iter().enumerate() {
                    let s = parse_date_loose(&tk.start)
                        .unwrap_or_else(|| Local::now().date_naive());
                    let e = parse_date_loose(&tk.end).unwrap_or(s).max(s);
                    let row_idx = rows.len();
                    let sub = if tk.owner.is_empty() {
                        format!("{} › {}", book.name, page.title)
                    } else {
                        format!("{} • {}", tk.owner, page.title)
                    };
                    rows.push(DisplayRow {
                        row_idx,
                        task_id: tk.id.clone(),
                        title: tk.title.clone(),
                        subtitle: sub,
                        start: s,
                        end: e,
                        progress: tk.progress,
                        color: parse_hex(&tk.color),
                        milestone: tk.milestone,
                        editable: true,
                        jump: Some((book.id.clone(), sec.id.clone(), page.id.clone())),
                    });
                    locators.push(RowLocator {
                        book_idx: bi,
                        sec_idx: si,
                        page_idx: pi,
                        task_idx: Some(ti),
                    });
                }
                if let Some(due) = note_auto_deadline(page) {
                    let created_d = parse_date_loose(&page.created)
                        .unwrap_or(due)
                        .min(due);
                    let row_idx = rows.len();
                    rows.push(DisplayRow {
                        row_idx,
                        task_id: format!("deadline-{}", page.id),
                        title: page.title.clone(),
                        subtitle: format!("{} › {} (Deadline)", book.name, sec.name),
                        start: created_d,
                        end: due,
                        progress: 0,
                        color: pal.amber,
                        milestone: created_d == due,
                        editable: false,
                        jump: Some((book.id.clone(), sec.id.clone(), page.id.clone())),
                    });
                    locators.push(RowLocator {
                        book_idx: bi,
                        sec_idx: si,
                        page_idx: pi,
                        task_idx: None,
                    });
                }
            }
        }
    }

    if rows.is_empty() {
        Frame::new()
            .fill(pal.bg_card)
            .stroke(Stroke::new(1.0_f32, pal.border))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::same(24))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.vertical_centered(|ui| {
                    ui.label(
                        RichText::new(t(
                            lang,
                            "Belum ada item jadwal di buku catatan ini.",
                            "No scheduled items yet in this notebook.",
                        ))
                        .size(14.0)
                        .strong()
                        .color(pal.text_secondary),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(t(
                            lang,
                            "Buka catatan mana saja lalu klik tombol 'Gantt' untuk menambahkan tugas & milestone, atau tambahkan metadata 'Deadline'.",
                            "Open any note and click 'Gantt' to add tasks & milestones, or add 'Deadline' metadata.",
                        ))
                        .size(12.0)
                        .color(pal.text_muted),
                    );
                });
            });
    } else if let Some(ev) = render_timeline_grid(ui, pal, lang, state, &mut rows, 360.0) {
        match ev {
            GridEvent::Shift { idx, delta_days } => {
                if let Some(loc) = locators.get(idx) {
                    if let Some(ti) = loc.task_idx {
                        let tk = &mut store.books[loc.book_idx].sections[loc.sec_idx].pages
                            [loc.page_idx]
                            .gantt_tasks[ti];
                        if shift_task_days(tk, delta_days) {
                            store_changed = true;
                        }
                    }
                }
            }
            GridEvent::ResizeEnd { idx, delta_days } => {
                if let Some(loc) = locators.get(idx) {
                    if let Some(ti) = loc.task_idx {
                        let tk = &mut store.books[loc.book_idx].sections[loc.sec_idx].pages
                            [loc.page_idx]
                            .gantt_tasks[ti];
                        if resize_task_end_days(tk, delta_days) {
                            store_changed = true;
                        }
                    }
                }
            }
            GridEvent::Jump {
                book_id,
                sec_id,
                page_id,
            } => {
                action = Some(GlobalGanttAction::JumpToPage {
                    book_id,
                    sec_id,
                    page_id,
                });
            }
            GridEvent::Delete { idx } => {
                if let Some(loc) = locators.get(idx) {
                    if let Some(ti) = loc.task_idx {
                        store.books[loc.book_idx].sections[loc.sec_idx].pages[loc.page_idx]
                            .gantt_tasks
                            .remove(ti);
                        store_changed = true;
                    }
                }
            }
            GridEvent::Select { .. } => {}
        }
    }

    (store_changed, action)
}

pub(crate) fn render_date_picker_button(
    ui: &mut egui::Ui,
    pal: &Palette,
    lang: Lang,
    popup_id: egui::Id,
    date_str: &mut String,
) -> bool {
    let today = Local::now().date_naive();
    let cur = parse_date_loose(date_str).unwrap_or(today);
    let mut picked = false;

    let label = format!("📅 {}", fmt_date(cur));
    let btn_resp = ui
        .add(
            egui::Button::new(
                RichText::new(&label)
                    .size(11.5)
                    .monospace()
                    .color(pal.text_primary),
            )
            .fill(pal.bg_input)
            .stroke(Stroke::new(1.0_f32, pal.border))
            .corner_radius(CornerRadius::same(7))
            .min_size(Vec2::new(104.0, 26.0)),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(t(lang, "Klik untuk pilih tanggal dari kalender", "Click to pick a date"));

    if btn_resp.clicked() {
        ui.ctx()
            .data_mut(|d| d.insert_temp(popup_id, (cur.year(), cur.month())));
        ui.memory_mut(|m| m.toggle_popup(popup_id));
    }

    egui::popup_above_or_below_widget(
        ui,
        popup_id,
        &btn_resp,
        egui::AboveOrBelow::Below,
        egui::PopupCloseBehavior::CloseOnClickOutside,
        |ui| {
            let (mut vy, mut vm) = ui
                .ctx()
                .data(|d| d.get_temp::<(i32, u32)>(popup_id))
                .unwrap_or((cur.year(), cur.month()));

            ui.set_min_width(224.0);
            ui.set_max_width(224.0);

            // Month navigation header
            ui.horizontal(|ui| {
                if ui
                    .small_button("‹")
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    if vm == 1 {
                        vm = 12;
                        vy -= 1;
                    } else {
                        vm -= 1;
                    }
                }
                ui.label(
                    RichText::new(format!("{} {vy}", short_month_label(vm, lang)))
                        .size(12.5)
                        .strong()
                        .color(pal.text_primary),
                );
                if ui
                    .small_button("›")
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    if vm == 12 {
                        vm = 1;
                        vy += 1;
                    } else {
                        vm += 1;
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .small_button(RichText::new(t(lang, "Hari ini", "Today")).color(pal.accent))
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                    {
                        *date_str = fmt_date(today);
                        picked = true;
                        ui.memory_mut(|m| m.close_popup());
                    }
                });
            });

            ui.ctx().data_mut(|d| d.insert_temp(popup_id, (vy, vm)));
            ui.add_space(4.0);

            let cell_w = 30.0_f32;
            let cell_h = 24.0_f32;
            let wds = match lang {
                Lang::Id => ["Sn", "Sl", "Rb", "Km", "Jm", "Sb", "Mg"],
                Lang::En => ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"],
            };
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                for wd in wds {
                    let (r, _) = ui.allocate_exact_size(Vec2::new(cell_w, 16.0), Sense::hover());
                    ui.painter().text(
                        r.center(),
                        Align2::CENTER_CENTER,
                        wd,
                        FontId::proportional(10.0),
                        pal.text_muted,
                    );
                }
            });

            let grid = crate::home::build_calendar_grid(vy, vm);
            for week in grid.chunks(7) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    for cell in week {
                        let (r, resp) =
                            ui.allocate_exact_size(Vec2::new(cell_w, cell_h), Sense::click());
                        if let Some(d) = *cell {
                            let is_sel = d == cur;
                            let is_today = d == today;
                            if is_sel {
                                ui.painter()
                                    .rect_filled(r, CornerRadius::same(6), pal.accent);
                            } else if resp.hovered() {
                                ui.painter()
                                    .rect_filled(r, CornerRadius::same(6), pal.bg_card_hover);
                            }
                            if is_today && !is_sel {
                                ui.painter().rect_stroke(
                                    r,
                                    CornerRadius::same(6),
                                    Stroke::new(1.0_f32, pal.accent),
                                    egui::StrokeKind::Inside,
                                );
                            }
                            ui.painter().text(
                                r.center(),
                                Align2::CENTER_CENTER,
                                d.day().to_string(),
                                FontId::proportional(11.0),
                                if is_sel {
                                    Color32::WHITE
                                } else {
                                    pal.text_primary
                                },
                            );
                            if resp
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                *date_str = fmt_date(d);
                                picked = true;
                                ui.memory_mut(|m| m.close_popup());
                            }
                        }
                    }
                });
            }
        },
    );

    picked
}

fn short_month_label(m: u32, lang: Lang) -> &'static str {
    match (lang, m) {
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

struct DisplayRow {
    row_idx: usize,
    task_id: String,
    title: String,
    subtitle: String,
    start: NaiveDate,
    end: NaiveDate,
    progress: u8,
    color: Color32,
    milestone: bool,
    editable: bool,
    jump: Option<(String, String, String)>,
}

enum GridEvent {
    Shift { idx: usize, delta_days: i64 },
    ResizeEnd { idx: usize, delta_days: i64 },
    Select { task_id: String },
    Delete { idx: usize },
    Jump { book_id: String, sec_id: String, page_id: String },
}

fn render_timeline_grid(
    ui: &mut egui::Ui,
    pal: &Palette,
    lang: Lang,
    state: &mut GanttUiState,
    rows: &mut [DisplayRow],
    max_height: f32,
) -> Option<GridEvent> {
    let today = Local::now().date_naive();
    let min_date = rows
        .iter()
        .map(|r| r.start)
        .min()
        .unwrap_or(today)
        .min(today)
        - Duration::days(3);
    let max_date = rows
        .iter()
        .map(|r| r.end)
        .max()
        .unwrap_or(today + Duration::days(14))
        .max(today + Duration::days(14))
        + Duration::days(7);
    let total_days = ((max_date - min_date).num_days() + 1).clamp(14, 365);

    let day_w = state.zoom.day_width();
    let label_w = 195.0_f32;
    let header_h = 34.0_f32;
    let row_h = 34.0_f32;
    let timeline_w = (total_days as f32 * day_w).max(460.0);
    let total_h = header_h + rows.len() as f32 * row_h + 6.0;

    let mut event: Option<GridEvent> = None;

    Frame::new()
        .fill(pal.bg_canvas)
        .stroke(Stroke::new(1.0_f32, pal.border))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::ZERO)
        .show(ui, |ui| {
            ScrollArea::both()
                .id_salt("gantt_chart_scroll")
                .max_height(max_height)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    let total_w = label_w + timeline_w;
                    let (canvas_r, _) =
                        ui.allocate_exact_size(Vec2::new(total_w, total_h), Sense::hover());
                    let p = ui.painter();

                    // Header strip background
                    let hdr_r = Rect::from_min_size(canvas_r.min, Vec2::new(total_w, header_h));
                    p.rect_filled(hdr_r, CornerRadius::ZERO, pal.bg_sidebar);
                    p.line_segment(
                        [
                            Pos2::new(canvas_r.left(), hdr_r.bottom()),
                            Pos2::new(canvas_r.right(), hdr_r.bottom()),
                        ],
                        Stroke::new(1.0_f32, pal.border_strong),
                    );
                    p.text(
                        Pos2::new(canvas_r.left() + 10.0, hdr_r.center().y),
                        Align2::LEFT_CENTER,
                        t(lang, "Tugas / Jadwal", "Task / Schedule"),
                        FontId::proportional(11.5),
                        pal.text_muted,
                    );

                    let tl_left = canvas_r.left() + label_w;
                    // Vertical gridlines, weekend shading, and date labels
                    for d_i in 0..total_days {
                        let date = min_date + Duration::days(d_i);
                        let x0 = tl_left + d_i as f32 * day_w;
                        let is_weekend = matches!(date.weekday(), Weekday::Sat | Weekday::Sun);
                        if is_weekend {
                            let wk_r = Rect::from_min_max(
                                Pos2::new(x0, hdr_r.bottom()),
                                Pos2::new(x0 + day_w, canvas_r.bottom()),
                            );
                            p.rect_filled(
                                wk_r,
                                CornerRadius::ZERO,
                                Color32::from_rgba_unmultiplied(148, 163, 184, if pal.dark { 12 } else { 20 }),
                            );
                        }
                        let show_line = match state.zoom {
                            GanttZoom::Day => true,
                            GanttZoom::Week => date.weekday() == Weekday::Mon || d_i == 0,
                            GanttZoom::Month => date.day() == 1 || d_i == 0,
                        };
                        if show_line {
                            p.line_segment(
                                [
                                    Pos2::new(x0, hdr_r.bottom()),
                                    Pos2::new(x0, canvas_r.bottom()),
                                ],
                                Stroke::new(1.0_f32, pal.border.linear_multiply(0.55)),
                            );
                            let lbl = match state.zoom {
                                GanttZoom::Day => {
                                    if date.day() == 1 || d_i == 0 {
                                        date.format("%b %d").to_string()
                                    } else {
                                        format!("{}", date.day())
                                    }
                                }
                                GanttZoom::Week => date.format("%b %d").to_string(),
                                GanttZoom::Month => date.format("%b %Y").to_string(),
                            };
                            p.text(
                                Pos2::new(x0 + 4.0, hdr_r.center().y),
                                Align2::LEFT_CENTER,
                                lbl,
                                FontId::proportional(10.5),
                                if date == today {
                                    pal.amber
                                } else {
                                    pal.text_muted
                                },
                            );
                        }
                    }

                    // Separator between left task column and timeline grid
                    p.line_segment(
                        [
                            Pos2::new(tl_left, canvas_r.top()),
                            Pos2::new(tl_left, canvas_r.bottom()),
                        ],
                        Stroke::new(1.0_f32, pal.border_strong),
                    );

                    // Today vertical marker line
                    let today_off = (today - min_date).num_days();
                    if today_off >= 0 && today_off < total_days {
                        let tx = tl_left + (today_off as f32 + 0.5) * day_w;
                        p.line_segment(
                            [Pos2::new(tx, hdr_r.bottom()), Pos2::new(tx, canvas_r.bottom())],
                            Stroke::new(1.6_f32, pal.amber),
                        );
                    }

                    // Render each task row + interactive bar
                    for (i, row) in rows.iter().enumerate() {
                        let y0 = hdr_r.bottom() + i as f32 * row_h;
                        let row_r = Rect::from_min_size(
                            Pos2::new(canvas_r.left(), y0),
                            Vec2::new(total_w, row_h),
                        );
                        if i % 2 == 1 {
                            p.rect_filled(
                                row_r,
                                CornerRadius::ZERO,
                                Color32::from_rgba_unmultiplied(148, 163, 184, if pal.dark { 7 } else { 10 }),
                            );
                        }
                        p.line_segment(
                            [
                                Pos2::new(canvas_r.left(), row_r.bottom()),
                                Pos2::new(canvas_r.right(), row_r.bottom()),
                            ],
                            Stroke::new(0.6_f32, pal.border.linear_multiply(0.45)),
                        );

                        // Left column label + visible 1-click "×" delete button on editable tasks
                        let lbl_r = Rect::from_min_size(
                            Pos2::new(canvas_r.left(), y0),
                            Vec2::new(label_w, row_h),
                        );
                        let is_selected =
                            state.selected_task_id.as_deref() == Some(row.task_id.as_str());
                        if is_selected {
                            p.rect_filled(lbl_r, CornerRadius::ZERO, pal.accent_soft);
                        }
                        let del_r = Rect::from_center_size(
                            Pos2::new(lbl_r.right() - 14.0, lbl_r.center().y),
                            Vec2::splat(18.0),
                        );
                        let lbl_click_r = if row.editable {
                            Rect::from_min_max(
                                lbl_r.min,
                                Pos2::new((lbl_r.right() - 26.0).max(lbl_r.left()), lbl_r.bottom()),
                            )
                        } else {
                            lbl_r
                        };
                        let lbl_resp = ui.interact(
                            lbl_click_r,
                            ui.id().with(("gantt_lbl", &row.task_id, i)),
                            Sense::click(),
                        );
                        let title_y = if row.subtitle.is_empty() {
                            lbl_r.center().y
                        } else {
                            lbl_r.top() + 11.0
                        };
                        let max_title_chars = if row.editable { 20 } else { 24 };
                        p.text(
                            Pos2::new(lbl_r.left() + 10.0, title_y),
                            Align2::LEFT_CENTER,
                            crate::truncate_chars(&row.title, max_title_chars),
                            FontId::proportional(11.8),
                            if is_selected {
                                pal.accent
                            } else {
                                pal.text_primary
                            },
                        );
                        if !row.subtitle.is_empty() {
                            p.text(
                                Pos2::new(lbl_r.left() + 10.0, lbl_r.bottom() - 8.5),
                                Align2::LEFT_CENTER,
                                crate::truncate_chars(&row.subtitle, 22),
                                FontId::proportional(9.8),
                                pal.text_muted,
                            );
                        }
                        if row.editable {
                            let del_resp = ui.interact(
                                del_r,
                                ui.id().with(("gantt_del", &row.task_id, i)),
                                Sense::click(),
                            );
                            if del_resp.hovered() {
                                p.rect_filled(del_r, CornerRadius::same(5), pal.danger_soft);
                            }
                            p.text(
                                del_r.center(),
                                Align2::CENTER_CENTER,
                                "×",
                                FontId::proportional(13.0),
                                if del_resp.hovered() {
                                    pal.danger
                                } else {
                                    pal.text_muted
                                },
                            );
                            if del_resp
                                .on_hover_text(t(lang, "Hapus tugas ini", "Delete this task"))
                                .clicked()
                            {
                                event = Some(GridEvent::Delete { idx: row.row_idx });
                            }
                        }
                        if lbl_resp.clicked() {
                            if let Some((bid, sid, pid)) = &row.jump {
                                event = Some(GridEvent::Jump {
                                    book_id: bid.clone(),
                                    sec_id: sid.clone(),
                                    page_id: pid.clone(),
                                });
                            } else {
                                event = Some(GridEvent::Select {
                                    task_id: row.task_id.clone(),
                                });
                            }
                        }

                        // Compute bar geometry
                        let start_off = (row.start - min_date).num_days().max(0) as f32;
                        let dur_days = task_duration_days(row.start, row.end) as f32;
                        let bx = tl_left + start_off * day_w + 2.0;
                        let bw = (dur_days * day_w - 4.0).max(16.0);
                        let bar_r = Rect::from_min_size(
                            Pos2::new(bx, y0 + 6.0),
                            Vec2::new(bw, row_h - 12.0),
                        );

                        if row.milestone {
                            let c = Pos2::new(tl_left + (start_off + 0.5) * day_w, y0 + row_h * 0.5);
                            let d = 8.5_f32;
                            let pts = vec![
                                Pos2::new(c.x, c.y - d),
                                Pos2::new(c.x + d, c.y),
                                Pos2::new(c.x, c.y + d),
                                Pos2::new(c.x - d, c.y),
                            ];
                            p.add(egui::Shape::convex_polygon(
                                pts,
                                row.color,
                                Stroke::new(1.2_f32, Color32::WHITE),
                            ));
                        } else {
                            // Translucent full bar + solid progress overlay
                            p.rect_filled(
                                bar_r,
                                CornerRadius::same(6),
                                row.color.linear_multiply(0.35),
                            );
                            let prog_frac = if row.progress == 0 {
                                1.0
                            } else {
                                row.progress as f32 / 100.0
                            };
                            let fill_col = if row.progress == 0 {
                                row.color.linear_multiply(0.82)
                            } else {
                                row.color
                            };
                            let prog_r = Rect::from_min_size(
                                bar_r.min,
                                Vec2::new((bar_r.width() * prog_frac).max(4.0), bar_r.height()),
                            );
                            p.rect_filled(prog_r, CornerRadius::same(6), fill_col);
                            p.rect_stroke(
                                bar_r,
                                CornerRadius::same(6),
                                Stroke::new(
                                    if is_selected { 1.8_f32 } else { 1.0_f32 },
                                    if is_selected {
                                        Color32::WHITE
                                    } else {
                                        row.color
                                    },
                                ),
                                egui::StrokeKind::Inside,
                            );
                            if bar_r.width() >= 48.0 {
                                let bar_txt = if row.progress > 0 {
                                    format!("{} ({}%)", crate::truncate_chars(&row.title, 14), row.progress)
                                } else {
                                    crate::truncate_chars(&row.title, 16)
                                };
                                p.text(
                                    Pos2::new(bar_r.left() + 6.0, bar_r.center().y),
                                    Align2::LEFT_CENTER,
                                    bar_txt,
                                    FontId::proportional(10.5),
                                    Color32::from_rgb(12, 18, 28),
                                );
                            }
                        }

                        // Interactive drag-to-move & right-edge resize
                        let hit_r = if row.milestone {
                            Rect::from_center_size(
                                Pos2::new(tl_left + (start_off + 0.5) * day_w, y0 + row_h * 0.5),
                                Vec2::splat(22.0),
                            )
                        } else {
                            bar_r
                        };
                        let resize_r = Rect::from_min_max(
                            Pos2::new((bar_r.right() - 8.0).max(bar_r.left()), bar_r.top()),
                            bar_r.max,
                        );
                        let resize_resp = if row.editable && !row.milestone {
                            Some(ui.interact(
                                resize_r,
                                ui.id().with(("gantt_rsz", &row.task_id, i)),
                                Sense::drag(),
                            ))
                        } else {
                            None
                        };
                        let bar_resp = ui.interact(
                            hit_r,
                            ui.id().with(("gantt_bar", &row.task_id, i)),
                            Sense::click_and_drag(),
                        );

                        if let Some(rr) = resize_resp {
                            if rr.hovered() || rr.dragged() {
                                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                            }
                            if rr.dragged() {
                                state.drag_accum_px += rr.drag_delta().x;
                                let delta_days = (state.drag_accum_px / day_w).trunc() as i64;
                                if delta_days != 0 {
                                    state.drag_accum_px -= delta_days as f32 * day_w;
                                    event = Some(GridEvent::ResizeEnd {
                                        idx: row.row_idx,
                                        delta_days,
                                    });
                                }
                            } else if rr.drag_stopped() {
                                state.drag_accum_px = 0.0;
                            }
                        }

                        if row.editable && bar_resp.dragged() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                            state.drag_accum_px += bar_resp.drag_delta().x;
                            let delta_days = (state.drag_accum_px / day_w).trunc() as i64;
                            if delta_days != 0 {
                                state.drag_accum_px -= delta_days as f32 * day_w;
                                event = Some(GridEvent::Shift {
                                    idx: row.row_idx,
                                    delta_days,
                                });
                            }
                        } else if bar_resp.drag_stopped() {
                            state.drag_accum_px = 0.0;
                        } else if bar_resp.clicked() {
                            if let Some((bid, sid, pid)) = &row.jump {
                                event = Some(GridEvent::Jump {
                                    book_id: bid.clone(),
                                    sec_id: sid.clone(),
                                    page_id: pid.clone(),
                                });
                            } else {
                                event = Some(GridEvent::Select {
                                    task_id: row.task_id.clone(),
                                });
                            }
                        }

                        if row.editable {
                            bar_resp.clone().context_menu(|ui| {
                                if ui
                                    .button(t(lang, "Hapus tugas jadwal", "Delete schedule task"))
                                    .clicked()
                                {
                                    event = Some(GridEvent::Delete { idx: row.row_idx });
                                    ui.close_menu();
                                }
                            });
                        }

                        let days = task_duration_days(row.start, row.end);
                        let tip = format!(
                            "{}\n{} → {} ({} {})\n{}: {}%",
                            row.title,
                            fmt_date(row.start),
                            fmt_date(row.end),
                            days,
                            t(lang, "hari", "days"),
                            t(lang, "Progres", "Progress"),
                            row.progress
                        );
                        bar_resp.on_hover_text(tip);
                    }
                });
        });

    event
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shift_and_resize_gantt_task_dates_cleanly() {
        let mut tk = GanttTask {
            id: "t1".into(),
            title: "Desain UI".into(),
            start: "2026-12-15".into(),
            end: "2026-12-18".into(),
            progress: 40,
            owner: "Abdul".into(),
            color: "#38BDF8".into(),
            milestone: false,
        };
        assert!(shift_task_days(&mut tk, 3));
        assert_eq!(tk.start, "2026-12-18");
        assert_eq!(tk.end, "2026-12-21");

        // Shrinking beyond start date clamps cleanly to start date
        assert!(resize_task_end_days(&mut tk, -10));
        assert_eq!(tk.end, "2026-12-18");
        assert!(resize_task_end_days(&mut tk, 5));
        assert_eq!(tk.end, "2026-12-23");
    }

    #[test]
    fn global_timeline_counts_gantt_tasks_and_deadline_meta() {
        let mut store = model::sample_data();
        let before = count_global_timeline_items(&store);
        let p = &mut store.books[0].sections[0].pages[0];
        p.gantt_tasks.push(GanttTask {
            id: "g1".into(),
            title: "Kickoff".into(),
            start: "2026-12-15".into(),
            end: "2026-12-17".into(),
            progress: 50,
            owner: String::new(),
            color: "#34D399".into(),
            milestone: false,
        });
        p.meta.push(model::NoteMeta {
            key: "Deadline".into(),
            value: "2026-12-25".into(),
        });
        assert_eq!(count_global_timeline_items(&store), before + 2);
    }
}
