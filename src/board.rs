//! Integrated Kanban Task Board (`Notes -> Tasks -> Board -> Timeline / Gantt`).
//!
//! Features:
//! - 4 clean color-coded Kanban columns: **To Do**, **In Progress**, **Review**, **Done**
//! - Convert any Note or its Markdown/HTML checklists into Board task cards
//! - Filter by Project (Notebook) and search query
//! - Interactive Date Picker for due dates, `#tag` labels, and priority badges
//! - 1-click jump back to the linked source Note
//! - 2-way sync to **Timeline / Gantt Chart**: promoting a Board task to Gantt creates/updates
//!   a linked `GanttTask`, and moving columns automatically updates Gantt completion percentage.

use chrono::{Duration, Local};
use eframe::egui::{
    self, Align, Color32, CornerRadius, Frame, Layout, Margin, Pos2, Rect, RichText, ScrollArea,
    Sense, Stroke, TextEdit, Vec2,
};

use crate::gantt;
use crate::i18n::{t, Lang};
use crate::model::{
    self, BoardColumn, BoardPriority, BoardTask, GanttTask, NotebookStore, Page,
};
use crate::theme::{parse_hex, Palette};

/// UI state for the Kanban Board workspace.
pub struct BoardUiState {
    pub filter_book_id: Option<String>,
    pub search_query: String,
    pub editing_task_id: Option<String>,
    /// When `Some(col)`, shows the inline "+ Add task" composer inside that column.
    pub adding_in_col: Option<BoardColumn>,
    pub draft_title: String,
    pub draft_desc: String,
    pub draft_tag: String,
    pub draft_due: String,
    pub draft_priority: BoardPriority,
    pub draft_book_id: Option<String>,
    /// Active drag-and-drop state for moving a card directly across columns.
    pub dragging_task_id: Option<String>,
    pub dragging_task_title: String,
}

impl Default for BoardUiState {
    fn default() -> Self {
        let due = (Local::now().date_naive() + Duration::days(3))
            .format("%Y-%m-%d")
            .to_string();
        Self {
            filter_book_id: None,
            search_query: String::new(),
            editing_task_id: None,
            adding_in_col: None,
            draft_title: String::new(),
            draft_desc: String::new(),
            draft_tag: String::new(),
            draft_due: due,
            draft_priority: BoardPriority::Medium,
            draft_book_id: None,
            dragging_task_id: None,
            dragging_task_title: String::new(),
        }
    }
}

/// Actions emitted by the Kanban Board back to `CatatanApp`.
#[derive(Debug, Clone)]
pub enum BoardAction {
    OpenNote {
        book_id: String,
        section_id: String,
        page_id: String,
    },
    OpenGantt,
    StoreDirty,
    Toast {
        text: String,
        is_error: bool,
    },
}

/// Extracts checklist items (`- [ ] text`, `- [x] text`, `* [ ] text`, or HTML checkboxes)
/// from a note's body text. Returns `(item_text, is_done)` pairs.
pub fn extract_checklist_items(body: &str) -> Vec<(String, bool)> {
    let mut out = Vec::new();
    for raw in body.lines() {
        let trimmed = raw.trim();
        for (pfx, done) in [
            ("- [ ] ", false),
            ("- [x] ", true),
            ("- [X] ", true),
            ("* [ ] ", false),
            ("* [x] ", true),
            ("* [X] ", true),
            ("☐ ", false),
            ("☑ ", true),
        ] {
            if let Some(rest) = trimmed.strip_prefix(pfx) {
                let text = rest.trim();
                if !text.is_empty() {
                    out.push((text.to_string(), done));
                }
                break;
            }
        }
    }
    out
}

/// Counts total open (non-Done) tasks on the Kanban Board.
pub fn count_open_board_tasks(store: &NotebookStore) -> usize {
    store
        .board_tasks
        .iter()
        .filter(|tk| tk.column != BoardColumn::Done)
        .count()
}

/// Counts `(done, total)` tasks on the Kanban Board.
pub fn board_progress(store: &NotebookStore) -> (usize, usize) {
    let total = store.board_tasks.len();
    let done = store
        .board_tasks
        .iter()
        .filter(|tk| tk.column == BoardColumn::Done)
        .count();
    (done, total)
}

/// Counts how many Board tasks are currently linked to `note_id`.
pub fn count_tasks_for_note(store: &NotebookStore, note_id: &str) -> usize {
    store
        .board_tasks
        .iter()
        .filter(|tk| tk.note_id.as_deref() == Some(note_id))
        .count()
}

/// Converts a Note itself into a Kanban Board task card (placed in `To Do`).
pub fn convert_note_to_task(
    store: &mut NotebookStore,
    book_id: &str,
    section_id: &str,
    page: &Page,
) -> BoardTask {
    let mut tag = String::new();
    let mut due = String::new();
    for m in &page.meta {
        let k = m.key.trim().to_lowercase();
        if (k == "tag" || k == "tags" || k == "label") && tag.is_empty() {
            tag = m
                .value
                .split(',')
                .next()
                .unwrap_or("")
                .trim()
                .trim_start_matches('#')
                .to_string();
        }
        if (k == "deadline" || k == "due" || k == "tenggat") && due.is_empty() {
            if let Some(d) = gantt::parse_date_loose(&m.value) {
                due = gantt::fmt_date(d);
            }
        }
    }
    if due.is_empty() {
        if let Some(rem) = &page.reminder {
            if let Some(d) = gantt::parse_date_loose(&rem.at) {
                due = gantt::fmt_date(d);
            }
        }
    }
    let title = if page.title.trim().is_empty() {
        "Tugas Tanpa Judul".to_string()
    } else {
        page.title.trim().to_string()
    };
    let task = BoardTask {
        id: model::new_id(),
        title,
        description: String::new(),
        column: BoardColumn::Todo,
        priority: BoardPriority::Medium,
        tag,
        due_date: due,
        book_id: Some(book_id.to_string()),
        section_id: Some(section_id.to_string()),
        note_id: Some(page.id.clone()),
        gantt_task_id: None,
        created: model::now_stamp(),
    };
    store.board_tasks.insert(0, task.clone());
    task
}

/// Converts all checklist items in a Note's plaintext body into Kanban Board tasks,
/// skipping duplicates that already exist for this note with the same title.
/// Returns the number of newly created tasks.
pub fn convert_note_checklists_to_tasks(
    store: &mut NotebookStore,
    book_id: &str,
    section_id: &str,
    page_id: &str,
    page_title: &str,
    plain_body: &str,
) -> usize {
    let items = extract_checklist_items(plain_body);
    let mut created = 0usize;
    for (text, done) in items {
        let dup = store.board_tasks.iter().any(|tk| {
            tk.note_id.as_deref() == Some(page_id)
                && tk.title.eq_ignore_ascii_case(text.trim())
        });
        if dup {
            continue;
        }
        store.board_tasks.push(BoardTask {
            id: model::new_id(),
            title: text,
            description: format!("Dari: {}", page_title.trim()),
            column: if done {
                BoardColumn::Done
            } else {
                BoardColumn::Todo
            },
            priority: BoardPriority::Medium,
            tag: String::new(),
            due_date: String::new(),
            book_id: Some(book_id.to_string()),
            section_id: Some(section_id.to_string()),
            note_id: Some(page_id.to_string()),
            gantt_task_id: None,
            created: model::now_stamp(),
        });
        created += 1;
    }
    created
}

/// Syncs a Board task's title, due date, and column progress (`0% / 50% / 80% / 100%`)
/// to its linked `GanttTask` if it has one.
pub fn sync_board_task_to_existing_gantt(store: &mut NotebookStore, task_id: &str) {
    let Some(bt) = store.board_tasks.iter().find(|t| t.id == task_id).cloned() else {
        return;
    };
    let Some(gid) = bt.gantt_task_id.as_deref() else {
        return;
    };
    for book in &mut store.books {
        for sec in &mut book.sections {
            for page in &mut sec.pages {
                if let Some(gt) = page.gantt_tasks.iter_mut().find(|g| g.id == gid) {
                    gt.title = bt.title.clone();
                    gt.progress = bt.column.progress_pct();
                    if let Some(due) = gantt::parse_date_loose(&bt.due_date) {
                        gt.end = gantt::fmt_date(due);
                        if let Some(s) = gantt::parse_date_loose(&gt.start) {
                            if s > due {
                                gt.start = gt.end.clone();
                            }
                        }
                    }
                    page.updated = Some(model::now_stamp());
                    return;
                }
            }
        }
    }
}

/// Promotes (or updates) a Board task onto the Timeline / Gantt Chart.
/// Attaches the `GanttTask` to the task's linked source Note, or falls back to the first page
/// in the task's project book (or first available page in the store).
pub fn push_board_task_to_gantt(store: &mut NotebookStore, task_id: &str) -> bool {
    let Some(idx) = store.board_tasks.iter().position(|t| t.id == task_id) else {
        return false;
    };
    if store.board_tasks[idx].gantt_task_id.is_some() {
        sync_board_task_to_existing_gantt(store, task_id);
        return true;
    }

    let bt = store.board_tasks[idx].clone();
    let today = Local::now().date_naive();
    let end_date = gantt::parse_date_loose(&bt.due_date)
        .unwrap_or_else(|| today + Duration::days(3));
    let start_date = if end_date >= today {
        today
    } else {
        end_date - Duration::days(2)
    };
    let color = match bt.column {
        BoardColumn::Todo => "#818CF8",
        BoardColumn::InProgress => "#38BDF8",
        BoardColumn::Review => "#FBBF24",
        BoardColumn::Done => "#34D399",
    };
    let new_gt = GanttTask {
        id: model::new_id(),
        title: bt.title.clone(),
        start: gantt::fmt_date(start_date),
        end: gantt::fmt_date(end_date),
        progress: bt.column.progress_pct(),
        owner: bt.tag.clone(),
        color: color.to_string(),
        milestone: false,
    };
    let gid = new_gt.id.clone();

    // Try exact linked note first
    if let Some(nid) = bt.note_id.as_deref() {
        for book in &mut store.books {
            for sec in &mut book.sections {
                if let Some(page) = sec.pages.iter_mut().find(|p| p.id == nid) {
                    page.gantt_tasks.push(new_gt);
                    page.updated = Some(model::now_stamp());
                    store.board_tasks[idx].gantt_task_id = Some(gid);
                    return true;
                }
            }
        }
    }

    // Fallback: first non-archived page in the task's book, or any book
    let target_bid = bt.book_id.clone();
    for pass in 0..2 {
        for book in &mut store.books {
            if pass == 0 && target_bid.as_deref().is_some() && target_bid.as_deref() != Some(book.id.as_str()) {
                continue;
            }
            for sec in &mut book.sections {
                if sec.is_divider {
                    continue;
                }
                if let Some(page) = sec.pages.iter_mut().find(|p| !p.archived) {
                    let bid = book.id.clone();
                    let sid = sec.id.clone();
                    let pid = page.id.clone();
                    page.gantt_tasks.push(new_gt);
                    page.updated = Some(model::now_stamp());
                    store.board_tasks[idx].book_id = Some(bid);
                    store.board_tasks[idx].section_id = Some(sid);
                    store.board_tasks[idx].note_id = Some(pid);
                    store.board_tasks[idx].gantt_task_id = Some(gid);
                    return true;
                }
            }
        }
    }
    false
}

fn find_note_title(store: &NotebookStore, note_id: &str) -> Option<(String, String, String, String)> {
    for book in &store.books {
        for sec in &book.sections {
            if sec.is_divider {
                continue;
            }
            if let Some(p) = sec.pages.iter().find(|p| p.id == note_id) {
                return Some((
                    book.id.clone(),
                    sec.id.clone(),
                    p.id.clone(),
                    p.title.clone(),
                ));
            }
        }
    }
    None
}

struct ColumnVisuals {
    accent: Color32,
    col_bg: Color32,
    col_border: Color32,
    badge_bg: Color32,
    badge_fg: Color32,
    card_bg: Color32,
    card_border: Color32,
    btn_bg: Color32,
    btn_border: Color32,
    empty_bg: Color32,
}

fn column_visuals(col: BoardColumn, dark: bool) -> ColumnVisuals {
    let accent = match col {
        BoardColumn::Todo => Color32::from_rgb(129, 140, 248),       // Indigo
        BoardColumn::InProgress => Color32::from_rgb(56, 189, 248),  // Sky
        BoardColumn::Review => Color32::from_rgb(245, 158, 11),      // Amber
        BoardColumn::Done => Color32::from_rgb(34, 197, 94),         // Emerald
    };
    let (badge_bg, badge_fg) = if dark {
        match col {
            BoardColumn::Todo => (Color32::from_rgb(41, 44, 69), Color32::from_rgb(180, 188, 255)),
            BoardColumn::InProgress => (Color32::from_rgb(22, 50, 66), Color32::from_rgb(125, 211, 252)),
            BoardColumn::Review => (Color32::from_rgb(62, 46, 20), Color32::from_rgb(253, 214, 99)),
            BoardColumn::Done => (Color32::from_rgb(20, 56, 38), Color32::from_rgb(110, 231, 183)),
        }
    } else {
        match col {
            BoardColumn::Todo => (Color32::from_rgb(228, 231, 255), Color32::from_rgb(67, 56, 202)),
            BoardColumn::InProgress => (Color32::from_rgb(220, 241, 254), Color32::from_rgb(3, 105, 161)),
            BoardColumn::Review => (Color32::from_rgb(254, 240, 199), Color32::from_rgb(180, 83, 9)),
            BoardColumn::Done => (Color32::from_rgb(218, 247, 230), Color32::from_rgb(21, 128, 61)),
        }
    };

    if dark {
        ColumnVisuals {
            accent,
            col_bg: Color32::from_rgb(28, 29, 33),
            col_border: Color32::from_rgb(52, 54, 62),
            badge_bg,
            badge_fg,
            card_bg: Color32::from_rgb(39, 41, 47),
            card_border: Color32::from_rgb(64, 67, 76),
            btn_bg: Color32::from_rgb(48, 51, 59),
            btn_border: Color32::from_rgb(72, 76, 87),
            empty_bg: Color32::from_rgb(24, 25, 29),
        }
    } else {
        ColumnVisuals {
            accent,
            col_bg: Color32::from_rgb(244, 246, 250),
            col_border: Color32::from_rgb(218, 223, 232),
            badge_bg,
            badge_fg,
            card_bg: Color32::WHITE,
            card_border: Color32::from_rgb(212, 217, 226),
            btn_bg: Color32::from_rgb(236, 239, 246),
            btn_border: Color32::from_rgb(206, 212, 224),
            empty_bg: Color32::from_rgb(250, 251, 253),
        }
    }
}

/// Returns `(label, pill_bg, pill_fg, stripe_accent)` with crisp opaque contrast.
fn priority_style(prio: BoardPriority, lang: Lang, dark: bool) -> (&'static str, Color32, Color32, Color32) {
    match prio {
        BoardPriority::High => (
            t(lang, "Tinggi", "High"),
            if dark { Color32::from_rgb(72, 27, 37) } else { Color32::from_rgb(254, 226, 226) },
            if dark { Color32::from_rgb(253, 164, 175) } else { Color32::from_rgb(185, 28, 28) },
            Color32::from_rgb(244, 63, 94),
        ),
        BoardPriority::Medium => (
            t(lang, "Sedang", "Medium"),
            if dark { Color32::from_rgb(66, 47, 18) } else { Color32::from_rgb(254, 243, 199) },
            if dark { Color32::from_rgb(253, 214, 99) } else { Color32::from_rgb(180, 83, 9) },
            Color32::from_rgb(245, 158, 11),
        ),
        BoardPriority::Low => (
            t(lang, "Rendah", "Low"),
            if dark { Color32::from_rgb(22, 50, 68) } else { Color32::from_rgb(224, 242, 254) },
            if dark { Color32::from_rgb(125, 211, 252) } else { Color32::from_rgb(3, 105, 161) },
            Color32::from_rgb(56, 189, 248),
        ),
    }
}

/// Renders the full Kanban Task Board inside the CentralPanel.
pub fn render_board_workspace(
    ctx: &egui::Context,
    pal: &Palette,
    store: &mut NotebookStore,
    state: &mut BoardUiState,
    lang: Lang,
) -> Vec<BoardAction> {
    let mut actions = Vec::new();
    let books_meta: Vec<(String, String, String)> = store
        .books
        .iter()
        .map(|b| (b.id.clone(), b.name.clone(), b.color.clone()))
        .collect();

    let (done_cnt, total_cnt) = board_progress(store);
    let today = Local::now().date_naive();

    egui::CentralPanel::default()
        .frame(
            Frame::new()
                .fill(pal.bg_canvas)
                .inner_margin(Margin::symmetric(18, 14)),
        )
        .show(ctx, |ui| {
            // --- TOP HEADER BAR ---
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(t(lang, "Task Board (Kanban)", "Task Board (Kanban)"))
                                .size(19.0)
                                .strong()
                                .color(pal.text_primary),
                        );
                        if total_cnt > 0 {
                            ui.add_space(6.0);
                            let pct = (done_cnt * 100) / total_cnt;
                            let (prog_bg, prog_fg, prog_border) = if pal.dark {
                                (
                                    Color32::from_rgb(28, 46, 70),
                                    Color32::from_rgb(147, 197, 253),
                                    Color32::from_rgb(52, 92, 142),
                                )
                            } else {
                                (
                                    Color32::from_rgb(224, 238, 255),
                                    Color32::from_rgb(24, 86, 186),
                                    Color32::from_rgb(176, 208, 250),
                                )
                            };
                            Frame::new()
                                .fill(prog_bg)
                                .stroke(Stroke::new(1.0_f32, prog_border))
                                .corner_radius(CornerRadius::same(10))
                                .inner_margin(Margin::symmetric(9, 2))
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new(format!("{done_cnt}/{total_cnt} ({pct}%)"))
                                            .size(11.5)
                                            .strong()
                                            .color(prog_fg),
                                    );
                                });
                        }
                    });
                    ui.label(
                        RichText::new(t(
                            lang,
                            "Kelola catatan & ceklis menjadi tugas terstruktur, lalu sinkronkan ke Timeline / Gantt.",
                            "Organize notes & checklists into actionable tasks and sync with Timeline / Gantt.",
                        ))
                        .size(11.8)
                        .color(pal.text_secondary),
                    );
                });

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    // Open Timeline / Gantt
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new(t(lang, "Timeline / Gantt", "Timeline / Gantt"))
                                    .size(12.0)
                                    .color(pal.text_primary),
                            )
                            .fill(pal.bg_card)
                            .stroke(Stroke::new(1.0_f32, pal.border))
                            .corner_radius(CornerRadius::same(8))
                            .min_size(Vec2::new(0.0, 30.0)),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                    {
                        actions.push(BoardAction::OpenGantt);
                    }

                    // Primary + Tambah Task button
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new(t(lang, "+ Tambah Task", "+ Add Task"))
                                    .size(12.0)
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(pal.accent)
                            .corner_radius(CornerRadius::same(8))
                            .min_size(Vec2::new(0.0, 30.0)),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                    {
                        state.adding_in_col = Some(BoardColumn::Todo);
                        state.editing_task_id = None;
                        state.draft_title.clear();
                        state.draft_desc.clear();
                        state.draft_tag.clear();
                        state.draft_priority = BoardPriority::Medium;
                        state.draft_book_id = state.filter_book_id.clone();
                    }
                });
            });

            ui.add_space(10.0);

            // --- FILTER & PROJECT TOOLBAR ---
            Frame::new()
                .fill(pal.bg_card)
                .stroke(Stroke::new(1.0_f32, pal.border))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(Margin::symmetric(12, 7))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(t(lang, "Proyek:", "Project:"))
                                .size(11.8)
                                .strong()
                                .color(pal.text_secondary),
                        );
                        let cur_book_label = state
                            .filter_book_id
                            .as_deref()
                            .and_then(|bid| {
                                books_meta
                                    .iter()
                                    .find(|(id, _, _)| id == bid)
                                    .map(|(_, n, _)| n.as_str())
                            })
                            .unwrap_or_else(|| t(lang, "Semua Buku", "All Notebooks"));

                        egui::ComboBox::from_id_salt("board_project_filter")
                            .selected_text(cur_book_label)
                            .width(160.0)
                            .show_ui(ui, |ui| {
                                if ui
                                    .selectable_label(
                                        state.filter_book_id.is_none(),
                                        t(lang, "Semua Buku", "All Notebooks"),
                                    )
                                    .clicked()
                                {
                                    state.filter_book_id = None;
                                }
                                for (bid, bname, _) in &books_meta {
                                    if ui
                                        .selectable_label(
                                            state.filter_book_id.as_deref() == Some(bid.as_str()),
                                            bname,
                                        )
                                        .clicked()
                                    {
                                        state.filter_book_id = Some(bid.clone());
                                    }
                                }
                            });

                        ui.add_space(10.0);
                        ui.add(
                            TextEdit::singleline(&mut state.search_query)
                                .hint_text(t(lang, "Cari tugas atau #tag...", "Search tasks or #tag..."))
                                .desired_width(210.0)
                                .margin(Margin::symmetric(8, 5)),
                        );
                        if !state.search_query.is_empty()
                            && ui
                                .add(
                                    egui::Button::new(RichText::new("×").size(12.0))
                                        .fill(pal.bg_input)
                                        .corner_radius(CornerRadius::same(6)),
                                )
                                .clicked()
                        {
                            state.search_query.clear();
                        }

                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(
                                RichText::new(t(
                                    lang,
                                    "Tip: Buka catatan lalu klik '+ Board' untuk konversi otomatis",
                                    "Tip: Open a note and click '+ Board' to convert it into tasks",
                                ))
                                .size(11.2)
                                .color(pal.text_secondary),
                            );
                        });
                    });
                });

            ui.add_space(12.0);

            // --- INLINE EDIT TASK DRAWER (when editing an existing card) ---
            let mut close_editor = false;
            if let Some(edit_id) = state.editing_task_id.clone() {
                if let Some(pos) = store.board_tasks.iter().position(|tk| tk.id == edit_id) {
                    let mut edited = false;
                    let mut delete_this = false;
                    Frame::new()
                        .fill(pal.bg_card)
                        .stroke(Stroke::new(1.2_f32, pal.accent.linear_multiply(0.75)))
                        .corner_radius(CornerRadius::same(12))
                        .inner_margin(Margin::symmetric(14, 10))
                        .show(ui, |ui| {
                            let tk = &mut store.board_tasks[pos];
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(t(lang, "Edit Tugas", "Edit Task"))
                                        .size(13.0)
                                        .strong()
                                        .color(pal.accent),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new(t(lang, "Selesai", "Done"))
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
                                        close_editor = true;
                                    }
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new(t(lang, "Hapus", "Delete"))
                                                    .size(11.5)
                                                    .color(pal.danger),
                                            )
                                            .fill(pal.danger_soft)
                                            .corner_radius(CornerRadius::same(7)),
                                        )
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .clicked()
                                    {
                                        delete_this = true;
                                    }
                                });
                            });
                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(t(lang, "Judul:", "Title:")).size(11.5).color(pal.text_muted));
                                if ui
                                    .add(
                                        TextEdit::singleline(&mut tk.title)
                                            .desired_width(240.0)
                                            .margin(Margin::symmetric(8, 4)),
                                    )
                                    .changed()
                                {
                                    edited = true;
                                }
                                ui.label(RichText::new("Tag:").size(11.5).color(pal.text_muted));
                                if ui
                                    .add(
                                        TextEdit::singleline(&mut tk.tag)
                                            .hint_text("acdm")
                                            .desired_width(90.0)
                                            .margin(Margin::symmetric(6, 4)),
                                    )
                                    .changed()
                                {
                                    edited = true;
                                }
                                ui.label(RichText::new(t(lang, "Tenggat:", "Due:")).size(11.5).color(pal.text_muted));
                                if gantt::render_date_picker_button(
                                    ui,
                                    pal,
                                    lang,
                                    egui::Id::new("board_edit_due_picker").with(&tk.id),
                                    &mut tk.due_date,
                                ) {
                                    edited = true;
                                }
                                if !tk.due_date.is_empty()
                                    && ui
                                        .small_button("×")
                                        .on_hover_text(t(lang, "Hapus tenggat", "Clear due date"))
                                        .clicked()
                                {
                                    tk.due_date.clear();
                                    edited = true;
                                }
                            });
                            ui.add_space(5.0);
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(t(lang, "Status:", "Status:")).size(11.5).color(pal.text_muted));
                                for col in BoardColumn::ALL {
                                    let sel = tk.column == col;
                                    if ui
                                        .selectable_label(sel, col.label())
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .clicked()
                                    {
                                        tk.column = col;
                                        edited = true;
                                    }
                                }
                                ui.add_space(10.0);
                                ui.label(RichText::new(t(lang, "Prioritas:", "Priority:")).size(11.5).color(pal.text_muted));
                                for pr in [BoardPriority::Low, BoardPriority::Medium, BoardPriority::High] {
                                    let (plbl, _, pfg, _) = priority_style(pr, lang, pal.dark);
                                    if ui
                                        .selectable_label(
                                            tk.priority == pr,
                                            RichText::new(plbl).strong().color(pfg),
                                        )
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .clicked()
                                    {
                                        tk.priority = pr;
                                        edited = true;
                                    }
                                }
                            });
                        });
                    if delete_this {
                        store.board_tasks.remove(pos);
                        state.editing_task_id = None;
                        actions.push(BoardAction::StoreDirty);
                    } else if edited {
                        sync_board_task_to_existing_gantt(store, &edit_id);
                        actions.push(BoardAction::StoreDirty);
                    }
                    ui.add_space(10.0);
                } else {
                    state.editing_task_id = None;
                }
            }
            if close_editor {
                state.editing_task_id = None;
            }

            // Single concise onboarding banner when the entire board is empty (replaces 4 repetitive empty boxes)
            if total_cnt == 0 && state.adding_in_col.is_none() {
                Frame::new()
                    .fill(pal.accent_soft)
                    .stroke(Stroke::new(1.0_f32, pal.accent.linear_multiply(0.55)))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(Margin::symmetric(14, 9))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(t(
                                    lang,
                                    "Board masih kosong — klik '+ Tambah Task' di kanan atas, '+' di kolom mana saja, atau buka catatan lalu klik '+ Board' untuk mengubah catatan/ceklis menjadi tugas.",
                                    "Your board is empty — click '+ Add Task' above, '+' on any column, or open a note and click '+ Board' to turn notes & checklists into tasks.",
                                ))
                                .size(11.8)
                                .color(pal.text_primary),
                            );
                        });
                    });
                ui.add_space(10.0);
            }

            // --- 4-COLUMN KANBAN GRID ---
            let avail_w = ui.available_width();
            let avail_h = ui.available_height().max(260.0);
            let gap = 10.0;
            let col_w = ((avail_w - gap * 3.0) / 4.0).max(176.0);
            let col_inner_w = (col_w - 20.0).max(150.0);

            let q = state.search_query.trim().to_lowercase();
            let mut move_req: Option<(String, BoardColumn)> = None;
            let mut delete_req: Option<String> = None;
            let mut gantt_sync_req: Option<String> = None;
            let mut create_req: Option<BoardTask> = None;
            let mut col_rects: Vec<(BoardColumn, Rect)> = Vec::with_capacity(4);
            let pointer_pos = ctx.input(|i| i.pointer.hover_pos().or_else(|| i.pointer.interact_pos()));
            let is_dragging_any = state.dragging_task_id.is_some();

            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for col in BoardColumn::ALL {
                    let cv = column_visuals(col, pal.dark);
                    let col_accent = cv.accent;

                    let col_tasks: Vec<BoardTask> = store
                        .board_tasks
                        .iter()
                        .filter(|tk| {
                            if tk.column != col {
                                return false;
                            }
                            if let Some(fb) = &state.filter_book_id {
                                if tk.book_id.as_deref() != Some(fb.as_str()) {
                                    return false;
                                }
                            }
                            if !q.is_empty() {
                                let m_title = tk.title.to_lowercase().contains(&q);
                                let m_tag = tk.tag.to_lowercase().contains(&q);
                                let m_desc = tk.description.to_lowercase().contains(&q);
                                if !m_title && !m_tag && !m_desc {
                                    return false;
                                }
                            }
                            true
                        })
                        .cloned()
                        .collect();

                    let is_drop_target = is_dragging_any
                        && state
                            .dragging_task_id
                            .as_deref()
                            .and_then(|did| store.board_tasks.iter().find(|t| t.id == did))
                            .map(|t| t.column != col)
                            .unwrap_or(false);
                    let col_resp = Frame::new()
                        .fill(cv.col_bg)
                        .stroke(Stroke::new(
                            if is_drop_target { 1.5_f32 } else { 1.0_f32 },
                            cv.col_border,
                        ))
                        .corner_radius(CornerRadius::same(14))
                        .inner_margin(Margin::symmetric(11, 12))
                        .show(ui, |ui| {
                            ui.vertical(|ui| {
                                ui.set_width(col_inner_w);
                                ui.set_min_height((avail_h - 24.0).max(220.0));

                                // Column header
                                ui.horizontal(|ui| {
                                    let (dr, _) = ui.allocate_exact_size(Vec2::splat(11.0), Sense::hover());
                                    ui.painter().circle_filled(dr.center(), 4.8, col_accent);
                                    ui.label(
                                        RichText::new(col.label())
                                            .size(13.8)
                                            .strong()
                                            .color(pal.text_primary),
                                    );
                                    Frame::new()
                                        .fill(cv.badge_bg)
                                        .corner_radius(CornerRadius::same(9))
                                        .inner_margin(Margin::symmetric(8, 2))
                                        .show(ui, |ui| {
                                            ui.label(
                                                RichText::new(col_tasks.len().to_string())
                                                    .size(11.2)
                                                    .strong()
                                                    .color(cv.badge_fg),
                                            );
                                        });
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if ui
                                            .add(
                                                egui::Button::new(
                                                    RichText::new("+")
                                                        .size(14.0)
                                                        .strong()
                                                        .color(pal.text_primary),
                                                )
                                                .fill(cv.btn_bg)
                                                .stroke(Stroke::new(1.0_f32, cv.btn_border))
                                                .corner_radius(CornerRadius::same(7))
                                                .min_size(Vec2::new(26.0, 24.0)),
                                            )
                                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                                            .on_hover_text(t(lang, "Tambah tugas di kolom ini", "Add task in this column"))
                                            .clicked()
                                        {
                                            state.adding_in_col = Some(col);
                                            state.editing_task_id = None;
                                            state.draft_title.clear();
                                            state.draft_tag.clear();
                                            state.draft_book_id = state.filter_book_id.clone();
                                        }
                                    });
                                });

                                ui.add_space(10.0);

                                // Scrollable cards list
                                let cards_max_h = (avail_h - 74.0).max(140.0);
                                let card_inner_w = (col_inner_w - 28.0).max(120.0);
                                ScrollArea::vertical()
                                    .id_salt(format!("board_col_{:?}", col))
                                    .max_height(cards_max_h)
                                    .auto_shrink([false, false])
                                    .show(ui, |ui| {
                                        ui.spacing_mut().item_spacing.y = 9.0;

                                        if col_tasks.is_empty()
                                            && total_cnt > 0
                                            && state.adding_in_col != Some(col)
                                        {
                                            ui.add_space(10.0);
                                            ui.vertical_centered(|ui| {
                                                ui.label(
                                                    RichText::new(t(
                                                        lang,
                                                        "Seret kartu ke sini",
                                                        "Drop a task here",
                                                    ))
                                                    .size(11.2)
                                                    .color(pal.text_muted),
                                                );
                                            });
                                        }

                                        for tk in &col_tasks {
                                            let is_editing = state.editing_task_id.as_deref() == Some(tk.id.as_str());
                                            let (plbl, pbg, pfg, pstripe) =
                                                priority_style(tk.priority, lang, pal.dark);
                                            let card_border = if is_editing {
                                                Stroke::new(1.5_f32, pal.accent)
                                            } else {
                                                Stroke::new(1.0_f32, cv.card_border)
                                            };
                                            let card_frame = Frame::new()
                                                .fill(cv.card_bg)
                                                .stroke(card_border)
                                                .corner_radius(CornerRadius::same(11))
                                                .inner_margin(Margin {
                                                    left: 13,
                                                    right: 10,
                                                    top: 10,
                                                    bottom: 9,
                                                });

                                            let card_resp = card_frame.show(ui, |ui| {
                                                ui.vertical(|ui| {
                                                    ui.set_width((card_inner_w - 3.0).max(115.0));

                                                    // Title + crisp left drag-grip handle (never overlaps buttons below!)
                                                    let title_rt = if col == BoardColumn::Done {
                                                        RichText::new(&tk.title)
                                                            .size(13.0)
                                                            .strong()
                                                            .strikethrough()
                                                            .color(pal.text_secondary)
                                                    } else {
                                                        RichText::new(&tk.title)
                                                            .size(13.0)
                                                            .strong()
                                                            .color(pal.text_primary)
                                                    };
                                                    ui.horizontal_top(|ui| {
                                                        ui.spacing_mut().item_spacing.x = 6.0;
                                                        // Dedicated 6-dot drag grip handle (easy to grab, never blocks buttons)
                                                        let (grip_r, grip_resp) = ui.allocate_exact_size(
                                                            Vec2::new(14.0, 20.0),
                                                            Sense::drag(),
                                                        );
                                                        let dot_c = if grip_resp.hovered() || grip_resp.dragged() {
                                                            col_accent
                                                        } else {
                                                            pal.text_muted
                                                        };
                                                        for row in 0..3 {
                                                            for col_d in 0..2 {
                                                                ui.painter().circle_filled(
                                                                    Pos2::new(
                                                                        grip_r.left() + 3.5 + col_d as f32 * 5.0,
                                                                        grip_r.top() + 4.5 + row as f32 * 5.0,
                                                                    ),
                                                                    1.3,
                                                                    dot_c,
                                                                );
                                                            }
                                                        }
                                                        let grip_resp = grip_resp
                                                            .on_hover_cursor(egui::CursorIcon::Grab)
                                                            .on_hover_text(t(
                                                                lang,
                                                                "Seret untuk pindah kolom",
                                                                "Drag to move column",
                                                            ));
                                                        if grip_resp.drag_started() {
                                                            state.dragging_task_id = Some(tk.id.clone());
                                                            state.dragging_task_title = tk.title.clone();
                                                        }

                                                        let title_resp = ui
                                                            .add(
                                                                egui::Label::new(title_rt)
                                                                    .wrap()
                                                                    .selectable(false)
                                                                    .sense(Sense::click_and_drag()),
                                                            )
                                                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                                                            .on_hover_text(t(
                                                                lang,
                                                                "Klik untuk edit · Seret untuk pindah kolom",
                                                                "Click to edit · Drag to move column",
                                                            ));
                                                        if title_resp.dragged()
                                                            && state.dragging_task_id.is_none()
                                                            && title_resp.drag_delta().length() > 3.0
                                                        {
                                                            state.dragging_task_id = Some(tk.id.clone());
                                                            state.dragging_task_title = tk.title.clone();
                                                        }
                                                        if title_resp.clicked() {
                                                            state.editing_task_id = Some(tk.id.clone());
                                                            state.adding_in_col = None;
                                                        }
                                                    });

                                                    // Optional description preview
                                                    if !tk.description.trim().is_empty() {
                                                        ui.add_space(2.0);
                                                        ui.add(
                                                            egui::Label::new(
                                                                RichText::new(tk.description.trim())
                                                                    .size(11.0)
                                                                    .color(pal.text_secondary),
                                                            )
                                                            .wrap(),
                                                        );
                                                    }

                                                    // Metadata badges row (priority, #tag, due date)
                                                    ui.add_space(6.0);
                                                    ui.horizontal_wrapped(|ui| {
                                                        ui.spacing_mut().item_spacing = Vec2::new(6.0, 4.0);

                                                        // Priority pill (opaque, high contrast)
                                                        Frame::new()
                                                            .fill(pbg)
                                                            .corner_radius(CornerRadius::same(6))
                                                            .inner_margin(Margin::symmetric(7, 2))
                                                            .show(ui, |ui| {
                                                                ui.label(
                                                                    RichText::new(plbl)
                                                                        .size(10.5)
                                                                        .strong()
                                                                        .color(pfg),
                                                                );
                                                            });

                                                        // #tag pill
                                                        if !tk.tag.trim().is_empty() {
                                                            let tag_txt = format!(
                                                                "#{}",
                                                                tk.tag.trim().trim_start_matches('#')
                                                            );
                                                            let (tbg, tfg) = if pal.dark {
                                                                (Color32::from_rgb(30, 46, 72), Color32::from_rgb(147, 197, 253))
                                                            } else {
                                                                (Color32::from_rgb(226, 238, 255), Color32::from_rgb(29, 78, 216))
                                                            };
                                                            Frame::new()
                                                                .fill(tbg)
                                                                .corner_radius(CornerRadius::same(6))
                                                                .inner_margin(Margin::symmetric(7, 2))
                                                                .show(ui, |ui| {
                                                                    ui.label(
                                                                        RichText::new(tag_txt)
                                                                            .size(10.5)
                                                                            .strong()
                                                                            .color(tfg),
                                                                    );
                                                                });
                                                        }

                                                        // Due date pill
                                                        if !tk.due_date.trim().is_empty() {
                                                            let overdue = col != BoardColumn::Done
                                                                && gantt::parse_date_loose(&tk.due_date)
                                                                    .map(|d| d < today)
                                                                    .unwrap_or(false);
                                                            let (dbg, dfg) = if overdue {
                                                                if pal.dark {
                                                                    (Color32::from_rgb(74, 26, 32), Color32::from_rgb(253, 164, 175))
                                                                } else {
                                                                    (Color32::from_rgb(254, 226, 226), Color32::from_rgb(185, 28, 28))
                                                                }
                                                            } else {
                                                                (cv.btn_bg, pal.text_primary)
                                                            };
                                                            Frame::new()
                                                                .fill(dbg)
                                                                .corner_radius(CornerRadius::same(6))
                                                                .inner_margin(Margin::symmetric(7, 2))
                                                                .show(ui, |ui| {
                                                                    ui.label(
                                                                        RichText::new(&tk.due_date)
                                                                            .size(10.2)
                                                                            .monospace()
                                                                            .color(dfg),
                                                                    );
                                                                });
                                                        }
                                                    });

                                                    // Linked Note chip
                                                    if let Some(nid) = tk.note_id.as_deref() {
                                                        if let Some((bid, sid, pid, ntitle)) =
                                                            find_note_title(store, nid)
                                                        {
                                                            ui.add_space(6.0);
                                                            let short = if ntitle.chars().count() > 24 {
                                                                format!(
                                                                    "↗ {}…",
                                                                    ntitle.chars().take(23).collect::<String>()
                                                                )
                                                            } else {
                                                                format!("↗ {ntitle}")
                                                            };
                                                            let book_col = books_meta
                                                                .iter()
                                                                .find(|(id, _, _)| id == &bid)
                                                                .map(|(_, _, c)| parse_hex(c))
                                                                .unwrap_or(pal.accent);
                                                            let chip_bg = if pal.dark {
                                                                Color32::from_rgb(47, 50, 58)
                                                            } else {
                                                                Color32::from_rgb(242, 245, 250)
                                                            };
                                                            let chip_fg = if pal.dark {
                                                                pal.text_primary
                                                            } else {
                                                                Color32::from_rgb(35, 42, 54)
                                                            };
                                                            if ui
                                                                .add(
                                                                    egui::Button::new(
                                                                        RichText::new(short)
                                                                            .size(10.8)
                                                                            .color(chip_fg),
                                                                    )
                                                                    .fill(chip_bg)
                                                                    .stroke(Stroke::new(1.0_f32, book_col))
                                                                    .corner_radius(CornerRadius::same(6))
                                                                    .min_size(Vec2::new(0.0, 22.0)),
                                                                )
                                                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                                                .on_hover_text(t(
                                                                    lang,
                                                                    "Buka catatan sumber",
                                                                    "Open source note",
                                                                ))
                                                                .clicked()
                                                            {
                                                                actions.push(BoardAction::OpenNote {
                                                                    book_id: bid,
                                                                    section_id: sid,
                                                                    page_id: pid,
                                                                });
                                                            }
                                                        }
                                                    }

                                                    // Quick action footer row: Move ← / →, Sync Timeline, Delete
                                                    ui.add_space(8.0);
                                                    ui.horizontal(|ui| {
                                                        ui.spacing_mut().item_spacing.x = 5.0;
                                                        if let Some(prev_col) = col.prev() {
                                                            if ui
                                                                .add(
                                                                    egui::Button::new(
                                                                        RichText::new("←")
                                                                            .size(12.0)
                                                                            .strong()
                                                                            .color(pal.text_primary),
                                                                    )
                                                                    .fill(cv.btn_bg)
                                                                    .stroke(Stroke::new(1.0_f32, cv.btn_border))
                                                                    .corner_radius(CornerRadius::same(6))
                                                                    .min_size(Vec2::new(26.0, 22.0)),
                                                                )
                                                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                                                .on_hover_text(format!(
                                                                    "{} {}",
                                                                    t(lang, "Pindah ke", "Move to"),
                                                                    prev_col.label()
                                                                ))
                                                                .clicked()
                                                            {
                                                                move_req = Some((tk.id.clone(), prev_col));
                                                            }
                                                        }
                                                        if let Some(next_col) = col.next() {
                                                            if ui
                                                                .add(
                                                                    egui::Button::new(
                                                                        RichText::new("→")
                                                                            .size(12.0)
                                                                            .strong()
                                                                            .color(cv.badge_fg),
                                                                    )
                                                                    .fill(cv.badge_bg)
                                                                    .stroke(Stroke::new(1.0_f32, col_accent))
                                                                    .corner_radius(CornerRadius::same(6))
                                                                    .min_size(Vec2::new(26.0, 22.0)),
                                                                )
                                                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                                                .on_hover_text(format!(
                                                                    "{} {}",
                                                                    t(lang, "Pindah ke", "Move to"),
                                                                    next_col.label()
                                                                ))
                                                                .clicked()
                                                            {
                                                                move_req = Some((tk.id.clone(), next_col));
                                                            }
                                                        }

                                                        let synced = tk.gantt_task_id.is_some();
                                                        let (gbg, gfg, gborder) = if synced {
                                                            if pal.dark {
                                                                (
                                                                    Color32::from_rgb(20, 56, 40),
                                                                    Color32::from_rgb(110, 231, 183),
                                                                    Color32::from_rgb(34, 130, 88),
                                                                )
                                                            } else {
                                                                (
                                                                    Color32::from_rgb(218, 247, 230),
                                                                    Color32::from_rgb(21, 128, 61),
                                                                    Color32::from_rgb(134, 219, 170),
                                                                )
                                                            }
                                                        } else {
                                                            (cv.btn_bg, pal.text_primary, cv.btn_border)
                                                        };
                                                        if ui
                                                            .add(
                                                                egui::Button::new(
                                                                    RichText::new(if synced {
                                                                        "Gantt ✓"
                                                                    } else {
                                                                        "+ Gantt"
                                                                    })
                                                                    .size(10.5)
                                                                    .strong()
                                                                    .color(gfg),
                                                                )
                                                                .fill(gbg)
                                                                .stroke(Stroke::new(1.0_f32, gborder))
                                                                .corner_radius(CornerRadius::same(6))
                                                                .min_size(Vec2::new(0.0, 22.0)),
                                                            )
                                                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                                                            .on_hover_text(t(
                                                                lang,
                                                                "Tambahkan / sinkronkan tugas ini ke Timeline Gantt",
                                                                "Add or sync this task to the Gantt Timeline",
                                                            ))
                                                            .clicked()
                                                        {
                                                            gantt_sync_req = Some(tk.id.clone());
                                                        }

                                                        ui.with_layout(
                                                            Layout::right_to_left(Align::Center),
                                                            |ui| {
                                                                if ui
                                                                    .add(
                                                                        egui::Button::new(
                                                                            RichText::new("×")
                                                                                .size(13.0)
                                                                                .strong()
                                                                                .color(pal.text_secondary),
                                                                        )
                                                                        .fill(cv.btn_bg)
                                                                        .stroke(Stroke::new(1.0_f32, cv.btn_border))
                                                                        .corner_radius(CornerRadius::same(6))
                                                                        .min_size(Vec2::new(22.0, 22.0)),
                                                                    )
                                                                    .on_hover_cursor(
                                                                        egui::CursorIcon::PointingHand,
                                                                    )
                                                                    .on_hover_text(t(lang, "Hapus tugas", "Delete task"))
                                                                    .clicked()
                                                                {
                                                                    delete_req = Some(tk.id.clone());
                                                                }
                                                            },
                                                        );
                                                    });
                                                });
                                            });
                                            // Curved full-edge left priority accent stripe following the card's exact 11px corners
                                            let cr = card_resp.response.rect;
                                            let stripe_clip = Rect::from_min_max(
                                                cr.min,
                                                Pos2::new(cr.left() + 4.5, cr.bottom()),
                                            );
                                            ui.painter().with_clip_rect(stripe_clip).rect_filled(
                                                cr,
                                                CornerRadius::same(11),
                                                pstripe,
                                            );
                                        }

                                        // Inline "+ Add task" form inside this column
                                        if state.adding_in_col == Some(col) {
                                            Frame::new()
                                                .fill(pal.bg_card)
                                                .stroke(Stroke::new(1.2_f32, col_accent))
                                                .corner_radius(CornerRadius::same(10))
                                                .inner_margin(Margin::symmetric(9, 8))
                                                .show(ui, |ui| {
                                                    ui.vertical(|ui| {
                                                        ui.set_width(card_inner_w);
                                                        let title_resp = ui.add(
                                                            TextEdit::singleline(&mut state.draft_title)
                                                                .hint_text(t(
                                                                    lang,
                                                                    "Judul tugas baru...",
                                                                    "New task title...",
                                                                ))
                                                                .desired_width(card_inner_w)
                                                                .margin(Margin::symmetric(7, 5)),
                                                        );
                                                        ui.add_space(4.0);
                                                        ui.horizontal(|ui| {
                                                            ui.add(
                                                                TextEdit::singleline(&mut state.draft_tag)
                                                                    .hint_text("#tag")
                                                                    .desired_width(68.0)
                                                                    .margin(Margin::symmetric(6, 4)),
                                                            );
                                                            gantt::render_date_picker_button(
                                                                ui,
                                                                pal,
                                                                lang,
                                                                egui::Id::new("board_new_due_picker")
                                                                    .with(col),
                                                                &mut state.draft_due,
                                                            );
                                                        });
                                                        ui.add_space(5.0);
                                                        ui.horizontal(|ui| {
                                                            let enter_submit = title_resp.lost_focus()
                                                                && ui.input(|i| i.key_pressed(egui::Key::Enter));
                                                            if (enter_submit
                                                                || ui
                                                                    .add(
                                                                        egui::Button::new(
                                                                            RichText::new(t(
                                                                                lang, "Simpan", "Save",
                                                                            ))
                                                                            .size(11.0)
                                                                            .strong()
                                                                            .color(Color32::WHITE),
                                                                        )
                                                                        .fill(col_accent)
                                                                        .corner_radius(CornerRadius::same(6)),
                                                                    )
                                                                    .on_hover_cursor(
                                                                        egui::CursorIcon::PointingHand,
                                                                    )
                                                                    .clicked())
                                                                && !state.draft_title.trim().is_empty()
                                                            {
                                                                create_req = Some(BoardTask {
                                                                    id: model::new_id(),
                                                                    title: state.draft_title.trim().to_string(),
                                                                    description: state.draft_desc.trim().to_string(),
                                                                    column: col,
                                                                    priority: state.draft_priority,
                                                                    tag: state
                                                                        .draft_tag
                                                                        .trim()
                                                                        .trim_start_matches('#')
                                                                        .to_string(),
                                                                    due_date: state.draft_due.trim().to_string(),
                                                                    book_id: state.draft_book_id.clone().or_else(|| {
                                                                        store.books.first().map(|b| b.id.clone())
                                                                    }),
                                                                    section_id: None,
                                                                    note_id: None,
                                                                    gantt_task_id: None,
                                                                    created: model::now_stamp(),
                                                                });
                                                                state.adding_in_col = None;
                                                                state.draft_title.clear();
                                                                state.draft_tag.clear();
                                                            }
                                                            if ui
                                                                .add(
                                                                    egui::Button::new(
                                                                        RichText::new(t(lang, "Batal", "Cancel"))
                                                                            .size(11.0)
                                                                            .color(pal.text_secondary),
                                                                    )
                                                                    .fill(pal.bg_input)
                                                                    .corner_radius(CornerRadius::same(6)),
                                                                )
                                                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                                                .clicked()
                                                            {
                                                                state.adding_in_col = None;
                                                            }
                                                        });
                                                    });
                                                });
                                        }
                                    });

                            });
                        });
                    // Curved full-edge top accent cap following the column's exact 14px rounded corners
                    let r = col_resp.response.rect;
                    col_rects.push((col, r));
                    let top_clip = Rect::from_min_max(
                        r.min,
                        Pos2::new(r.right(), r.top() + 4.5),
                    );
                    ui.painter().with_clip_rect(top_clip).rect_filled(
                        r,
                        CornerRadius::same(14),
                        col_accent,
                    );
                    // Highlight column border if pointer hovers over it while dragging a card
                    if is_dragging_any {
                        if let Some(pp) = pointer_pos {
                            if r.contains(pp) {
                                ui.painter().rect_stroke(
                                    r,
                                    CornerRadius::same(14),
                                    Stroke::new(2.2_f32, col_accent),
                                    egui::StrokeKind::Inside,
                                );
                            }
                        }
                    }
                }
            });

            // Render floating drag preview pill & commit drop on pointer release
            if let Some(drag_id) = state.dragging_task_id.clone() {
                ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
                if let Some(pp) = pointer_pos {
                    egui::Area::new(egui::Id::new("kanban_drag_ghost"))
                        .fixed_pos(pp + Vec2::new(12.0, 12.0))
                        .order(egui::Order::Tooltip)
                        .interactable(false)
                        .show(ctx, |ui| {
                            Frame::new()
                                .fill(pal.bg_modal)
                                .stroke(Stroke::new(1.5_f32, pal.accent))
                                .corner_radius(CornerRadius::same(9))
                                .inner_margin(Margin::symmetric(10, 6))
                                .shadow(ctx.style().visuals.popup_shadow)
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new(format!("✥ {}", state.dragging_task_title))
                                            .size(12.0)
                                            .strong()
                                            .color(pal.text_primary),
                                    );
                                });
                        });
                }
                if ctx.input(|i| i.pointer.any_released() || !i.pointer.any_down()) {
                    if let Some(pp) = pointer_pos {
                        if let Some((target_col, _)) =
                            col_rects.iter().find(|(_, rect)| rect.contains(pp))
                        {
                            move_req = Some((drag_id, *target_col));
                        }
                    }
                    state.dragging_task_id = None;
                    state.dragging_task_title.clear();
                }
            }

            if let Some(task) = create_req {
                store.board_tasks.push(task);
                actions.push(BoardAction::StoreDirty);
                actions.push(BoardAction::Toast {
                    text: t(lang, "Tugas baru ditambahkan ke Board.", "New task added to Board.")
                        .into(),
                    is_error: false,
                });
            }
            if let Some((tid, new_col)) = move_req {
                if let Some(tk) = store.board_tasks.iter_mut().find(|t| t.id == tid) {
                    tk.column = new_col;
                }
                sync_board_task_to_existing_gantt(store, &tid);
                actions.push(BoardAction::StoreDirty);
            }
            if let Some(tid) = delete_req {
                store.board_tasks.retain(|t| t.id != tid);
                if state.editing_task_id.as_deref() == Some(tid.as_str()) {
                    state.editing_task_id = None;
                }
                actions.push(BoardAction::StoreDirty);
            }
            if let Some(tid) = gantt_sync_req {
                if push_board_task_to_gantt(store, &tid) {
                    actions.push(BoardAction::StoreDirty);
                    actions.push(BoardAction::Toast {
                        text: t(
                            lang,
                            "Tugas disinkronkan ke Timeline / Gantt Chart.",
                            "Task synced to Timeline / Gantt Chart.",
                        )
                        .into(),
                        is_error: false,
                    });
                } else {
                    actions.push(BoardAction::Toast {
                        text: t(
                            lang,
                            "Buat minimal 1 catatan untuk menyimpan jadwal Gantt.",
                            "Create at least 1 note to attach a Gantt schedule.",
                        )
                        .into(),
                        is_error: true,
                    });
                }
            }
        });

    actions
}

/// Draws a crisp vector Kanban Board icon (3 vertical rounded columns) for the sidebar button.
pub fn draw_board_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let w = rect.width();
    let h = rect.height();
    let col_w = (w - 4.0) / 3.0;
    let heights = [h * 0.92, h * 0.62, h * 0.78];
    for (i, ch) in heights.into_iter().enumerate() {
        let x = rect.left() + (col_w + 2.0) * i as f32;
        let r = Rect::from_min_size(Pos2::new(x, rect.top() + 0.5), Vec2::new(col_w, ch));
        painter.rect_filled(r, CornerRadius::same(2), color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_markdown_checklists_for_board() {
        let md = "# Plan\n- [ ] Finalisasi kebutuhan\n- [x] Kick off meeting\n* [ ] Uji integrasi\nNormal line";
        let items = extract_checklist_items(md);
        assert_eq!(
            items,
            vec![
                ("Finalisasi kebutuhan".to_string(), false),
                ("Kick off meeting".to_string(), true),
                ("Uji integrasi".to_string(), false),
            ]
        );
    }

    #[test]
    fn note_checklist_conversion_and_gantt_sync_work() {
        let mut store = model::sample_data();
        let bid = store.books[0].id.clone();
        let sid = store.books[0].sections[0].id.clone();
        let pid = store.books[0].sections[0].pages[0].id.clone();
        let body = "- [ ] Task Satu\n- [x] Task Dua";
        let added = convert_note_checklists_to_tasks(&mut store, &bid, &sid, &pid, "Welcome", body);
        assert_eq!(added, 2);
        // Re-running skips duplicates
        let added2 = convert_note_checklists_to_tasks(&mut store, &bid, &sid, &pid, "Welcome", body);
        assert_eq!(added2, 0);

        let tid = store.board_tasks.last().unwrap().id.clone();
        assert!(push_board_task_to_gantt(&mut store, &tid));
        let gid = store.board_tasks.last().unwrap().gantt_task_id.clone().unwrap();
        assert!(store.books[0].sections[0].pages[0]
            .gantt_tasks
            .iter()
            .any(|g| g.id == gid && g.progress == 100));
    }
}
