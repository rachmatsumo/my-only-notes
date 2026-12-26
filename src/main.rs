#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod backup;
mod board;
mod claude;
mod claude_term;
mod coolby;
mod coolby_art;
mod crypto;
mod emoji;
mod gantt;
mod home;
mod i18n;
mod media;
mod model;
mod music;
mod productivity;
mod richtext;
mod search;
mod sorter;
mod stt;
mod theme;
mod tray;
mod ubuntu;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId,
    Frame, Id, Key, Layout, Margin, Modifiers, Pos2, Rect, RichText, ScrollArea, Sense, Stroke,
    TextEdit, TextureHandle, TextureOptions, Vec2,
};

use i18n::{t, Lang};
use model::{Book, NotebookStore, Page, Section, SECTION_ICONS, SWATCH_COLORS};
use theme::{apply_theme, parse_hex, Palette};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EditorMode {
    Editor,
    Split,
    Rich,
}

struct UndoHistory {
    undo: Vec<String>,
    redo: Vec<String>,
    last_snap: Instant,
    last_was_delete: bool,
}

impl UndoHistory {
    fn new() -> Self {
        Self {
            undo: Vec::new(),
            redo: Vec::new(),
            last_snap: Instant::now() - Duration::from_secs(10),
            last_was_delete: false,
        }
    }

    /// Records `before` onto the undo stack whenever `before != after`.
    /// Immediately snapshots on delete/backspace direction switches, multi-char deletes,
    /// newline/word boundaries, programmatic inserts, or pauses > 350ms so Backspace/Delete
    /// can ALWAYS be undone reliably!
    fn record(&mut self, before: &str, after: &str, force: bool) {
        if before == after {
            return;
        }
        let is_delete = after.len() < before.len();
        let multi_delete = before.len().saturating_sub(after.len()) > 1;
        let direction_flip = is_delete != self.last_was_delete;
        let pause_elapsed = self.last_snap.elapsed() >= Duration::from_millis(350);

        if force || self.undo.is_empty() || multi_delete || direction_flip || pause_elapsed {
            if self.undo.last().map(|s| s.as_str()) != Some(before) {
                self.undo.push(before.to_string());
                if self.undo.len() > 120 {
                    self.undo.remove(0);
                }
            }
            self.last_snap = Instant::now();
        }
        self.last_was_delete = is_delete;
        self.redo.clear();
    }

    fn undo(&mut self, current: &str) -> Option<String> {
        let prev = self.undo.pop()?;
        self.redo.push(current.to_string());
        if self.redo.len() > 120 {
            self.redo.remove(0);
        }
        self.last_snap = Instant::now() - Duration::from_secs(10);
        Some(prev)
    }

    fn redo(&mut self, current: &str) -> Option<String> {
        let next = self.redo.pop()?;
        self.undo.push(current.to_string());
        self.last_snap = Instant::now() - Duration::from_secs(10);
        Some(next)
    }
}

enum EditorInsert {
    Raw(String),
    Wrap {
        before: &'static str,
        after: &'static str,
        placeholder: &'static str,
    },
    /// Prefixes each line intersecting the current selection (or the current line if empty)
    /// without ever deleting the user's selected text!
    PrefixLines {
        prefix: &'static str,
        numbered: bool,
    },
}

enum AsyncAction {
    ImportedFiles { section_id: String, paths: Vec<PathBuf> },
    ImportedFolder { book_id: String, dir: PathBuf },
    SmartScanReady { paths: Vec<PathBuf>, summary: String },
    InsertedImage { page_id: String, result: Result<(String, String), String> },
    ClaudeGenerated { prompt_name: String, result: Result<String, String> },
    ExportedPage { path: PathBuf, result: Result<(), String> },
    BackupFinished { result: Result<backup::BackupSummary, String> },
    RestorePicked { path: PathBuf, mode: backup::RestoreMode },
    SttTranscribed { page_id: String, result: Result<String, String> },
    SttInstalled { result: Result<String, String> },
}

enum Modal {
    NewBook {
        name: String,
        color: String,
    },
    RenameBook {
        book_id: String,
        name: String,
        color: String,
    },
    NewSection {
        book_id: String,
        parent_id: Option<String>,
        parent_name: Option<String>,
        is_divider: bool,
        name: String,
        color: String,
        icon: String,
    },
    RenameSection {
        book_id: String,
        section_id: String,
        name: String,
        color: String,
        icon: String,
    },
    LockPage {
        page_id: String,
        pw1: String,
        pw2: String,
        show_pw: bool,
        error: Option<String>,
    },
    LockBulk {
        target: LockBulkTarget,
        pw1: String,
        pw2: String,
        show_pw: bool,
        error: Option<String>,
    },
    ChangePassword {
        page_id: String,
        pw1: String,
        pw2: String,
        show_pw: bool,
        error: Option<String>,
    },
    ConfirmDelete {
        title: String,
        message: String,
        target: DeleteTarget,
    },
    UbuntuSetup {
        status: Option<Result<String, String>>,
    },
    SmartImport {
        scanning: bool,
        plan: Option<sorter::SortPlan>,
        message: Option<String>,
    },
    ClaudeFormat {
        selected_prompt_idx: usize,
        show_api_key: bool,
        generating: bool,
        generated_output: Option<String>,
        generated_prompt_name: String,
        error: Option<String>,
    },
    SetReminder {
        page_id: String,
        date_str: String,
        time_str: String,
        note_str: String,
        has_existing: bool,
        error: Option<String>,
    },
    Archive {
        query: String,
    },
    Trash {
        query: String,
    },
    BackupRestore {
        mode: backup::RestoreMode,
        busy: bool,
        status: Option<Result<String, String>>,
    },
    SpeechToText {
        backend: stt::SttBackend,
        installing: bool,
        status: Option<Result<String, String>>,
    },
    GlobalGantt,
    VersionHistory,
    SyncFolder {
        status: Option<Result<String, String>>,
    },
    About,
}

enum DeleteTarget {
    Book(String),
    Section { book_id: String, section_id: String },
    Page { section_id: String, page_id: String },
    PagesBulk { section_id: String, page_ids: Vec<String> },
    RemoveLock(String),
    TrashPurge(String),
}

enum LockBulkTarget {
    Book(String),
    Section { book_id: String, section_id: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PageSortMode {
    /// Insertion order (what drag/"Move up"/"Move down" rearrange); pinned notes still float up.
    Manual,
    UpdatedDesc,
    CreatedDesc,
    TitleAsc,
}

impl PageSortMode {
    fn label(self, lang: Lang) -> &'static str {
        match self {
            PageSortMode::Manual => t(lang, "Manual", "Manual"),
            PageSortMode::UpdatedDesc => t(lang, "Terakhir diperbarui", "Last updated"),
            PageSortMode::CreatedDesc => t(lang, "Terbaru dibuat", "Newest created"),
            PageSortMode::TitleAsc => t(lang, "Judul (A-Z)", "Title (A-Z)"),
        }
    }
}

struct LockBulkJob {
    done: Arc<AtomicUsize>,
    total: usize,
    rx: Receiver<Vec<(String, String, String)>>,
}

struct Toast {
    text: String,
    is_error: bool,
    until: Instant,
}

struct CatatanApp {
    store: NotebookStore,
    data_file: PathBuf,
    read_only_demo: bool,

    selected_book: Option<String>,
    selected_section: Option<String>,
    selected_page: Option<String>,
    /// Ordered list of open note tabs (`page_id`s) for quick switching across books & sections.
    open_tabs: Vec<String>,

    /// Unlocked passwords kept only in memory for this session (`page_id -> password`).
    unlocked_pws: HashMap<String, String>,
    unlock_input: String,
    unlock_show_pw: bool,
    unlock_error: Option<String>,

    search_query: String,
    active_find_query: String,
    active_find_idx: usize,
    pending_cursor_range: Option<(usize, usize)>,
    focus_search: bool,
    /// Set once after jumping to a note from search so the pages list scrolls it into view.
    scroll_to_selected_page: bool,
    /// How the current section's notes list is ordered (not persisted; resets per launch).
    page_sort: PageSortMode,
    /// Whether the notes list is in multi-select mode (checkbox-style bulk move/archive/delete).
    multi_select_mode: bool,
    selected_pages: HashSet<String>,
    sidebar_open: bool,
    collapsed_sections: HashSet<String>,
    editor_mode: EditorMode,
    editor_cursor: Option<(usize, usize)>,
    pending_cursor_pos: Option<usize>,
    pending_shortcut_format: Option<EditorInsert>,
    word_drag_anchor: Option<(usize, usize)>,
    undo_stacks: HashMap<String, UndoHistory>,
    coolby: coolby::CoolbyPet,
    coolby_floating_active: bool,
    last_float_check: Instant,
    emoji_search: String,
    show_checklist_card: bool,
    new_checklist_item: String,
    focus_checklist_input: bool,
    /// Dynamic optional metadata editor state for the active note.
    editing_meta: bool,
    new_meta_key: String,
    new_meta_val: String,
    focus_meta_value_idx: Option<usize>,
    /// Offline & Live Streaming Speech-to-Text (Whisper) state.
    stt_live: Option<stt::LiveSttHandle>,
    stt_live_rx: Option<Receiver<stt::LiveSttEvent>>,
    stt_transcribing: bool,
    stt_lang: stt::SttLanguage,
    stt_model: stt::WhisperModel,
    /// Interactive Gantt chart / Timeline UI state (per-note & global).
    show_note_gantt: bool,
    gantt_ui: gantt::GanttUiState,
    /// Integrated Kanban Board view & state (`Notes -> Tasks -> Board -> Timeline`).
    show_board: bool,
    board_ui: board::BoardUiState,
    /// Index into `DAILY_QUOTES` randomized per launch/day for the Bottom Bar.
    daily_quote_idx: usize,
    /// Integrated terminal-style Claude CLI chat drawer.
    claude_term: claude_term::ClaudeTerminal,
    /// Home Dashboard view & built-in tools (Stopwatch, Timer, Calculator, Pomodoro, Sound Record, App Launcher).
    show_home: bool,
    home_state: home::HomeDashboardState,
    /// Cached OS Launch-at-Startup state (Linux autostart .desktop / Windows HKCU Run / macOS LaunchAgent).
    autostart_enabled: bool,
    emoji_cache: emoji::EmojiCache,
    media_cache: media::MediaCache,
    claude_cfg: claude::ClaudeConfig,
    last_reminder_check: Instant,
    /// Triggered reminder banner: `(book_id, sec_id, page_id, page_title, message)`.
    fired_reminder_banner: Option<(String, String, String, String, String)>,

    dirty: bool,
    last_save: Instant,
    saved_label: String,

    modal: Option<Modal>,
    modal_just_opened: bool,
    toast: Option<Toast>,

    /// Active drag-and-drop payload: `(source_section_id, page_id, page_title)`.
    dragging_page: Option<(String, String, String)>,
    /// Active section drag payload: `(source_book_id, section_id, section_name)`.
    dragging_section: Option<(String, String, String)>,

    header_icon: Option<TextureHandle>,
    rx: Option<Receiver<AsyncAction>>,
    command_palette: productivity::CommandPaletteState,
    last_activity: Instant,
    lock_bulk_job: Option<LockBulkJob>,
    music: music::MusicPlayerState,

    // Screenshot automation state
    shot_path: Option<PathBuf>,
    shot_frames: u32,
    shot_requested: bool,
    shot_saved: bool,
}

impl CatatanApp {
    fn new(
        cc: &eframe::CreationContext<'_>,
        data_file: PathBuf,
        shot_path: Option<PathBuf>,
        force_light: bool,
        start_rich: bool,
        start_home: bool,
        start_board: bool,
        start_tool: Option<home::ActiveTool>,
        start_terminal: bool,
    ) -> Self {
        install_fonts(&cc.egui_ctx);

        let read_only_demo = shot_path.is_some();
        let mut store = if read_only_demo {
            model::sample_data()
        } else {
            NotebookStore::load(&data_file)
        };
        if force_light {
            store.dark_mode = false;
        }
        apply_theme(&cc.egui_ctx, store.dark_mode);

        let header_icon = ubuntu::load_header_icon_image().map(|img| {
            cc.egui_ctx
                .load_texture("catatan_header_icon", img, TextureOptions::LINEAR)
        });

        let (
            selected_book,
            selected_section,
            selected_page,
            open_tabs,
            sidebar_open,
            collapsed_sections,
            restored_home,
            restored_board,
        ) = if read_only_demo {
            let sb = store.books.first().map(|b| b.id.clone());
            let ss = store
                .books
                .first()
                .and_then(|b| b.sections.iter().find(|s| !s.is_divider))
                .map(|s| s.id.clone());
            let sp = store
                .books
                .first()
                .and_then(|b| b.sections.iter().find(|s| !s.is_divider))
                .and_then(|s| s.pages.first())
                .map(|p| p.id.clone());
            let tabs: Vec<String> = sp.iter().cloned().collect();
            (sb, ss, sp, tabs, true, HashSet::new(), start_home && !start_board, start_board)
        } else {
            let s = store.resolve_restored_session();
            let collapsed: HashSet<String> = s.collapsed_sections.into_iter().collect();
            let show_b = start_board || (!start_home && s.show_board);
            let show_h = !show_b && (start_home || s.show_home);
            (
                s.selected_book,
                s.selected_section,
                s.selected_page,
                s.open_tabs,
                s.sidebar_open,
                collapsed,
                show_h,
                show_b,
            )
        };
        let daily_quote_idx = if read_only_demo {
            0
        } else {
            pick_random_quote_index()
        };
        let autostart_enabled = if read_only_demo {
            false
        } else {
            ubuntu::is_autostart_enabled()
        };
        let scroll_to_selected_page = selected_page.is_some();
        let saved_label = t(store.lang, "Tersimpan", "Saved").to_string();

        Self {
            store,
            data_file,
            read_only_demo,
            selected_book,
            selected_section,
            selected_page,
            open_tabs,
            unlocked_pws: HashMap::new(),
            unlock_input: String::new(),
            unlock_show_pw: false,
            unlock_error: None,
            search_query: String::new(),
            active_find_query: String::new(),
            active_find_idx: 0,
            pending_cursor_range: None,
            focus_search: false,
            scroll_to_selected_page,
            page_sort: PageSortMode::Manual,
            multi_select_mode: false,
            selected_pages: HashSet::new(),
            sidebar_open,
            collapsed_sections,
            // SunEditor-style Visual/Rich rendering is the primary default mode so tables,
            // images, bold, italic, checklists, and HTML render beautifully right away.
            editor_mode: {
                let _ = start_rich;
                EditorMode::Rich
            },
            editor_cursor: None,
            pending_cursor_pos: None,
            pending_shortcut_format: None,
            word_drag_anchor: None,
            undo_stacks: HashMap::new(),
            coolby: coolby::CoolbyPet::default(),
            coolby_floating_active: if read_only_demo {
                false
            } else {
                coolby::is_floating_desktop_running()
            },
            last_float_check: Instant::now(),
            emoji_search: String::new(),
            show_checklist_card: false,
            new_checklist_item: String::new(),
            focus_checklist_input: false,
            editing_meta: false,
            new_meta_key: String::new(),
            new_meta_val: String::new(),
            focus_meta_value_idx: None,
            stt_live: None,
            stt_live_rx: None,
            stt_transcribing: false,
            stt_lang: stt::SttLanguage::Auto,
            stt_model: stt::WhisperModel::Base,
            show_note_gantt: false,
            gantt_ui: gantt::GanttUiState::default(),
            show_board: restored_board,
            board_ui: board::BoardUiState::default(),
            daily_quote_idx,
            claude_term: {
                let mut ct = claude_term::ClaudeTerminal::default();
                if start_terminal {
                    ct.load_demo_markdown_sample();
                }
                ct
            },
            show_home: restored_home,
            home_state: {
                let mut hs = home::HomeDashboardState::default();
                hs.active_tool = start_tool;
                hs
            },
            autostart_enabled,
            emoji_cache: emoji::EmojiCache::default(),
            media_cache: media::MediaCache::default(),
            claude_cfg: if read_only_demo {
                claude::ClaudeConfig::default()
            } else {
                claude::ClaudeConfig::load()
            },
            last_reminder_check: Instant::now(),
            fired_reminder_banner: None,
            dirty: false,
            last_save: Instant::now(),
            saved_label,
            modal: None,
            modal_just_opened: false,
            toast: None,
            dragging_page: None,
            dragging_section: None,
            header_icon,
            rx: None,
            command_palette: productivity::CommandPaletteState::default(),
            last_activity: Instant::now(),
            lock_bulk_job: None,
            music: music::MusicPlayerState::default(),
            shot_path,
            shot_frames: 0,
            shot_requested: false,
            shot_saved: false,
        }
    }

    fn show_toast(&mut self, text: impl Into<String>, is_error: bool) {
        self.toast = Some(Toast {
            text: text.into(),
            is_error,
            until: Instant::now() + Duration::from_secs(4),
        });
    }

    fn toggle_autostart(&mut self) {
        let target = !self.autostart_enabled;
        match ubuntu::set_autostart_enabled(target) {
            Ok(msg) => {
                self.autostart_enabled = target;
                self.show_toast(msg, false);
            }
            Err(err) => {
                self.show_toast(err, true);
            }
        }
    }

    fn handle_home_actions(&mut self, ctx: &egui::Context, actions: Vec<home::HomeAction>) {
        let lang = self.store.lang;
        for action in actions {
            match action {
                home::HomeAction::OpenNote {
                    book_id,
                    section_id,
                    page_id,
                } => {
                    self.show_home = false;
                    self.show_board = false;
                    // Expand parent section if needed
                    if let Some(parent_id) = self
                        .store
                        .books
                        .iter()
                        .find(|b| b.id == book_id)
                        .and_then(|b| b.sections.iter().find(|s| s.id == section_id))
                        .and_then(|s| s.parent_id.clone())
                    {
                        self.collapsed_sections.remove(&parent_id);
                    }
                    self.selected_book = Some(book_id);
                    self.selected_section = Some(section_id);
                    self.select_page(Some(page_id));
                    self.scroll_to_selected_page = true;
                }
                home::HomeAction::NewNote => {
                    self.show_home = false;
                    self.show_board = false;
                    self.add_new_page();
                }
                home::HomeAction::ViewAllNotes => {
                    self.show_home = false;
                    self.show_board = false;
                }
                home::HomeAction::OpenGantt => {
                    self.open_modal(Modal::GlobalGantt);
                }
                home::HomeAction::TranscribeRecording { path } => {
                    // Ensure we have a valid target book/section
                    if self.selected_book.is_none() {
                        self.selected_book = self.store.books.first().map(|b| b.id.clone());
                    }
                    if self.selected_section.is_none() {
                        self.selected_section = self.selected_book.as_deref().and_then(|bid| {
                            self.store
                                .books
                                .iter()
                                .find(|b| b.id == bid)
                                .and_then(|b| b.sections.iter().find(|s| !s.is_divider))
                                .map(|s| s.id.clone())
                        });
                    }
                    let title = path
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .map(|s| format!("Transkrip {s}"))
                        .unwrap_or_else(|| "Transkrip Suara".into());
                    let page = model::new_page(title, "");
                    let pid = page.id.clone();
                    let mut created = false;
                    if let (Some(bid), Some(sid)) =
                        (self.selected_book.clone(), self.selected_section.clone())
                    {
                        if let Some(book) = self.store.books.iter_mut().find(|b| b.id == bid) {
                            if let Some(sec) = book.sections.iter_mut().find(|s| s.id == sid) {
                                sec.pages.insert(0, page);
                                self.select_page(Some(pid.clone()));
                                self.dirty = true;
                                created = true;
                            }
                        }
                    }
                    if created {
                        self.show_home = false;
                        let stt_lang = self.stt_lang;
                        let stt_model = self.stt_model;
                        let (tx, rx) = mpsc::channel();
                        self.rx = Some(rx);
                        let ctx_clone = ctx.clone();
                        self.stt_transcribing = true;
                        self.show_toast(
                            t(
                                lang,
                                "Mentranskripsi rekaman ke catatan baru...",
                                "Transcribing recording into a new note...",
                            ),
                            false,
                        );
                        std::thread::spawn(move || {
                            let result = stt::transcribe_audio_file(&path, stt_lang, stt_model);
                            let _ = tx.send(AsyncAction::SttTranscribed {
                                page_id: pid,
                                result,
                            });
                            ctx_clone.request_repaint();
                        });
                    }
                }
                home::HomeAction::StoreDirty => {
                    self.dirty = true;
                    self.save_now();
                }
                home::HomeAction::Toast { text, is_error } => {
                    self.show_toast(text, is_error);
                }
            }
        }
    }

    fn handle_board_actions(&mut self, actions: Vec<board::BoardAction>) {
        for action in actions {
            match action {
                board::BoardAction::OpenNote {
                    book_id,
                    section_id,
                    page_id,
                } => {
                    self.show_board = false;
                    self.show_home = false;
                    if let Some(parent_id) = self
                        .store
                        .books
                        .iter()
                        .find(|b| b.id == book_id)
                        .and_then(|b| b.sections.iter().find(|s| s.id == section_id))
                        .and_then(|s| s.parent_id.clone())
                    {
                        self.collapsed_sections.remove(&parent_id);
                    }
                    self.selected_book = Some(book_id);
                    self.selected_section = Some(section_id);
                    self.select_page(Some(page_id));
                    self.scroll_to_selected_page = true;
                }
                board::BoardAction::OpenGantt => {
                    self.open_modal(Modal::GlobalGantt);
                }
                board::BoardAction::StoreDirty => {
                    self.dirty = true;
                    self.save_now();
                }
                board::BoardAction::Toast { text, is_error } => {
                    self.show_toast(text, is_error);
                }
            }
        }
    }

    fn snapshot_session(&self) -> model::WorkspaceSession {
        let mut collapsed: Vec<String> = self.collapsed_sections.iter().cloned().collect();
        collapsed.sort();
        model::WorkspaceSession {
            selected_book: self.selected_book.clone(),
            selected_section: self.selected_section.clone(),
            selected_page: self.selected_page.clone(),
            open_tabs: self.open_tabs.clone(),
            sidebar_open: self.sidebar_open,
            collapsed_sections: collapsed,
            show_home: self.show_home,
            show_board: self.show_board,
        }
    }

    fn save_now(&mut self) {
        if self.read_only_demo {
            self.dirty = false;
            return;
        }
        // Record a lightweight revision snapshot for the active non-locked page.
        if let Some(p) = self.current_page_mut() {
            p.record_snapshot();
        }
        // Keep persisted workspace session in sync with the latest book/section/tabs state.
        self.store.session = self.snapshot_session();
        // Re-encrypt any modified unlocked pages before writing to disk.
        self.sync_encrypted_pages();
        match self.store.save(&self.data_file) {
            Ok(()) => {
                self.dirty = false;
                self.last_save = Instant::now();
                self.saved_label = format!(
                    "{} {}",
                    t(self.store.lang, "Tersimpan", "Saved"),
                    chrono::Local::now().format("%H:%M")
                );
            }
            Err(e) => self.show_toast(e, true),
        }
    }

    fn add_page_from_template(&mut self, tpl: productivity::NoteTemplate) {
        let lang = self.store.lang;
        let (title, body, meta) = tpl.build(lang);
        let mut page = model::new_page(title, body);
        page.meta = meta;
        let pid = page.id.clone();

        let target_bid = self
            .selected_book
            .clone()
            .or_else(|| self.store.books.first().map(|b| b.id.clone()));
        let mut target_sid = self.selected_section.clone();
        if let Some(bid) = target_bid {
            if let Some(b) = self.store.books.iter_mut().find(|b| b.id == bid) {
                let sec_idx = target_sid
                    .as_deref()
                    .and_then(|sid| b.sections.iter().position(|s| s.id == sid && !s.is_divider))
                    .or_else(|| b.sections.iter().position(|s| !s.is_divider));
                if let Some(idx) = sec_idx {
                    let s = &mut b.sections[idx];
                    target_sid = Some(s.id.clone());
                    s.pages.insert(0, page);
                }
            }
            self.selected_book = Some(bid);
            if let Some(sid) = target_sid {
                self.selected_section = Some(sid);
            }
            self.show_home = false;
            self.show_board = false;
            self.select_page(Some(pid));
            self.editor_mode = EditorMode::Editor;
            self.dirty = true;
            self.save_now();
            self.show_toast(
                format!(
                    "{}: {}",
                    t(lang, "Dibuat dari template", "Created from template"),
                    tpl.short_label(lang)
                ),
                false,
            );
        }
    }

    fn create_linked_note(&mut self, title: String) {
        let lang = self.store.lang;
        let page = model::new_page(title.clone(), format!("# {title}\n\n"));
        let pid = page.id.clone();
        let target_bid = self
            .selected_book
            .clone()
            .or_else(|| self.store.books.first().map(|b| b.id.clone()));
        let mut target_sid = self.selected_section.clone();
        if let Some(bid) = target_bid {
            if let Some(b) = self.store.books.iter_mut().find(|b| b.id == bid) {
                let sec_idx = target_sid
                    .as_deref()
                    .and_then(|sid| b.sections.iter().position(|s| s.id == sid && !s.is_divider))
                    .or_else(|| b.sections.iter().position(|s| !s.is_divider));
                if let Some(idx) = sec_idx {
                    let s = &mut b.sections[idx];
                    target_sid = Some(s.id.clone());
                    s.pages.insert(0, page);
                }
            }
            self.selected_book = Some(bid);
            if let Some(sid) = target_sid {
                self.selected_section = Some(sid);
            }
            self.show_home = false;
            self.show_board = false;
            self.select_page(Some(pid));
            self.editor_mode = EditorMode::Editor;
            self.dirty = true;
            self.save_now();
            self.show_toast(
                format!("{} '{title}'", t(lang, "Catatan baru dibuat:", "Created note:")),
                false,
            );
        }
    }

    fn check_vault_auto_lock(&mut self, ctx: &egui::Context) {
        let had_input = ctx.input(|i| {
            i.pointer.any_down()
                || i.pointer.any_released()
                || i.pointer.delta().length_sq() > 0.5
                || !i.events.is_empty()
        });
        if had_input {
            self.last_activity = Instant::now();
        }
        let mins = self.store.vault_auto_lock_mins;
        if mins == 0 || self.unlocked_pws.is_empty() {
            return;
        }
        if self.last_activity.elapsed() >= Duration::from_secs(u64::from(mins) * 60) {
            self.relock_all();
            self.show_toast(
                match self.store.lang {
                    Lang::Id => format!("Brankas otomatis dikunci setelah {mins} menit tidak aktif."),
                    Lang::En => format!("Vault auto-locked after {mins} min of inactivity."),
                },
                false,
            );
        }
    }

    fn handle_palette_action(&mut self, action: productivity::PaletteAction) {
        match action {
            productivity::PaletteAction::OpenHome => {
                self.show_home = true;
                self.show_board = false;
            }
            productivity::PaletteAction::OpenBoard => {
                self.show_board = true;
                self.show_home = false;
            }
            productivity::PaletteAction::OpenGantt => {
                self.open_modal(Modal::GlobalGantt);
            }
            productivity::PaletteAction::ToggleClaudeTerminal => {
                self.claude_term.toggle();
            }
            productivity::PaletteAction::NewBlankNote => {
                self.show_home = false;
                self.show_board = false;
                self.add_new_page();
            }
            productivity::PaletteAction::NewFromTemplate(tpl) => {
                self.add_page_from_template(tpl);
            }
            productivity::PaletteAction::ToggleTheme => {
                self.store.dark_mode = !self.store.dark_mode;
                self.dirty = true;
            }
            productivity::PaletteAction::LockAllVault => {
                self.relock_all();
            }
            productivity::PaletteAction::OpenVersionHistory => {
                self.open_modal(Modal::VersionHistory);
            }
            productivity::PaletteAction::OpenBackupRestore => {
                self.open_modal(Modal::BackupRestore {
                    mode: backup::RestoreMode::Merge,
                    busy: false,
                    status: None,
                });
            }
            productivity::PaletteAction::OpenSyncFolderSettings => {
                self.open_modal(Modal::SyncFolder { status: None });
            }
            productivity::PaletteAction::OpenNote(nr) => {
                self.show_home = false;
                self.show_board = false;
                self.selected_book = Some(nr.book_id);
                self.selected_section = Some(nr.section_id);
                self.select_page(Some(nr.page_id));
            }
        }
    }

    fn sync_encrypted_pages(&mut self) {
        for book in &mut self.store.books {
            for sec in &mut book.sections {
                for page in &mut sec.pages {
                    if page.locked {
                        if let (Some(plain), Some(pw)) =
                            (page.plain.as_deref(), self.unlocked_pws.get(&page.id))
                        {
                            if let Ok((salt, cipher)) = crypto::encrypt_text(plain, pw) {
                                page.salt = Some(salt);
                                page.body = cipher;
                            }
                        }
                    }
                }
            }
        }
    }

    fn current_book(&self) -> Option<&Book> {
        let id = self.selected_book.as_deref()?;
        self.store.books.iter().find(|b| b.id == id)
    }

    fn current_section(&self) -> Option<&Section> {
        let sid = self.selected_section.as_deref()?;
        self.current_book()?
            .sections
            .iter()
            .find(|s| s.id == sid)
    }

    fn current_page(&self) -> Option<&Page> {
        let pid = self.selected_page.as_deref()?;
        self.current_section()?.pages.iter().find(|p| p.id == pid)
    }

    fn current_page_mut(&mut self) -> Option<&mut Page> {
        let bid = self.selected_book.clone()?;
        let sid = self.selected_section.clone()?;
        let pid = self.selected_page.clone()?;
        let book = self.store.books.iter_mut().find(|b| b.id == bid)?;
        let sec = book.sections.iter_mut().find(|s| s.id == sid)?;
        sec.pages.iter_mut().find(|p| p.id == pid)
    }

    fn select_book(&mut self, book_id: String) {
        self.selected_book = Some(book_id.clone());
        let first_sec = self
            .store
            .books
            .iter()
            .find(|b| b.id == book_id)
            .and_then(|b| b.sections.iter().find(|s| !s.is_divider))
            .map(|s| s.id.clone());
        if let Some(sid) = first_sec {
            self.select_section(sid);
        } else {
            self.selected_section = None;
            self.select_page(None);
        }
    }

    fn select_section(&mut self, section_id: String) {
        self.selected_section = Some(section_id);
        // Do not auto-open the first note when browsing books/sections — keep
        // the editor blank until the user explicitly opens a note or tab.
        self.select_page(None);
    }

    fn select_page(&mut self, page_id: Option<String>) {
        if self.editing_meta {
            if let Some(p) = self.current_page_mut() {
                if p.prune_empty_meta() {
                    self.dirty = true;
                }
            }
        }
        if let Some(ref pid) = page_id {
            tab_ensure_open(&mut self.open_tabs, pid);
        }
        self.selected_page = page_id;
        self.unlock_input.clear();
        self.unlock_error = None;
        self.show_checklist_card = false;
        self.new_checklist_item.clear();
        self.editing_meta = false;
        self.new_meta_key.clear();
        self.new_meta_val.clear();
        self.focus_meta_value_idx = None;
        self.show_note_gantt = false;
        self.gantt_ui.selected_task_id = None;
        self.editor_cursor = None;
        self.pending_cursor_pos = None;
    }

    /// Finds the `(book_id, section_id)` owning a non-archived page by ID.
    fn locate_page(&self, page_id: &str) -> Option<(String, String)> {
        for book in &self.store.books {
            for sec in &book.sections {
                if sec.is_divider {
                    continue;
                }
                if sec.pages.iter().any(|p| p.id == page_id && !p.archived) {
                    return Some((book.id.clone(), sec.id.clone()));
                }
            }
        }
        None
    }

    /// Activates an open note tab, syncing the sidebar Book & Section automatically.
    fn open_page_tab(&mut self, page_id: String) {
        if let Some((bid, sid)) = self.locate_page(&page_id) {
            self.selected_book = Some(bid);
            self.selected_section = Some(sid);
            self.select_page(Some(page_id));
            self.scroll_to_selected_page = true;
        }
    }

    /// Closes a tab by `page_id` and activates a neighbor tab if it was the active one.
    fn close_tab_by_id(&mut self, page_id: &str) {
        if let Some(next_opt) =
            tab_close(&mut self.open_tabs, self.selected_page.as_deref(), page_id)
        {
            match next_opt {
                Some(next_pid) => self.open_page_tab(next_pid),
                None => self.select_page(None),
            }
        }
    }

    /// Removes tabs whose notes were deleted or archived.
    fn prune_stale_tabs(&mut self) {
        let valid_ids: HashSet<String> = self
            .store
            .books
            .iter()
            .flat_map(|b| b.sections.iter())
            .filter(|s| !s.is_divider)
            .flat_map(|s| s.pages.iter())
            .filter(|p| !p.archived)
            .map(|p| p.id.clone())
            .collect();
        self.open_tabs.retain(|pid| valid_ids.contains(pid));
        if let Some(ref pid) = self.selected_page {
            if valid_ids.contains(pid) {
                tab_ensure_open(&mut self.open_tabs, pid);
            }
        }
    }

    fn perform_undo(&mut self) -> bool {
        let Some(pid) = self.selected_page.clone() else {
            return false;
        };
        let is_unlocked = self.unlocked_pws.contains_key(&pid);
        let cur_text = match self.current_page() {
            Some(p) if !p.locked => p.body.clone(),
            Some(p) if p.locked && is_unlocked => p.plain.clone().unwrap_or_default(),
            _ => return false,
        };
        let restored = self
            .undo_stacks
            .get_mut(&pid)
            .and_then(|h| h.undo(&cur_text));
        if let Some(prev) = restored {
            let new_len = prev.chars().count();
            if let Some(p) = self.current_page_mut() {
                if p.locked {
                    p.plain = Some(prev);
                } else {
                    p.body = prev;
                }
                p.updated = Some(model::now_stamp());
            }
            self.editor_cursor = Some((new_len, new_len));
            self.pending_cursor_pos = Some(new_len);
            self.dirty = true;
            return true;
        }
        false
    }

    fn perform_redo(&mut self) -> bool {
        let Some(pid) = self.selected_page.clone() else {
            return false;
        };
        let is_unlocked = self.unlocked_pws.contains_key(&pid);
        let cur_text = match self.current_page() {
            Some(p) if !p.locked => p.body.clone(),
            Some(p) if p.locked && is_unlocked => p.plain.clone().unwrap_or_default(),
            _ => return false,
        };
        let restored = self
            .undo_stacks
            .get_mut(&pid)
            .and_then(|h| h.redo(&cur_text));
        if let Some(next) = restored {
            let new_len = next.chars().count();
            if let Some(p) = self.current_page_mut() {
                if p.locked {
                    p.plain = Some(next);
                } else {
                    p.body = next;
                }
                p.updated = Some(model::now_stamp());
            }
            self.editor_cursor = Some((new_len, new_len));
            self.pending_cursor_pos = Some(new_len);
            self.dirty = true;
            return true;
        }
        false
    }

    fn duplicate_page_action(&mut self, section_id: String, page_id: String) {
        self.sync_encrypted_pages();
        let orig_pw = self.unlocked_pws.get(&page_id).cloned();
        if let Some(new_pid) = self.store.duplicate_page(&section_id, &page_id) {
            if let Some(pw) = orig_pw {
                self.unlocked_pws.insert(new_pid.clone(), pw);
            }
            self.select_page(Some(new_pid));
            self.dirty = true;
            self.save_now();
            self.show_toast("Halaman berhasil diduplikat.", false);
        }
    }

    fn add_new_page(&mut self) {
        let Some(bid) = self.selected_book.clone() else {
            self.show_toast("Buat buku catatan terlebih dahulu.", true);
            return;
        };
        let Some(sid) = self.selected_section.clone() else {
            self.show_toast("Pilih atau buat bagian terlebih dahulu.", true);
            return;
        };
        let page = model::new_page("Halaman Baru", "");
        let pid = page.id.clone();
        if let Some(book) = self.store.books.iter_mut().find(|b| b.id == bid) {
            if let Some(sec) = book.sections.iter_mut().find(|s| s.id == sid) {
                sec.pages.insert(0, page);
                self.select_page(Some(pid));
                // Open brand-new blank notes in Split mode so you can start typing immediately
                // while seeing live rich rendering on the right!
                if self.editor_mode == EditorMode::Rich {
                    self.editor_mode = EditorMode::Split;
                }
                self.dirty = true;
            }
        }
    }

    fn open_modal(&mut self, modal: Modal) {
        self.modal = Some(modal);
        self.modal_just_opened = true;
    }

    fn trigger_import_files(&mut self, ctx: &egui::Context, section_id: Option<String>) {
        let Some(sid) = section_id.or_else(|| self.selected_section.clone()) else {
            self.show_toast("Pilih bagian tujuan terlebih dahulu.", true);
            return;
        };
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        let ctx_clone = ctx.clone();
        std::thread::spawn(move || {
            let paths = ubuntu::pick_import_files();
            let _ = tx.send(AsyncAction::ImportedFiles {
                section_id: sid,
                paths,
            });
            ctx_clone.request_repaint();
        });
    }

    fn trigger_import_folder(&mut self, ctx: &egui::Context) {
        let Some(bid) = self.selected_book.clone() else {
            self.show_toast("Pilih buku tujuan terlebih dahulu.", true);
            return;
        };
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        let ctx_clone = ctx.clone();
        std::thread::spawn(move || {
            if let Some(dir) = ubuntu::pick_import_folder() {
                let _ = tx.send(AsyncAction::ImportedFolder { book_id: bid, dir });
                ctx_clone.request_repaint();
            }
        });
    }

    fn trigger_smart_scan_folder(&mut self, ctx: &egui::Context) {
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        let ctx_clone = ctx.clone();
        std::thread::spawn(move || {
            if let Some(dir) = ubuntu::pick_import_folder() {
                let paths = sorter::scan_directory_safe(&dir);
                let name = dir
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("Folder");
                let summary = format!("Dipindai lokal dari folder '{name}'");
                let _ = tx.send(AsyncAction::SmartScanReady { paths, summary });
            } else {
                let _ = tx.send(AsyncAction::SmartScanReady {
                    paths: Vec::new(),
                    summary: "Pemilihan folder dibatalkan.".into(),
                });
            }
            ctx_clone.request_repaint();
        });
    }

    fn trigger_smart_scan_files(&mut self, ctx: &egui::Context) {
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        let ctx_clone = ctx.clone();
        std::thread::spawn(move || {
            let paths = ubuntu::pick_import_files();
            let summary = if paths.is_empty() {
                "Pemilihan berkas dibatalkan.".into()
            } else {
                format!("Dipilih {} berkas lokal", paths.len())
            };
            let _ = tx.send(AsyncAction::SmartScanReady { paths, summary });
            ctx_clone.request_repaint();
        });
    }

    fn trigger_smart_scan_ubuntu(&mut self, ctx: &egui::Context) {
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        let ctx_clone = ctx.clone();
        std::thread::spawn(move || {
            let (paths, summary) = sorter::scan_ubuntu_common_folders();
            let _ = tx.send(AsyncAction::SmartScanReady { paths, summary });
            ctx_clone.request_repaint();
        });
    }

    fn trigger_insert_image(&mut self, ctx: &egui::Context) {
        let Some(page) = self.current_page() else {
            self.show_toast("Pilih atau buat halaman terlebih dahulu.", true);
            return;
        };
        if page.locked && !self.unlocked_pws.contains_key(&page.id) {
            self.show_toast("Buka halaman terenkripsi terlebih dahulu untuk menyisipkan gambar.", true);
            return;
        }
        let pid = page.id.clone();
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        let ctx_clone = ctx.clone();
        std::thread::spawn(move || {
            if let Some(src) = ubuntu::pick_image_file() {
                let result = media::import_image_file(&src);
                let _ = tx.send(AsyncAction::InsertedImage {
                    page_id: pid,
                    result,
                });
                ctx_clone.request_repaint();
            }
        });
    }

    fn trigger_claude_generate(&mut self, ctx: &egui::Context, prompt_idx: usize) {
        let Some(page) = self.current_page() else {
            self.show_toast("Pilih catatan terlebih dahulu.", true);
            return;
        };
        let note_body = if page.locked {
            match page.plain.clone() {
                Some(p) => p,
                None => {
                    self.show_toast(
                        "Catatan terkunci tidak pernah dikirim. Buka kunci halaman dulu jika ingin memformatnya.",
                        true,
                    );
                    return;
                }
            }
        } else {
            page.body.clone()
        };
        let Some(master_prompt) = self.claude_cfg.prompts.get(prompt_idx).cloned() else {
            return;
        };
        let cfg = self.claude_cfg.clone();
        let _ = cfg.save();
        let title = page.title.clone();
        let prompt_name = master_prompt.name.clone();

        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        let ctx_clone = ctx.clone();
        std::thread::spawn(move || {
            let result = claude::generate_with_claude(&cfg, &master_prompt, &title, &note_body);
            let _ = tx.send(AsyncAction::ClaudeGenerated {
                prompt_name,
                result,
            });
            ctx_clone.request_repaint();
        });
    }

    fn trigger_export_page(&mut self, ctx: &egui::Context, target_ext: &'static str) {
        let Some(page) = self.current_page() else {
            self.show_toast("Tidak ada halaman untuk diekspor.", true);
            return;
        };
        let content = if page.locked {
            match page.plain.clone() {
                Some(p) => p,
                None => {
                    self.show_toast("Buka halaman terenkripsi terlebih dahulu untuk mengekspor.", true);
                    return;
                }
            }
        } else {
            page.body.clone()
        };
        let title = page.title.clone();
        let is_html = page.is_html;
        let meta_entries: Vec<(String, String)> = page
            .meta
            .iter()
            .filter(|m| !m.key.trim().is_empty() && !m.value.trim().is_empty())
            .map(|m| (m.key.trim().to_string(), m.value.trim().to_string()))
            .collect();
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        let ctx_clone = ctx.clone();
        std::thread::spawn(move || {
            if let Some(mut path) = ubuntu::pick_export_file(&title, target_ext) {
                // The save dialog's filename field can keep whichever extension the person
                // started with instead of following the format they picked here, so force it
                // to match — otherwise picking "PDF" could still save a plain .md file.
                if path
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|e| !e.eq_ignore_ascii_case(target_ext))
                    .unwrap_or(true)
                {
                    path.set_extension(target_ext);
                }
                let content_with_meta = if meta_entries.is_empty() {
                    content
                } else if is_html || richtext::looks_like_html(&content) {
                    let rows: String = meta_entries
                        .iter()
                        .map(|(k, v)| format!("<div><b>{k}:</b> {v}</div>"))
                        .collect::<Vec<_>>()
                        .join("");
                    format!(
                        "<div style=\"margin-bottom:12px;padding:8px 12px;border:1px solid #d1d5db;border-radius:6px;font-size:0.92em;\">{rows}</div>\n{content}"
                    )
                } else {
                    let lines: String = meta_entries
                        .iter()
                        .map(|(k, v)| format!("**{k}:** {v}"))
                        .collect::<Vec<_>>()
                        .join("  \n");
                    format!("{lines}\n\n---\n\n{content}")
                };
                let result = if target_ext == "pdf" || target_ext == "docx" {
                    let html = richtext::to_standalone_html(&title, &content_with_meta, is_html);
                    ubuntu::export_via_libreoffice(&html, &path, target_ext)
                } else {
                    let final_text = if target_ext == "html" || target_ext == "htm" {
                        richtext::to_standalone_html(&title, &content_with_meta, is_html)
                    } else if target_ext == "txt"
                        && (is_html || richtext::looks_like_html(&content_with_meta))
                    {
                        model::html_to_text(&content_with_meta)
                    } else {
                        content_with_meta
                    };
                    ubuntu::export_text(&path, &final_text)
                };
                let _ = tx.send(AsyncAction::ExportedPage { path, result });
                ctx_clone.request_repaint();
            }
        });
    }

    fn poll_async(&mut self) {
        // 1. Drain any Live Streaming Speech-to-Text events (never blocked by `self.rx`)
        let mut live_events = Vec::new();
        if let Some(rx) = self.stt_live_rx.as_ref() {
            while let Ok(ev) = rx.try_recv() {
                live_events.push(ev);
            }
        }
        if !live_events.is_empty() {
            let lang = self.store.lang;
            let target_pid = self
                .stt_live
                .as_ref()
                .map(|h| h.page_id.clone())
                .or_else(|| self.selected_page.clone());
            for ev in live_events {
                match ev {
                    stt::LiveSttEvent::Ready => {
                        if let Some(h) = self.stt_live.as_mut() {
                            h.ready = true;
                        }
                        self.coolby.say(
                            t(
                                lang,
                                "Dikte live aktif! Mulai bicara — teks muncul langsung di editor.",
                                "Live dictation active! Speak now — words appear live in the editor.",
                            ),
                            coolby::CoolbyMood::Happy,
                            5,
                        );
                    }
                    stt::LiveSttEvent::Transcript(chunk) => {
                        if let Some(ref pid) = target_pid {
                            self.insert_transcript_into_page(pid, &chunk);
                        }
                    }
                    stt::LiveSttEvent::Error(err) => {
                        self.stt_live = None;
                        self.stt_live_rx = None;
                        self.show_toast(err, true);
                    }
                    stt::LiveSttEvent::Stopped => {
                        self.stt_live = None;
                        self.stt_live_rx = None;
                        if self.dirty {
                            self.save_now();
                        }
                    }
                }
            }
        }

        let Some(rx) = self.rx.as_ref() else {
            return;
        };
        let Ok(action) = rx.try_recv() else {
            return;
        };
        self.rx = None;
        match action {
            AsyncAction::ImportedFiles { section_id, paths } => {
                if paths.is_empty() {
                    return;
                }
                let mut count = 0usize;
                let mut last_pid = None;
                let mut target_book = None;
                let mut sec_name = String::new();
                for book in &mut self.store.books {
                    if let Some(sec) = book.sections.iter_mut().find(|s| s.id == section_id) {
                        target_book = Some(book.id.clone());
                        sec_name = sec.name.clone();
                        for p in &paths {
                            if let Ok(page) = model::read_note_file(p) {
                                last_pid = Some(page.id.clone());
                                sec.pages.insert(0, page);
                                count += 1;
                            }
                        }
                        break;
                    }
                }
                if count > 0 {
                    if let Some(bid) = target_book {
                        self.selected_book = Some(bid);
                    }
                    self.selected_section = Some(section_id);
                    self.select_page(last_pid);
                    self.dirty = true;
                    self.save_now();
                    self.show_toast(format!("{count} catatan diimpor ke '{sec_name}'"), false);
                } else {
                    self.show_toast("Tidak ada catatan yang berhasil dibaca.", true);
                }
            }
            AsyncAction::ImportedFolder { book_id, dir } => {
                let files = model::collect_note_files(&dir);
                if files.is_empty() {
                    self.show_toast("Tidak ditemukan berkas catatan (.txt/.md/.html) di folder tersebut.", true);
                    return;
                }
                let sec_name = dir
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("Impor Folder")
                    .to_string();
                let mut pages = Vec::new();
                for f in &files {
                    if let Ok(page) = model::read_note_file(f) {
                        pages.push(page);
                    }
                }
                let count = pages.len();
                let first_pid = pages.first().map(|p| p.id.clone());
                let sid = model::new_id();
                if let Some(book) = self.store.books.iter_mut().find(|b| b.id == book_id) {
                    let color = SWATCH_COLORS[book.sections.len() % SWATCH_COLORS.len()]
                        .1
                        .to_string();
                    book.sections.push(Section {
                        id: sid.clone(),
                        name: sec_name.clone(),
                        color,
                        icon: None,
                        parent_id: None,
                        is_divider: false,
                        pages,
                    });
                    self.selected_book = Some(book_id);
                    self.selected_section = Some(sid);
                    self.select_page(first_pid);
                    self.dirty = true;
                    self.save_now();
                    self.show_toast(
                        format!("{count} catatan diimpor sebagai bagian '{sec_name}'"),
                        false,
                    );
                }
            }
            AsyncAction::SmartScanReady { paths, summary } => {
                if paths.is_empty() {
                    self.modal = Some(Modal::SmartImport {
                        scanning: false,
                        plan: None,
                        message: Some(if summary.contains("dibatalkan") {
                            summary
                        } else {
                            format!("{summary} — tidak ditemukan berkas catatan (.txt/.md/.html/.note).")
                        }),
                    });
                } else {
                    let fb_book = self.current_book().map(|b| b.name.clone());
                    let fb_sec = self.current_section().map(|s| s.name.clone());
                    let plan = sorter::analyze_and_plan(
                        &paths,
                        &self.store,
                        fb_book.as_deref(),
                        fb_sec.as_deref(),
                        summary,
                    );
                    let msg = if plan.items.is_empty() {
                        Some("Berkas tidak dapat dibaca sebagai catatan teks.".into())
                    } else {
                        None
                    };
                    self.modal = Some(Modal::SmartImport {
                        scanning: false,
                        plan: if plan.items.is_empty() { None } else { Some(plan) },
                        message: msg,
                    });
                }
            }
            AsyncAction::InsertedImage { page_id, result } => match result {
                Ok((alt, rel_path)) => {
                    let snippet = format!("\n![{alt}]({rel_path})\n");
                    let cursor = self.editor_cursor;
                    let mut new_pos = None;
                    let mut before_text = None;
                    let mut after_text = None;
                    'img_loop: for b in &mut self.store.books {
                        for s in &mut b.sections {
                            if let Some(p) = s.pages.iter_mut().find(|p| p.id == page_id) {
                                let target = if p.locked {
                                    p.plain.get_or_insert_with(String::new)
                                } else {
                                    &mut p.body
                                };
                                before_text = Some(target.clone());
                                new_pos = Some(apply_editor_insert(
                                    target,
                                    cursor,
                                    EditorInsert::Raw(snippet),
                                ));
                                after_text = Some(target.clone());
                                p.updated = Some(model::now_stamp());
                                break 'img_loop;
                            }
                        }
                    }
                    if let (Some(b), Some(a)) = (before_text, after_text) {
                        self.undo_stacks
                            .entry(page_id)
                            .or_insert_with(UndoHistory::new)
                            .record(&b, &a, true);
                    }
                    if let Some(pos) = new_pos {
                        self.editor_cursor = Some((pos, pos));
                        self.pending_cursor_pos = Some(pos);
                    }
                    self.dirty = true;
                    self.save_now();
                    self.show_toast("Gambar disisipkan pada posisi kursor.", false);
                }
                Err(e) => self.show_toast(e, true),
            },
            AsyncAction::ClaudeGenerated {
                prompt_name,
                result,
            } => {
                if let Some(Modal::ClaudeFormat {
                    generating,
                    generated_output,
                    generated_prompt_name,
                    error,
                    ..
                }) = self.modal.as_mut()
                {
                    *generating = false;
                    *generated_prompt_name = prompt_name;
                    match result {
                        Ok(text) => {
                            *generated_output = Some(text);
                            *error = None;
                        }
                        Err(e) => {
                            *error = Some(e);
                        }
                    }
                }
            }
            AsyncAction::ExportedPage { path, result } => match result {
                Ok(()) => {
                    let name = path
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("berkas");
                    self.show_toast(format!("Halaman diekspor ke {name}"), false);
                }
                Err(e) => self.show_toast(e, true),
            },
            AsyncAction::BackupFinished { result } => {
                let lang = self.store.lang;
                match result {
                    Ok(summary) => {
                        let fname = summary
                            .path
                            .file_name()
                            .and_then(|s| s.to_str())
                            .unwrap_or("backup.monbackup");
                        let msg = match lang {
                            Lang::Id => format!(
                                "Cadangan berhasil disimpan ke {fname} ({} buku, {} catatan, {} terenkripsi aman, {} media).",
                                summary.book_count,
                                summary.page_count,
                                summary.locked_count,
                                summary.media_count
                            ),
                            Lang::En => format!(
                                "Backup saved to {fname} ({} books, {} notes, {} securely encrypted, {} media).",
                                summary.book_count,
                                summary.page_count,
                                summary.locked_count,
                                summary.media_count
                            ),
                        };
                        if let Some(Modal::BackupRestore { busy, status, .. }) =
                            self.modal.as_mut()
                        {
                            *busy = false;
                            *status = Some(Ok(msg.clone()));
                        }
                        self.show_toast(msg, false);
                    }
                    Err(e) => {
                        if let Some(Modal::BackupRestore { busy, status, .. }) =
                            self.modal.as_mut()
                        {
                            *busy = false;
                            *status = Some(Err(e.clone()));
                        }
                        self.show_toast(e, true);
                    }
                }
            }
            AsyncAction::RestorePicked { path, mode } => {
                let lang = self.store.lang;
                if !self.read_only_demo {
                    self.save_now();
                }
                match backup::apply_restore(
                    &mut self.store,
                    &self.data_file,
                    &media::media_dir(),
                    &path,
                    mode,
                ) {
                    Ok(summary) => {
                        // Force all restored locked notes to require password unlock again.
                        self.unlocked_pws.clear();
                        self.unlock_input.clear();
                        self.unlock_error = None;
                        self.open_tabs.clear();
                        self.selected_page = None;
                        self.selected_book = self.store.books.first().map(|b| b.id.clone());
                        self.selected_section = self
                            .store
                            .books
                            .first()
                            .and_then(|b| b.sections.iter().find(|s| !s.is_divider))
                            .map(|s| s.id.clone());
                        self.media_cache = media::MediaCache::default();
                        self.dirty = true;
                        self.save_now();
                        let snap_note = if summary.safety_snapshot.is_some() {
                            t(
                                lang,
                                " Salinan pengaman otomatis sebelum pemulihan telah dibuat.",
                                " An automatic pre-restore safety snapshot was saved.",
                            )
                        } else {
                            ""
                        };
                        let msg = match (lang, summary.mode) {
                            (Lang::Id, backup::RestoreMode::Replace) => format!(
                                "Pemulihan penuh berhasil ({} buku, {} catatan, {} tetap terenkripsi, {} media).{snap_note}",
                                summary.book_count,
                                summary.page_count,
                                summary.locked_count,
                                summary.media_restored
                            ),
                            (Lang::En, backup::RestoreMode::Replace) => format!(
                                "Full restore complete ({} books, {} notes, {} remain encrypted, {} media).{snap_note}",
                                summary.book_count,
                                summary.page_count,
                                summary.locked_count,
                                summary.media_restored
                            ),
                            (Lang::Id, backup::RestoreMode::Merge) => format!(
                                "Penggabungan cadangan selesai (+{} buku baru, +{} catatan baru, {} terenkripsi aman, {} media).{snap_note}",
                                summary.book_count,
                                summary.page_count,
                                summary.locked_count,
                                summary.media_restored
                            ),
                            (Lang::En, backup::RestoreMode::Merge) => format!(
                                "Merge restore complete (+{} new books, +{} new notes, {} securely encrypted, {} media).{snap_note}",
                                summary.book_count,
                                summary.page_count,
                                summary.locked_count,
                                summary.media_restored
                            ),
                        };
                        if let Some(Modal::BackupRestore { busy, status, .. }) =
                            self.modal.as_mut()
                        {
                            *busy = false;
                            *status = Some(Ok(msg.clone()));
                        }
                        self.show_toast(msg, false);
                    }
                    Err(e) => {
                        if let Some(Modal::BackupRestore { busy, status, .. }) =
                            self.modal.as_mut()
                        {
                            *busy = false;
                            *status = Some(Err(e.clone()));
                        }
                        self.show_toast(e, true);
                    }
                }
            }
            AsyncAction::SttTranscribed { page_id, result } => {
                self.stt_transcribing = false;
                let lang = self.store.lang;
                match result {
                    Ok(transcript) => {
                        if self.insert_transcript_into_page(&page_id, &transcript) {
                            self.save_now();
                            self.coolby.say(
                                t(
                                    lang,
                                    "Suara berhasil diubah menjadi teks!",
                                    "Voice transcribed into your note!",
                                ),
                                coolby::CoolbyMood::Happy,
                                4,
                            );
                            self.show_toast(
                                t(
                                    lang,
                                    "Transkripsi suara disisipkan ke catatan.",
                                    "Speech transcription inserted into note.",
                                ),
                                false,
                            );
                        }
                    }
                    Err(e) => {
                        if let Some(Modal::SpeechToText { status, .. }) = self.modal.as_mut() {
                            *status = Some(Err(e.clone()));
                        }
                        self.show_toast(e, true);
                    }
                }
            }
            AsyncAction::SttInstalled { result } => {
                let backend = stt::detect_backend(self.stt_model);
                match result {
                    Ok(msg) => {
                        if let Some(Modal::SpeechToText {
                            backend: b,
                            installing,
                            status,
                        }) = self.modal.as_mut()
                        {
                            *b = backend;
                            *installing = false;
                            *status = Some(Ok(msg.clone()));
                        }
                        self.show_toast(msg, false);
                    }
                    Err(e) => {
                        if let Some(Modal::SpeechToText {
                            backend: b,
                            installing,
                            status,
                        }) = self.modal.as_mut()
                        {
                            *b = backend;
                            *installing = false;
                            *status = Some(Err(e.clone()));
                        }
                        self.show_toast(e, true);
                    }
                }
            }
        }
    }

    fn insert_transcript_into_page(&mut self, page_id: &str, transcript: &str) -> bool {
        let mut inserted = false;
        'find_stt: for book in &mut self.store.books {
            for sec in &mut book.sections {
                if let Some(page) = sec.pages.iter_mut().find(|p| p.id == page_id) {
                    let body_ref = if page.locked {
                        page.plain.get_or_insert_with(String::new)
                    } else {
                        &mut page.body
                    };
                    let prev = body_ref.clone();
                    let to_insert = if body_ref.is_empty()
                        || body_ref.ends_with('\n')
                        || body_ref.ends_with(' ')
                    {
                        transcript.to_string()
                    } else {
                        format!(" {transcript}")
                    };
                    let new_pos = apply_editor_insert(
                        body_ref,
                        self.editor_cursor,
                        EditorInsert::Raw(to_insert),
                    );
                    self.undo_stacks
                        .entry(page_id.to_string())
                        .or_insert_with(UndoHistory::new)
                        .record(&prev, body_ref, true);
                    self.editor_cursor = Some((new_pos, new_pos));
                    self.pending_cursor_pos = Some(new_pos);
                    page.updated = Some(model::now_stamp());
                    inserted = true;
                    break 'find_stt;
                }
            }
        }
        if inserted {
            self.dirty = true;
        }
        inserted
    }

    fn start_stt_live(&mut self, ctx: &egui::Context) {
        let lang = self.store.lang;
        let Some(page_id) = self.selected_page.clone() else {
            self.show_toast(
                t(
                    lang,
                    "Buka catatan terlebih dahulu sebelum memulai dikte suara.",
                    "Open a note first before starting live voice dictation.",
                ),
                true,
            );
            return;
        };
        match stt::start_live_streaming(page_id, self.stt_lang, self.stt_model, ctx.clone()) {
            Ok((handle, rx)) => {
                self.stt_live = Some(handle);
                self.stt_live_rx = Some(rx);
                self.coolby.say(
                    t(
                        lang,
                        "Menyiapkan model Whisper untuk dikte live...",
                        "Loading Whisper model for live dictation...",
                    ),
                    coolby::CoolbyMood::Normal,
                    4,
                );
            }
            Err(e) => self.show_toast(e, true),
        }
    }

    fn stop_stt_live(&mut self) {
        if let Some(live) = self.stt_live.take() {
            live.stop();
        }
        let lang = self.store.lang;
        self.show_toast(
            t(
                lang,
                "Dikte live dihentikan.",
                "Live dictation stopped.",
            ),
            false,
        );
    }

    fn trigger_stt_transcribe_file(&mut self, ctx: &egui::Context) {
        let Some(page_id) = self.selected_page.clone() else {
            return;
        };
        let stt_lang = self.stt_lang;
        let stt_model = self.stt_model;
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        let ctx_clone = ctx.clone();
        self.stt_transcribing = true;
        std::thread::spawn(move || {
            if let Some(audio_path) = ubuntu::pick_audio_file() {
                let result = stt::transcribe_audio_file(&audio_path, stt_lang, stt_model);
                let _ = tx.send(AsyncAction::SttTranscribed { page_id, result });
            } else {
                let _ = tx.send(AsyncAction::SttTranscribed {
                    page_id,
                    result: Err("Pemilihan berkas audio dibatalkan.".into()),
                });
            }
            ctx_clone.request_repaint();
        });
    }

    fn trigger_stt_install(&mut self, ctx: &egui::Context) {
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        let ctx_clone = ctx.clone();
        std::thread::spawn(move || {
            let result = stt::install_faster_whisper_engine();
            let _ = tx.send(AsyncAction::SttInstalled { result });
            ctx_clone.request_repaint();
        });
    }

    fn trigger_backup_save(&mut self, ctx: &egui::Context) {
        // Re-encrypt any modified unlocked pages before snapshotting so ciphertexts are up to date
        // and plaintext never touches the backup file.
        self.sync_encrypted_pages();
        let store_snapshot = self.store.clone();
        let media_dir = media::media_dir();
        let default_name = format!(
            "my-only-notes-backup-{}",
            chrono::Local::now().format("%Y%m%d-%H%M")
        );
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        let ctx_clone = ctx.clone();
        std::thread::spawn(move || {
            if let Some(mut path) = ubuntu::pick_backup_save_file(&default_name) {
                if path
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|e| !e.eq_ignore_ascii_case("monbackup") && !e.eq_ignore_ascii_case("json"))
                    .unwrap_or(true)
                {
                    path.set_extension("monbackup");
                }
                let result = backup::write_backup_file(&store_snapshot, &media_dir, &path);
                let _ = tx.send(AsyncAction::BackupFinished { result });
                ctx_clone.request_repaint();
            }
        });
    }

    fn trigger_backup_restore(&mut self, ctx: &egui::Context, mode: backup::RestoreMode) {
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        let ctx_clone = ctx.clone();
        std::thread::spawn(move || {
            if let Some(path) = ubuntu::pick_backup_open_file() {
                let _ = tx.send(AsyncAction::RestorePicked { path, mode });
                ctx_clone.request_repaint();
            }
        });
    }

    fn relock_all(&mut self) {
        self.sync_encrypted_pages();
        for book in &mut self.store.books {
            for sec in &mut book.sections {
                for page in &mut sec.pages {
                    page.plain = None;
                }
            }
        }
        let n = self.unlocked_pws.len();
        self.unlocked_pws.clear();
        self.unlock_input.clear();
        self.unlock_error = None;
        if n > 0 {
            self.show_toast("Semua halaman terenkripsi dikunci kembali.", false);
        } else {
            self.show_toast("Tidak ada halaman terenkripsi yang sedang terbuka.", false);
        }
    }

    fn toggle_lock_current(&mut self) {
        let Some(page) = self.current_page() else {
            return;
        };
        let pid = page.id.clone();
        if page.locked {
            if self.unlocked_pws.contains_key(&pid) {
                self.sync_encrypted_pages();
                self.unlocked_pws.remove(&pid);
                if let Some(p) = self.current_page_mut() {
                    p.plain = None;
                }
                self.unlock_input.clear();
                self.unlock_error = None;
                self.show_toast("Halaman dikunci kembali.", false);
            } else {
                self.show_toast("Halaman sudah dalam keadaan terkunci.", false);
            }
        } else {
            self.open_modal(Modal::LockPage {
                page_id: pid,
                pw1: String::new(),
                pw2: String::new(),
                show_pw: false,
                error: None,
            });
        }
    }

    fn attempt_unlock_current(&mut self) {
        let pw = self.unlock_input.clone();
        if pw.is_empty() {
            self.unlock_error = Some("Masukkan kata sandi terlebih dahulu.".into());
            return;
        }
        let Some(page) = self.current_page() else {
            return;
        };
        let pid = page.id.clone();
        let salt = page.salt.clone().unwrap_or_default();
        let cipher = page.body.clone();
        match crypto::decrypt_text(&salt, &cipher, &pw) {
            Ok(plain) => {
                if let Some(p) = self.current_page_mut() {
                    p.plain = Some(plain);
                }
                self.unlocked_pws.insert(pid, pw);
                self.unlock_input.clear();
                self.unlock_error = None;
                self.show_toast("Halaman berhasil dibuka.", false);
            }
            Err(e) => {
                self.unlock_error = Some(e);
            }
        }
    }

    fn open_reminder_modal(&mut self) {
        let Some(page) = self.current_page() else {
            return;
        };
        let pid = page.id.clone();
        if let Some(rem) = &page.reminder {
            let mut parts = rem.at.split_whitespace();
            let date_str = parts
                .next()
                .unwrap_or(&chrono::Local::now().format("%Y-%m-%d").to_string())
                .to_string();
            let time_str = parts.next().unwrap_or("09:00").to_string();
            let note_str = rem.note.clone();
            self.open_modal(Modal::SetReminder {
                page_id: pid,
                date_str,
                time_str,
                note_str,
                has_existing: true,
                error: None,
            });
        } else {
            let default_dt = chrono::Local::now() + chrono::Duration::minutes(30);
            self.open_modal(Modal::SetReminder {
                page_id: pid,
                date_str: default_dt.format("%Y-%m-%d").to_string(),
                time_str: default_dt.format("%H:%M").to_string(),
                note_str: String::new(),
                has_existing: false,
                error: None,
            });
        }
    }

    fn check_reminders(&mut self, ctx: &egui::Context) {
        if self.read_only_demo {
            return;
        }
        // Check every 8 seconds and request periodic wakeups only when any active reminder exists
        let has_pending = self.store.books.iter().any(|b| {
            b.sections.iter().any(|s| {
                s.pages
                    .iter()
                    .any(|p| p.reminder.as_ref().map(|r| !r.fired).unwrap_or(false))
            })
        });
        if !has_pending {
            return;
        }
        ctx.request_repaint_after(Duration::from_secs(10));
        if self.last_reminder_check.elapsed() < Duration::from_secs(8) {
            return;
        }
        self.last_reminder_check = Instant::now();

        let now_str = chrono::Local::now().format("%Y-%m-%d %H:%M").to_string();
        let mut fired_info: Option<(String, String, String, String, String)> = None;

        'rem_scan: for book in &mut self.store.books {
            for sec in &mut book.sections {
                for page in &mut sec.pages {
                    if let Some(rem) = page.reminder.as_mut() {
                        if !rem.fired && rem.at.as_str() <= now_str.as_str() {
                            rem.fired = true;
                            let msg = if rem.note.trim().is_empty() {
                                format!("Waktunya meninjau catatan '{}'", page.title)
                            } else {
                                rem.note.clone()
                            };
                            fired_info = Some((
                                book.id.clone(),
                                sec.id.clone(),
                                page.id.clone(),
                                page.title.clone(),
                                msg,
                            ));
                            break 'rem_scan;
                        }
                    }
                }
            }
        }

        if let Some((bid, sid, pid, title, msg)) = fired_info {
            ubuntu::send_desktop_notification(&format!("Pengingat: {title}"), &msg);
            self.coolby
                .say(format!("Pengingat: {title} — {msg}"), coolby::CoolbyMood::Alert, 15);
            self.fired_reminder_banner = Some((bid, sid, pid, title, msg));
            self.dirty = true;
            self.save_now();
        }
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        if self.modal.is_some() {
            if ctx.input(|i| i.key_pressed(Key::Escape)) {
                self.modal = None;
            }
            return;
        }
        // Intercept Ctrl+Z (Undo) & Ctrl+Shift+Z / Ctrl+Y (Redo) BEFORE egui TextEdit consumes them,
        // so Backspace/Delete edits ALWAYS undo & redo reliably!
        let do_redo = ctx.input_mut(|i| {
            i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z)
                || i.consume_key(Modifiers::COMMAND, Key::Y)
        });
        let do_undo = !do_redo && ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Z));
        if do_undo {
            self.perform_undo();
            return;
        }
        if do_redo {
            self.perform_redo();
            return;
        }
        // Rich formatting shortcuts: Ctrl+B (Bold), Ctrl+I (Italic), Ctrl+U (Underline)
        if self.editor_mode != EditorMode::Rich {
            let (fmt_b, fmt_i, fmt_u) = ctx.input_mut(|i| {
                (
                    i.consume_key(Modifiers::COMMAND, Key::B),
                    i.consume_key(Modifiers::COMMAND, Key::I),
                    i.consume_key(Modifiers::COMMAND, Key::U),
                )
            });
            if fmt_b {
                self.pending_shortcut_format = Some(EditorInsert::Wrap {
                    before: "**",
                    after: "**",
                    placeholder: "teks tebal",
                });
                return;
            }
            if fmt_i {
                self.pending_shortcut_format = Some(EditorInsert::Wrap {
                    before: "*",
                    after: "*",
                    placeholder: "teks miring",
                });
                return;
            }
            if fmt_u {
                self.pending_shortcut_format = Some(EditorInsert::Wrap {
                    before: "<u>",
                    after: "</u>",
                    placeholder: "garis bawah",
                });
                return;
            }
        }
        // Tab navigation shortcuts: Ctrl+W (close tab), Ctrl+T (new note tab),
        // Ctrl+Tab / Ctrl+PageDown (next tab), Ctrl+Shift+Tab / Ctrl+PageUp (prev tab).
        let (close_tab, new_tab, prev_tab, next_tab) = ctx.input_mut(|i| {
            let prev = i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::Tab)
                || i.consume_key(Modifiers::COMMAND, Key::PageUp);
            let next = !prev
                && (i.consume_key(Modifiers::COMMAND, Key::Tab)
                    || i.consume_key(Modifiers::COMMAND, Key::PageDown));
            let close = i.consume_key(Modifiers::COMMAND, Key::W);
            let new_t = i.consume_key(Modifiers::COMMAND, Key::T);
            (close, new_t, prev, next)
        });
        if close_tab {
            if let Some(pid) = self.selected_page.clone() {
                self.close_tab_by_id(&pid);
            }
            return;
        }
        if new_tab {
            self.add_new_page();
            return;
        }
        if prev_tab {
            if let Some(pid) = tab_cycle(&self.open_tabs, self.selected_page.as_deref(), -1) {
                self.open_page_tab(pid);
            }
            return;
        }
        if next_tab {
            if let Some(pid) = tab_cycle(&self.open_tabs, self.selected_page.as_deref(), 1) {
                self.open_page_tab(pid);
            }
            return;
        }

        // Toggle Command Palette with Ctrl+K (Cmd+K on macOS)
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::K)) {
            self.command_palette.toggle();
            return;
        }

        // Toggle integrated Claude Terminal with Ctrl+` (like VSCode)
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Backtick)) {
            self.claude_term.toggle();
            return;
        }

        let (new_page, dup_page, save, search, lock, theme_toggle) = ctx.input(|i| {
            (
                i.key_pressed(Key::N) && i.modifiers.command,
                i.key_pressed(Key::D) && i.modifiers.matches_exact(Modifiers::COMMAND),
                i.key_pressed(Key::S) && i.modifiers.command,
                i.key_pressed(Key::F) && i.modifiers.command,
                i.key_pressed(Key::L) && i.modifiers.command,
                i.key_pressed(Key::D)
                    && i.modifiers.matches_exact(Modifiers::COMMAND | Modifiers::SHIFT),
            )
        });
        if new_page {
            self.add_new_page();
        }
        if dup_page {
            if let (Some(sid), Some(pid)) =
                (self.selected_section.clone(), self.selected_page.clone())
            {
                self.duplicate_page_action(sid, pid);
            }
        }
        if save {
            self.save_now();
            self.show_toast("Catatan disimpan.", false);
        }
        if search {
            self.focus_search = true;
        }
        if lock {
            self.toggle_lock_current();
        }
        if theme_toggle {
            self.store.dark_mode = !self.store.dark_mode;
            self.dirty = true;
        }
    }

    fn handle_screenshot(&mut self, ctx: &egui::Context) {
        let Some(out_path) = self.shot_path.clone() else {
            return;
        };

        // Check if screenshot arrived in input events
        let mut captured = None;
        ctx.input(|i| {
            for ev in &i.events {
                if let egui::Event::Screenshot { image, .. } = ev {
                    captured = Some(image.clone());
                }
            }
        });

        if let Some(img) = captured {
            if !self.shot_saved {
                if let Some(parent) = out_path.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let [w, h] = img.size;
                let mut rgba = Vec::with_capacity(w * h * 4);
                for px in &img.pixels {
                    rgba.extend_from_slice(&px.to_array());
                }
                if let Err(e) = image::save_buffer_with_format(
                    &out_path,
                    &rgba,
                    w as u32,
                    h as u32,
                    image::ColorType::Rgba8,
                    image::ImageFormat::Png,
                ) {
                    eprintln!("Gagal menyimpan screenshot: {e}");
                }
                self.shot_saved = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            return;
        }

        self.shot_frames += 1;
        ctx.request_repaint();
        ctx.request_repaint_after(Duration::from_millis(16));

        if self.shot_frames >= 120
            && (!self.shot_requested || (self.shot_frames - 120).is_multiple_of(30))
        {
            self.shot_requested = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
        } else if self.shot_frames >= 360 && !self.shot_saved {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

impl eframe::App for CatatanApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_async();
        self.check_reminders(ctx);
        self.handle_shortcuts(ctx);

        if self.dirty && self.last_save.elapsed() >= Duration::from_secs(3) {
            self.save_now();
        }

        if !self.read_only_demo && self.last_float_check.elapsed() >= Duration::from_millis(1200) {
            self.last_float_check = Instant::now();
            self.coolby_floating_active = coolby::is_floating_desktop_running();
        }

        let (synced_weather, home_toast, alarm_dirty) = self.home_state.tick(
            ctx,
            &mut self.coolby.pomodoro,
            &mut self.store.alarms,
            &self.store.weather_city,
            self.store.lang,
            self.read_only_demo,
            self.show_home,
        );
        if let Some(w) = synced_weather {
            self.coolby.weather = w;
        }
        if alarm_dirty {
            self.dirty = true;
            self.save_now();
        }
        if let Some((msg, is_err)) = home_toast {
            self.show_toast(msg, is_err);
        }

        self.check_vault_auto_lock(ctx);
        self.music.tick(ctx, self.read_only_demo);
        let pal = apply_theme(ctx, self.store.dark_mode);

        self.render_header(ctx, &pal);
        self.render_bottom_bar(ctx, &pal);
        if self.sidebar_open {
            self.render_left_sidebar(ctx, &pal);
        }
        if self.show_home {
            let lang = self.store.lang;
            self.render_claude_terminal(ctx, &pal);
            let home_actions = home::render_home_dashboard(
                ctx,
                &pal,
                &mut self.store,
                &mut self.home_state,
                &mut self.coolby.pomodoro,
                &mut self.music,
                lang,
            );
            self.handle_home_actions(ctx, home_actions);
        } else if self.show_board {
            let lang = self.store.lang;
            self.render_claude_terminal(ctx, &pal);
            let board_actions = board::render_board_workspace(
                ctx,
                &pal,
                &mut self.store,
                &mut self.board_ui,
                lang,
            );
            self.handle_board_actions(board_actions);
        } else {
            self.render_pages_pane(ctx, &pal);
            self.render_claude_terminal(ctx, &pal);
            self.render_editor_pane(ctx, &pal);
        }
        // Coolby auto-docks inside Claude Terminal whenever the terminal is open (even if Coolby is
        // disabled outside). Otherwise Coolby appears across Home, Board, and Notes when enabled,
        // yielding cleanly while a Home tool modal popup is open.
        let coolby_docked_in_term = self.claude_term.open;
        let home_tool_popup_open = self.show_home && self.home_state.active_tool.is_some();
        let draw_outer_avatar = self.store.show_coolby
            && !self.coolby_floating_active
            && !coolby_docked_in_term
            && !home_tool_popup_open;
        let show_coolby_overlay = self.modal.is_none()
            && !home_tool_popup_open
            && !self.coolby_floating_active
            && (draw_outer_avatar || self.coolby.panel_open);
        if show_coolby_overlay {
            self.render_coolby_overlay(ctx, &pal, draw_outer_avatar);
        }
        self.render_drag_overlay(ctx, &pal);
        if home::render_ringing_alarm_dialog(
            ctx,
            &pal,
            &mut self.home_state,
            &mut self.store.alarms,
            self.store.lang,
        ) {
            self.dirty = true;
            self.save_now();
        }
        self.render_modal(ctx, &pal);
        music::render_playlist_modal(ctx, &pal, self.store.lang, &mut self.music);
        if let Some(p_action) = productivity::render_command_palette(
            ctx,
            &pal,
            self.store.lang,
            &self.store,
            &mut self.command_palette,
        ) {
            self.handle_palette_action(p_action);
        }
        self.render_toast(ctx, &pal);

        self.handle_screenshot(ctx);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.music.stop_local();
        self.claude_term.stop_running();
        self.home_state.shutdown();
        if let Some(live) = self.stt_live.take() {
            live.stop();
        }
        if self.editing_meta {
            if let Some(p) = self.current_page_mut() {
                if p.prune_empty_meta() {
                    self.dirty = true;
                }
            }
        }
        let session_changed = self.snapshot_session() != self.store.session;
        if (self.dirty || session_changed) && !self.read_only_demo {
            self.save_now();
        }
        // Never spawn floating Coolby when closing the app if floating is NOT active.
        // Only stop an already-running floating Coolby if the user did not ask to keep it floating.
        let floating_running = !self.read_only_demo
            && (self.coolby_floating_active || coolby::is_floating_desktop_running());
        if coolby::floating_exit_action(
            self.read_only_demo,
            floating_running,
            self.store.coolby_float_on_close,
        ) == coolby::FloatingExitAction::StopFloating
        {
            coolby::stop_floating_desktop_pet();
        }
    }
}

// ============================================================================
// UI SECTIONS
// ============================================================================

impl CatatanApp {
    fn render_header(&mut self, ctx: &egui::Context, pal: &Palette) {
        let lang = self.store.lang;
        let mut toggle_theme = false;
        let mut toggle_lang = false;
        let mut trigger_new_page = false;
        let mut trigger_smart_import = false;
        let mut trigger_import_files = false;
        let mut trigger_import_folder = false;
        let mut trigger_export: Option<&'static str> = None;
        let mut trigger_lock = false;
        let mut trigger_relock_all = false;
        let mut trigger_remove_lock = false;
        let mut trigger_change_pw = false;
        let mut trigger_duplicate = false;
        #[allow(unused_mut)]
        let mut trigger_ubuntu_setup = false;
        let mut trigger_backup_modal = false;
        let mut trigger_archive_modal = false;
        let mut trigger_trash_modal = false;
        let mut trigger_claude = false;
        let mut trigger_claude_term = false;
        let mut trigger_toggle_coolby = false;
        let mut trigger_float_coolby = false;
        let mut trigger_toggle_autostart = false;
        let mut set_coolby_size: Option<u8> = None;
        let mut trigger_about = false;
        let mut trigger_cmd_palette = false;
        let mut trigger_sync_folder = false;
        let mut trigger_hero_bg_modal = false;
        let mut trigger_template: Option<productivity::NoteTemplate> = None;
        let mut search_jump: Option<(String, String, String, Option<usize>)> = None;

        let current_locked = self.current_page().map(|p| p.locked).unwrap_or(false);
        let current_unlocked = self
            .current_page()
            .map(|p| self.unlocked_pws.contains_key(&p.id))
            .unwrap_or(false);
        let archived_count: usize = self
            .store
            .books
            .iter()
            .flat_map(|b| b.sections.iter())
            .flat_map(|s| s.pages.iter())
            .filter(|p| p.archived)
            .count();
        let trash_count: usize = self.store.trash.len();

        egui::TopBottomPanel::top("header_bar")
            .exact_height(54.0)
            .frame(
                Frame::new()
                    .fill(pal.bg_header)
                    .inner_margin(Margin::symmetric(14, 8))
                    .stroke(Stroke::new(1.0_f32, pal.border)),
            )
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    // Sidebar toggle button
                    if icon_btn(
                        ui,
                        pal,
                        t(lang, "Sembunyikan/Tampilkan bilah samping", "Show/Hide sidebar"),
                        |p, r, c| {
                            draw_sidebar_icon(p, r, c);
                        },
                    )
                    .clicked()
                    {
                        self.sidebar_open = !self.sidebar_open;
                    }

                    ui.add_space(4.0);

                    // Brand icon (pure transparent backgroundless notebook glyph!) + title
                    if let Some(tex) = &self.header_icon {
                        ui.add(egui::Image::new((tex.id(), Vec2::splat(28.0))));
                    }
                    ui.label(
                        RichText::new("My Only Notes")
                            .size(16.0)
                            .strong()
                            .color(pal.text_primary),
                    );

                    ui.add_space(14.0);

                    // Sleek Pill Search Box
                    let search_w = (ui.available_width() - 710.0).clamp(150.0, 320.0);
                    let search_frame = Frame::new()
                        .fill(pal.bg_input)
                        .stroke(Stroke::new(1.0_f32, pal.border))
                        .corner_radius(CornerRadius::same(18))
                        .inner_margin(Margin::symmetric(12, 5));
                    let search_resp = search_frame.show(ui, |ui| {
                        ui.set_width(search_w);
                        ui.horizontal_centered(|ui| {
                            let (icon_rect, _) =
                                ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                            draw_search_icon(ui.painter(), icon_rect, pal.text_muted);
                            ui.add_space(4.0);
                            let te = ui.add(
                                TextEdit::singleline(&mut self.search_query)
                                    .hint_text(
                                        RichText::new(t(
                                            lang,
                                            "Cari judul & isi catatan... (Ctrl+F)",
                                            "Search titles & note contents... (Ctrl+F)",
                                        ))
                                        .color(pal.text_muted),
                                    )
                                    .frame(false)
                                    .desired_width(search_w - 42.0),
                            );
                            if self.focus_search {
                                te.request_focus();
                                self.focus_search = false;
                            }
                            if !self.search_query.is_empty()
                                && ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new("×").color(pal.text_secondary),
                                        )
                                        .frame(false),
                                    )
                                    .clicked()
                            {
                                self.search_query.clear();
                            }
                        });
                    });

                    // Live Deep Full-Text Search dropdown popup (searches titles + full body + HTML + multi-keyword!)
                    if !self.search_query.trim().is_empty() {
                        let hits = search::deep_search(
                            &self.store,
                            &self.unlocked_pws,
                            &self.search_query,
                        );
                        let q_terms: Vec<String> = self
                            .search_query
                            .trim()
                            .to_lowercase()
                            .split_whitespace()
                            .map(|s| s.to_string())
                            .collect();

                        let popup_pos = Pos2::new(
                            search_resp.response.rect.left(),
                            search_resp.response.rect.bottom() + 6.0,
                        );
                        egui::Area::new(Id::new("search_results_popup"))
                            .fixed_pos(popup_pos)
                            .order(egui::Order::Foreground)
                            .show(ctx, |ui| {
                                Frame::new()
                                    .fill(pal.bg_modal)
                                    .stroke(Stroke::new(1.0_f32, pal.border_strong))
                                    .corner_radius(CornerRadius::same(12))
                                    .inner_margin(Margin::same(10))
                                    .shadow(ctx.style().visuals.popup_shadow)
                                    .show(ui, |ui| {
                                        let pop_w = (search_w + 170.0).clamp(400.0, 540.0);
                                        ui.set_width(pop_w);
                                        if hits.is_empty() {
                                            ui.label(
                                                RichText::new(t(
                                                    lang,
                                                    "Tidak ada catatan yang cocok dengan kata kunci tersebut",
                                                    "No notes match those keywords",
                                                ))
                                                .size(12.5)
                                                .color(pal.text_muted),
                                            );
                                        } else {
                                            ui.horizontal(|ui| {
                                                let found_txt = match lang {
                                                    Lang::Id => format!(
                                                        "Ditemukan {} catatan (judul, isi & meta)",
                                                        hits.len()
                                                    ),
                                                    Lang::En => format!(
                                                        "Found {} notes (titles, body & meta)",
                                                        hits.len()
                                                    ),
                                                };
                                                ui.label(
                                                    RichText::new(found_txt)
                                                        .size(11.5)
                                                        .strong()
                                                        .color(pal.text_muted),
                                                );
                                            });
                                            ui.add_space(6.0);
                                            // Inside an auto-sized egui::Area, ScrollArea defaults
                                            // `min_scrolled_height` to 64px, which collapses multi-hit
                                            // lists to a single card. Setting it to `max_list_h` expands
                                            // multi-result lists cleanly while still shrinking snugly
                                            // when only 1-2 items match.
                                            let max_list_h = (ctx.screen_rect().bottom()
                                                - popup_pos.y
                                                - 64.0)
                                                .clamp(260.0, 520.0);
                                            ScrollArea::vertical()
                                                .id_salt("search_results_scroll")
                                                .max_height(max_list_h)
                                                .min_scrolled_height(max_list_h)
                                                .show(
                                                ui,
                                                |ui| {
                                                    for hit in hits.into_iter().take(40) {
                                                        let card = Frame::new()
                                                            .fill(pal.bg_card)
                                                            .stroke(Stroke::new(1.0_f32, pal.border))
                                                            .corner_radius(CornerRadius::same(9))
                                                            .inner_margin(Margin::symmetric(10, 8))
                                                            .show(ui, |ui| {
                                                                ui.set_width(ui.available_width());
                                                                ui.horizontal(|ui| {
                                                                    let title_txt = if hit.locked {
                                                                        format!(
                                                                            "{}  ({})",
                                                                            hit.page_title,
                                                                            t(lang, "Terkunci", "Locked")
                                                                        )
                                                                    } else {
                                                                        hit.page_title.clone()
                                                                    };
                                                                    ui.label(
                                                                        RichText::new(truncate_chars(
                                                                            &title_txt, 42,
                                                                        ))
                                                                        .size(13.5)
                                                                        .strong()
                                                                        .color(pal.text_primary),
                                                                    );
                                                                    ui.with_layout(
                                                                        Layout::right_to_left(
                                                                            Align::Center,
                                                                        ),
                                                                        |ui| {
                                                                            stat_pill(
                                                                                ui,
                                                                                &format!(
                                                                                    "{} {}",
                                                                                    hit.match_count,
                                                                                    t(lang, "cocok", "hits")
                                                                                ),
                                                                                pal.accent_soft,
                                                                                pal.accent,
                                                                            );
                                                                        },
                                                                    );
                                                                });

                                                                if !hit.snippet.is_empty() {
                                                                    ui.add_space(3.0);
                                                                    render_highlighted_snippet(
                                                                        ui,
                                                                        pal,
                                                                        &hit.snippet,
                                                                        &q_terms,
                                                                    );
                                                                }

                                                                ui.add_space(3.0);
                                                                ui.label(
                                                                    RichText::new(format!(
                                                                        "{} › {}",
                                                                        hit.book_name,
                                                                        hit.section_name
                                                                    ))
                                                                    .size(11.0)
                                                                    .color(pal.text_muted),
                                                                );
                                                            });
                                                        if card
                                                            .response
                                                            .interact(Sense::click())
                                                            .clicked()
                                                        {
                                                            search_jump = Some((
                                                                hit.book_id,
                                                                hit.section_id,
                                                                hit.page_id,
                                                                hit.first_match_char,
                                                            ));
                                                        }
                                                        ui.add_space(5.0);
                                                    }
                                                },
                                            );
                                        }
                                    });
                            });
                    }

                    // Right-aligned action controls — UNIFORM 34px height across EVERY button!
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        // 1. Uniform 34x34 Circular "..." Settings & Overflow Menu
                        let more_popup_id = ui.make_persistent_id("header_more_menu_popup");
                        let more_resp = circle_icon_btn(
                            ui,
                            pal,
                            t(lang, "Pengaturan & Menu lainnya", "Settings & More options"),
                            |p, r| draw_dots_icon(p, r, pal.text_secondary),
                        );
                        if more_resp.clicked() {
                            ui.memory_mut(|m| m.toggle_popup(more_popup_id));
                        }
                        egui::popup_below_widget(
                            ui,
                            more_popup_id,
                            &more_resp,
                            egui::PopupCloseBehavior::CloseOnClickOutside,
                            |ui| {
                                ui.set_min_width(235.0);

                                // Quick Access: Command Palette
                                if ui
                                    .button(
                                        RichText::new(t(
                                            lang,
                                            "⌘ Command Palette (Ctrl+K)",
                                            "⌘ Command Palette (Ctrl+K)",
                                        ))
                                        .strong()
                                        .color(pal.accent),
                                    )
                                    .clicked()
                                {
                                    trigger_cmd_palette = true;
                                    ui.close_menu();
                                }

                                ui.separator();

                                // 1. Notes & Templates
                                ui.menu_button(
                                    t(lang, "Catatan & Template", "Notes & Templates"),
                                    |ui| {
                                        ui.set_min_width(225.0);
                                        ui.menu_button(
                                            t(lang, "Buat dari Template...", "New from Template..."),
                                            |ui| {
                                                ui.set_min_width(210.0);
                                                for tpl in productivity::NoteTemplate::ALL {
                                                    if ui.button(tpl.label(lang)).clicked() {
                                                        trigger_template = Some(tpl);
                                                        ui.close_menu();
                                                    }
                                                }
                                            },
                                        );
                                        if ui
                                            .button(t(
                                                lang,
                                                "Duplikat halaman aktif (Ctrl+D)",
                                                "Duplicate active page (Ctrl+D)",
                                            ))
                                            .clicked()
                                        {
                                            trigger_duplicate = true;
                                            ui.close_menu();
                                        }
                                        ui.menu_button(
                                            t(lang, "Ekspor halaman aktif...", "Export active page..."),
                                            |ui| {
                                                ui.set_min_width(160.0);
                                                for (lbl_id, lbl_en, ext) in [
                                                    ("Sebagai PDF (.pdf)...", "As PDF (.pdf)...", "pdf"),
                                                    ("Sebagai Word (.docx)...", "As Word (.docx)...", "docx"),
                                                    ("Sebagai HTML (.html)...", "As HTML (.html)...", "html"),
                                                    (
                                                        "Sebagai Markdown (.md)...",
                                                        "As Markdown (.md)...",
                                                        "md",
                                                    ),
                                                    ("Sebagai Teks (.txt)...", "As Text (.txt)...", "txt"),
                                                ] {
                                                    if ui.button(t(lang, lbl_id, lbl_en)).clicked() {
                                                        trigger_export = Some(ext);
                                                        ui.close_menu();
                                                    }
                                                }
                                            },
                                        );
                                        ui.separator();
                                        if ui
                                            .button(
                                                RichText::new(t(
                                                    lang,
                                                    "Impor & Sortir Otomatis (Offline)...",
                                                    "Smart Auto-Sort Import (Offline)...",
                                                ))
                                                .strong()
                                                .color(pal.accent),
                                            )
                                            .clicked()
                                        {
                                            trigger_smart_import = true;
                                            ui.close_menu();
                                        }
                                    },
                                );

                                // 2. AI & Assistant (Claude + Coolby)
                                ui.menu_button(
                                    t(lang, "AI & Asisten (Claude / Coolby)", "AI & Assistant (Claude / Coolby)"),
                                    |ui| {
                                        ui.set_min_width(245.0);
                                        if ui
                                            .button(
                                                RichText::new(t(
                                                    lang,
                                                    ">_ Claude Terminal (CLI Chat, Ctrl+`)",
                                                    ">_ Claude Terminal (CLI Chat, Ctrl+`)",
                                                ))
                                                .color(pal.emerald),
                                            )
                                            .clicked()
                                        {
                                            trigger_claude_term = true;
                                            ui.close_menu();
                                        }
                                        if ui
                                            .button(
                                                RichText::new(t(
                                                    lang,
                                                    "Format dengan Claude AI (Master Prompt)...",
                                                    "Format with Claude AI (Master Prompt)...",
                                                ))
                                                .color(pal.accent),
                                            )
                                            .clicked()
                                        {
                                            trigger_claude = true;
                                            ui.close_menu();
                                        }
                                        ui.separator();
                                        let coolby_lbl = if self.store.show_coolby {
                                            t(
                                                lang,
                                                "Sembunyikan Companion Pet Coolby",
                                                "Hide Coolby Companion Pet",
                                            )
                                        } else {
                                            t(
                                                lang,
                                                "Tampilkan Companion Pet Coolby",
                                                "Show Coolby Companion Pet",
                                            )
                                        };
                                        if ui.button(coolby_lbl).clicked() {
                                            trigger_toggle_coolby = true;
                                            ui.close_menu();
                                        }
                                        let float_lbl = if self.coolby_floating_active {
                                            t(
                                                lang,
                                                "Hentikan Coolby Mengambang",
                                                "Stop Floating Coolby",
                                            )
                                        } else {
                                            t(
                                                lang,
                                                "Melayangkan Coolby di Desktop (Always on Top)",
                                                "Float Coolby on Desktop (Always on Top)",
                                            )
                                        };
                                        if ui
                                            .button(RichText::new(float_lbl).color(pal.emerald))
                                            .clicked()
                                        {
                                            trigger_float_coolby = true;
                                            ui.close_menu();
                                        }
                                        ui.menu_button(t(lang, "Ukuran Coolby...", "Coolby size..."), |ui| {
                                            ui.set_min_width(150.0);
                                            for (idx, lbl) in tray::SIZE_LABELS_ID.iter().enumerate() {
                                                let lbl = t(lang, lbl, tray::SIZE_LABELS_EN[idx]);
                                                let is_cur = self.store.coolby_size == idx as u8;
                                                let text = if is_cur {
                                                    format!("{lbl}  *")
                                                } else {
                                                    lbl.to_string()
                                                };
                                                if ui.button(text).clicked() {
                                                    set_coolby_size = Some(idx as u8);
                                                    ui.close_menu();
                                                }
                                            }
                                        });
                                    },
                                );

                                // 3. Data & Security
                                ui.menu_button(
                                    t(lang, "Data & Keamanan", "Data & Security"),
                                    |ui| {
                                        ui.set_min_width(240.0);
                                        if ui
                                            .button(
                                                RichText::new(t(
                                                    lang,
                                                    "Cadangkan & Pulihkan Data (Backup/Restore)...",
                                                    "Backup & Restore Data...",
                                                ))
                                                .color(pal.emerald),
                                            )
                                            .clicked()
                                        {
                                            trigger_backup_modal = true;
                                            ui.close_menu();
                                        }
                                        if ui
                                            .button(t(
                                                lang,
                                                "Folder Sync & Auto-Lock Brankas...",
                                                "Sync Folder & Vault Auto-Lock...",
                                            ))
                                            .clicked()
                                        {
                                            trigger_sync_folder = true;
                                            ui.close_menu();
                                        }
                                        ui.separator();
                                        if ui
                                            .button(t(
                                                lang,
                                                "Kunci semua halaman yang terbuka",
                                                "Lock all unlocked pages",
                                            ))
                                            .clicked()
                                        {
                                            trigger_relock_all = true;
                                            ui.close_menu();
                                        }
                                        if current_locked && current_unlocked {
                                            if ui
                                                .button(t(
                                                    lang,
                                                    "Ganti kata sandi halaman...",
                                                    "Change page password...",
                                                ))
                                                .clicked()
                                            {
                                                trigger_change_pw = true;
                                                ui.close_menu();
                                            }
                                            if ui
                                                .button(
                                                    RichText::new(t(
                                                        lang,
                                                        "Hapus proteksi kata sandi permanen...",
                                                        "Remove password protection permanently...",
                                                    ))
                                                    .color(pal.danger),
                                                )
                                                .clicked()
                                            {
                                                trigger_remove_lock = true;
                                                ui.close_menu();
                                            }
                                        }
                                    },
                                );

                                // 4. Appearance & System
                                ui.menu_button(
                                    t(lang, "Tampilan & Sistem", "Appearance & System"),
                                    |ui| {
                                        ui.set_min_width(240.0);
                                        if ui
                                            .button(t(
                                                lang,
                                                "Atur Background Banner Home...",
                                                "Customize Home Banner Background...",
                                            ))
                                            .clicked()
                                        {
                                            trigger_hero_bg_modal = true;
                                            ui.close_menu();
                                        }
                                        ui.separator();
                                        // Launch at Startup toggle switch
                                        {
                                            let row_w = ui.available_width();
                                            let (sw_rect, sw_resp) = ui.allocate_exact_size(
                                                Vec2::new(row_w, 28.0),
                                                Sense::click(),
                                            );
                                            if sw_resp.hovered() {
                                                ui.painter().rect_filled(
                                                    sw_rect,
                                                    CornerRadius::same(6),
                                                    pal.bg_card_hover,
                                                );
                                            }
                                            ui.painter().text(
                                                Pos2::new(sw_rect.left() + 6.0, sw_rect.center().y),
                                                Align2::LEFT_CENTER,
                                                t(lang, "Jalankan saat startup", "Launch at startup"),
                                                FontId::proportional(12.5),
                                                if self.autostart_enabled {
                                                    pal.text_primary
                                                } else {
                                                    pal.text_secondary
                                                },
                                            );
                                            let track_r = Rect::from_center_size(
                                                Pos2::new(sw_rect.right() - 20.0, sw_rect.center().y),
                                                Vec2::new(30.0, 16.0),
                                            );
                                            ui.painter().rect_filled(
                                                track_r,
                                                CornerRadius::same(8),
                                                if self.autostart_enabled {
                                                    pal.accent
                                                } else {
                                                    pal.border_strong
                                                },
                                            );
                                            let kx = if self.autostart_enabled {
                                                track_r.right() - 8.0
                                            } else {
                                                track_r.left() + 8.0
                                            };
                                            ui.painter().circle_filled(
                                                Pos2::new(kx, track_r.center().y),
                                                6.0,
                                                Color32::WHITE,
                                            );
                                            if sw_resp.clicked() {
                                                trigger_toggle_autostart = true;
                                            }
                                        }
                                        #[cfg(target_os = "linux")]
                                        {
                                            let installed = ubuntu::is_desktop_installed();
                                            let ub_lbl = if installed {
                                                t(
                                                    lang,
                                                    "Terpasang di Menu Ubuntu...",
                                                    "Installed in Ubuntu Menu...",
                                                )
                                            } else {
                                                t(
                                                    lang,
                                                    "Pasang ke Menu Ubuntu (Ikon & Launcher)...",
                                                    "Install to Ubuntu Menu (Icon & Launcher)...",
                                                )
                                            };
                                            if ui
                                                .button(RichText::new(ub_lbl).color(if installed {
                                                    pal.emerald
                                                } else {
                                                    pal.text_primary
                                                }))
                                                .clicked()
                                            {
                                                trigger_ubuntu_setup = true;
                                                ui.close_menu();
                                            }
                                        }
                                    },
                                );

                                ui.separator();
                                if ui
                                    .button(t(
                                        lang,
                                        "Tentang My Only Notes...",
                                        "About My Only Notes...",
                                    ))
                                    .clicked()
                                {
                                    trigger_about = true;
                                    ui.close_menu();
                                }
                            },
                        );

                        // 2. Uniform 34x34 Circular Dark / Light Mode toggle
                        let theme_tip = if pal.dark {
                            t(
                                lang,
                                "Ganti ke Mode Terang (Ctrl+Shift+D)",
                                "Switch to Light Mode (Ctrl+Shift+D)",
                            )
                        } else {
                            t(
                                lang,
                                "Ganti ke Mode Gelap (Ctrl+Shift+D)",
                                "Switch to Dark Mode (Ctrl+Shift+D)",
                            )
                        };
                        if circle_icon_btn(ui, pal, theme_tip, |p, r| {
                            if pal.dark {
                                draw_moon_icon(p, r, pal.amber);
                            } else {
                                draw_sun_icon(p, r, pal.amber);
                            }
                        })
                        .clicked()
                        {
                            toggle_theme = true;
                        }

                        // 3. Uniform 34px Bilingual ID / EN pill
                        let lang_btn = egui::Button::new(
                            RichText::new(lang.code())
                                .size(12.0)
                                .strong()
                                .color(pal.text_secondary),
                        )
                        .fill(pal.bg_card)
                        .stroke(Stroke::new(1.0_f32, pal.border))
                        .corner_radius(CornerRadius::same(10))
                        .min_size(Vec2::new(38.0, 34.0));
                        if ui
                            .add(lang_btn)
                            .on_hover_text(t(
                                lang,
                                "Ganti bahasa ke English (EN)",
                                "Switch language to Bahasa Indonesia (ID)",
                            ))
                            .clicked()
                        {
                            toggle_lang = true;
                        }

                        // 3b. Uniform 34px Trash (Sampah) pill — placed right after Archive (visually: Lock | Archive | Trash)
                        let trash_lbl = if trash_count > 0 {
                            format!("{} ({trash_count})", t(lang, "Sampah", "Trash"))
                        } else {
                            t(lang, "Sampah", "Trash").to_string()
                        };
                        let trash_fg = if trash_count > 0 {
                            pal.danger
                        } else {
                            pal.text_primary
                        };
                        if pill_icon_btn(
                            ui,
                            pal,
                            &trash_lbl,
                            pal.bg_card,
                            trash_fg,
                            t(
                                lang,
                                "Pulihkan atau hapus permanen item yang dihapus (30 hari)",
                                "Restore or permanently delete removed items (30 days)",
                            ),
                            draw_trash_icon,
                        )
                        .clicked()
                        {
                            trigger_trash_modal = true;
                        }

                        // 3a. Uniform 34px Archive (Arsip) pill — right after Lock
                        let arch_lbl = if archived_count > 0 {
                            format!("{} ({archived_count})", t(lang, "Arsip", "Archive"))
                        } else {
                            t(lang, "Arsip", "Archive").to_string()
                        };
                        let arch_fg = if archived_count > 0 {
                            pal.amber
                        } else {
                            pal.text_primary
                        };
                        if pill_icon_btn(
                            ui,
                            pal,
                            &arch_lbl,
                            pal.bg_card,
                            arch_fg,
                            t(
                                lang,
                                "Lihat, pulihkan, atau kelola catatan yang diarsipkan",
                                "View, restore, or manage archived notes",
                            ),
                            draw_archive_icon,
                        )
                        .clicked()
                        {
                            trigger_archive_modal = true;
                        }

                        // 4. Uniform 34px Lock / Security pill button
                        if current_locked && current_unlocked {
                            let sec_popup_id = ui.make_persistent_id("header_security_popup");
                            let sec_resp = pill_icon_btn(
                                ui,
                                pal,
                                t(lang, "Keamanan", "Security"),
                                pal.emerald_soft,
                                pal.emerald,
                                t(lang, "Kelola enkripsi halaman ini", "Manage page encryption"),
                                |p, r, c| draw_lock_icon(p, r, c, false),
                            );
                            if sec_resp.clicked() {
                                ui.memory_mut(|m| m.toggle_popup(sec_popup_id));
                            }
                            egui::popup_below_widget(
                                ui,
                                sec_popup_id,
                                &sec_resp,
                                egui::PopupCloseBehavior::CloseOnClick,
                                |ui| {
                                    ui.set_min_width(220.0);
                                    if ui
                                        .button(t(
                                            lang,
                                            "Kunci kembali sekarang (Ctrl+L)",
                                            "Lock again now (Ctrl+L)",
                                        ))
                                        .clicked()
                                    {
                                        trigger_lock = true;
                                    }
                                    if ui
                                        .button(t(lang, "Ganti kata sandi...", "Change password..."))
                                        .clicked()
                                    {
                                        trigger_change_pw = true;
                                    }
                                    ui.separator();
                                    if ui
                                        .button(
                                            RichText::new(t(
                                                lang,
                                                "Hapus kunci permanen...",
                                                "Remove lock permanently...",
                                            ))
                                            .color(pal.danger),
                                        )
                                        .clicked()
                                    {
                                        trigger_remove_lock = true;
                                    }
                                },
                            );
                        } else {
                            let (lock_label, lock_bg, lock_fg) = if current_locked {
                                (t(lang, "Terkunci", "Locked"), pal.emerald_soft, pal.emerald)
                            } else {
                                (t(lang, "Kunci", "Lock"), pal.bg_card, pal.text_primary)
                            };
                            if pill_icon_btn(
                                ui,
                                pal,
                                lock_label,
                                lock_bg,
                                lock_fg,
                                t(
                                    lang,
                                    "Lindungi halaman dengan kata sandi (Ctrl+L)",
                                    "Protect page with password (Ctrl+L)",
                                ),
                                |p, r, c| draw_lock_icon(p, r, c, current_locked),
                            )
                            .clicked()
                            {
                                trigger_lock = true;
                            }
                        }

                        // 5. Uniform 34px Import pill button with crisp vector import tray icon
                        let imp_popup_id = ui.make_persistent_id("header_import_popup");
                        let imp_resp = pill_icon_btn(
                            ui,
                            pal,
                            t(lang, "Impor", "Import"),
                            pal.bg_card,
                            pal.text_primary,
                            t(lang, "Impor catatan lokal", "Import local notes"),
                            draw_import_icon,
                        );
                        if imp_resp.clicked() {
                            ui.memory_mut(|m| m.toggle_popup(imp_popup_id));
                        }
                        egui::popup_below_widget(
                            ui,
                            imp_popup_id,
                            &imp_resp,
                            egui::PopupCloseBehavior::CloseOnClick,
                            |ui| {
                                ui.set_min_width(250.0);
                                if ui
                                    .button(
                                        RichText::new(t(
                                            lang,
                                            "Impor & Sortir Otomatis (Offline)...",
                                            "Smart Auto-Sort Import (Offline)...",
                                        ))
                                        .strong()
                                        .color(pal.accent),
                                    )
                                    .clicked()
                                {
                                    trigger_smart_import = true;
                                }
                                ui.separator();
                                if ui
                                    .button(t(
                                        lang,
                                        "Impor berkas catatan ke bagian ini...",
                                        "Import note files into this section...",
                                    ))
                                    .clicked()
                                {
                                    trigger_import_files = true;
                                }
                                if ui
                                    .button(t(
                                        lang,
                                        "Impor 1 folder sebagai bagian baru...",
                                        "Import folder as a new section...",
                                    ))
                                    .clicked()
                                {
                                    trigger_import_folder = true;
                                }
                            },
                        );

                        // 6. Uniform 34px Primary Vibrant Purple "+ Catatan" / "+ Note" pill button
                        let new_btn = egui::Button::new(
                            RichText::new(t(lang, "+ Catatan", "+ Note"))
                                .size(13.0)
                                .strong()
                                .color(Color32::WHITE),
                        )
                        .fill(pal.accent)
                        .stroke(Stroke::NONE)
                        .corner_radius(CornerRadius::same(10))
                        .min_size(Vec2::new(96.0, 34.0));
                        if ui
                            .add(new_btn)
                            .on_hover_text(t(
                                lang,
                                "Buat catatan baru (Ctrl+N)",
                                "Create new note (Ctrl+N)",
                            ))
                            .clicked()
                        {
                            trigger_new_page = true;
                        }
                    });
                });
            });

        if toggle_theme {
            self.store.dark_mode = !self.store.dark_mode;
            self.dirty = true;
        }
        if toggle_lang {
            self.store.lang = self.store.lang.toggle();
            self.saved_label = t(self.store.lang, "Tersimpan", "Saved").to_string();
            self.dirty = true;
            self.save_now();
            self.show_toast(
                t(
                    self.store.lang,
                    "Bahasa diubah ke Bahasa Indonesia (ID).",
                    "Language switched to English (EN).",
                ),
                false,
            );
        }
        if trigger_float_coolby {
            self.coolby_floating_active = coolby::toggle_floating_desktop_pet();
            self.show_toast(
                if self.coolby_floating_active {
                    t(
                        self.store.lang,
                        "Coolby melayang Always-on-Top di desktop Anda! Cek system tray.",
                        "Coolby is now floating Always-on-Top on your desktop! Check your system tray.",
                    )
                } else {
                    t(
                        self.store.lang,
                        "Coolby mengambang dihentikan.",
                        "Floating Coolby stopped.",
                    )
                },
                false,
            );
        }
        if let Some(size) = set_coolby_size {
            self.store.coolby_size = size;
            self.dirty = true;
            self.save_now();
        }
        if trigger_new_page {
            self.show_home = false;
            self.show_board = false;
            self.add_new_page();
        }
        if trigger_smart_import {
            self.open_modal(Modal::SmartImport {
                scanning: false,
                plan: None,
                message: None,
            });
        }
        if trigger_import_files {
            self.trigger_import_files(ctx, None);
        }
        if trigger_import_folder {
            self.trigger_import_folder(ctx);
        }
        if let Some(ext) = trigger_export {
            self.trigger_export_page(ctx, ext);
        }
        if trigger_lock {
            self.toggle_lock_current();
        }
        if trigger_relock_all {
            self.relock_all();
        }
        if trigger_duplicate {
            if let (Some(sid), Some(pid)) =
                (self.selected_section.clone(), self.selected_page.clone())
            {
                self.duplicate_page_action(sid, pid);
            }
        }
        if trigger_change_pw {
            if let Some(p) = self.current_page() {
                self.open_modal(Modal::ChangePassword {
                    page_id: p.id.clone(),
                    pw1: String::new(),
                    pw2: String::new(),
                    show_pw: false,
                    error: None,
                });
            }
        }
        if trigger_remove_lock {
            if let Some(p) = self.current_page() {
                self.open_modal(Modal::ConfirmDelete {
                    title: "Hapus Proteksi Kata Sandi".into(),
                    message: format!(
                        "Halaman '{}' akan disimpan kembali tanpa enkripsi. Lanjutkan?",
                        p.title
                    ),
                    target: DeleteTarget::RemoveLock(p.id.clone()),
                });
            }
        }
        if trigger_ubuntu_setup {
            self.open_modal(Modal::UbuntuSetup { status: None });
        }
        if trigger_toggle_autostart {
            self.toggle_autostart();
        }
        if trigger_backup_modal {
            self.open_modal(Modal::BackupRestore {
                mode: backup::RestoreMode::Merge,
                busy: false,
                status: None,
            });
        }
        if trigger_archive_modal {
            self.open_modal(Modal::Archive {
                query: String::new(),
            });
        }
        if trigger_trash_modal {
            self.open_modal(Modal::Trash {
                query: String::new(),
            });
        }
        if trigger_claude {
            self.open_modal(Modal::ClaudeFormat {
                selected_prompt_idx: 0,
                show_api_key: false,
                generating: false,
                generated_output: None,
                generated_prompt_name: String::new(),
                error: None,
            });
        }
        if trigger_claude_term {
            self.claude_term.toggle();
        }
        if trigger_toggle_coolby {
            self.store.show_coolby = !self.store.show_coolby;
            self.dirty = true;
            self.save_now();
            if self.store.show_coolby {
                self.coolby.say("Halo lagi! Coolby siap menemani.", coolby::CoolbyMood::Happy, 4);
            }
        }
        if trigger_about {
            self.open_modal(Modal::About);
        }
        if trigger_cmd_palette {
            self.command_palette.toggle();
        }
        if trigger_sync_folder {
            self.open_modal(Modal::SyncFolder { status: None });
        }
        if trigger_hero_bg_modal {
            self.show_home = true;
            self.show_board = false;
            self.home_state.hero_bg_modal_open = true;
        }
        if let Some(tpl) = trigger_template {
            self.add_page_from_template(tpl);
        }
        if let Some((bid, sid, pid, first_char)) = search_jump {
            self.show_home = false;
            self.show_board = false;
            let active_q = self.search_query.trim().to_string();
            // Expand the parent section in the sidebar tree if the target is a sub-section.
            if let Some(parent_id) = self
                .store
                .books
                .iter()
                .find(|b| b.id == bid)
                .and_then(|b| b.sections.iter().find(|s| s.id == sid))
                .and_then(|s| s.parent_id.clone())
            {
                self.collapsed_sections.remove(&parent_id);
            }
            self.selected_book = Some(bid);
            self.selected_section = Some(sid);
            self.select_page(Some(pid));
            self.active_find_query = active_q.clone();
            self.active_find_idx = 0;
            if let Some(ch_pos) = first_char {
                let len = active_q
                    .split_whitespace()
                    .next()
                    .map(|t| t.chars().count())
                    .unwrap_or(1);
                self.pending_cursor_range = Some((ch_pos, ch_pos + len));
            }
            self.search_query.clear();
            self.scroll_to_selected_page = true;
        }
    }

    fn render_left_sidebar(&mut self, ctx: &egui::Context, pal: &Palette) {
        let lang = self.store.lang;
        let mut click_book: Option<String> = None;
        let mut click_section: Option<String> = None;
        let mut toggle_collapse: Option<String> = None;
        let mut promote_subsection: Option<(String, String)> = None;
        let mut open_modal: Option<Modal> = None;
        let mut import_into_section: Option<String> = None;
        let mut trigger_import_folder = false;
        let mut drop_page_to_book: Option<String> = None;
        let mut drop_page_to_section: Option<(String, String)> = None;
        let mut drop_section_to_book: Option<String> = None;
        let mut start_drag_section: Option<(String, String, String)> = None;
        let mut move_book_dir: Option<(String, bool)> = None;
        let mut move_section_dir: Option<(String, bool)> = None;

        let pointer_pos = ctx.input(|i| i.pointer.interact_pos().or(i.pointer.hover_pos()));
        let pointer_released = ctx.input(|i| i.pointer.any_released());
        let is_dragging_page = self.dragging_page.is_some();
        let is_dragging_sec = self.dragging_section.is_some();
        let drag_src_sec = self.dragging_page.as_ref().map(|(s, _, _)| s.clone());
        let drag_src_book = self.dragging_section.as_ref().map(|(b, _, _)| b.clone());

        let books_snapshot: Vec<(String, String, String, usize)> = self
            .store
            .books
            .iter()
            .map(|b| {
                let real_secs = b.sections.iter().filter(|s| !s.is_divider).count();
                (b.id.clone(), b.name.clone(), b.color.clone(), real_secs)
            })
            .collect();

        let current_book_id = self.selected_book.clone();

        // (id, name, color, icon, active_page_count, parent_id, is_divider)
        let sections_snapshot: Vec<(
            String,
            String,
            String,
            Option<String>,
            usize,
            Option<String>,
            bool,
        )> = self
            .current_book()
            .map(|b| {
                b.sections
                    .iter()
                    .map(|s| {
                        let active_cnt = s.pages.iter().filter(|p| !p.archived).count();
                        (
                            s.id.clone(),
                            s.name.clone(),
                            s.color.clone(),
                            s.icon.clone(),
                            active_cnt,
                            s.parent_id.clone(),
                            s.is_divider,
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();

        // Build ordered display tree: top-level sections/dividers, with child sub-sections nested right underneath!
        let mut top_ids: HashSet<String> = HashSet::new();
        for (sid, _, _, _, _, pid, _) in &sections_snapshot {
            if pid.is_none() {
                top_ids.insert(sid.clone());
            }
        }
        // Any sub-section whose parent no longer exists is treated as top-level
        let mut display_rows: Vec<(usize, bool, bool)> = Vec::new(); // (idx in snapshot, is_child, has_children)
        for (idx, (sid, _, _, _, _, pid, is_div)) in sections_snapshot.iter().enumerate() {
            let is_top = pid.as_deref().map(|p| !top_ids.contains(p)).unwrap_or(true);
            if !is_top {
                continue;
            }
            let children: Vec<usize> = if *is_div {
                Vec::new()
            } else {
                sections_snapshot
                    .iter()
                    .enumerate()
                    .filter(|(_, (_, _, _, _, _, cpid, cdiv))| {
                        !cdiv && cpid.as_deref() == Some(sid.as_str())
                    })
                    .map(|(ci, _)| ci)
                    .collect()
            };
            let has_children = !children.is_empty();
            display_rows.push((idx, false, has_children));
            if has_children && !self.collapsed_sections.contains(sid) {
                for ci in children {
                    display_rows.push((ci, true, false));
                }
            }
        }

        egui::SidePanel::left("books_sections_panel")
            .resizable(true)
            .default_width(226.0)
            .width_range(190.0..=300.0)
            .frame(
                Frame::new()
                    .fill(pal.bg_sidebar)
                    .inner_margin(Margin::symmetric(8, 8))
                    .stroke(Stroke::new(1.0_f32, pal.border)),
            )
            .show(ctx, |ui| {
                // --- HOME DASHBOARD NAV BUTTON ---
                {
                    let home_w = ui.available_width();
                    let (h_rect, h_resp) =
                        ui.allocate_exact_size(Vec2::new(home_w, 29.0), Sense::click());
                    let h_bg = if self.show_home {
                        pal.bg_card_active
                    } else if h_resp.hovered() {
                        pal.bg_card_hover
                    } else {
                        Color32::TRANSPARENT
                    };
                    ui.painter()
                        .rect_filled(h_rect, CornerRadius::same(8), h_bg);
                    if self.show_home {
                        ui.painter().rect_stroke(
                            h_rect,
                            CornerRadius::same(8),
                            Stroke::new(1.0_f32, pal.accent.linear_multiply(0.5)),
                            egui::StrokeKind::Inside,
                        );
                    }
                    let hic = Rect::from_center_size(
                        Pos2::new(h_rect.left() + 15.0, h_rect.center().y),
                        Vec2::splat(13.5),
                    );
                    draw_home_icon(
                        ui.painter(),
                        hic,
                        if self.show_home {
                            pal.accent
                        } else {
                            pal.text_secondary
                        },
                    );
                    ui.painter().text(
                        Pos2::new(h_rect.left() + 29.0, h_rect.center().y),
                        Align2::LEFT_CENTER,
                        "Home",
                        FontId::proportional(12.8),
                        if self.show_home {
                            pal.text_primary
                        } else {
                            pal.text_secondary
                        },
                    );
                    if h_resp
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(t(
                            lang,
                            "Buka Dashboard Home, Jam, Cuaca & Tools Produktivitas",
                            "Open Home Dashboard, Clock, Weather & Productivity Tools",
                        ))
                        .clicked()
                    {
                        self.show_home = true;
                        self.show_board = false;
                    }
                }
                ui.add_space(6.0);

                // --- CATATAN SAYA / MY NOTES (compact padding for more visible items) ---
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(t(lang, "CATATAN SAYA", "MY NOTEBOOKS"))
                            .size(10.2)
                            .strong()
                            .color(pal.text_muted),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if small_plus_btn(ui, pal, t(lang, "Tambah Buku Baru", "Add New Notebook"))
                            .clicked()
                        {
                            let color = SWATCH_COLORS[books_snapshot.len() % SWATCH_COLORS.len()]
                                .1
                                .to_string();
                            open_modal = Some(Modal::NewBook {
                                name: String::new(),
                                color,
                            });
                        }
                    });
                });

                ui.add_space(3.0);

                ScrollArea::vertical()
                    .id_salt("books_scroll")
                    .max_height(152.0)
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        for (bid, bname, bcolor, sec_count) in &books_snapshot {
                            let active = !self.show_home
                                && !self.show_board
                                && self.selected_book.as_deref() == Some(bid.as_str());
                            let color = parse_hex(bcolor);
                            let can_drop = is_dragging_page
                                || (is_dragging_sec
                                    && drag_src_book.as_deref() != Some(bid.as_str()));
                            let (resp, hovered_drop, _) = sidebar_row(
                                ui,
                                pal,
                                bname,
                                *sec_count,
                                color,
                                None,
                                active,
                                false,
                                0.0,
                                None,
                                can_drop,
                                pointer_pos,
                            );
                            if hovered_drop && pointer_released {
                                if is_dragging_page {
                                    drop_page_to_book = Some(bid.clone());
                                } else if is_dragging_sec {
                                    drop_section_to_book = Some(bid.clone());
                                }
                            } else if resp.clicked() && !is_dragging_page && !is_dragging_sec {
                                click_book = Some(bid.clone());
                            }
                            resp.context_menu(|ui| {
                                if ui
                                    .button(t(lang, "Ganti nama & warna...", "Rename & color..."))
                                    .clicked()
                                {
                                    open_modal = Some(Modal::RenameBook {
                                        book_id: bid.clone(),
                                        name: bname.clone(),
                                        color: bcolor.clone(),
                                    });
                                    ui.close_menu();
                                }
                                if ui
                                    .button(t(
                                        lang,
                                        "Impor folder ke buku ini...",
                                        "Import folder into this notebook...",
                                    ))
                                    .clicked()
                                {
                                    click_book = Some(bid.clone());
                                    trigger_import_folder = true;
                                    ui.close_menu();
                                }
                                if ui
                                    .button(t(
                                        lang,
                                        "Kunci seluruh buku ini...",
                                        "Lock this entire notebook...",
                                    ))
                                    .clicked()
                                {
                                    open_modal = Some(Modal::LockBulk {
                                        target: LockBulkTarget::Book(bid.clone()),
                                        pw1: String::new(),
                                        pw2: String::new(),
                                        show_pw: false,
                                        error: None,
                                    });
                                    ui.close_menu();
                                }
                                ui.separator();
                                if ui
                                    .button(t(lang, "Pindahkan ke atas", "Move up"))
                                    .clicked()
                                {
                                    move_book_dir = Some((bid.clone(), true));
                                    ui.close_menu();
                                }
                                if ui
                                    .button(t(lang, "Pindahkan ke bawah", "Move down"))
                                    .clicked()
                                {
                                    move_book_dir = Some((bid.clone(), false));
                                    ui.close_menu();
                                }
                                ui.separator();
                                if ui
                                    .button(
                                        RichText::new(t(lang, "Hapus buku...", "Delete notebook..."))
                                            .color(pal.danger),
                                    )
                                    .clicked()
                                {
                                    open_modal = Some(Modal::ConfirmDelete {
                                        title: t(lang, "Hapus Buku Catatan", "Delete Notebook")
                                            .into(),
                                        message: match lang {
                                            Lang::Id => format!(
                                                "Hapus buku '{}' beserta seluruh bagian dan halamannya?",
                                                bname
                                            ),
                                            Lang::En => format!(
                                                "Delete notebook '{}' and all its sections and pages?",
                                                bname
                                            ),
                                        },
                                        target: DeleteTarget::Book(bid.clone()),
                                    });
                                    ui.close_menu();
                                }
                            });
                        }
                    });

                ui.add_space(6.0);
                ui.add(egui::Separator::default().spacing(4.0));
                ui.add_space(4.0);

                // --- BAGIAN / SECTIONS (compact padding for more visible items) ---
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(t(lang, "BAGIAN", "SECTIONS"))
                            .size(10.2)
                            .strong()
                            .color(pal.text_muted),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if small_plus_btn(ui, pal, t(lang, "Tambah Bagian Baru", "Add New Section"))
                            .clicked()
                        {
                            if let Some(bid) = &current_book_id {
                                let color = SWATCH_COLORS
                                    [(sections_snapshot.len() + 1) % SWATCH_COLORS.len()]
                                    .1
                                    .to_string();
                                open_modal = Some(Modal::NewSection {
                                    book_id: bid.clone(),
                                    parent_id: None,
                                    parent_name: None,
                                    is_divider: false,
                                    name: String::new(),
                                    color,
                                    icon: "auto".into(),
                                });
                            }
                        }
                        // Quick Add Divider (Pembatas Sub-Bab) button
                        let div_btn = egui::Button::new(
                            RichText::new("—")
                                .size(11.5)
                                .strong()
                                .color(pal.text_secondary),
                        )
                        .fill(pal.bg_card)
                        .stroke(Stroke::new(1.0_f32, pal.border))
                        .corner_radius(CornerRadius::same(6))
                        .min_size(Vec2::new(24.0, 24.0));
                        if ui
                            .add(div_btn)
                            .on_hover_text(t(
                                lang,
                                "Tambah Pembatas / Divider Sub-Bab",
                                "Add Section Divider / Chapter Header",
                            ))
                            .clicked()
                        {
                            if let Some(bid) = &current_book_id {
                                open_modal = Some(Modal::NewSection {
                                    book_id: bid.clone(),
                                    parent_id: None,
                                    parent_name: None,
                                    is_divider: true,
                                    name: String::new(),
                                    color: "#FBBF24".into(),
                                    icon: "auto".into(),
                                });
                            }
                        }
                    });
                });

                ui.add_space(3.0);

                // Hard-clip the scrollable Sections list to the exact space remaining above the
                // compact 4-row footer (Separator + Claude Terminal + Board + Timeline/Gantt + Coolby)
                // so sections NEVER overlap the Board/Gantt buttons at any window size.
                let footer_reserve = 142.0;
                let sec_height = (ui.available_height() - footer_reserve).max(48.0);
                ui.allocate_ui_with_layout(
                    Vec2::new(ui.available_width(), sec_height),
                    Layout::top_down(Align::LEFT),
                    |ui| {
                        ScrollArea::vertical()
                            .id_salt("sections_scroll")
                            .max_height(sec_height)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                ui.spacing_mut().item_spacing.y = 2.0;
                                if display_rows.is_empty() {
                                    ui.label(
                                        RichText::new(t(
                                            lang,
                                            "Belum ada bagian.\nKlik + untuk membuat.",
                                            "No sections yet.\nClick + to create one.",
                                        ))
                                        .size(12.0)
                                        .color(pal.text_muted),
                                    );
                                }
                                for (idx, is_child, has_children) in &display_rows {
                                    let (sid, sname, scolor, sicon, page_count, _pid, is_div) =
                                        &sections_snapshot[*idx];
                                    let color = parse_hex(scolor);

                                    if *is_div {
                                        let div_resp = sidebar_divider_row(ui, pal, sname, color);
                                        div_resp.context_menu(|ui| {
                                            if ui
                                        .button(t(
                                            lang,
                                            "Ubah judul pembatas...",
                                            "Rename divider...",
                                        ))
                                        .clicked()
                                    {
                                        if let Some(bid) = &current_book_id {
                                            open_modal = Some(Modal::RenameSection {
                                                book_id: bid.clone(),
                                                section_id: sid.clone(),
                                                name: sname.clone(),
                                                color: scolor.clone(),
                                                icon: sicon
                                                    .clone()
                                                    .unwrap_or_else(|| "auto".into()),
                                            });
                                        }
                                        ui.close_menu();
                                    }
                                    ui.separator();
                                    if ui
                                        .button(
                                            RichText::new(t(
                                                lang,
                                                "Hapus pembatas...",
                                                "Delete divider...",
                                            ))
                                            .color(pal.danger),
                                        )
                                        .clicked()
                                    {
                                        if let Some(bid) = &current_book_id {
                                            open_modal = Some(Modal::ConfirmDelete {
                                                title: t(lang, "Hapus Pembatas", "Delete Divider")
                                                    .into(),
                                                message: match lang {
                                                    Lang::Id => format!("Hapus pembatas '{}'?", sname),
                                                    Lang::En => format!("Delete divider '{}'?", sname),
                                                },
                                                target: DeleteTarget::Section {
                                                    book_id: bid.clone(),
                                                    section_id: sid.clone(),
                                                },
                                            });
                                        }
                                        ui.close_menu();
                                    }
                                });
                                continue;
                            }

                            let active = !self.show_home
                                && !self.show_board
                                && self.selected_section.as_deref() == Some(sid.as_str());
                            let can_drop = is_dragging_page
                                && drag_src_sec.as_deref() != Some(sid.as_str());
                            let collapse_state = if *has_children {
                                Some(self.collapsed_sections.contains(sid))
                            } else {
                                None
                            };
                            let (resp, hovered_drop, chevron_clicked) = sidebar_row(
                                ui,
                                pal,
                                sname,
                                *page_count,
                                color,
                                sicon.as_deref(),
                                active,
                                true,
                                if *is_child { 18.0 } else { 0.0 },
                                collapse_state,
                                can_drop,
                                pointer_pos,
                            );
                            if chevron_clicked {
                                toggle_collapse = Some(sid.clone());
                            } else if hovered_drop && pointer_released && is_dragging_page {
                                if let Some(bid) = &current_book_id {
                                    drop_page_to_section = Some((bid.clone(), sid.clone()));
                                }
                            } else if resp.drag_started() {
                                if let Some(bid) = &current_book_id {
                                    start_drag_section =
                                        Some((bid.clone(), sid.clone(), sname.clone()));
                                }
                            } else if resp.clicked() && !is_dragging_page && !is_dragging_sec {
                                click_section = Some(sid.clone());
                            }
                            resp.context_menu(|ui| {
                                if !*is_child {
                                    if ui
                                        .button(
                                            RichText::new(t(
                                                lang,
                                                "+ Tambah Sub-Bagian (Sub-Bab)...",
                                                "+ Add Sub-Section...",
                                            ))
                                            .color(pal.accent),
                                        )
                                        .clicked()
                                    {
                                        if let Some(bid) = &current_book_id {
                                            let sub_col = SWATCH_COLORS
                                                [(sections_snapshot.len() + 2) % SWATCH_COLORS.len()]
                                                .1
                                                .to_string();
                                            open_modal = Some(Modal::NewSection {
                                                book_id: bid.clone(),
                                                parent_id: Some(sid.clone()),
                                                parent_name: Some(sname.clone()),
                                                is_divider: false,
                                                name: String::new(),
                                                color: sub_col,
                                                icon: "auto".into(),
                                            });
                                        }
                                        ui.close_menu();
                                    }
                                    ui.separator();
                                } else if ui
                                    .button(t(
                                        lang,
                                        "Jadikan bagian utama",
                                        "Promote to top section",
                                    ))
                                    .clicked()
                                {
                                    if let Some(bid) = &current_book_id {
                                        promote_subsection = Some((bid.clone(), sid.clone()));
                                    }
                                    ui.close_menu();
                                }
                                if ui
                                    .button(t(
                                        lang,
                                        "Ubah nama, ikon & warna...",
                                        "Edit name, icon & color...",
                                    ))
                                    .clicked()
                                {
                                    if let Some(bid) = &current_book_id {
                                        open_modal = Some(Modal::RenameSection {
                                            book_id: bid.clone(),
                                            section_id: sid.clone(),
                                            name: sname.clone(),
                                            color: scolor.clone(),
                                            icon: sicon
                                                .clone()
                                                .unwrap_or_else(|| "auto".into()),
                                        });
                                    }
                                    ui.close_menu();
                                }
                                if ui
                                    .button(t(
                                        lang,
                                        "Impor berkas catatan ke sini...",
                                        "Import note files here...",
                                    ))
                                    .clicked()
                                {
                                    import_into_section = Some(sid.clone());
                                    ui.close_menu();
                                }
                                if !*is_div
                                    && ui
                                        .button(t(
                                            lang,
                                            "Kunci seluruh bagian ini...",
                                            "Lock this entire section...",
                                        ))
                                        .clicked()
                                {
                                    if let Some(bid) = &current_book_id {
                                        open_modal = Some(Modal::LockBulk {
                                            target: LockBulkTarget::Section {
                                                book_id: bid.clone(),
                                                section_id: sid.clone(),
                                            },
                                            pw1: String::new(),
                                            pw2: String::new(),
                                            show_pw: false,
                                            error: None,
                                        });
                                    }
                                    ui.close_menu();
                                }
                                ui.separator();
                                if ui
                                    .button(t(lang, "Pindahkan ke atas", "Move up"))
                                    .clicked()
                                {
                                    move_section_dir = Some((sid.clone(), true));
                                    ui.close_menu();
                                }
                                if ui
                                    .button(t(lang, "Pindahkan ke bawah", "Move down"))
                                    .clicked()
                                {
                                    move_section_dir = Some((sid.clone(), false));
                                    ui.close_menu();
                                }
                                ui.separator();
                                if ui
                                    .button(
                                        RichText::new(t(lang, "Hapus bagian...", "Delete section..."))
                                            .color(pal.danger),
                                    )
                                    .clicked()
                                {
                                    if let Some(bid) = &current_book_id {
                                        open_modal = Some(Modal::ConfirmDelete {
                                            title: t(lang, "Hapus Bagian", "Delete Section").into(),
                                            message: match lang {
                                                Lang::Id => format!(
                                                    "Hapus bagian '{}' beserta semua halamannya?",
                                                    sname
                                                ),
                                                Lang::En => format!(
                                                    "Delete section '{}' and all of its pages?",
                                                    sname
                                                ),
                                            },
                                            target: DeleteTarget::Section {
                                                book_id: bid.clone(),
                                                section_id: sid.clone(),
                                            },
                                        });
                                    }
                                    ui.close_menu();
                                }
                            });
                        }
                            });
                    },
                );

                // Compact Bottom Sidebar Footer (top-down below hard-clipped Sections — zero overlap!)
                // Settings & Launch at startup live cleanly in the top-right "..." menu.
                let mut open_coolby_panel = false;
                ui.scope(|ui| {
                    ui.spacing_mut().item_spacing.y = 3.0;
                    ui.add(egui::Separator::default().spacing(5.0));

                    // 1. Integrated Claude Terminal toggle row (CLI Chat, Ctrl+`)
                    {
                        let term_w = ui.available_width();
                        let (term_rect, term_resp) =
                            ui.allocate_exact_size(Vec2::new(term_w, 27.0), Sense::click());
                        let term_bg = if self.claude_term.open {
                            pal.emerald_soft
                        } else if term_resp.hovered() {
                            pal.bg_card_hover
                        } else {
                            Color32::TRANSPARENT
                        };
                        ui.painter()
                            .rect_filled(term_rect, CornerRadius::same(7), term_bg);
                        ui.painter().text(
                            Pos2::new(term_rect.left() + 15.0, term_rect.center().y),
                            Align2::CENTER_CENTER,
                            ">_",
                            FontId::monospace(11.2),
                            pal.emerald,
                        );
                        ui.painter().text(
                            Pos2::new(term_rect.left() + 28.0, term_rect.center().y),
                            Align2::LEFT_CENTER,
                            "Claude Terminal",
                            FontId::proportional(12.0),
                            if self.claude_term.open {
                                pal.emerald
                            } else {
                                pal.text_secondary
                            },
                        );
                        if self.claude_term.running {
                            ui.painter().circle_filled(
                                Pos2::new(term_rect.right() - 14.0, term_rect.center().y),
                                3.8,
                                pal.amber,
                            );
                        }
                        if term_resp
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(t(
                                lang,
                                "Buka terminal chat Claude CLI (Ctrl+`)",
                                "Open Claude CLI chat terminal (Ctrl+`)",
                            ))
                            .clicked()
                        {
                            self.claude_term.toggle();
                        }
                    }

                    // 2. Task Board (Kanban) row — placed right ABOVE Timeline / Gantt!
                    {
                        let open_tasks = board::count_open_board_tasks(&self.store);
                        let board_w = ui.available_width();
                        let (board_rect, board_resp) =
                            ui.allocate_exact_size(Vec2::new(board_w, 27.0), Sense::click());
                        let board_bg = if self.show_board {
                            pal.bg_card_active
                        } else if board_resp.hovered() {
                            pal.bg_card_hover
                        } else {
                            Color32::TRANSPARENT
                        };
                        ui.painter()
                            .rect_filled(board_rect, CornerRadius::same(7), board_bg);
                        if self.show_board {
                            ui.painter().rect_stroke(
                                board_rect,
                                CornerRadius::same(7),
                                Stroke::new(1.0_f32, pal.accent.linear_multiply(0.5)),
                                egui::StrokeKind::Inside,
                            );
                        }
                        let board_ic = Rect::from_center_size(
                            Pos2::new(board_rect.left() + 15.0, board_rect.center().y),
                            Vec2::splat(12.5),
                        );
                        board::draw_board_icon(
                            ui.painter(),
                            board_ic,
                            if self.show_board {
                                pal.accent
                            } else {
                                Color32::from_rgb(139, 92, 246)
                            },
                        );
                        ui.painter().text(
                            Pos2::new(board_rect.left() + 28.0, board_rect.center().y),
                            Align2::LEFT_CENTER,
                            t(lang, "Board (Kanban)", "Board (Kanban)"),
                            FontId::proportional(12.0),
                            if self.show_board {
                                pal.text_primary
                            } else {
                                pal.text_secondary
                            },
                        );
                        let board_badge_r = Rect::from_center_size(
                            Pos2::new(board_rect.right() - 15.0, board_rect.center().y),
                            Vec2::new(20.0, 16.0),
                        );
                        ui.painter().rect_filled(
                            board_badge_r,
                            CornerRadius::same(8),
                            if self.show_board {
                                pal.accent_soft
                            } else {
                                pal.bg_input
                            },
                        );
                        ui.painter().text(
                            board_badge_r.center(),
                            Align2::CENTER_CENTER,
                            open_tasks.to_string(),
                            FontId::proportional(10.2),
                            if open_tasks > 0 || self.show_board {
                                pal.accent
                            } else {
                                pal.text_muted
                            },
                        );
                        if board_resp
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(t(
                                lang,
                                "Buka Kanban Board untuk kelola catatan & daftar tugas",
                                "Open Kanban Board to manage notes & task lists",
                            ))
                            .clicked()
                        {
                            self.show_board = true;
                            self.show_home = false;
                        }
                    }

                    // 3. Project Timeline / Gantt Chart row
                    {
                        let gantt_count = gantt::count_global_timeline_items(&self.store);
                        let gantt_w = ui.available_width();
                        let (gantt_rect, gantt_resp) =
                            ui.allocate_exact_size(Vec2::new(gantt_w, 27.0), Sense::click());
                        let gantt_bg = if gantt_resp.hovered() {
                            pal.bg_card_hover
                        } else {
                            Color32::TRANSPARENT
                        };
                        ui.painter()
                            .rect_filled(gantt_rect, CornerRadius::same(7), gantt_bg);
                        let gantt_ic = Rect::from_center_size(
                            Pos2::new(gantt_rect.left() + 15.0, gantt_rect.center().y),
                            Vec2::splat(12.5),
                        );
                        draw_gantt_icon(ui.painter(), gantt_ic, pal.accent);
                        ui.painter().text(
                            Pos2::new(gantt_rect.left() + 28.0, gantt_rect.center().y),
                            Align2::LEFT_CENTER,
                            t(lang, "Timeline / Gantt", "Timeline / Gantt"),
                            FontId::proportional(12.0),
                            pal.text_secondary,
                        );
                        let gantt_badge_r = Rect::from_center_size(
                            Pos2::new(gantt_rect.right() - 15.0, gantt_rect.center().y),
                            Vec2::new(20.0, 16.0),
                        );
                        ui.painter()
                            .rect_filled(gantt_badge_r, CornerRadius::same(8), pal.bg_input);
                        ui.painter().text(
                            gantt_badge_r.center(),
                            Align2::CENTER_CENTER,
                            gantt_count.to_string(),
                            FontId::proportional(10.2),
                            if gantt_count > 0 {
                                pal.accent
                            } else {
                                pal.text_muted
                            },
                        );
                        if gantt_resp
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(t(
                                lang,
                                "Buka Gantt Chart & jadwal lintas buku catatan",
                                "Open cross-notebook Gantt Chart & timeline scheduler",
                            ))
                            .clicked()
                        {
                            open_modal = Some(Modal::GlobalGantt);
                        }
                    }

                    ui.add_space(2.0);

                    // 4. Compact Coolby Assistant button (sleek single-row 31px card!)
                    {
                        let card_w = ui.available_width();
                        let (card_rect, card_resp) =
                            ui.allocate_exact_size(Vec2::new(card_w, 31.0), Sense::click());
                        let card_bg = if card_resp.hovered() {
                            pal.bg_card_hover
                        } else {
                            pal.bg_card
                        };
                        let card_stroke = if card_resp.hovered() {
                            Stroke::new(1.0_f32, pal.accent.linear_multiply(0.75))
                        } else {
                            Stroke::new(1.0_f32, pal.border)
                        };
                        ui.painter()
                            .rect_filled(card_rect, CornerRadius::same(8), card_bg);
                        ui.painter().rect_stroke(
                            card_rect,
                            CornerRadius::same(8),
                            card_stroke,
                            egui::StrokeKind::Inside,
                        );

                        let av_rect = Rect::from_center_size(
                            Pos2::new(card_rect.left() + 16.0, card_rect.center().y),
                            Vec2::splat(19.0),
                        );
                        draw_coolby_mini_avatar(ui.painter(), av_rect);

                        ui.painter().text(
                            Pos2::new(card_rect.left() + 31.0, card_rect.center().y),
                            Align2::LEFT_CENTER,
                            "Coolby",
                            FontId::proportional(12.0),
                            pal.text_primary,
                        );
                        if self.coolby_floating_active {
                            ui.painter().text(
                                Pos2::new(card_rect.right() - 22.0, card_rect.center().y),
                                Align2::RIGHT_CENTER,
                                t(lang, "Aktif", "Float"),
                                FontId::proportional(10.0),
                                pal.emerald,
                            );
                        }
                        ui.painter().text(
                            Pos2::new(card_rect.right() - 11.0, card_rect.center().y),
                            Align2::CENTER_CENTER,
                            "›",
                            FontId::proportional(13.5),
                            pal.text_muted,
                        );
                        if card_resp
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(t(
                                lang,
                                "Klik untuk membuka panel catatan & pengingat cepat Coolby",
                                "Click to open Coolby quick note & reminder panel",
                            ))
                            .clicked()
                        {
                            open_coolby_panel = true;
                        }
                    }
                });

                if open_coolby_panel {
                    self.store.show_coolby = true;
                    self.coolby.panel_open = !self.coolby.panel_open;
                }
            });

        if let Some(sid) = toggle_collapse {
            if !self.collapsed_sections.remove(&sid) {
                self.collapsed_sections.insert(sid);
            }
        }
        if let Some((bid, sid)) = promote_subsection {
            if let Some(b) = self.store.books.iter_mut().find(|b| b.id == bid) {
                if let Some(s) = b.sections.iter_mut().find(|s| s.id == sid) {
                    s.parent_id = None;
                    self.dirty = true;
                    self.save_now();
                }
            }
        }
        if let Some((bid, up)) = move_book_dir {
            if self.store.move_book(&bid, up) {
                self.dirty = true;
                self.save_now();
            }
        }
        if let Some((sid, up)) = move_section_dir {
            if let Some(bid) = current_book_id.clone() {
                if self.store.move_section(&bid, &sid, up) {
                    self.dirty = true;
                    self.save_now();
                }
            }
        }
        if let Some(drag) = start_drag_section {
            self.dragging_section = Some(drag);
        }
        if let Some((to_bid, to_sid)) = drop_page_to_section {
            if let Some((from_sid, pid, _)) = self.dragging_page.take() {
                if let Some((_bname, sname)) =
                    self.store.move_page_to_section(&from_sid, &pid, &to_bid, &to_sid)
                {
                    self.selected_book = Some(to_bid);
                    self.selected_section = Some(to_sid);
                    self.select_page(Some(pid));
                    self.dirty = true;
                    self.save_now();
                    self.show_toast(
                        match lang {
                            Lang::Id => format!("Catatan dipindahkan ke bagian '{sname}'"),
                            Lang::En => format!("Note moved to section '{sname}'"),
                        },
                        false,
                    );
                }
            }
        }
        if let Some(to_bid) = drop_page_to_book {
            if let Some((from_sid, pid, _)) = self.dragging_page.take() {
                if let Some((to_sid, bname, sname)) =
                    self.store.move_page_to_book(&from_sid, &pid, &to_bid)
                {
                    self.selected_book = Some(to_bid);
                    self.selected_section = Some(to_sid);
                    self.select_page(Some(pid));
                    self.dirty = true;
                    self.save_now();
                    self.show_toast(
                        match lang {
                            Lang::Id => format!("Catatan dipindahkan ke '{bname}' › '{sname}'"),
                            Lang::En => format!("Note moved to '{bname}' › '{sname}'"),
                        },
                        false,
                    );
                }
            }
        }
        if let Some(to_bid) = drop_section_to_book {
            if let Some((from_bid, sid, _)) = self.dragging_section.take() {
                if let Some((bname, sname)) =
                    self.store.move_section_to_book(&from_bid, &sid, &to_bid)
                {
                    self.selected_book = Some(to_bid);
                    self.select_section(sid);
                    self.dirty = true;
                    self.save_now();
                    self.show_toast(
                        match lang {
                            Lang::Id => format!("Bagian '{sname}' dipindahkan ke buku '{bname}'"),
                            Lang::En => format!("Section '{sname}' moved to notebook '{bname}'"),
                        },
                        false,
                    );
                }
            }
        }
        if let Some(bid) = click_book {
            self.show_home = false;
            self.show_board = false;
            self.select_book(bid);
        }
        if let Some(sid) = click_section {
            self.show_home = false;
            self.show_board = false;
            self.select_section(sid);
        }
        if let Some(m) = open_modal {
            self.open_modal(m);
        }
        if let Some(sid) = import_into_section {
            self.trigger_import_files(ctx, Some(sid));
        }
        if trigger_import_folder {
            self.trigger_import_folder(ctx);
        }
    }

    fn render_pages_pane(&mut self, ctx: &egui::Context, pal: &Palette) {
        let lang = self.store.lang;
        let mut click_page: Option<String> = None;
        let mut trigger_new_page = false;
        let mut open_modal: Option<Modal> = None;
        let mut trigger_lock_page: Option<String> = None;
        let mut trigger_dup_page: Option<(String, String)> = None;
        let mut toggle_pin_page: Option<(String, String)> = None;
        let mut archive_page: Option<(String, String)> = None;
        let mut set_color_page: Option<(String, String, Option<String>)> = None;
        let mut start_drag_page: Option<(String, String, String)> = None;
        let mut menu_move_page: Option<(String, String, String, String)> = None;
        let mut move_page_dir: Option<(String, String, bool)> = None;
        let mut toggle_select_page: Option<String> = None;
        let mut bulk_archive = false;
        let mut bulk_delete = false;
        let mut bulk_move: Option<(String, String)> = None;

        let all_destinations: Vec<(String, String, Vec<(String, String, bool)>)> = self
            .store
            .books
            .iter()
            .map(|b| {
                (
                    b.id.clone(),
                    b.name.clone(),
                    b.sections
                        .iter()
                        .filter(|s| !s.is_divider)
                        .map(|s| (s.id.clone(), s.name.clone(), s.parent_id.is_some()))
                        .collect(),
                )
            })
            .collect();
        let dragged_pid = self.dragging_page.as_ref().map(|(_, pid, _)| pid.clone());

        let sec_info = self.current_section().map(|s| {
            let active_cnt = s.pages.iter().filter(|p| !p.archived).count();
            (s.id.clone(), s.name.clone(), parse_hex(&s.color), active_cnt)
        });

        // (id, title, preview, date, locked, unlocked, pinned, color_opt)
        let mut pages_snapshot: Vec<(
            String,
            String,
            String,
            String,
            bool,
            bool,
            bool,
            Option<String>,
            String,
            String,
        )> = self.current_section()
                .map(|s| {
                    s.pages
                        .iter()
                        .filter(|p| !p.archived)
                        .map(|p| {
                            let unlocked = self.unlocked_pws.contains_key(&p.id);
                            let preview = if p.locked && !unlocked {
                                t(
                                    lang,
                                    "Dilindungi kata sandi AES-256",
                                    "AES-256 password protected",
                                )
                                .to_string()
                            } else {
                                let src = if p.locked {
                                    p.plain.as_deref().unwrap_or("")
                                } else {
                                    &p.body
                                };
                                make_preview(src, lang)
                            };
                            let date_label = if let Some(upd) = &p.updated {
                                format!("{} {upd}", t(lang, "Diperbarui", "Updated"))
                            } else {
                                format!("{} {}", t(lang, "Dibuat", "Created"), p.created)
                            };
                            let rem_tag = p
                                .reminder
                                .as_ref()
                                .filter(|r| !r.fired)
                                .map(|r| format!("  •  {} {}", t(lang, "Pengingat", "Reminder"), r.at))
                                .unwrap_or_default();
                            let updated_or_created =
                                p.updated.clone().unwrap_or_else(|| p.created.clone());
                            (
                                p.id.clone(),
                                if p.title.trim().is_empty() {
                                    t(lang, "(Tanpa judul)", "(Untitled)").to_string()
                                } else {
                                    p.title.clone()
                                },
                                preview,
                                format!("{date_label}{rem_tag}"),
                                p.locked,
                                unlocked,
                                p.pinned,
                                p.color.clone(),
                                p.created.clone(),
                                updated_or_created,
                            )
                        })
                        .collect()
                })
                .unwrap_or_default();

        // Apply the chosen sort (Manual keeps insertion order as-is), then always float
        // pinned notes to the top on top of whatever ordering was just chosen.
        match self.page_sort {
            PageSortMode::Manual => {}
            PageSortMode::UpdatedDesc => pages_snapshot.sort_by(|a, b| b.9.cmp(&a.9)),
            PageSortMode::CreatedDesc => pages_snapshot.sort_by(|a, b| b.8.cmp(&a.8)),
            PageSortMode::TitleAsc => {
                pages_snapshot.sort_by(|a, b| a.1.to_lowercase().cmp(&b.1.to_lowercase()))
            }
        }
        pages_snapshot.sort_by_key(|p| !p.6);

        egui::SidePanel::left("pages_list_panel")
            .resizable(true)
            .default_width(262.0)
            .width_range(210.0..=360.0)
            .frame(
                Frame::new()
                    .fill(pal.bg_list)
                    .inner_margin(Margin::symmetric(10, 12))
                    .stroke(Stroke::new(1.0_f32, pal.border)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if let Some((_, sname, scolor, count)) = &sec_info {
                        let (dot_rect, _) =
                            ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
                        ui.painter()
                            .circle_filled(dot_rect.center(), 4.5, *scolor);
                        ui.label(
                            RichText::new(sname)
                                .size(14.0)
                                .strong()
                                .color(pal.text_primary),
                        );
                        ui.label(
                            RichText::new(format!("({count})"))
                                .size(12.0)
                                .color(pal.text_muted),
                        );
                    } else {
                        ui.label(
                            RichText::new(t(lang, "HALAMAN", "PAGES"))
                                .size(12.0)
                                .strong()
                                .color(pal.text_muted),
                        );
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if small_plus_btn(
                            ui,
                            pal,
                            t(lang, "Tambah Halaman Baru (Ctrl+N)", "Add New Page (Ctrl+N)"),
                        )
                        .clicked()
                        {
                            trigger_new_page = true;
                        }
                    });
                });

                // Select & Sort controls get their own row (and wrap if the panel is narrow)
                // so they never fight the title row above for space and overlap it.
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    let select_btn = egui::Button::new(
                        RichText::new(if self.multi_select_mode {
                            t(lang, "Batal Pilih", "Cancel select")
                        } else {
                            t(lang, "Pilih", "Select")
                        })
                        .size(11.0)
                        .color(if self.multi_select_mode {
                            pal.accent
                        } else {
                            pal.text_secondary
                        }),
                    )
                    .fill(if self.multi_select_mode {
                        pal.accent_soft
                    } else {
                        pal.bg_card
                    })
                    .stroke(Stroke::new(1.0_f32, pal.border));
                    if ui.add(select_btn).clicked() {
                        self.multi_select_mode = !self.multi_select_mode;
                        self.selected_pages.clear();
                    }
                    ui.menu_button(
                        RichText::new(format!(
                            "{} {}",
                            t(lang, "Urutkan:", "Sort:"),
                            self.page_sort.label(lang)
                        ))
                        .size(11.0)
                        .color(pal.text_secondary),
                        |ui| {
                            ui.set_min_width(150.0);
                            for mode in [
                                PageSortMode::Manual,
                                PageSortMode::UpdatedDesc,
                                PageSortMode::CreatedDesc,
                                PageSortMode::TitleAsc,
                            ] {
                                let is_cur = self.page_sort == mode;
                                let lbl = if is_cur {
                                    format!("{}  *", mode.label(lang))
                                } else {
                                    mode.label(lang).to_string()
                                };
                                if ui.button(lbl).clicked() {
                                    self.page_sort = mode;
                                    ui.close_menu();
                                }
                            }
                        },
                    );
                });

                if self.multi_select_mode && !self.selected_pages.is_empty() {
                    ui.add_space(6.0);
                    Frame::new()
                        .fill(pal.accent_soft)
                        .stroke(Stroke::new(1.0_f32, pal.accent))
                        .corner_radius(CornerRadius::same(9))
                        .inner_margin(Margin::symmetric(10, 7))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    RichText::new(match lang {
                                        Lang::Id => format!("{} dipilih", self.selected_pages.len()),
                                        Lang::En => format!("{} selected", self.selected_pages.len()),
                                    })
                                    .size(12.0)
                                    .strong()
                                    .color(pal.accent),
                                );
                                ui.menu_button(t(lang, "Pindahkan...", "Move..."), |ui| {
                                    ui.set_min_width(190.0);
                                    for (bid, bname, secs) in &all_destinations {
                                        ui.label(
                                            RichText::new(bname)
                                                .size(11.0)
                                                .strong()
                                                .color(pal.text_muted),
                                        );
                                        for (sid, sname, is_sub) in secs {
                                            let prefix = if *is_sub { "    └ " } else { "  " };
                                            if ui.button(format!("{prefix}{sname}")).clicked() {
                                                bulk_move = Some((bid.clone(), sid.clone()));
                                                ui.close_menu();
                                            }
                                        }
                                        ui.add_space(4.0);
                                    }
                                });
                                if ui.button(t(lang, "Arsipkan", "Archive")).clicked() {
                                    bulk_archive = true;
                                }
                                if ui
                                    .button(
                                        RichText::new(t(lang, "Hapus...", "Delete...")).color(pal.danger),
                                    )
                                    .clicked()
                                {
                                    bulk_delete = true;
                                }
                                if ui.button(t(lang, "Batal", "Clear")).clicked() {
                                    self.selected_pages.clear();
                                }
                            });
                        });
                }

                ui.add_space(10.0);

                let should_scroll_to_active = std::mem::take(&mut self.scroll_to_selected_page);
                ScrollArea::vertical()
                    .id_salt("pages_scroll")
                    .show(ui, |ui| {
                        if pages_snapshot.is_empty() {
                            ui.add_space(28.0);
                            ui.vertical_centered(|ui| {
                                ui.label(
                                    RichText::new(t(lang, "Belum ada halaman", "No pages yet"))
                                        .size(13.5)
                                        .color(pal.text_secondary),
                                );
                                ui.add_space(6.0);
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new(t(lang, "+ Buat Halaman", "+ Create Page"))
                                                .size(12.5)
                                                .color(Color32::WHITE),
                                        )
                                        .fill(pal.accent)
                                        .corner_radius(CornerRadius::same(8)),
                                    )
                                    .clicked()
                                {
                                    trigger_new_page = true;
                                }
                            });
                            return;
                        }

                        for (pid, title, preview, date, locked, unlocked, pinned, note_col_hex, _, _) in
                            &pages_snapshot
                        {
                            let active = if self.multi_select_mode {
                                self.selected_pages.contains(pid)
                            } else {
                                self.selected_page.as_deref() == Some(pid.as_str())
                            };
                            let is_being_dragged = dragged_pid.as_deref() == Some(pid.as_str());
                            let note_color = note_col_hex.as_deref().map(parse_hex);
                            let resp = page_card(
                                ui,
                                pal,
                                title,
                                preview,
                                date,
                                *locked,
                                *unlocked,
                                *pinned,
                                note_color,
                                active,
                                is_being_dragged,
                            );
                            if active && !self.multi_select_mode && should_scroll_to_active {
                                resp.scroll_to_me(Some(Align::Center));
                            }
                            if self.multi_select_mode {
                                if resp.clicked() {
                                    toggle_select_page = Some(pid.clone());
                                }
                            } else if resp.drag_started() {
                                if let Some((sid, _, _, _)) = &sec_info {
                                    start_drag_page =
                                        Some((sid.clone(), pid.clone(), title.clone()));
                                }
                            } else if resp.clicked() {
                                click_page = Some(pid.clone());
                            }
                            resp.context_menu(|ui| {
                                if let Some((cur_sid, _, _, _)) = &sec_info {
                                    let pin_lbl = if *pinned {
                                        t(lang, "Lepas Pin catatan", "Unpin note")
                                    } else {
                                        t(lang, "Sematkan (Pin) di atas", "Pin note to top")
                                    };
                                    if ui
                                        .button(RichText::new(pin_lbl).color(pal.amber))
                                        .clicked()
                                    {
                                        toggle_pin_page = Some((cur_sid.clone(), pid.clone()));
                                        ui.close_menu();
                                    }
                                    ui.menu_button(
                                        t(lang, "Warna catatan...", "Note color..."),
                                        |ui| {
                                            ui.set_min_width(150.0);
                                            if ui
                                                .button(t(lang, "Tanpa warna", "No color"))
                                                .clicked()
                                            {
                                                set_color_page =
                                                    Some((cur_sid.clone(), pid.clone(), None));
                                                ui.close_menu();
                                            }
                                            ui.separator();
                                            for (cname, hex) in SWATCH_COLORS {
                                                let col = parse_hex(hex);
                                                let is_cur = note_col_hex
                                                    .as_deref()
                                                    .map(|h| h.eq_ignore_ascii_case(hex))
                                                    .unwrap_or(false);
                                                ui.horizontal(|ui| {
                                                    let (dr, _) = ui.allocate_exact_size(
                                                        Vec2::splat(12.0),
                                                        Sense::hover(),
                                                    );
                                                    ui.painter().circle_filled(dr.center(), 5.0, col);
                                                    let lbl = if is_cur {
                                                        format!("{cname}  *")
                                                    } else {
                                                        (*cname).to_string()
                                                    };
                                                    if ui.button(lbl).clicked() {
                                                        set_color_page = Some((
                                                            cur_sid.clone(),
                                                            pid.clone(),
                                                            Some((*hex).to_string()),
                                                        ));
                                                        ui.close_menu();
                                                    }
                                                });
                                            }
                                        },
                                    );
                                    ui.separator();
                                    ui.menu_button(t(lang, "Pindahkan ke...", "Move to..."), |ui| {
                                        ui.set_min_width(190.0);
                                        for (bid, bname, secs) in &all_destinations {
                                            ui.label(
                                                RichText::new(bname)
                                                    .size(11.0)
                                                    .strong()
                                                    .color(pal.text_muted),
                                            );
                                            for (sid, sname, is_sub) in secs {
                                                let same = sid == cur_sid;
                                                let prefix = if *is_sub { "    └ " } else { "  " };
                                                if ui
                                                    .add_enabled(
                                                        !same,
                                                        egui::Button::new(format!(
                                                            "{prefix}{sname}"
                                                        )),
                                                    )
                                                    .clicked()
                                                {
                                                    menu_move_page = Some((
                                                        cur_sid.clone(),
                                                        pid.clone(),
                                                        bid.clone(),
                                                        sid.clone(),
                                                    ));
                                                    ui.close_menu();
                                                }
                                            }
                                            ui.add_space(4.0);
                                        }
                                    });
                                    ui.separator();
                                    if ui
                                        .button(t(lang, "Duplikat halaman", "Duplicate page"))
                                        .clicked()
                                    {
                                        trigger_dup_page = Some((cur_sid.clone(), pid.clone()));
                                        ui.close_menu();
                                    }
                                    if ui
                                        .button(t(lang, "Arsipkan catatan", "Archive note"))
                                        .clicked()
                                    {
                                        archive_page = Some((cur_sid.clone(), pid.clone()));
                                        ui.close_menu();
                                    }
                                    if self.page_sort == PageSortMode::Manual {
                                        ui.separator();
                                        if ui
                                            .button(t(lang, "Pindahkan ke atas", "Move up"))
                                            .clicked()
                                        {
                                            move_page_dir =
                                                Some((cur_sid.clone(), pid.clone(), true));
                                            ui.close_menu();
                                        }
                                        if ui
                                            .button(t(lang, "Pindahkan ke bawah", "Move down"))
                                            .clicked()
                                        {
                                            move_page_dir =
                                                Some((cur_sid.clone(), pid.clone(), false));
                                            ui.close_menu();
                                        }
                                    }
                                }
                                if !locked {
                                    if ui
                                        .button(t(
                                            lang,
                                            "Kunci dengan kata sandi...",
                                            "Lock with password...",
                                        ))
                                        .clicked()
                                    {
                                        trigger_lock_page = Some(pid.clone());
                                        ui.close_menu();
                                    }
                                }
                                if ui
                                    .button(
                                        RichText::new(t(lang, "Hapus halaman...", "Delete page..."))
                                            .color(pal.danger),
                                    )
                                    .clicked()
                                {
                                    if let Some((sid, _, _, _)) = &sec_info {
                                        open_modal = Some(Modal::ConfirmDelete {
                                            title: t(lang, "Hapus Halaman", "Delete Page").into(),
                                            message: match lang {
                                                Lang::Id => format!("Hapus halaman '{}'?", title),
                                                Lang::En => format!("Delete page '{}'?", title),
                                            },
                                            target: DeleteTarget::Page {
                                                section_id: sid.clone(),
                                                page_id: pid.clone(),
                                            },
                                        });
                                    }
                                    ui.close_menu();
                                }
                            });
                            ui.add_space(4.0);
                        }
                    });
            });

        if let Some((sid, pid, up)) = move_page_dir {
            if self.store.move_page(&sid, &pid, up) {
                self.dirty = true;
                self.save_now();
            }
        }
        if let Some(pid) = toggle_select_page {
            if !self.selected_pages.remove(&pid) {
                self.selected_pages.insert(pid);
            }
        }
        if let Some((to_bid, to_sid)) = bulk_move {
            if let Some((from_sid, _, _, _)) = &sec_info {
                let from_sid = from_sid.clone();
                let ids: Vec<String> = self.selected_pages.iter().cloned().collect();
                let mut moved = 0usize;
                for pid in &ids {
                    if self
                        .store
                        .move_page_to_section(&from_sid, pid, &to_bid, &to_sid)
                        .is_some()
                    {
                        moved += 1;
                    }
                }
                self.selected_pages.clear();
                self.dirty = true;
                self.save_now();
                self.show_toast(
                    match lang {
                        Lang::Id => format!("{moved} catatan dipindahkan."),
                        Lang::En => format!("{moved} note(s) moved."),
                    },
                    false,
                );
            }
        }
        if bulk_archive {
            if let Some((sid, _, _, _)) = &sec_info {
                let mut archived = 0usize;
                if let Some(b) = self
                    .store
                    .books
                    .iter_mut()
                    .find(|b| b.sections.iter().any(|s| s.id == *sid))
                {
                    if let Some(s) = b.sections.iter_mut().find(|s| s.id == *sid) {
                        for p in s.pages.iter_mut() {
                            if self.selected_pages.contains(&p.id) {
                                p.archived = true;
                                archived += 1;
                            }
                        }
                    }
                }
                self.selected_pages.clear();
                self.dirty = true;
                self.save_now();
                self.show_toast(
                    match lang {
                        Lang::Id => format!("{archived} catatan diarsipkan."),
                        Lang::En => format!("{archived} note(s) archived."),
                    },
                    false,
                );
            }
        }
        if bulk_delete {
            if let Some((sid, _, _, _)) = &sec_info {
                let ids: Vec<String> = self.selected_pages.iter().cloned().collect();
                let n = ids.len();
                open_modal = Some(Modal::ConfirmDelete {
                    title: t(lang, "Hapus Catatan Terpilih", "Delete Selected Notes").into(),
                    message: match lang {
                        Lang::Id => format!(
                            "Pindahkan {n} catatan terpilih ke Sampah? Bisa dipulihkan selama 30 hari."
                        ),
                        Lang::En => format!(
                            "Move {n} selected note(s) to Trash? They can be restored within 30 days."
                        ),
                    },
                    target: DeleteTarget::PagesBulk {
                        section_id: sid.clone(),
                        page_ids: ids,
                    },
                });
            }
        }
        if let Some((sid, pid)) = archive_page {
            let mut archived_ok = false;
            let mut next_pid = None;
            for b in &mut self.store.books {
                if let Some(s) = b.sections.iter_mut().find(|s| s.id == sid) {
                    if let Some(p) = s.pages.iter_mut().find(|p| p.id == pid) {
                        p.archived = true;
                        archived_ok = true;
                        next_pid = s
                            .pages
                            .iter()
                            .find(|pg| !pg.archived)
                            .map(|pg| pg.id.clone());
                        break;
                    }
                }
            }
            if archived_ok {
                if self.selected_page.as_deref() == Some(pid.as_str()) {
                    self.select_page(next_pid);
                }
                self.dirty = true;
                self.save_now();
                self.show_toast(
                    t(
                        lang,
                        "Catatan diarsipkan. Buka 'Arsip Catatan' untuk memulihkan.",
                        "Note archived. Open 'Archived Notes' to restore anytime.",
                    ),
                    false,
                );
            }
        }
        if let Some((sid, pid)) = toggle_pin_page {
            for b in &mut self.store.books {
                if let Some(s) = b.sections.iter_mut().find(|s| s.id == sid) {
                    if let Some(p) = s.pages.iter_mut().find(|p| p.id == pid) {
                        p.pinned = !p.pinned;
                        let is_p = p.pinned;
                        self.dirty = true;
                        self.save_now();
                        self.show_toast(
                            if is_p {
                                t(lang, "Catatan disematkan di atas.", "Note pinned to top.")
                            } else {
                                t(lang, "Pin catatan dilepas.", "Note unpinned.")
                            },
                            false,
                        );
                        break;
                    }
                }
            }
        }
        if let Some((sid, pid, col_opt)) = set_color_page {
            for b in &mut self.store.books {
                if let Some(s) = b.sections.iter_mut().find(|s| s.id == sid) {
                    if let Some(p) = s.pages.iter_mut().find(|p| p.id == pid) {
                        p.color = col_opt;
                        self.dirty = true;
                        self.save_now();
                        break;
                    }
                }
            }
        }
        if let Some(drag) = start_drag_page {
            self.dragging_page = Some(drag);
        }
        if let Some((from_sid, pid, to_bid, to_sid)) = menu_move_page {
            if let Some((bname, sname)) =
                self.store.move_page_to_section(&from_sid, &pid, &to_bid, &to_sid)
            {
                self.selected_book = Some(to_bid);
                self.selected_section = Some(to_sid);
                self.select_page(Some(pid));
                self.dirty = true;
                self.save_now();
                self.show_toast(
                    match lang {
                        Lang::Id => format!("Catatan dipindahkan ke '{bname}' › '{sname}'"),
                        Lang::En => format!("Note moved to '{bname}' › '{sname}'"),
                    },
                    false,
                );
            }
        }
        if trigger_new_page {
            self.show_home = false;
            self.show_board = false;
            self.add_new_page();
        }
        if let Some(pid) = click_page {
            self.select_page(Some(pid));
        }
        if let Some((sid, pid)) = trigger_dup_page {
            self.duplicate_page_action(sid, pid);
        }
        if let Some(pid) = trigger_lock_page {
            self.select_page(Some(pid.clone()));
            self.open_modal(Modal::LockPage {
                page_id: pid,
                pw1: String::new(),
                pw2: String::new(),
                show_pw: false,
                error: None,
            });
        }
        if let Some(m) = open_modal {
            self.open_modal(m);
        }
    }

    fn render_claude_terminal(&mut self, ctx: &egui::Context, pal: &Palette) {
        let lang = self.store.lang;
        let active_note_owned: Option<(String, String)> = self.current_page().and_then(|p| {
            let unlocked = self.unlocked_pws.contains_key(&p.id);
            if p.locked && !unlocked {
                None
            } else {
                let body = if p.locked {
                    p.plain.clone().unwrap_or_default()
                } else {
                    p.body.clone()
                };
                Some((p.title.clone(), body))
            }
        });
        let active_note_ref = active_note_owned
            .as_ref()
            .map(|(t, b)| (t.as_str(), b.as_str()));

        let animate_coolby = self.shot_path.is_none();
        let action = self.claude_term.render_panel(
            ctx,
            pal,
            lang,
            &self.claude_cfg,
            active_note_ref,
            &mut self.coolby,
            animate_coolby,
        );

        if let Some(act) = action {
            match act {
                claude_term::TermAppAction::InsertIntoActiveNote(text) => {
                    if let Some(pid) = self.selected_page.clone() {
                        if self.insert_transcript_into_page(&pid, &text) {
                            self.save_now();
                            self.show_toast(
                                t(
                                    lang,
                                    "Hasil Claude Terminal disisipkan ke catatan.",
                                    "Claude Terminal output inserted into note.",
                                ),
                                false,
                            );
                        }
                    }
                }
                claude_term::TermAppAction::CreateNotes(specs) => {
                    let mut created_count = 0usize;
                    let mut last_target: Option<(String, String, String)> = None;
                    for spec in specs {
                        let target_bid = spec
                            .book_hint
                            .as_deref()
                            .and_then(|hint| {
                                let hl = hint.to_lowercase();
                                self.store
                                    .books
                                    .iter()
                                    .find(|b| b.name.to_lowercase().contains(&hl))
                                    .map(|b| b.id.clone())
                            })
                            .or_else(|| self.selected_book.clone())
                            .or_else(|| self.store.books.first().map(|b| b.id.clone()));

                        if let Some(bid) = target_bid {
                            let page = model::new_page(spec.title, spec.body);
                            let pid = page.id.clone();
                            let mut target_sid = None;
                            if let Some(b) = self.store.books.iter_mut().find(|b| b.id == bid) {
                                let sidx = spec
                                    .section_hint
                                    .as_deref()
                                    .and_then(|hint| {
                                        let hl = hint.to_lowercase();
                                        b.sections.iter().position(|s| {
                                            !s.is_divider && s.name.to_lowercase().contains(&hl)
                                        })
                                    })
                                    .or_else(|| {
                                        self.selected_section.as_deref().and_then(|sid| {
                                            b.sections
                                                .iter()
                                                .position(|s| s.id == sid && !s.is_divider)
                                        })
                                    })
                                    .or_else(|| b.sections.iter().position(|s| !s.is_divider));
                                if let Some(idx) = sidx {
                                    let sec = &mut b.sections[idx];
                                    target_sid = Some(sec.id.clone());
                                    sec.pages.insert(0, page);
                                    created_count += 1;
                                }
                            }
                            if let Some(sid) = target_sid {
                                last_target = Some((bid, sid, pid));
                            }
                        }
                    }
                    if let Some((bid, sid, pid)) = last_target {
                        self.selected_book = Some(bid);
                        self.selected_section = Some(sid);
                        self.select_page(Some(pid));
                        self.scroll_to_selected_page = true;
                        self.dirty = true;
                        self.save_now();
                        self.show_toast(
                            match lang {
                                Lang::Id => format!(
                                    "{created_count} catatan baru dibuat & disimpan dari Claude Terminal."
                                ),
                                Lang::En => format!(
                                    "{created_count} new note(s) created & saved from Claude Terminal."
                                ),
                            },
                            false,
                        );
                    }
                }
                claude_term::TermAppAction::SaveNow => {
                    self.save_now();
                    self.show_toast(
                        t(
                            lang,
                            "Seluruh catatan berhasil disimpan.",
                            "All notes saved.",
                        ),
                        false,
                    );
                }
            }
        }
    }

    fn render_editor_pane(&mut self, ctx: &egui::Context, pal: &Palette) {
        let lang = self.store.lang;
        self.prune_stale_tabs();

        // Snapshot open tabs so each tab renders its live title, book/section tooltip,
        // lock badge, and accent color without holding borrows on `self.store`.
        struct TabItem {
            page_id: String,
            title: String,
            location: String,
            accent: Color32,
            locked: bool,
            unlocked: bool,
        }
        let tab_items: Vec<TabItem> = self
            .open_tabs
            .iter()
            .filter_map(|tab_pid| {
                for b in &self.store.books {
                    for s in &b.sections {
                        if s.is_divider {
                            continue;
                        }
                        if let Some(p) = s.pages.iter().find(|p| p.id == *tab_pid && !p.archived) {
                            let title = if p.title.trim().is_empty() {
                                t(lang, "Tanpa judul", "Untitled").to_string()
                            } else {
                                p.title.clone()
                            };
                            let accent = p
                                .color
                                .as_deref()
                                .map(parse_hex)
                                .unwrap_or_else(|| parse_hex(&s.color));
                            return Some(TabItem {
                                page_id: p.id.clone(),
                                title,
                                location: format!("{} › {}", b.name, s.name),
                                accent,
                                locked: p.locked,
                                unlocked: self.unlocked_pws.contains_key(&p.id),
                            });
                        }
                    }
                }
                None
            })
            .collect();
        let mut tab_activate: Option<String> = None;
        let mut tab_close_one: Option<String> = None;
        let mut tab_close_others_keep: Option<String> = None;
        let mut tab_close_right_of: Option<String> = None;
        let mut tab_close_all_flag = false;

        let breadcrumb = match (self.current_book(), self.current_section()) {
            (Some(b), Some(s)) => {
                let sec_path = if let Some(pid) = &s.parent_id {
                    if let Some(parent) = b.sections.iter().find(|p| p.id == *pid) {
                        format!("{} › {}", parent.name, s.name)
                    } else {
                        s.name.clone()
                    }
                } else {
                    s.name.clone()
                };
                (b.name.clone(), sec_path, parse_hex(&s.color))
            }
            (Some(b), None) => (b.name.clone(), String::new(), parse_hex(&b.color)),
            _ => (String::new(), String::new(), pal.accent),
        };

        let page_meta = self.current_page().map(|p| {
            let unlocked = self.unlocked_pws.contains_key(&p.id);
            let word_count = if p.locked && !unlocked {
                0
            } else {
                let txt = if p.locked {
                    p.plain.as_deref().unwrap_or("")
                } else {
                    &p.body
                };
                txt.split_whitespace().count()
            };
            (
                p.id.clone(),
                p.title.clone(),
                p.created.clone(),
                p.updated.clone(),
                p.reminder.clone(),
                p.locked,
                unlocked,
                word_count,
                p.pinned,
                p.color.clone(),
            )
        });

        let mut format_insert: Option<EditorInsert> = self.pending_shortcut_format.take();
        let mut trigger_archive_active = false;
        // (from_section_id, page_id, to_book_id, to_section_id) — Move to... while the note is open
        let mut menu_move_page_ed: Option<(String, String, String, String)> = None;
        let move_destinations: Vec<(String, String, Vec<(String, String, bool)>)> = self
            .store
            .books
            .iter()
            .map(|b| {
                (
                    b.id.clone(),
                    b.name.clone(),
                    b.sections
                        .iter()
                        .filter(|s| !s.is_divider)
                        .map(|s| (s.id.clone(), s.name.clone(), s.parent_id.is_some()))
                        .collect(),
                )
            })
            .collect();
        let mut trigger_undo = false;
        let mut trigger_redo = false;
        let mut do_unlock = false;
        let mut toggle_lock = false;
        let mut trigger_change_pw = false;
        let mut trigger_remove_lock = false;
        let mut trigger_new_page = false;
        let mut trigger_insert_img = false;
        let mut trigger_open_claude = false;
        let mut trigger_stt_click = false;
        let mut trigger_open_reminder = false;
        let mut trigger_send_note_to_board = false;
        let mut trigger_send_checklists_to_board = false;
        let mut trigger_open_board_view = false;
        let mut trigger_open_history = false;
        let mut wikilink_action: Option<productivity::WikiLinkAction> = None;
        let active_note_board_tasks = self
            .selected_page
            .as_deref()
            .map(|pid| board::count_tasks_for_note(&self.store, pid))
            .unwrap_or(0);
        let mut paste_clipboard_img = false;
        let mut page_edited = false;
        let mut jump_reminder_target: Option<(String, String, String)> = None;
        let mut dismiss_reminder_banner = false;

        let can_undo = self
            .selected_page
            .as_deref()
            .and_then(|pid| self.undo_stacks.get(pid))
            .map(|h| !h.undo.is_empty())
            .unwrap_or(false);
        let can_redo = self
            .selected_page
            .as_deref()
            .and_then(|pid| self.undo_stacks.get(pid))
            .map(|h| !h.redo.is_empty())
            .unwrap_or(false);

        // Detect Ctrl+V while viewing/editing an unlocked note to check clipboard for an image!
        let ctrl_v_pressed = self.modal.is_none()
            && ctx.input(|i| i.key_pressed(Key::V) && i.modifiers.command);
        if ctrl_v_pressed {
            paste_clipboard_img = true;
        }

        let current_mode = self.editor_mode;
        let active_indices = self.selected_book.as_deref().and_then(|bid| {
            let bi = self.store.books.iter().position(|b| b.id == bid)?;
            let sid = self.selected_section.as_deref()?;
            let si = self.store.books[bi].sections.iter().position(|s| s.id == sid)?;
            let pid = self.selected_page.as_deref()?;
            let pi = self.store.books[bi].sections[si]
                .pages
                .iter()
                .position(|p| p.id == pid)?;
            Some((bi, si, pi))
        });

        egui::CentralPanel::default()
            .frame(Frame::new().fill(pal.bg_canvas).inner_margin(Margin::ZERO))
            .show(ctx, |ui| {
                let saved_item_spacing_y = ui.spacing().item_spacing.y;
                ui.spacing_mut().item_spacing.y = 0.0;

                // Sleek full-width Note Tabs bar flush on the editor baseline, with instant
                // tab switching, "+" new tab, and "Close all" control.
                if !tab_items.is_empty() {
                    const TAB_H: f32 = 30.0;
                    let active_pid_opt = self.selected_page.clone();
                    let tab_count = tab_items.len();
                    let full_bar_w = ui.available_width();
                    let mut active_tab_span: Option<(f32, f32)> = None;

                    let tab_bar_resp = Frame::new()
                        .fill(pal.bg_sidebar)
                        .inner_margin(Margin {
                            left: 12,
                            right: 12,
                            top: 6,
                            bottom: 0,
                        })
                        .stroke(Stroke::NONE)
                        .show(ui, |ui| {
                            ui.set_width((full_bar_w - 24.0).max(120.0));
                            ui.spacing_mut().item_spacing = Vec2::new(4.0, 0.0);
                            ui.spacing_mut().interact_size.y = TAB_H;
                            let row_w = ui.available_width();
                            // Reserve clean space on the right for the "Close all" button.
                            let close_all_lbl = t(lang, "Tutup semua", "Close all");
                            let close_all_reserve = 94.0_f32;
                            let scroll_max_w = (row_w - close_all_reserve - 34.0).max(120.0);

                            ui.allocate_ui_with_layout(
                                Vec2::new(row_w, TAB_H),
                                Layout::left_to_right(Align::Center),
                                |ui| {
                                    ui.spacing_mut().item_spacing = Vec2::new(4.0, 0.0);
                                    ScrollArea::horizontal()
                                        .id_salt("note_tabs_scroll")
                                        .max_width(scroll_max_w)
                                        .max_height(TAB_H)
                                        .min_scrolled_height(TAB_H)
                                        .auto_shrink([true, true])
                                        .scroll_bar_visibility(
                                            egui::scroll_area::ScrollBarVisibility::AlwaysHidden,
                                        )
                                        .show(ui, |ui| {
                                            ui.spacing_mut().item_spacing = Vec2::new(4.0, 0.0);
                                            ui.horizontal(|ui| {
                                                ui.spacing_mut().item_spacing = Vec2::new(4.0, 0.0);
                                                for (idx, tab) in tab_items.iter().enumerate() {
                                                    let is_active = active_pid_opt.as_deref()
                                                        == Some(tab.page_id.as_str());
                                                    let disp_title = truncate_chars(&tab.title, 22);
                                                    let text_galley = ui.painter().layout_no_wrap(
                                                        disp_title.clone(),
                                                        FontId::proportional(12.0),
                                                        if is_active {
                                                            pal.text_primary
                                                        } else {
                                                            pal.text_secondary
                                                        },
                                                    );
                                                    let lock_extra = if tab.locked { 16.0 } else { 0.0 };
                                                    let tab_w = (text_galley.size().x
                                                        + 50.0
                                                        + lock_extra)
                                                        .clamp(92.0, 210.0);
                                                    let (tab_rect, tab_resp) = ui
                                                        .allocate_exact_size(
                                                            Vec2::new(tab_w, TAB_H),
                                                            Sense::click(),
                                                        );

                                                    if is_active {
                                                        active_tab_span = Some((
                                                            tab_rect.left(),
                                                            tab_rect.right(),
                                                        ));
                                                    }

                                                    // Dedicated close button rect on the right side of the tab
                                                    let close_rect = Rect::from_center_size(
                                                        Pos2::new(
                                                            tab_rect.right() - 14.0,
                                                            tab_rect.center().y,
                                                        ),
                                                        Vec2::splat(16.0),
                                                    );
                                                    let pointer_pos =
                                                        ui.input(|i| i.pointer.hover_pos());
                                                    let close_hovered = pointer_pos
                                                        .map(|p| close_rect.contains(p))
                                                        .unwrap_or(false);
                                                    let tab_hovered = tab_resp.hovered();

                                                    let corner = CornerRadius {
                                                        nw: 8,
                                                        ne: 8,
                                                        sw: 0,
                                                        se: 0,
                                                    };
                                                    let fill = if is_active {
                                                        pal.bg_canvas
                                                    } else if tab_hovered {
                                                        pal.bg_card_hover
                                                    } else {
                                                        Color32::TRANSPARENT
                                                    };
                                                    if fill != Color32::TRANSPARENT {
                                                        ui.painter()
                                                            .rect_filled(tab_rect, corner, fill);
                                                    }
                                                    if is_active {
                                                        ui.painter().rect_stroke(
                                                            tab_rect,
                                                            corner,
                                                            Stroke::new(1.0_f32, pal.border_strong),
                                                            egui::StrokeKind::Inside,
                                                        );
                                                        // Seamless canvas bridge along the bottom of the active tab
                                                        ui.painter().line_segment(
                                                            [
                                                                Pos2::new(
                                                                    tab_rect.left() + 1.0,
                                                                    tab_rect.bottom() - 0.5,
                                                                ),
                                                                Pos2::new(
                                                                    tab_rect.right() - 1.0,
                                                                    tab_rect.bottom() - 0.5,
                                                                ),
                                                            ],
                                                            Stroke::new(2.0_f32, pal.bg_canvas),
                                                        );
                                                        // Crisp top accent bar on active tab
                                                        let top_bar = Rect::from_min_max(
                                                            Pos2::new(
                                                                tab_rect.left() + 6.0,
                                                                tab_rect.top(),
                                                            ),
                                                            Pos2::new(
                                                                tab_rect.right() - 6.0,
                                                                tab_rect.top() + 2.5,
                                                            ),
                                                        );
                                                        ui.painter().rect_filled(
                                                            top_bar,
                                                            CornerRadius::same(2),
                                                            tab.accent,
                                                        );
                                                    }

                                                    // Left color indicator dot
                                                    let mid_y = tab_rect.center().y;
                                                    let mut x_cur = tab_rect.left() + 10.0;
                                                    ui.painter().circle_filled(
                                                        Pos2::new(x_cur + 3.0, mid_y),
                                                        3.2,
                                                        tab.accent,
                                                    );
                                                    x_cur += 11.0;

                                                    // Optional lock icon
                                                    if tab.locked {
                                                        let lr = Rect::from_center_size(
                                                            Pos2::new(x_cur + 5.5, mid_y),
                                                            Vec2::splat(11.0),
                                                        );
                                                        draw_lock_icon(
                                                            ui.painter(),
                                                            lr,
                                                            if tab.unlocked {
                                                                pal.emerald
                                                            } else {
                                                                pal.text_muted
                                                            },
                                                            !tab.unlocked,
                                                        );
                                                        x_cur += 15.0;
                                                    }

                                                    // Tab title vertically centered on exact tab midline
                                                    let text_pos = Pos2::new(
                                                        x_cur,
                                                        mid_y - text_galley.size().y * 0.5,
                                                    );
                                                    ui.painter().galley(
                                                        text_pos,
                                                        text_galley,
                                                        if is_active {
                                                            pal.text_primary
                                                        } else {
                                                            pal.text_secondary
                                                        },
                                                    );

                                                    // Close "×" glyph
                                                    if is_active || tab_hovered || close_hovered {
                                                        if close_hovered {
                                                            ui.painter().rect_filled(
                                                                close_rect,
                                                                CornerRadius::same(5),
                                                                pal.danger_soft,
                                                            );
                                                        }
                                                        let x_col = if close_hovered {
                                                            pal.danger
                                                        } else {
                                                            pal.text_muted
                                                        };
                                                        ui.painter().text(
                                                            close_rect.center(),
                                                            Align2::CENTER_CENTER,
                                                            "×",
                                                            FontId::proportional(13.0),
                                                            x_col,
                                                        );
                                                    }

                                                    // Click & middle-click handling
                                                    if tab_resp.middle_clicked() {
                                                        tab_close_one = Some(tab.page_id.clone());
                                                    } else if tab_resp.clicked() {
                                                        let clicked_close = tab_resp
                                                            .interact_pointer_pos()
                                                            .map(|p| close_rect.contains(p))
                                                            .unwrap_or(false);
                                                        if clicked_close {
                                                            tab_close_one =
                                                                Some(tab.page_id.clone());
                                                        } else if !is_active {
                                                            tab_activate =
                                                                Some(tab.page_id.clone());
                                                        }
                                                    }

                                                    let tip =
                                                        format!("{}\n{}", tab.title, tab.location);
                                                    tab_resp.clone().on_hover_text(tip);

                                                    // Right-click tab context menu
                                                    let pid_menu = tab.page_id.clone();
                                                    tab_resp.context_menu(|ui| {
                                                        if ui
                                                            .button(t(
                                                                lang,
                                                                "Tutup tab (Ctrl+W)",
                                                                "Close tab (Ctrl+W)",
                                                            ))
                                                            .clicked()
                                                        {
                                                            tab_close_one = Some(pid_menu.clone());
                                                            ui.close_menu();
                                                        }
                                                        if ui
                                                            .add_enabled(
                                                                tab_count > 1,
                                                                egui::Button::new(t(
                                                                    lang,
                                                                    "Tutup tab lain",
                                                                    "Close other tabs",
                                                                )),
                                                            )
                                                            .clicked()
                                                        {
                                                            tab_close_others_keep =
                                                                Some(pid_menu.clone());
                                                            ui.close_menu();
                                                        }
                                                        if ui
                                                            .add_enabled(
                                                                idx + 1 < tab_count,
                                                                egui::Button::new(t(
                                                                    lang,
                                                                    "Tutup tab di kanan",
                                                                    "Close tabs to the right",
                                                                )),
                                                            )
                                                            .clicked()
                                                        {
                                                            tab_close_right_of =
                                                                Some(pid_menu.clone());
                                                            ui.close_menu();
                                                        }
                                                        ui.separator();
                                                        if ui
                                                            .button(t(
                                                                lang,
                                                                "Tutup semua tab",
                                                                "Close all tabs",
                                                            ))
                                                            .clicked()
                                                        {
                                                            tab_close_all_flag = true;
                                                            ui.close_menu();
                                                        }
                                                    });
                                                }
                                            });
                                        });

                                    // Compact "+" button vertically centered on exact tab midline
                                    let (plus_r, plus_resp) = ui.allocate_exact_size(
                                        Vec2::new(26.0, TAB_H),
                                        Sense::click(),
                                    );
                                    let plus_box =
                                        Rect::from_center_size(plus_r.center(), Vec2::splat(22.0));
                                    if plus_resp.hovered() {
                                        ui.painter().rect_filled(
                                            plus_box,
                                            CornerRadius::same(6),
                                            pal.bg_card_hover,
                                        );
                                    }
                                    ui.painter().text(
                                        plus_r.center(),
                                        Align2::CENTER_CENTER,
                                        "+",
                                        FontId::proportional(15.0),
                                        if plus_resp.hovered() {
                                            pal.text_primary
                                        } else {
                                            pal.text_secondary
                                        },
                                    );
                                    if plus_resp
                                        .on_hover_text(t(
                                            lang,
                                            "Buka tab catatan baru (Ctrl+T)",
                                            "New note tab (Ctrl+T)",
                                        ))
                                        .clicked()
                                    {
                                        trigger_new_page = true;
                                    }

                                    // Right-aligned "Close all" pill vertically centered inside the full
                                    // 36px tab strip (equal top & bottom breathing room, never glued
                                    // to the baseline).
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        let label_txt = format!("× {close_all_lbl}");
                                        let galley = ui.painter().layout_no_wrap(
                                            label_txt,
                                            FontId::proportional(11.0),
                                            pal.text_muted,
                                        );
                                        let pill_w = (galley.size().x + 18.0).max(74.0);
                                        let pill_h = 22.0_f32;
                                        let (slot_r, resp) = ui.allocate_exact_size(
                                            Vec2::new(pill_w, TAB_H),
                                            Sense::click(),
                                        );
                                        // Full tab bar spans `(slot_r.top() - 6.0) .. slot_r.bottom()`,
                                        // whose exact vertical center is `slot_r.center().y - 3.0`.
                                        let pill_center =
                                            Pos2::new(slot_r.center().x, slot_r.center().y - 3.0);
                                        let pill_r = Rect::from_center_size(
                                            pill_center,
                                            Vec2::new(pill_w, pill_h),
                                        );
                                        let hovered = resp.hovered();
                                        let (fill, stroke_col, txt_col) = if hovered {
                                            (pal.danger_soft, pal.danger.linear_multiply(0.5), pal.danger)
                                        } else {
                                            (Color32::TRANSPARENT, pal.border, pal.text_muted)
                                        };
                                        if fill != Color32::TRANSPARENT {
                                            ui.painter().rect_filled(
                                                pill_r,
                                                CornerRadius::same(7),
                                                fill,
                                            );
                                        }
                                        ui.painter().rect_stroke(
                                            pill_r,
                                            CornerRadius::same(7),
                                            Stroke::new(1.0_f32, stroke_col),
                                            egui::StrokeKind::Inside,
                                        );
                                        let txt_pos = Pos2::new(
                                            pill_r.center().x - galley.size().x * 0.5,
                                            pill_r.center().y - galley.size().y * 0.5,
                                        );
                                        ui.painter().galley(txt_pos, galley, txt_col);
                                        if resp
                                            .on_hover_text(t(
                                                lang,
                                                "Tutup semua tab yang terbuka",
                                                "Close all open tabs",
                                            ))
                                            .clicked()
                                        {
                                            tab_close_all_flag = true;
                                        }
                                    });
                                },
                            );
                        });

                    // Draw a single crisp 1px baseline along the exact bottom of the tab bar,
                    // skipping the active tab's span so the active tab merges flush into the canvas.
                    let bar_r = tab_bar_resp.response.rect;
                    let base_y = bar_r.bottom() - 0.5;
                    if let Some((ax0, ax1)) = active_tab_span {
                        if ax0 > bar_r.left() {
                            ui.painter().line_segment(
                                [Pos2::new(bar_r.left(), base_y), Pos2::new(ax0 + 1.0, base_y)],
                                Stroke::new(1.0_f32, pal.border),
                            );
                        }
                        if ax1 < bar_r.right() {
                            ui.painter().line_segment(
                                [Pos2::new(ax1 - 1.0, base_y), Pos2::new(bar_r.right(), base_y)],
                                Stroke::new(1.0_f32, pal.border),
                            );
                        }
                    } else {
                        ui.painter().line_segment(
                            [Pos2::new(bar_r.left(), base_y), Pos2::new(bar_r.right(), base_y)],
                            Stroke::new(1.0_f32, pal.border),
                        );
                    }
                }

                let Some((
                    pid,
                    _,
                    created,
                    updated,
                    reminder,
                    locked,
                    unlocked,
                    word_count,
                    is_pinned,
                    note_color_hex,
                )) = page_meta
                else {
                    ui.spacing_mut().item_spacing.y = saved_item_spacing_y;
                    ui.centered_and_justified(|ui| {
                        ui.vertical_centered(|ui| {
                            ui.add_space(160.0);
                            ui.label(
                                RichText::new(t(
                                    lang,
                                    "Pilih atau buat halaman catatan",
                                    "Select or create a note page",
                                ))
                                .size(18.0)
                                .strong()
                                .color(pal.text_secondary),
                            );
                            ui.add_space(10.0);
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(t(lang, "+ Halaman Baru", "+ New Page"))
                                            .color(Color32::WHITE),
                                    )
                                    .fill(pal.accent)
                                    .corner_radius(CornerRadius::same(8)),
                                )
                                .clicked()
                            {
                                trigger_new_page = true;
                            }
                        });
                    });
                    return;
                };

                // Top editor sub-bar — sits flush beneath the active tab with a single bottom border.
                let subbar_resp = Frame::new()
                    .fill(pal.bg_canvas)
                    .inner_margin(Margin::symmetric(24, 8))
                    .stroke(Stroke::NONE)
                    .show(ui, |ui| {
                        let bar_w = ui.available_width();
                        ui.allocate_ui_with_layout(
                            Vec2::new(bar_w, 32.0),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                // Left: Breadcrumb
                                if !breadcrumb.0.is_empty() {
                                    ui.label(
                                        RichText::new(&breadcrumb.0)
                                            .size(12.5)
                                            .color(pal.text_muted),
                                    );
                                    if !breadcrumb.1.is_empty() {
                                        ui.label(
                                            RichText::new("›").size(13.0).color(pal.text_muted),
                                        );
                                        let (dot_r, _) =
                                            ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
                                        ui.painter()
                                            .circle_filled(dot_r.center(), 3.5, breadcrumb.2);
                                        ui.label(
                                            RichText::new(&breadcrumb.1)
                                                .size(12.5)
                                                .strong()
                                                .color(pal.text_secondary),
                                        );
                                    }
                                }

                                // Right: Status + 3-way View Mode toggle (Edit | Split | Baca / HTML)
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.label(
                                        RichText::new(if self.dirty {
                                            t(lang, "Menyimpan...", "Saving...")
                                        } else {
                                            &self.saved_label
                                        })
                                        .size(11.5)
                                        .color(pal.text_muted),
                                    );

                                    if !locked || unlocked {
                                        ui.label(RichText::new("•").color(pal.border_strong));
                                        ui.label(
                                            RichText::new(format!(
                                                "{word_count} {}",
                                                t(lang, "kata", "words")
                                            ))
                                            .size(11.5)
                                            .color(pal.text_muted),
                                        );

                                        ui.add_space(10.0);

                                        Frame::new()
                                            .fill(pal.bg_input)
                                            .corner_radius(CornerRadius::same(8))
                                            .stroke(Stroke::new(1.0_f32, pal.border))
                                            .inner_margin(Margin::same(2))
                                            .show(ui, |ui| {
                                                ui.horizontal(|ui| {
                                                    ui.spacing_mut().item_spacing.x = 2.0;
                                                    for (mode, label) in [
                                                        (
                                                            EditorMode::Rich,
                                                            t(lang, "Visual", "Visual"),
                                                        ),
                                                        (EditorMode::Split, "Split"),
                                                        (
                                                            EditorMode::Editor,
                                                            t(lang, "</> Kode", "</> Code"),
                                                        ),
                                                    ] {
                                                        let active = self.editor_mode == mode;
                                                        let btn = egui::Button::new(
                                                            RichText::new(label).size(12.0).color(
                                                                if active {
                                                                    Color32::WHITE
                                                                } else {
                                                                    pal.text_secondary
                                                                },
                                                            ),
                                                        )
                                                        .fill(if active {
                                                            pal.accent
                                                        } else {
                                                            Color32::TRANSPARENT
                                                        })
                                                        .stroke(Stroke::NONE)
                                                        .corner_radius(CornerRadius::same(6));
                                                        if ui.add(btn).clicked() {
                                                            self.editor_mode = mode;
                                                        }
                                                    }
                                                });
                                            });
                                    }
                                });
                            },
                        );
                    });
                let sr = subbar_resp.response.rect;
                ui.painter().line_segment(
                    [
                        Pos2::new(sr.left(), sr.bottom() - 0.5),
                        Pos2::new(sr.right(), sr.bottom() - 0.5),
                    ],
                    Stroke::new(1.0_f32, pal.border),
                );
                ui.spacing_mut().item_spacing.y = saved_item_spacing_y;

                // Active In-Page Find / Jump Bar (shown when opening a note from Deep Search)
                if !self.active_find_query.trim().is_empty() && (!locked || unlocked) {
                    let body_for_find: String = self
                        .current_page()
                        .map(|p| {
                            if p.locked {
                                p.plain.clone().unwrap_or_default()
                            } else {
                                p.body.clone()
                            }
                        })
                        .unwrap_or_default();
                    let matches = search::find_all_char_matches(&body_for_find, &self.active_find_query);
                    let total = matches.len();
                    if total > 0 && self.active_find_idx >= total {
                        self.active_find_idx = 0;
                    }

                    Frame::new()
                        .fill(pal.bg_card)
                        .stroke(Stroke::new(1.0_f32, pal.accent.linear_multiply(0.5)))
                        .inner_margin(Margin::symmetric(20, 6))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new("Pencarian di halaman:")
                                        .size(12.0)
                                        .color(pal.text_secondary),
                                );
                                ui.add(
                                    TextEdit::singleline(&mut self.active_find_query)
                                        .desired_width(180.0),
                                );
                                let count_lbl = if total == 0 {
                                    "0 cocok di isi teks".to_string()
                                } else {
                                    format!("{} / {} cocok", self.active_find_idx + 1, total)
                                };
                                ui.label(
                                    RichText::new(count_lbl)
                                        .size(12.0)
                                        .strong()
                                        .color(if total > 0 { pal.amber } else { pal.text_muted }),
                                );

                                if total > 0 {
                                    if ui
                                        .add(
                                            egui::Button::new(RichText::new("Sebelumnya").size(11.5))
                                                .corner_radius(CornerRadius::same(6)),
                                        )
                                        .clicked()
                                    {
                                        self.active_find_idx = if self.active_find_idx == 0 {
                                            total - 1
                                        } else {
                                            self.active_find_idx - 1
                                        };
                                        if self.editor_mode == EditorMode::Rich {
                                            self.editor_mode = EditorMode::Split;
                                        }
                                        self.pending_cursor_range =
                                            Some(matches[self.active_find_idx]);
                                    }
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new("Berikutnya")
                                                    .size(11.5)
                                                    .color(Color32::WHITE),
                                            )
                                            .fill(pal.accent)
                                            .corner_radius(CornerRadius::same(6)),
                                        )
                                        .clicked()
                                    {
                                        self.active_find_idx = (self.active_find_idx + 1) % total;
                                        if self.editor_mode == EditorMode::Rich {
                                            self.editor_mode = EditorMode::Split;
                                        }
                                        self.pending_cursor_range =
                                            Some(matches[self.active_find_idx]);
                                    }
                                }

                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new("× Tutup").size(11.5),
                                            )
                                            .corner_radius(CornerRadius::same(6)),
                                        )
                                        .clicked()
                                    {
                                        self.active_find_query.clear();
                                    }
                                });
                            });
                        });
                }

                // Fired Reminder in-app alert banner (if any)
                if let Some((rbid, rsid, rpid, rtitle, rmsg)) = &self.fired_reminder_banner {
                    Frame::new()
                        .fill(pal.bg_card)
                        .stroke(Stroke::new(1.2_f32, pal.amber))
                        .inner_margin(Margin::symmetric(20, 8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(format!("Pengingat: {rtitle}"))
                                        .size(13.0)
                                        .strong()
                                        .color(pal.amber),
                                );
                                ui.label(
                                    RichText::new(format!("— {rmsg}"))
                                        .size(12.5)
                                        .color(pal.text_primary),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new("Tutup").size(11.5),
                                            )
                                            .corner_radius(CornerRadius::same(6)),
                                        )
                                        .clicked()
                                    {
                                        dismiss_reminder_banner = true;
                                    }
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new("Buka Halaman")
                                                    .size(11.5)
                                                    .color(Color32::WHITE),
                                            )
                                            .fill(pal.accent)
                                            .corner_radius(CornerRadius::same(6)),
                                        )
                                        .clicked()
                                    {
                                        jump_reminder_target =
                                            Some((rbid.clone(), rsid.clone(), rpid.clone()));
                                        dismiss_reminder_banner = true;
                                    }
                                });
                            });
                        });
                }

                // Locked gate screen
                if locked && !unlocked {
                    ui.vertical_centered(|ui| {
                        ui.add_space((ui.available_height() * 0.16).max(36.0));
                        Frame::new()
                            .fill(pal.bg_modal)
                            .stroke(Stroke::new(1.0_f32, pal.border_strong))
                            .corner_radius(CornerRadius::same(18))
                            .inner_margin(Margin::symmetric(36, 32))
                            .shadow(ctx.style().visuals.window_shadow)
                            .show(ui, |ui| {
                                ui.set_width(360.0);
                                ui.vertical_centered(|ui| {
                                    // Vector padlock emblem inside emerald soft circle
                                    let (emblem_rect, _) = ui.allocate_exact_size(
                                        Vec2::splat(68.0),
                                        Sense::hover(),
                                    );
                                    ui.painter().circle_filled(
                                        emblem_rect.center(),
                                        34.0,
                                        pal.emerald_soft,
                                    );
                                    draw_lock_icon(
                                        ui.painter(),
                                        emblem_rect.shrink(18.0),
                                        pal.emerald,
                                        true,
                                    );

                                    ui.add_space(14.0);
                                    ui.label(
                                        RichText::new(t(
                                            lang,
                                            "Halaman Ini Terenkripsi",
                                            "This Page Is Encrypted",
                                        ))
                                        .size(20.0)
                                        .strong()
                                        .color(pal.text_primary),
                                    );
                                    ui.add_space(4.0);
                                    ui.label(
                                        RichText::new(t(
                                            lang,
                                            "Dilindungi enkripsi AES-256-GCM.\nMasukkan kata sandi untuk membaca dan mengedit.",
                                            "Protected with AES-256-GCM encryption.\nEnter password to view and edit.",
                                        ))
                                        .size(13.0)
                                        .color(pal.text_secondary),
                                    );

                                    ui.add_space(20.0);

                                    Frame::new()
                                        .fill(pal.bg_input)
                                        .stroke(Stroke::new(
                                            1.0_f32,
                                            if self.unlock_error.is_some() {
                                                pal.danger
                                            } else {
                                                pal.border_strong
                                            },
                                        ))
                                        .corner_radius(CornerRadius::same(10))
                                        .inner_margin(Margin::symmetric(12, 8))
                                        .show(ui, |ui| {
                                            ui.horizontal(|ui| {
                                                let te = ui.add(
                                                    TextEdit::singleline(&mut self.unlock_input)
                                                        .password(!self.unlock_show_pw)
                                                        .hint_text(t(
                                                            lang,
                                                            "Kata sandi halaman...",
                                                            "Page password...",
                                                        ))
                                                        .frame(false)
                                                        .desired_width(275.0),
                                                );
                                                if te.lost_focus()
                                                    && ui.input(|i| i.key_pressed(Key::Enter))
                                                {
                                                    do_unlock = true;
                                                }
                                                let eye_lbl = if self.unlock_show_pw {
                                                    t(lang, "Tutup", "Hide")
                                                } else {
                                                    t(lang, "Lihat", "Show")
                                                };
                                                if ui
                                                    .add(
                                                        egui::Button::new(
                                                            RichText::new(eye_lbl)
                                                                .size(11.5)
                                                                .color(pal.text_muted),
                                                        )
                                                        .frame(false),
                                                    )
                                                    .clicked()
                                                {
                                                    self.unlock_show_pw = !self.unlock_show_pw;
                                                }
                                            });
                                        });

                                    if let Some(err) = &self.unlock_error {
                                        ui.add_space(8.0);
                                        ui.label(
                                            RichText::new(err).size(12.5).color(pal.danger),
                                        );
                                    }

                                    ui.add_space(16.0);
                                    let open_btn = egui::Button::new(
                                        RichText::new(t(lang, "Buka Catatan", "Unlock Note"))
                                            .size(14.0)
                                            .strong()
                                            .color(Color32::WHITE),
                                    )
                                    .fill(pal.accent)
                                    .stroke(Stroke::NONE)
                                    .corner_radius(CornerRadius::same(10))
                                    .min_size(Vec2::new(340.0, 40.0));
                                    if ui.add(open_btn).clicked() {
                                        do_unlock = true;
                                    }
                                });
                            });
                    });
                    return;
                }

                // Sleek Unified SunEditor-style Rich Formatting Toolbar (visible in Visual, Split, and </> Code!)
                {
                    Frame::new()
                        .fill(pal.bg_canvas)
                        .inner_margin(Margin::symmetric(16, 10))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.spacing_mut().interact_size.y = 34.0;
                            ui.horizontal_wrapped(|ui| {
                                // Main unified rounded toolbar capsule with crisp hairline group dividers
                                Frame::new()
                                    .fill(pal.bg_card)
                                    .stroke(Stroke::new(1.0_f32, pal.border))
                                    .corner_radius(CornerRadius::same(10))
                                    .inner_margin(Margin::symmetric(6, 4))
                                    .show(ui, |ui| {
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing = Vec2::new(1.5, 0.0);

                                            // Group 1: Undo / Redo vector icons
                                            if toolbar_icon_btn(
                                                ui,
                                                pal,
                                                can_undo,
                                                false,
                                                t(lang, "Urungkan (Ctrl+Z)", "Undo (Ctrl+Z)"),
                                                draw_undo_icon,
                                            )
                                            .clicked()
                                                && can_undo
                                            {
                                                trigger_undo = true;
                                            }
                                            if toolbar_icon_btn(
                                                ui,
                                                pal,
                                                can_redo,
                                                false,
                                                t(lang, "Ulangi (Ctrl+Y)", "Redo (Ctrl+Y)"),
                                                draw_redo_icon,
                                            )
                                            .clicked()
                                                && can_redo
                                            {
                                                trigger_redo = true;
                                            }

                                            toolbar_vsep(ui, pal);

                                            // Group 2: H1 / H2 / H3 (prefixes selected line(s) without erasing text!)
                                            for (lbl, tip, prefix) in [
                                                ("H1", t(lang, "Judul besar", "Heading 1"), "# "),
                                                ("H2", t(lang, "Subjudul", "Heading 2"), "## "),
                                                ("H3", t(lang, "Subjudul kecil", "Heading 3"), "### "),
                                            ] {
                                                let b = egui::Button::new(
                                                    RichText::new(lbl)
                                                        .size(12.0)
                                                        .color(pal.text_secondary),
                                                )
                                                .fill(Color32::TRANSPARENT)
                                                .stroke(Stroke::NONE)
                                                .corner_radius(CornerRadius::same(6))
                                                .min_size(Vec2::new(26.0, 26.0));
                                                if ui.add(b).on_hover_text(tip).clicked() {
                                                    format_insert =
                                                        Some(EditorInsert::PrefixLines {
                                                            prefix,
                                                            numbered: false,
                                                        });
                                                }
                                            }

                                            toolbar_vsep(ui, pal);

                                            // Group 3: B / I / U / S
                                            for (lbl, tip, before, after, placeholder) in [
                                                ("B", t(lang, "Tebal", "Bold"), "**", "**", "teks tebal"),
                                                ("I", t(lang, "Miring", "Italic"), "*", "*", "teks miring"),
                                                ("U", t(lang, "Garis bawah", "Underline"), "<u>", "</u>", "underline"),
                                                ("S", t(lang, "Coret teks", "Strikethrough"), "~~", "~~", "strike"),
                                            ] {
                                                let rt = match lbl {
                                                    "B" => RichText::new(lbl).size(13.0).strong(),
                                                    "I" => RichText::new(lbl).size(13.0).italics(),
                                                    "U" => RichText::new(lbl).size(13.0).underline(),
                                                    _ => RichText::new(lbl).size(13.0).strikethrough(),
                                                }
                                                .color(pal.text_primary);
                                                let b = egui::Button::new(rt)
                                                    .fill(Color32::TRANSPARENT)
                                                    .stroke(Stroke::NONE)
                                                    .corner_radius(CornerRadius::same(6))
                                                    .min_size(Vec2::new(26.0, 26.0));
                                                if ui.add(b).on_hover_text(tip).clicked() {
                                                    format_insert = Some(EditorInsert::Wrap {
                                                        before,
                                                        after,
                                                        placeholder,
                                                    });
                                                }
                                            }

                                            toolbar_vsep(ui, pal);

                                            // Group 4: Bullet List / Numbered List / Interactive Checklist
                                            // Prefixes every selected line cleanly without deleting text!
                                            if toolbar_icon_btn(
                                                ui,
                                                pal,
                                                true,
                                                false,
                                                t(lang, "Daftar poin", "Bullet list"),
                                                draw_bullet_list_icon,
                                            )
                                            .clicked()
                                            {
                                                format_insert = Some(EditorInsert::PrefixLines {
                                                    prefix: "• ",
                                                    numbered: false,
                                                });
                                            }
                                            if toolbar_icon_btn(
                                                ui,
                                                pal,
                                                true,
                                                false,
                                                t(lang, "Daftar bernomor", "Numbered list"),
                                                draw_num_list_icon,
                                            )
                                            .clicked()
                                            {
                                                format_insert = Some(EditorInsert::PrefixLines {
                                                    prefix: "",
                                                    numbered: true,
                                                });
                                            }
                                            if toolbar_icon_btn(
                                                ui,
                                                pal,
                                                true,
                                                self.show_checklist_card,
                                                t(
                                                    lang,
                                                    "Daftar ceklis interaktif",
                                                    "Interactive checklist",
                                                ),
                                                draw_checkbox_icon,
                                            )
                                            .clicked()
                                            {
                                                self.show_checklist_card = true;
                                                self.focus_checklist_input = true;
                                            }

                                            toolbar_vsep(ui, pal);

                                            // Group 5: Quote / Code / Link / Table / Image / Reminder
                                            if toolbar_icon_btn(
                                                ui,
                                                pal,
                                                true,
                                                false,
                                                t(lang, "Kutipan", "Block quote"),
                                                draw_quote_icon,
                                            )
                                            .clicked()
                                            {
                                                format_insert = Some(EditorInsert::PrefixLines {
                                                    prefix: "> ",
                                                    numbered: false,
                                                });
                                            }
                                            if toolbar_icon_btn(
                                                ui,
                                                pal,
                                                true,
                                                false,
                                                t(lang, "Kode / HTML", "Inline code"),
                                                draw_code_icon,
                                            )
                                            .clicked()
                                            {
                                                format_insert = Some(EditorInsert::Wrap {
                                                    before: "`",
                                                    after: "`",
                                                    placeholder: "code",
                                                });
                                            }
                                            if toolbar_icon_btn(
                                                ui,
                                                pal,
                                                true,
                                                false,
                                                t(lang, "Sisipkan tautan", "Insert link"),
                                                draw_link_icon,
                                            )
                                            .clicked()
                                            {
                                                format_insert = Some(EditorInsert::Wrap {
                                                    before: "[",
                                                    after: "](https://)",
                                                    placeholder: "link",
                                                });
                                            }
                                            if toolbar_icon_btn(
                                                ui,
                                                pal,
                                                true,
                                                false,
                                                t(lang, "Sisipkan tabel", "Insert table"),
                                                draw_table_icon,
                                            )
                                            .clicked()
                                            {
                                                format_insert = Some(EditorInsert::Raw(
                                                    "\n| Kolom 1 | Kolom 2 | Kolom 3 |\n| --- | --- | --- |\n| Isi 1 | Isi 2 | Isi 3 |\n".into(),
                                                ));
                                            }
                                            if toolbar_icon_btn(
                                                ui,
                                                pal,
                                                true,
                                                false,
                                                t(
                                                    lang,
                                                    "Sisipkan gambar (atau Ctrl+V dari clipboard)",
                                                    "Insert image (or Ctrl+V from clipboard)",
                                                ),
                                                draw_image_icon,
                                            )
                                            .clicked()
                                            {
                                                trigger_insert_img = true;
                                            }
                                            let has_active_rem = reminder
                                                .as_ref()
                                                .map(|r| !r.fired)
                                                .unwrap_or(false);
                                            if toolbar_icon_btn(
                                                ui,
                                                pal,
                                                true,
                                                has_active_rem,
                                                t(
                                                    lang,
                                                    "Atur pengingat waktu",
                                                    "Set time reminder",
                                                ),
                                                draw_bell_icon,
                                            )
                                            .clicked()
                                            {
                                                trigger_open_reminder = true;
                                            }

                                            // Searchable Full-Color Emoji Picker right in the toolbar!
                                            ui.menu_button(
                                                RichText::new("☺")
                                                    .size(14.0)
                                                    .color(pal.text_secondary),
                                                |ui| {
                                                    ui.set_min_width(330.0);
                                                    ui.add(
                                                        TextEdit::singleline(&mut self.emoji_search)
                                                            .hint_text(t(
                                                                lang,
                                                                "Cari emoji... (jam, rapat, api, ceklis)",
                                                                "Search emoji... (clock, fire, check)",
                                                            ))
                                                            .desired_width(316.0),
                                                    );
                                                    ui.add_space(6.0);
                                                    let q = self
                                                        .emoji_search
                                                        .trim()
                                                        .to_ascii_lowercase();
                                                    ScrollArea::vertical()
                                                        .id_salt("emoji_picker_scroll")
                                                        .max_height(290.0)
                                                        .show(ui, |ui| {
                                                            let mut any_hit = false;
                                                            for (cat, list) in emoji::QUICK_EMOJIS {
                                                                let filtered: Vec<char> = list
                                                                    .iter()
                                                                    .filter(|(_, kw)| {
                                                                        q.is_empty()
                                                                            || kw.contains(q.as_str())
                                                                            || cat
                                                                                .to_ascii_lowercase()
                                                                                .contains(q.as_str())
                                                                    })
                                                                    .map(|(ch, _)| *ch)
                                                                    .collect();
                                                                if filtered.is_empty() {
                                                                    continue;
                                                                }
                                                                any_hit = true;
                                                                ui.label(
                                                                    RichText::new(*cat)
                                                                        .size(11.0)
                                                                        .strong()
                                                                        .color(pal.text_muted),
                                                                );
                                                                ui.horizontal_wrapped(|ui| {
                                                                    ui.spacing_mut().item_spacing =
                                                                        Vec2::new(4.0, 4.0);
                                                                    for ch in filtered {
                                                                        let ctx_c = ui.ctx().clone();
                                                                        let clicked = if let Some(tex) =
                                                                            self.emoji_cache
                                                                                .get_or_load(&ctx_c, ch)
                                                                        {
                                                                            ui.add(
                                                                                egui::Button::image(
                                                                                    egui::Image::new((
                                                                                        tex.id(),
                                                                                        Vec2::splat(20.0),
                                                                                    )),
                                                                                )
                                                                                .fill(pal.bg_card)
                                                                                .corner_radius(
                                                                                    CornerRadius::same(6),
                                                                                ),
                                                                            )
                                                                            .clicked()
                                                                        } else {
                                                                            ui.button(ch.to_string())
                                                                                .clicked()
                                                                        };
                                                                        if clicked {
                                                                            format_insert =
                                                                                Some(EditorInsert::Raw(
                                                                                    ch.to_string(),
                                                                                ));
                                                                            ui.close_menu();
                                                                        }
                                                                    }
                                                                });
                                                                ui.add_space(5.0);
                                                            }
                                                            if !any_hit {
                                                                ui.label(
                                                                    RichText::new(t(
                                                                        lang,
                                                                        "Emoji tidak ditemukan",
                                                                        "No emoji found",
                                                                    ))
                                                                    .size(12.0)
                                                                    .color(pal.text_muted),
                                                                );
                                                            }
                                                        });
                                                },
                                            );
                                        });
                                    });

                                ui.add_space(6.0);

                                // Sleek Violet-Bordered "✦ AI" pill button (Claude Master Prompt)
                                if ai_pill_btn(
                                    ui,
                                    pal,
                                    t(
                                        lang,
                                        "Format catatan dengan Claude AI (Master Prompt)",
                                        "Format note with Claude AI (Master Prompt)",
                                    ),
                                )
                                .clicked()
                                {
                                    trigger_open_claude = true;
                                }

                                ui.add_space(6.0);

                                // Offline & Live Streaming Speech-to-Text (Whisper) pill button
                                let live_state = self
                                    .stt_live
                                    .as_ref()
                                    .map(|h| (h.ready, h.elapsed_secs()));
                                if live_state.is_some() {
                                    ctx.request_repaint_after(Duration::from_millis(200));
                                }
                                let mic_tip = if live_state.is_some() {
                                    t(
                                        lang,
                                        "Dikte live sedang berjalan — klik untuk berhenti",
                                        "Live dictation is running — click to stop",
                                    )
                                } else {
                                    t(
                                        lang,
                                        "Dikte Live Suara ke Teks (Whisper Offline)",
                                        "Live Speech-to-Text Dictation (Offline Whisper)",
                                    )
                                };
                                if mic_pill_btn(
                                    ui,
                                    pal,
                                    lang,
                                    live_state,
                                    self.stt_transcribing,
                                    mic_tip,
                                )
                                .clicked()
                                {
                                    trigger_stt_click = true;
                                }
                            });
                        });
                }

                // Main document scroll area
                ScrollArea::vertical()
                    .id_salt(("editor_scroll", &pid))
                    .show(ui, |ui| {
                        let editor_scroll_clip = ui.clip_rect();
                        let content_pad = if current_mode == EditorMode::Split {
                            20.0_f32
                        } else {
                            ((ui.available_width() - 780.0) * 0.5).clamp(24.0, 96.0)
                        };
                        Frame::new()
                            .inner_margin(Margin {
                                left: content_pad as i8,
                                right: content_pad as i8,
                                top: 20,
                                bottom: 60,
                            })
                            .show(ui, |ui| {
                                if let Some((bi, si, pi)) = active_indices {
                                    let page = &mut self.store.books[bi].sections[si].pages[pi];
                                    // Signature vertical accent bar + bold title (matching picture-7.png!)
                                    let title_accent = note_color_hex
                                        .as_deref()
                                        .map(parse_hex)
                                        .unwrap_or(pal.accent);
                                    ui.horizontal(|ui| {
                                        let (bar_r, _) = ui.allocate_exact_size(
                                            Vec2::new(4.0, 30.0),
                                            Sense::hover(),
                                        );
                                        ui.painter().rect_filled(
                                            bar_r,
                                            CornerRadius::same(2),
                                            title_accent,
                                        );
                                        ui.add_space(4.0);
                                        let title_resp = ui.add(
                                            TextEdit::singleline(&mut page.title)
                                                .hint_text(
                                                    RichText::new(t(
                                                        lang,
                                                        "Judul halaman...",
                                                        "Page title...",
                                                    ))
                                                    .size(27.0)
                                                    .color(pal.text_muted),
                                                )
                                                .font(FontId::proportional(27.0))
                                                .frame(false)
                                                .desired_width(f32::INFINITY),
                                        );
                                        if title_resp.changed() {
                                            page.updated = Some(model::now_stamp());
                                            page_edited = true;
                                        }
                                    });

                                    ui.add_space(6.0);

                                    // Distinct Metadata row with crisp vector calendar & clock icons.
                                    // Set `interact_size.y` to the exact pill height before entering
                                    // `horizontal_wrapped` so icons, timestamps, and every pill button
                                    // share the exact same vertical midline.
                                    ui.scope(|ui| {
                                        const META_ROW_H: f32 = 26.0;
                                        ui.spacing_mut().interact_size.y = META_ROW_H;
                                        ui.spacing_mut().button_padding = Vec2::new(11.0, 5.0);
                                        ui.visuals_mut().widgets.inactive.corner_radius =
                                            CornerRadius::same(10);
                                        ui.visuals_mut().widgets.hovered.corner_radius =
                                            CornerRadius::same(10);
                                        ui.visuals_mut().widgets.active.corner_radius =
                                            CornerRadius::same(10);
                                        ui.visuals_mut().widgets.open.corner_radius =
                                            CornerRadius::same(10);

                                    ui.horizontal_wrapped(|ui| {
                                        let (cal_r, _) = ui.allocate_exact_size(
                                            Vec2::splat(13.0),
                                            Sense::hover(),
                                        );
                                        draw_calendar_icon(ui.painter(), cal_r, pal.text_muted);
                                        ui.label(
                                            RichText::new(&created)
                                                .size(12.0)
                                                .color(pal.text_muted),
                                        );
                                        ui.label(RichText::new("•").color(pal.border_strong));
                                        let (clk_r, _) = ui.allocate_exact_size(
                                            Vec2::splat(13.0),
                                            Sense::hover(),
                                        );
                                        draw_clock_icon(ui.painter(), clk_r, pal.text_muted);
                                        if let Some(upd) = &updated {
                                            ui.label(
                                                RichText::new(format!(
                                                    "{}: {upd}",
                                                    t(lang, "Diperbarui", "Updated")
                                                ))
                                                .size(12.0)
                                                .color(pal.text_secondary),
                                            );
                                        } else {
                                            ui.label(
                                                RichText::new(t(
                                                    lang,
                                                    "Belum diperbarui",
                                                    "Not yet updated",
                                                ))
                                                .size(12.0)
                                                .color(pal.text_muted),
                                            );
                                        }

                                        ui.add_space(6.0);
                                        // 1-Click Pin toggle pill
                                        let pin_btn = egui::Button::new(
                                            RichText::new(if is_pinned {
                                                t(lang, "★ Dipin", "★ Pinned")
                                            } else {
                                                t(lang, "Pin", "Pin")
                                            })
                                            .size(11.5)
                                            .color(if is_pinned {
                                                pal.amber
                                            } else {
                                                pal.text_secondary
                                            }),
                                        )
                                        .fill(if is_pinned {
                                            Color32::from_rgba_unmultiplied(251, 191, 36, 36)
                                        } else {
                                            pal.bg_card
                                        })
                                        .stroke(Stroke::new(
                                            1.0_f32,
                                            if is_pinned { pal.amber } else { pal.border },
                                        ))
                                        .corner_radius(CornerRadius::same(10))
                                        .min_size(Vec2::new(0.0, META_ROW_H));
                                        if ui
                                            .add(pin_btn)
                                            .on_hover_text(t(
                                                lang,
                                                "Sematkan catatan di bagian atas daftar",
                                                "Pin note to top of list",
                                            ))
                                            .clicked()
                                        {
                                            page.pinned = !page.pinned;
                                            page_edited = true;
                                        }

                                        // Move to... while the note is open (no need to go back
                                        // to the sidebar and drag it to the target section).
                                        if let Some(cur_sid) = self.selected_section.clone() {
                                            ui.menu_button(
                                                RichText::new(t(lang, "Pindahkan...", "Move to..."))
                                                    .size(11.5)
                                                    .color(pal.text_secondary),
                                                |ui| {
                                                    ui.set_min_width(190.0);
                                                    for (bid, bname, secs) in &move_destinations {
                                                        ui.label(
                                                            RichText::new(bname)
                                                                .size(11.0)
                                                                .strong()
                                                                .color(pal.text_muted),
                                                        );
                                                        for (sid, sname, is_sub) in secs {
                                                            let same = *sid == cur_sid;
                                                            let prefix =
                                                                if *is_sub { "    └ " } else { "  " };
                                                            if ui
                                                                .add_enabled(
                                                                    !same,
                                                                    egui::Button::new(format!(
                                                                        "{prefix}{sname}"
                                                                    )),
                                                                )
                                                                .clicked()
                                                            {
                                                                menu_move_page_ed = Some((
                                                                    cur_sid.clone(),
                                                                    pid.clone(),
                                                                    bid.clone(),
                                                                    sid.clone(),
                                                                ));
                                                                ui.close_menu();
                                                            }
                                                        }
                                                        ui.add_space(4.0);
                                                    }
                                                },
                                            );
                                        }

                                        // 1-Click Note Color swatch picker menu
                                        let col_lbl_color = note_color_hex
                                            .as_deref()
                                            .map(parse_hex)
                                            .unwrap_or(pal.text_secondary);
                                        ui.menu_button(
                                            RichText::new(if note_color_hex.is_some() {
                                                t(lang, "● Warna", "● Color")
                                            } else {
                                                t(lang, "Warna", "Color")
                                            })
                                            .size(11.5)
                                            .color(col_lbl_color),
                                            |ui| {
                                                ui.set_min_width(160.0);
                                                if ui
                                                    .button(t(lang, "Tanpa warna", "No color"))
                                                    .clicked()
                                                {
                                                    page.color = None;
                                                    page_edited = true;
                                                    ui.close_menu();
                                                }
                                                ui.separator();
                                                ui.horizontal_wrapped(|ui| {
                                                    for (cname, hex) in SWATCH_COLORS {
                                                        let c = parse_hex(hex);
                                                        let is_sel = page
                                                            .color
                                                            .as_deref()
                                                            .map(|h| h.eq_ignore_ascii_case(hex))
                                                            .unwrap_or(false);
                                                        let (r, resp) = ui.allocate_exact_size(
                                                            Vec2::splat(26.0),
                                                            Sense::click(),
                                                        );
                                                        if is_sel {
                                                            ui.painter().circle_stroke(
                                                                r.center(),
                                                                11.5,
                                                                Stroke::new(2.0_f32, pal.text_primary),
                                                            );
                                                        }
                                                        ui.painter().circle_filled(r.center(), 8.5, c);
                                                        if resp.on_hover_text(*cname).clicked() {
                                                            page.color = Some((*hex).to_string());
                                                            page_edited = true;
                                                            ui.close_menu();
                                                        }
                                                    }
                                                });
                                            },
                                        );

                                        // 1-Click Archive subtle pill button
                                        let arch_btn = egui::Button::new(
                                            RichText::new(t(lang, "Arsipkan", "Archive"))
                                                .size(11.5)
                                                .color(pal.text_secondary),
                                        )
                                        .fill(pal.bg_card)
                                        .stroke(Stroke::new(1.0_f32, pal.border))
                                        .corner_radius(CornerRadius::same(10))
                                        .min_size(Vec2::new(0.0, META_ROW_H));
                                        if ui
                                            .add(arch_btn)
                                            .on_hover_text(t(
                                                lang,
                                                "Arsipkan catatan ini agar daftar tetap rapi",
                                                "Archive this note to keep your notebook clean",
                                            ))
                                            .clicked()
                                        {
                                            trigger_archive_active = true;
                                        }

                                        // 1-Click Dynamic Metadata toggle pill (+ Meta / Meta (N))
                                        let meta_count = page.populated_meta_count();
                                        let meta_lbl = if meta_count > 0 {
                                            format!("Meta ({meta_count})")
                                        } else {
                                            "+ Meta".to_string()
                                        };
                                        let meta_active = self.editing_meta;
                                        let meta_btn = egui::Button::new(
                                            RichText::new(meta_lbl).size(11.5).color(
                                                if meta_active || meta_count > 0 {
                                                    pal.accent
                                                } else {
                                                    pal.text_secondary
                                                },
                                            ),
                                        )
                                        .fill(if meta_active {
                                            pal.accent_soft
                                        } else {
                                            pal.bg_card
                                        })
                                        .stroke(Stroke::new(
                                            1.0_f32,
                                            if meta_active { pal.accent } else { pal.border },
                                        ))
                                        .corner_radius(CornerRadius::same(10))
                                        .min_size(Vec2::new(0.0, META_ROW_H));
                                        if ui
                                            .add(meta_btn)
                                            .on_hover_text(t(
                                                lang,
                                                "Tambah atau edit metadata catatan (Author, Lead By, Deadline, Tag, dll.)",
                                                "Add or edit note metadata (Author, Lead By, Deadline, Tag, etc.)",
                                            ))
                                            .clicked()
                                        {
                                            if self.editing_meta {
                                                let k = self.new_meta_key.trim().to_string();
                                                let v = self.new_meta_val.trim().to_string();
                                                if !k.is_empty() && !v.is_empty() {
                                                    page.meta.push(model::NoteMeta {
                                                        key: k,
                                                        value: v,
                                                    });
                                                    page.updated = Some(model::now_stamp());
                                                    page_edited = true;
                                                }
                                                if page.prune_empty_meta() {
                                                    page.updated = Some(model::now_stamp());
                                                    page_edited = true;
                                                }
                                                self.editing_meta = false;
                                                self.new_meta_key.clear();
                                                self.new_meta_val.clear();
                                                self.focus_meta_value_idx = None;
                                            } else {
                                                self.editing_meta = true;
                                            }
                                        }

                                        // 1-Click Per-Note Gantt / Schedule toggle pill (+ Gantt / Gantt (N))
                                        let gantt_n = page.gantt_tasks.len();
                                        let gantt_lbl = if gantt_n > 0 {
                                            format!("Gantt ({gantt_n})")
                                        } else {
                                            "+ Gantt".to_string()
                                        };
                                        let gantt_open = self.show_note_gantt;
                                        let gantt_btn = egui::Button::new(
                                            RichText::new(gantt_lbl).size(11.5).color(
                                                if gantt_open || gantt_n > 0 {
                                                    pal.emerald
                                                } else {
                                                    pal.text_secondary
                                                },
                                            ),
                                        )
                                        .fill(if gantt_open {
                                            pal.emerald_soft
                                        } else {
                                            pal.bg_card
                                        })
                                        .stroke(Stroke::new(
                                            1.0_f32,
                                            if gantt_open { pal.emerald } else { pal.border },
                                        ))
                                        .corner_radius(CornerRadius::same(10))
                                        .min_size(Vec2::new(0.0, META_ROW_H));
                                        if ui
                                            .add(gantt_btn)
                                            .on_hover_text(t(
                                                lang,
                                                "Tampilkan atau kelola jadwal Gantt Chart pada catatan ini",
                                                "Show or manage the Gantt Chart schedule for this note",
                                            ))
                                            .clicked()
                                        {
                                            self.show_note_gantt = !self.show_note_gantt;
                                        }

                                        // 1-Click Note -> Board Task Conversion dropdown (+ Board / Board (N))
                                        {
                                            let b_n = active_note_board_tasks;
                                            let b_lbl = if b_n > 0 {
                                                format!("Board ({b_n}) ▾")
                                            } else {
                                                "+ Board ▾".to_string()
                                            };
                                            let b_col = Color32::from_rgb(139, 92, 246);
                                            let checklist_count = board::extract_checklist_items(
                                                page.plain.as_deref().unwrap_or(&page.body),
                                            )
                                            .len();
                                            let menu_btn = egui::Button::new(
                                                RichText::new(b_lbl).size(11.5).color(
                                                    if b_n > 0 {
                                                        b_col
                                                    } else {
                                                        pal.text_secondary
                                                    },
                                                ),
                                            )
                                            .fill(if b_n > 0 {
                                                Color32::from_rgba_unmultiplied(139, 92, 246, 26)
                                            } else {
                                                pal.bg_card
                                            })
                                            .stroke(Stroke::new(
                                                1.0_f32,
                                                if b_n > 0 {
                                                    b_col.linear_multiply(0.65)
                                                } else {
                                                    pal.border
                                                },
                                            ))
                                            .corner_radius(CornerRadius::same(10))
                                            .min_size(Vec2::new(0.0, META_ROW_H));
                                            let mresp = ui
                                                .add(menu_btn)
                                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                                .on_hover_text(t(
                                                    lang,
                                                    "Ubah catatan atau ceklis ini menjadi tugas di Kanban Board",
                                                    "Convert this note or its checklists into Kanban Board tasks",
                                                ));
                                            let pop_id = egui::Id::new("note_to_board_menu");
                                            if mresp.clicked() {
                                                ui.memory_mut(|m| m.toggle_popup(pop_id));
                                            }
                                            egui::popup_above_or_below_widget(
                                                ui,
                                                pop_id,
                                                &mresp,
                                                egui::AboveOrBelow::Below,
                                                egui::PopupCloseBehavior::CloseOnClick,
                                                |ui| {
                                                    ui.set_min_width(205.0);
                                                    if ui
                                                        .button(t(
                                                            lang,
                                                            "📋 Buat Task dari Catatan",
                                                            "📋 Create Task from Note",
                                                        ))
                                                        .clicked()
                                                    {
                                                        trigger_send_note_to_board = true;
                                                    }
                                                    let ck_lbl = if checklist_count > 0 {
                                                        match lang {
                                                            Lang::Id => format!(
                                                                "✅ Kirim Checklist ke Board ({checklist_count})"
                                                            ),
                                                            Lang::En => format!(
                                                                "✅ Send Checklists to Board ({checklist_count})"
                                                            ),
                                                        }
                                                    } else {
                                                        t(
                                                            lang,
                                                            "✅ Kirim Checklist ke Board",
                                                            "✅ Send Checklists to Board",
                                                        )
                                                        .to_string()
                                                    };
                                                    if ui
                                                        .add_enabled(
                                                            checklist_count > 0,
                                                            egui::Button::new(ck_lbl),
                                                        )
                                                        .clicked()
                                                    {
                                                        trigger_send_checklists_to_board = true;
                                                    }
                                                    ui.separator();
                                                    if ui
                                                        .button(t(
                                                            lang,
                                                            "🗂 Buka Board (Kanban)",
                                                            "🗂 Open Board (Kanban)",
                                                        ))
                                                        .clicked()
                                                    {
                                                        trigger_open_board_view = true;
                                                    }
                                                },
                                            );
                                        }

                                        // Version History / Local Snapshots button
                                        if !locked {
                                            let snap_n = page.snapshots.len();
                                            let h_lbl = if snap_n > 0 {
                                                format!("{} ({snap_n})", t(lang, "Riwayat", "History"))
                                            } else {
                                                t(lang, "Riwayat", "History").to_string()
                                            };
                                            if ui
                                                .add(
                                                    egui::Button::new(
                                                        RichText::new(h_lbl)
                                                            .size(11.5)
                                                            .color(pal.text_secondary),
                                                    )
                                                    .fill(pal.bg_card)
                                                    .stroke(Stroke::new(1.0_f32, pal.border))
                                                    .corner_radius(CornerRadius::same(10))
                                                    .min_size(Vec2::new(0.0, META_ROW_H)),
                                                )
                                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                                .on_hover_text(t(
                                                    lang,
                                                    "Lihat & pulihkan riwayat versi halaman ini",
                                                    "View & restore previous versions of this page",
                                                ))
                                                .clicked()
                                            {
                                                trigger_open_history = true;
                                            }
                                        }

                                        if let Some(rem) = &reminder {
                                            ui.add_space(6.0);
                                            let rem_lbl = if rem.fired {
                                                format!(
                                                    "{}: {}",
                                                    t(lang, "Pengingat selesai", "Reminder done"),
                                                    rem.at
                                                )
                                            } else {
                                                format!(
                                                    "{}: {}",
                                                    t(lang, "Pengingat", "Reminder"),
                                                    rem.at
                                                )
                                            };
                                            let rem_pill = egui::Button::new(
                                                RichText::new(rem_lbl).size(11.5).color(
                                                    if rem.fired {
                                                        pal.text_muted
                                                    } else {
                                                        pal.amber
                                                    },
                                                ),
                                            )
                                            .fill(pal.bg_card)
                                            .stroke(Stroke::new(
                                                1.0_f32,
                                                if rem.fired { pal.border } else { pal.amber },
                                            ))
                                            .corner_radius(CornerRadius::same(10))
                                            .min_size(Vec2::new(0.0, META_ROW_H));
                                            if ui.add(rem_pill).clicked() {
                                                trigger_open_reminder = true;
                                            }
                                        }

                                        if page.is_html || richtext::looks_like_html(&page.body) {
                                            ui.add_space(6.0);
                                            stat_pill(ui, "HTML", pal.accent_soft, pal.accent);
                                        }
                                        if locked {
                                            ui.add_space(8.0);
                                            Frame::new()
                                                .fill(pal.emerald_soft)
                                                .corner_radius(CornerRadius::same(10))
                                                .inner_margin(Margin::symmetric(8, 2))
                                                .show(ui, |ui| {
                                                    ui.horizontal(|ui| {
                                                        let (lr, _) = ui.allocate_exact_size(
                                                            Vec2::splat(11.0),
                                                            Sense::hover(),
                                                        );
                                                        draw_lock_icon(
                                                            ui.painter(),
                                                            lr,
                                                            pal.emerald,
                                                            false,
                                                        );
                                                        ui.label(
                                                            RichText::new(t(
                                                                lang,
                                                                "Terenkripsi (terbuka sesi ini)",
                                                                "Encrypted (unlocked this session)",
                                                            ))
                                                            .size(11.5)
                                                            .color(pal.emerald),
                                                        );
                                                    });
                                                });
                                            if ui
                                                .add(
                                                    egui::Button::new(
                                                        RichText::new(t(
                                                            lang,
                                                            "Kunci sekarang",
                                                            "Lock now",
                                                        ))
                                                        .size(11.5)
                                                        .color(pal.accent),
                                                    )
                                                    .fill(pal.accent_soft)
                                                    .stroke(Stroke::NONE)
                                                    .corner_radius(CornerRadius::same(6)),
                                                )
                                                .clicked()
                                            {
                                                toggle_lock = true;
                                            }
                                            if ui
                                                .add(
                                                    egui::Button::new(
                                                        RichText::new(t(
                                                            lang,
                                                            "Ganti Sandi",
                                                            "Change Password",
                                                        ))
                                                        .size(11.5)
                                                        .color(pal.text_secondary),
                                                    )
                                                    .fill(pal.bg_card)
                                                    .stroke(Stroke::new(1.0_f32, pal.border))
                                                    .corner_radius(CornerRadius::same(6)),
                                                )
                                                .clicked()
                                            {
                                                trigger_change_pw = true;
                                            }
                                            if ui
                                                .add(
                                                    egui::Button::new(
                                                        RichText::new(t(
                                                            lang,
                                                            "Hapus Kunci",
                                                            "Remove Lock",
                                                        ))
                                                        .size(11.5)
                                                        .color(pal.danger),
                                                    )
                                                    .fill(pal.danger_soft)
                                                    .stroke(Stroke::NONE)
                                                    .corner_radius(CornerRadius::same(6)),
                                                )
                                                .clicked()
                                            {
                                                trigger_remove_lock = true;
                                            }
                                        }
                                    });
                                    });

                                    // Dynamic Optional Note Metadata:
                                    // - Hidden completely when empty and not editing (zero clutter!)
                                    // - Displays compact clickable chips when populated
                                    // - Expands an inline editor when the user clicks "+ Meta" / "Meta (N)"
                                    if self.editing_meta {
                                        ui.add_space(8.0);
                                        Frame::new()
                                            .fill(pal.bg_card)
                                            .stroke(Stroke::new(1.0_f32, pal.border_strong))
                                            .corner_radius(CornerRadius::same(10))
                                            .inner_margin(Margin::symmetric(12, 10))
                                            .show(ui, |ui| {
                                                ui.set_width(ui.available_width());
                                                ui.horizontal(|ui| {
                                                    ui.label(
                                                        RichText::new(t(
                                                            lang,
                                                            "Metadata Catatan",
                                                            "Note Metadata",
                                                        ))
                                                        .size(12.5)
                                                        .strong()
                                                        .color(pal.text_primary),
                                                    );
                                                    ui.label(
                                                        RichText::new(t(
                                                            lang,
                                                            "• Hanya field yang ditambahkan di sini yang disimpan",
                                                            "• Only fields added here are stored on this note",
                                                        ))
                                                        .size(11.0)
                                                        .color(pal.text_muted),
                                                    );
                                                    ui.with_layout(
                                                        Layout::right_to_left(Align::Center),
                                                        |ui| {
                                                            let done_btn = egui::Button::new(
                                                                RichText::new(t(
                                                                    lang,
                                                                    "Selesai",
                                                                    "Done",
                                                                ))
                                                                .size(11.5)
                                                                .strong()
                                                                .color(pal.accent),
                                                            )
                                                            .fill(pal.accent_soft)
                                                            .stroke(Stroke::new(
                                                                1.0_f32,
                                                                pal.accent,
                                                            ))
                                                            .corner_radius(CornerRadius::same(8));
                                                            if ui.add(done_btn).clicked() {
                                                                let k = self
                                                                    .new_meta_key
                                                                    .trim()
                                                                    .to_string();
                                                                let v = self
                                                                    .new_meta_val
                                                                    .trim()
                                                                    .to_string();
                                                                if !k.is_empty() && !v.is_empty() {
                                                                    page.meta.push(
                                                                        model::NoteMeta {
                                                                            key: k,
                                                                            value: v,
                                                                        },
                                                                    );
                                                                    page.updated =
                                                                        Some(model::now_stamp());
                                                                    page_edited = true;
                                                                }
                                                                if page.prune_empty_meta() {
                                                                    page.updated =
                                                                        Some(model::now_stamp());
                                                                    page_edited = true;
                                                                }
                                                                self.editing_meta = false;
                                                                self.new_meta_key.clear();
                                                                self.new_meta_val.clear();
                                                                self.focus_meta_value_idx = None;
                                                            }
                                                        },
                                                    );
                                                });

                                                ui.add_space(6.0);

                                                // Existing appended metadata rows
                                                let mut remove_idx: Option<usize> = None;
                                                if page.meta.is_empty() {
                                                    ui.label(
                                                        RichText::new(t(
                                                            lang,
                                                            "Belum ada metadata. Klik saran di bawah atau tambahkan field kustom.",
                                                            "No metadata yet. Click a suggestion below or add a custom field.",
                                                        ))
                                                        .size(11.5)
                                                        .color(pal.text_muted),
                                                    );
                                                } else {
                                                    let row_avail = ui.available_width();
                                                    let key_w = 135.0_f32;
                                                    let val_w = (row_avail - key_w - 58.0).max(120.0);
                                                    for (idx, item) in
                                                        page.meta.iter_mut().enumerate()
                                                    {
                                                        ui.horizontal(|ui| {
                                                            let kr = ui.add(
                                                                TextEdit::singleline(&mut item.key)
                                                                    .id_salt(("meta_k", &pid, idx))
                                                                    .hint_text(
                                                                        RichText::new(t(
                                                                            lang,
                                                                            "Nama meta...",
                                                                            "Field name...",
                                                                        ))
                                                                        .color(pal.text_muted),
                                                                    )
                                                                    .desired_width(key_w),
                                                            );
                                                            if kr.changed() {
                                                                page.updated =
                                                                    Some(model::now_stamp());
                                                                page_edited = true;
                                                            }
                                                            ui.label(
                                                                RichText::new(":")
                                                                    .strong()
                                                                    .color(pal.text_muted),
                                                            );
                                                            let vr = ui.add(
                                                                TextEdit::singleline(&mut item.value)
                                                                    .id_salt(("meta_v", &pid, idx))
                                                                    .hint_text(
                                                                        RichText::new(t(
                                                                            lang,
                                                                            "Isi nilai...",
                                                                            "Enter value...",
                                                                        ))
                                                                        .color(pal.text_muted),
                                                                    )
                                                                    .desired_width(val_w),
                                                            );
                                                            if self.focus_meta_value_idx
                                                                == Some(idx)
                                                            {
                                                                vr.request_focus();
                                                                self.focus_meta_value_idx = None;
                                                            }
                                                            if vr.changed() {
                                                                page.updated =
                                                                    Some(model::now_stamp());
                                                                page_edited = true;
                                                            }
                                                            let del = egui::Button::new(
                                                                RichText::new("×")
                                                                    .size(13.0)
                                                                    .color(pal.danger),
                                                            )
                                                            .fill(pal.danger_soft)
                                                            .stroke(Stroke::NONE)
                                                            .corner_radius(CornerRadius::same(6))
                                                            .min_size(Vec2::new(24.0, 22.0));
                                                            if ui
                                                                .add(del)
                                                                .on_hover_text(t(
                                                                    lang,
                                                                    "Hapus field metadata ini",
                                                                    "Remove this metadata field",
                                                                ))
                                                                .clicked()
                                                            {
                                                                remove_idx = Some(idx);
                                                            }
                                                        });
                                                        ui.add_space(4.0);
                                                    }
                                                }
                                                if let Some(ri) = remove_idx {
                                                    page.meta.remove(ri);
                                                    page.updated = Some(model::now_stamp());
                                                    page_edited = true;
                                                }

                                                // Quick-append preset chips (only those not yet added)
                                                let remaining_presets: Vec<&'static str> =
                                                    model::PRESET_META_KEYS
                                                        .iter()
                                                        .copied()
                                                        .filter(|preset| {
                                                            !page.meta.iter().any(|m| {
                                                                m.key
                                                                    .trim()
                                                                    .eq_ignore_ascii_case(preset)
                                                            })
                                                        })
                                                        .collect();
                                                if !remaining_presets.is_empty() {
                                                    ui.add_space(6.0);
                                                    ui.horizontal_wrapped(|ui| {
                                                        ui.label(
                                                            RichText::new(t(
                                                                lang,
                                                                "Tambah cepat:",
                                                                "Quick add:",
                                                            ))
                                                            .size(11.0)
                                                            .color(pal.text_muted),
                                                        );
                                                        for preset in remaining_presets {
                                                            let chip = egui::Button::new(
                                                                RichText::new(format!("+ {preset}"))
                                                                    .size(11.0)
                                                                    .color(pal.text_secondary),
                                                            )
                                                            .fill(pal.bg_input)
                                                            .stroke(Stroke::new(
                                                                1.0_f32,
                                                                pal.border,
                                                            ))
                                                            .corner_radius(CornerRadius::same(10));
                                                            if ui.add(chip).clicked() {
                                                                page.meta.push(model::NoteMeta {
                                                                    key: preset.to_string(),
                                                                    value: String::new(),
                                                                });
                                                                self.focus_meta_value_idx = Some(
                                                                    page.meta.len() - 1,
                                                                );
                                                                page.updated =
                                                                    Some(model::now_stamp());
                                                                page_edited = true;
                                                            }
                                                        }
                                                    });
                                                }

                                                // Dynamic custom metadata field adder
                                                ui.add_space(6.0);
                                                ui.horizontal(|ui| {
                                                    let row_avail = ui.available_width();
                                                    let k_w = 135.0_f32;
                                                    let v_w = (row_avail - k_w - 96.0).max(110.0);
                                                    let kr = ui.add(
                                                        TextEdit::singleline(&mut self.new_meta_key)
                                                            .id_salt(("meta_new_k", &pid))
                                                            .hint_text(
                                                                RichText::new(t(
                                                                    lang,
                                                                    "Field kustom...",
                                                                    "Custom field...",
                                                                ))
                                                                .color(pal.text_muted),
                                                            )
                                                            .desired_width(k_w),
                                                    );
                                                    let vr = ui.add(
                                                        TextEdit::singleline(&mut self.new_meta_val)
                                                            .id_salt(("meta_new_v", &pid))
                                                            .hint_text(
                                                                RichText::new(t(
                                                                    lang,
                                                                    "Nilai (opsional)...",
                                                                    "Value (optional)...",
                                                                ))
                                                                .color(pal.text_muted),
                                                            )
                                                            .desired_width(v_w),
                                                    );
                                                    let enter_pressed = (kr.lost_focus()
                                                        || vr.lost_focus())
                                                        && ctx.input(|i| i.key_pressed(Key::Enter));
                                                    let can_add =
                                                        !self.new_meta_key.trim().is_empty();
                                                    let add_btn = ui.add_enabled(
                                                        can_add,
                                                        egui::Button::new(
                                                            RichText::new(t(
                                                                lang,
                                                                "+ Tambah",
                                                                "+ Add",
                                                            ))
                                                            .size(11.5)
                                                            .strong()
                                                            .color(if can_add {
                                                                Color32::WHITE
                                                            } else {
                                                                pal.text_muted
                                                            }),
                                                        )
                                                        .fill(if can_add {
                                                            pal.accent
                                                        } else {
                                                            pal.bg_input
                                                        })
                                                        .corner_radius(CornerRadius::same(8)),
                                                    );
                                                    if (add_btn.clicked() || enter_pressed)
                                                        && can_add
                                                    {
                                                        let k =
                                                            self.new_meta_key.trim().to_string();
                                                        let v =
                                                            self.new_meta_val.trim().to_string();
                                                        let empty_val = v.is_empty();
                                                        page.meta.push(model::NoteMeta {
                                                            key: k,
                                                            value: v,
                                                        });
                                                        if empty_val {
                                                            self.focus_meta_value_idx =
                                                                Some(page.meta.len() - 1);
                                                        }
                                                        self.new_meta_key.clear();
                                                        self.new_meta_val.clear();
                                                        page.updated = Some(model::now_stamp());
                                                        page_edited = true;
                                                    }
                                                });
                                            });
                                    } else {
                                        let filled: Vec<(String, String)> = page
                                            .meta
                                            .iter()
                                            .filter(|m| {
                                                !m.key.trim().is_empty()
                                                    && !m.value.trim().is_empty()
                                            })
                                            .map(|m| {
                                                (m.key.trim().to_string(), m.value.trim().to_string())
                                            })
                                            .collect();
                                        if !filled.is_empty() {
                                            ui.add_space(6.0);
                                            let mut open_meta_editor = false;
                                            ui.horizontal_wrapped(|ui| {
                                                ui.spacing_mut().item_spacing = Vec2::new(6.0, 5.0);
                                                for (k, v) in &filled {
                                                    let kl = k.to_lowercase();
                                                    let (fill, stroke, val_col) = if kl == "tag"
                                                        || kl == "tags"
                                                    {
                                                        (
                                                            pal.accent_soft,
                                                            pal.accent.linear_multiply(0.45),
                                                            pal.accent,
                                                        )
                                                    } else if kl == "deadline" || kl == "due" {
                                                        (
                                                            Color32::from_rgba_unmultiplied(
                                                                251, 191, 36, 26,
                                                            ),
                                                            pal.amber.linear_multiply(0.55),
                                                            pal.amber,
                                                        )
                                                    } else {
                                                        (pal.bg_card, pal.border, pal.text_primary)
                                                    };
                                                    let chip_frame = Frame::new()
                                                        .fill(fill)
                                                        .stroke(Stroke::new(1.0_f32, stroke))
                                                        .corner_radius(CornerRadius::same(8))
                                                        .inner_margin(Margin::symmetric(8, 3))
                                                        .show(ui, |ui| {
                                                            ui.horizontal(|ui| {
                                                                ui.spacing_mut().item_spacing.x =
                                                                    4.0;
                                                                ui.label(
                                                                    RichText::new(format!("{k}:"))
                                                                        .size(11.5)
                                                                        .strong()
                                                                        .color(pal.text_muted),
                                                                );
                                                                ui.label(
                                                                    RichText::new(v)
                                                                        .size(11.5)
                                                                        .color(val_col),
                                                                );
                                                            });
                                                        });
                                                    if chip_frame
                                                        .response
                                                        .interact(Sense::click())
                                                        .on_hover_text(t(
                                                            lang,
                                                            "Klik untuk mengedit metadata",
                                                            "Click to edit metadata",
                                                        ))
                                                        .clicked()
                                                    {
                                                        open_meta_editor = true;
                                                    }
                                                }
                                            });
                                            if open_meta_editor {
                                                self.editing_meta = true;
                                            }
                                        }
                                    }

                                    if self.show_note_gantt {
                                        ui.add_space(10.0);
                                        let def_col = note_color_hex
                                            .as_deref()
                                            .unwrap_or("#38BDF8");
                                        let outcome = gantt::render_note_gantt(
                                            ui,
                                            pal,
                                            lang,
                                            &mut self.gantt_ui,
                                            &mut page.gantt_tasks,
                                            def_col,
                                        );
                                        if outcome.changed {
                                            page.updated = Some(model::now_stamp());
                                            page_edited = true;
                                        }
                                        if outcome.close_panel {
                                            self.show_note_gantt = false;
                                        }
                                    }

                                    ui.add_space(10.0);
                                    ui.add(egui::Separator::default().spacing(8.0));
                                    ui.add_space(10.0);

                                    // Body text reference (plain if unlocked encrypted, else body)
                                    let is_html_page = page.is_html;
                                    let body_ref: &mut String = if page.locked {
                                        page.plain.get_or_insert_with(String::new)
                                    } else {
                                        &mut page.body
                                    };
                                    let undo_hist = self
                                        .undo_stacks
                                        .entry(pid.clone())
                                        .or_insert_with(UndoHistory::new);

                                    // Handle Ctrl+V clipboard image paste right at the cursor!
                                    if paste_clipboard_img {
                                        if let Ok(Some((alt, rel))) =
                                            media::try_paste_clipboard_image()
                                        {
                                            let prev = body_ref.clone();
                                            let new_pos = apply_editor_insert(
                                                body_ref,
                                                self.editor_cursor,
                                                EditorInsert::Raw(format!("\n![{alt}]({rel})\n")),
                                            );
                                            undo_hist.record(&prev, body_ref, true);
                                            self.editor_cursor = Some((new_pos, new_pos));
                                            self.pending_cursor_pos = Some(new_pos);
                                            page.updated = Some(model::now_stamp());
                                            page_edited = true;
                                        }
                                    }

                                    // Insert emoji or formatting AT THE LAST CURSOR POSITION (or wrap selection!)
                                    if let Some(action) = format_insert {
                                        let stay_visual = matches!(
                                            &action,
                                            EditorInsert::Raw(s) if s.contains("| Kolom") || s.contains("![")
                                        );
                                        let prev = body_ref.clone();
                                        let new_pos = apply_editor_insert(
                                            body_ref,
                                            self.editor_cursor,
                                            action,
                                        );
                                        undo_hist.record(&prev, body_ref, true);
                                        self.editor_cursor = Some((new_pos, new_pos));
                                        self.pending_cursor_pos = Some(new_pos);
                                        // When clicking a typing formatter (H1/B/I/1./•) from Visual
                                        // mode, switch cleanly to Split so the user can type right
                                        // away while seeing live rendered output!
                                        if self.editor_mode == EditorMode::Rich && !stay_visual {
                                            self.editor_mode = EditorMode::Split;
                                        }
                                        page.updated = Some(model::now_stamp());
                                        page_edited = true;
                                    }

                                    // Strip invisible variation selectors that cause tofu boxes in TextEdit
                                    if body_ref.contains('\u{FE0F}') || body_ref.contains('\u{FE0E}') {
                                        *body_ref = emoji::strip_tofu_variation_selectors(body_ref);
                                    }

                                    let body_edit_id = Id::new(("note_body_textedit", &pid));

                                    match current_mode {
                                        EditorMode::Rich => {
                                            let prev = body_ref.clone();
                                            if body_ref.trim().is_empty() {
                                                // Blank note in Visual mode: show an inviting click-to-write prompt
                                                ui.add_space(12.0);
                                                let click_r = Frame::new()
                                                    .fill(pal.bg_input)
                                                    .stroke(Stroke::new(1.0_f32, pal.border))
                                                    .corner_radius(CornerRadius::same(10))
                                                    .inner_margin(Margin::symmetric(16, 14))
                                                    .show(ui, |ui| {
                                                        ui.set_width(ui.available_width());
                                                        ui.label(
                                                            RichText::new(t(
                                                                lang,
                                                                "✎ Klik di sini untuk mulai menulis (atau pilih Split / </> Kode di kanan atas)...",
                                                                "✎ Click here to start writing (or choose Split / </> Code above)...",
                                                            ))
                                                            .size(13.5)
                                                            .color(pal.text_muted),
                                                        );
                                                    });
                                                if click_r.response.interact(Sense::click()).clicked() {
                                                    self.editor_mode = EditorMode::Split;
                                                    self.pending_cursor_pos = Some(0);
                                                }
                                            } else {
                                                if richtext::render_rich_document(
                                                    ui,
                                                    pal,
                                                    &mut self.emoji_cache,
                                                    &mut self.media_cache,
                                                    body_ref,
                                                    is_html_page,
                                                    &mut self.new_checklist_item,
                                                ) {
                                                    undo_hist.record(&prev, body_ref, true);
                                                    page.updated = Some(model::now_stamp());
                                                    page_edited = true;
                                                }
                                                ui.add_space(18.0);
                                                ui.horizontal(|ui| {
                                                    if ui
                                                        .add(
                                                            egui::Button::new(
                                                                RichText::new(t(
                                                                    lang,
                                                                    "✎ Edit Visual (Split)",
                                                                    "✎ Edit Visual (Split)",
                                                                ))
                                                                .size(12.0)
                                                                .color(pal.accent),
                                                            )
                                                            .fill(pal.accent_soft)
                                                            .stroke(Stroke::new(
                                                                1.0_f32,
                                                                pal.accent.linear_multiply(0.45),
                                                            ))
                                                            .corner_radius(CornerRadius::same(8)),
                                                        )
                                                        .clicked()
                                                    {
                                                        let end_pos = body_ref.chars().count();
                                                        self.editor_mode = EditorMode::Split;
                                                        self.pending_cursor_pos = Some(end_pos);
                                                    }
                                                    if ui
                                                        .add(
                                                            egui::Button::new(
                                                                RichText::new(t(
                                                                    lang,
                                                                    "</> Lihat Kode / HTML",
                                                                    "</> View Code / HTML",
                                                                ))
                                                                .size(12.0)
                                                                .color(pal.text_secondary),
                                                            )
                                                            .fill(pal.bg_card)
                                                            .stroke(Stroke::new(1.0_f32, pal.border))
                                                            .corner_radius(CornerRadius::same(8)),
                                                        )
                                                        .clicked()
                                                    {
                                                        self.editor_mode = EditorMode::Editor;
                                                    }
                                                });
                                            }
                                        }
                                        EditorMode::Split => {
                                            // Side-by-side Rich Editor + Live Inline Preview (images, emojis, HTML, checklists!)
                                            let half_w = ((ui.available_width() - 24.0) * 0.5).max(200.0);
                                            ui.columns(2, |cols| {
                                                cols[0].set_width(half_w);
                                                let prev = body_ref.clone();
                                                // Intercept Ctrl+A BEFORE TextEdit::show() so it reliably selects all text
                                                let body_has_focus = cols[0].ctx().memory(|m| m.has_focus(body_edit_id));
                                                if (body_has_focus
                                                    || (self.modal.is_none()
                                                        && !self.command_palette.open
                                                        && !cols[0].ctx().wants_keyboard_input()))
                                                    && cols[0].ctx().input_mut(|i| {
                                                        i.consume_key(Modifiers::COMMAND, Key::A)
                                                    })
                                                {
                                                    let len = body_ref.chars().count();
                                                    self.pending_cursor_range = Some((0, len));
                                                    self.editor_cursor = Some((0, len));
                                                    cols[0].ctx().request_repaint();
                                                }
                                                let out = TextEdit::multiline(body_ref)
                                                    .id(body_edit_id)
                                                    .hint_text(
                                                        RichText::new(
                                                            "Tulis di sini (Ctrl+V tempel gambar, Ctrl+Z undo)...",
                                                        )
                                                        .color(pal.text_muted),
                                                    )
                                                    .font(FontId::proportional(14.0))
                                                    .frame(false)
                                                    .desired_width(f32::INFINITY)
                                                    .desired_rows(26)
                                                    .show(&mut cols[0]);
                                                // Smooth auto-scroll when drag-selecting near top/bottom edge of editor
                                                if out.response.dragged() {
                                                    if let Some(pp) = cols[0].ctx().input(|i| i.pointer.interact_pos()) {
                                                        let edge = 32.0_f32;
                                                        if pp.y < editor_scroll_clip.top() + edge {
                                                            let speed = ((editor_scroll_clip.top() + edge - pp.y) * 0.45).clamp(6.0, 26.0);
                                                            cols[0].scroll_with_delta(Vec2::new(0.0, speed));
                                                            cols[0].ctx().request_repaint();
                                                        } else if pp.y > editor_scroll_clip.bottom() - edge {
                                                            let speed = ((pp.y - (editor_scroll_clip.bottom() - edge)) * 0.45).clamp(6.0, 26.0);
                                                            cols[0].scroll_with_delta(Vec2::new(0.0, -speed));
                                                            cols[0].ctx().request_repaint();
                                                        }
                                                    }
                                                }
                                                let mut state = out.state;
                                                let mut state_changed = false;
                                                if let Some((a, b)) = self.pending_cursor_range.take() {
                                                    let c1 = egui::text::CCursor::new(a);
                                                    let c2 = egui::text::CCursor::new(b);
                                                    state.cursor.set_char_range(Some(
                                                        egui::text::CCursorRange::two(c1, c2),
                                                    ));
                                                    state_changed = true;
                                                    out.response.request_focus();
                                                    cols[0].ctx().request_repaint();
                                                } else if let Some(pos) = self.pending_cursor_pos.take() {
                                                    let c = egui::text::CCursor::new(pos);
                                                    state.cursor.set_char_range(Some(
                                                        egui::text::CCursorRange::one(c),
                                                    ));
                                                    state_changed = true;
                                                    out.response.request_focus();
                                                } else if handle_word_drag_selection(
                                                    &cols[0],
                                                    body_ref,
                                                    &out.response,
                                                    &out.galley,
                                                    out.galley_pos,
                                                    out.cursor_range,
                                                    &mut self.word_drag_anchor,
                                                    &mut state,
                                                    &mut self.editor_cursor,
                                                ) {
                                                    state_changed = true;
                                                } else if let Some(cr) = out.cursor_range {
                                                    let a = cr.primary.ccursor.index;
                                                    let b = cr.secondary.ccursor.index;
                                                    self.editor_cursor = Some((a.min(b), a.max(b)));
                                                }
                                                if out.response.changed() {
                                                    // SunEditor-style auto-continuation on Enter for numbered, bullet, & checklist lists!
                                                    if let Some(cur_pos) =
                                                        self.editor_cursor.map(|(_, b)| b)
                                                    {
                                                        if let Some(next_pos) =
                                                            apply_smart_enter_continuation(
                                                                &prev,
                                                                body_ref,
                                                                cur_pos,
                                                            )
                                                        {
                                                            let c = egui::text::CCursor::new(next_pos);
                                                            state.cursor.set_char_range(Some(
                                                                egui::text::CCursorRange::one(c),
                                                            ));
                                                            state_changed = true;
                                                            self.editor_cursor =
                                                                Some((next_pos, next_pos));
                                                        }
                                                    }
                                                    undo_hist.record(&prev, body_ref, false);
                                                    page.updated = Some(model::now_stamp());
                                                    page_edited = true;
                                                }
                                                if state_changed {
                                                    state.store(cols[0].ctx(), body_edit_id);
                                                }

                                                Frame::new()
                                                    .fill(pal.bg_list)
                                                    .stroke(Stroke::new(1.0_f32, pal.border))
                                                    .corner_radius(CornerRadius::same(10))
                                                    .inner_margin(Margin::same(14))
                                                    .show(&mut cols[1], |ui| {
                                                        ui.set_width(ui.available_width());
                                                        let prev2 = body_ref.clone();
                                                        if richtext::render_rich_document(
                                                            ui,
                                                            pal,
                                                            &mut self.emoji_cache,
                                                            &mut self.media_cache,
                                                            body_ref,
                                                            is_html_page,
                                                            &mut self.new_checklist_item,
                                                        ) {
                                                            undo_hist.record(&prev2, body_ref, true);
                                                            page.updated = Some(model::now_stamp());
                                                            page_edited = true;
                                                        }
                                                    });
                                            });
                                        }
                                        EditorMode::Editor => {
                                            // Show embedded image gallery thumbnails right in Editor mode
                                            let prev_img = body_ref.clone();
                                            if media::render_edit_image_gallery(
                                                ui,
                                                pal,
                                                &mut self.media_cache,
                                                body_ref,
                                            ) {
                                                undo_hist.record(&prev_img, body_ref, true);
                                                page.updated = Some(model::now_stamp());
                                                page_edited = true;
                                            }
                                            if !media::extract_image_lines(body_ref).is_empty() {
                                                ui.add_space(10.0);
                                            }

                                            // Show live interactive clickable checklist card right in Editor mode
                                            let has_checklists =
                                                !richtext::extract_checklists(body_ref).is_empty();
                                            if self.show_checklist_card || has_checklists {
                                                let prev_ck = body_ref.clone();
                                                let (ck_changed, ck_close) =
                                                    richtext::render_inline_checklist_card(
                                                        ui,
                                                        pal,
                                                        &mut self.emoji_cache,
                                                        body_ref,
                                                        &mut self.new_checklist_item,
                                                        &mut self.focus_checklist_input,
                                                    );
                                                if ck_changed {
                                                    undo_hist.record(&prev_ck, body_ref, true);
                                                    page.updated = Some(model::now_stamp());
                                                    page_edited = true;
                                                }
                                                if ck_close {
                                                    self.show_checklist_card = false;
                                                    self.new_checklist_item.clear();
                                                }
                                                ui.add_space(12.0);
                                            }

                                            let prev_ed = body_ref.clone();
                                            // Intercept Ctrl+A BEFORE TextEdit::show() so it reliably selects all text
                                            let body_has_focus = ui.ctx().memory(|m| m.has_focus(body_edit_id));
                                            if (body_has_focus
                                                || (self.modal.is_none()
                                                    && !self.command_palette.open
                                                    && !ui.ctx().wants_keyboard_input()))
                                                && ui.ctx().input_mut(|i| {
                                                    i.consume_key(Modifiers::COMMAND, Key::A)
                                                })
                                            {
                                                let len = body_ref.chars().count();
                                                self.pending_cursor_range = Some((0, len));
                                                self.editor_cursor = Some((0, len));
                                                ui.ctx().request_repaint();
                                            }
                                            let out = TextEdit::multiline(body_ref)
                                                .id(body_edit_id)
                                                .hint_text(
                                                    RichText::new(t(
                                                        lang,
                                                        "Mulai menulis catatan Anda di sini... (Ctrl+V tempel gambar, Ctrl+Z undo)",
                                                        "Start writing your note here... (Ctrl+V paste image, Ctrl+Z undo)",
                                                    ))
                                                    .color(pal.text_muted),
                                                )
                                                .font(FontId::proportional(14.5))
                                                .frame(false)
                                                .desired_width(f32::INFINITY)
                                                .desired_rows(22)
                                                .show(ui);
                                            // Smooth auto-scroll when drag-selecting near top/bottom edge of editor
                                            if out.response.dragged() {
                                                if let Some(pp) = ui.ctx().input(|i| i.pointer.interact_pos()) {
                                                    let edge = 32.0_f32;
                                                    if pp.y < editor_scroll_clip.top() + edge {
                                                        let speed = ((editor_scroll_clip.top() + edge - pp.y) * 0.45).clamp(6.0, 26.0);
                                                        ui.scroll_with_delta(Vec2::new(0.0, speed));
                                                        ui.ctx().request_repaint();
                                                    } else if pp.y > editor_scroll_clip.bottom() - edge {
                                                        let speed = ((pp.y - (editor_scroll_clip.bottom() - edge)) * 0.45).clamp(6.0, 26.0);
                                                        ui.scroll_with_delta(Vec2::new(0.0, -speed));
                                                        ui.ctx().request_repaint();
                                                    }
                                                }
                                            }
                                            let mut state = out.state;
                                            let mut state_changed = false;
                                            if let Some((a, b)) = self.pending_cursor_range.take() {
                                                let c1 = egui::text::CCursor::new(a);
                                                let c2 = egui::text::CCursor::new(b);
                                                state.cursor.set_char_range(Some(
                                                    egui::text::CCursorRange::two(c1, c2),
                                                ));
                                                state_changed = true;
                                                out.response.request_focus();
                                                ui.ctx().request_repaint();
                                            } else if let Some(pos) = self.pending_cursor_pos.take() {
                                                let c = egui::text::CCursor::new(pos);
                                                state.cursor.set_char_range(Some(
                                                    egui::text::CCursorRange::one(c),
                                                ));
                                                state_changed = true;
                                                out.response.request_focus();
                                            } else if handle_word_drag_selection(
                                                ui,
                                                body_ref,
                                                &out.response,
                                                &out.galley,
                                                out.galley_pos,
                                                out.cursor_range,
                                                &mut self.word_drag_anchor,
                                                &mut state,
                                                &mut self.editor_cursor,
                                            ) {
                                                state_changed = true;
                                            } else if let Some(cr) = out.cursor_range {
                                                let a = cr.primary.ccursor.index;
                                                let b = cr.secondary.ccursor.index;
                                                self.editor_cursor = Some((a.min(b), a.max(b)));
                                            }
                                            if out.response.changed() {
                                                // SunEditor-style auto-continuation on Enter for numbered, bullet, & checklist lists!
                                                if let Some(cur_pos) =
                                                    self.editor_cursor.map(|(_, b)| b)
                                                {
                                                    if let Some(next_pos) =
                                                        apply_smart_enter_continuation(
                                                            &prev_ed,
                                                            body_ref,
                                                            cur_pos,
                                                        )
                                                    {
                                                        let c = egui::text::CCursor::new(next_pos);
                                                        state.cursor.set_char_range(Some(
                                                            egui::text::CCursorRange::one(c),
                                                        ));
                                                        state_changed = true;
                                                        self.editor_cursor =
                                                            Some((next_pos, next_pos));
                                                    }
                                                }
                                                undo_hist.record(&prev_ed, body_ref, false);
                                                page.updated = Some(model::now_stamp());
                                                page_edited = true;
                                            }
                                            if state_changed {
                                                state.store(ui.ctx(), body_edit_id);
                                            }
                                        }
                                    }
                                }
                            });
                        // Render Wiki-Links & Backlinks strip if the active page has [[...]] links or backlinks
                        if let Some(p) = self.current_page() {
                            if !p.locked || self.unlocked_pws.contains_key(&p.id) {
                                let wl_pid = p.id.clone();
                                let wl_title = p.title.clone();
                                let wl_body = if p.locked {
                                    p.plain.clone().unwrap_or_default()
                                } else {
                                    p.body.clone()
                                };
                                if let Some(act) = productivity::render_wikilinks_bar(
                                    ui,
                                    pal,
                                    lang,
                                    &self.store,
                                    &wl_pid,
                                    &wl_title,
                                    &wl_body,
                                ) {
                                    wikilink_action = Some(act);
                                }
                            }
                        }
                    });
            });

        if let Some((from_sid, pid, to_bid, to_sid)) = menu_move_page_ed {
            if let Some((bname, sname)) =
                self.store.move_page_to_section(&from_sid, &pid, &to_bid, &to_sid)
            {
                self.selected_book = Some(to_bid);
                self.selected_section = Some(to_sid);
                self.select_page(Some(pid));
                self.dirty = true;
                self.save_now();
                self.show_toast(
                    match lang {
                        Lang::Id => format!("Catatan dipindahkan ke '{bname}' › '{sname}'"),
                        Lang::En => format!("Note moved to '{bname}' › '{sname}'"),
                    },
                    false,
                );
            }
        }
        if trigger_archive_active {
            if let (Some(sid), Some(pid)) =
                (self.selected_section.clone(), self.selected_page.clone())
            {
                let mut archived_ok = false;
                let mut next_pid = None;
                for b in &mut self.store.books {
                    if let Some(s) = b.sections.iter_mut().find(|s| s.id == sid) {
                        if let Some(p) = s.pages.iter_mut().find(|p| p.id == pid) {
                            p.archived = true;
                            archived_ok = true;
                            next_pid = s
                                .pages
                                .iter()
                                .find(|pg| !pg.archived)
                                .map(|pg| pg.id.clone());
                            break;
                        }
                    }
                }
                if archived_ok {
                    self.select_page(next_pid);
                    self.dirty = true;
                    self.save_now();
                    self.show_toast(
                        t(
                            lang,
                            "Catatan diarsipkan. Buka 'Arsip Catatan' untuk memulihkan.",
                            "Note archived. Open 'Archived Notes' to restore anytime.",
                        ),
                        false,
                    );
                }
            }
        }
        if trigger_undo {
            self.perform_undo();
        }
        if trigger_redo {
            self.perform_redo();
        }
        if dismiss_reminder_banner {
            self.fired_reminder_banner = None;
        }
        if let Some((bid, sid, pid)) = jump_reminder_target {
            self.selected_book = Some(bid);
            self.selected_section = Some(sid);
            self.select_page(Some(pid));
        }
        if page_edited {
            self.dirty = true;
        }
        if do_unlock {
            self.attempt_unlock_current();
        }
        if toggle_lock {
            self.toggle_lock_current();
        }
        if trigger_change_pw {
            if let Some(p) = self.current_page() {
                self.open_modal(Modal::ChangePassword {
                    page_id: p.id.clone(),
                    pw1: String::new(),
                    pw2: String::new(),
                    show_pw: false,
                    error: None,
                });
            }
        }
        if trigger_remove_lock {
            if let Some(p) = self.current_page() {
                self.open_modal(Modal::ConfirmDelete {
                    title: "Hapus Proteksi Kata Sandi".into(),
                    message: format!(
                        "Halaman '{}' akan disimpan kembali tanpa enkripsi. Lanjutkan?",
                        p.title
                    ),
                    target: DeleteTarget::RemoveLock(p.id.clone()),
                });
            }
        }
        if trigger_new_page {
            self.show_home = false;
            self.show_board = false;
            self.add_new_page();
        }
        if trigger_insert_img {
            self.trigger_insert_image(ctx);
        }
        if trigger_open_reminder {
            self.open_reminder_modal();
        }
        if trigger_send_note_to_board {
            if let (Some(bid), Some(sid)) =
                (self.selected_book.clone(), self.selected_section.clone())
            {
                if let Some(page_clone) = self.current_page().cloned() {
                    board::convert_note_to_task(&mut self.store, &bid, &sid, &page_clone);
                    self.dirty = true;
                    self.save_now();
                    self.show_toast(
                        t(
                            lang,
                            "Catatan berhasil dikonversi menjadi tugas di Kanban Board.",
                            "Note converted into a task on the Kanban Board.",
                        ),
                        false,
                    );
                }
            }
        }
        if trigger_send_checklists_to_board {
            if let (Some(bid), Some(sid)) =
                (self.selected_book.clone(), self.selected_section.clone())
            {
                if let Some(page_clone) = self.current_page().cloned() {
                    let body = page_clone.plain.as_deref().unwrap_or(&page_clone.body);
                    let added = board::convert_note_checklists_to_tasks(
                        &mut self.store,
                        &bid,
                        &sid,
                        &page_clone.id,
                        &page_clone.title,
                        body,
                    );
                    if added > 0 {
                        self.dirty = true;
                        self.save_now();
                        self.show_toast(
                            match lang {
                                Lang::Id => {
                                    format!("{added} item checklist dikirim ke Kanban Board.")
                                }
                                Lang::En => {
                                    format!("{added} checklist items sent to Kanban Board.")
                                }
                            },
                            false,
                        );
                    } else {
                        self.show_toast(
                            t(
                                lang,
                                "Semua checklist catatan ini sudah ada di Board.",
                                "All checklists from this note are already on the Board.",
                            ),
                            false,
                        );
                    }
                }
            }
        }
        if trigger_open_board_view {
            self.show_board = true;
            self.show_home = false;
            self.board_ui.filter_book_id = self.selected_book.clone();
        }
        if trigger_open_history {
            self.open_modal(Modal::VersionHistory);
        }
        if let Some(wla) = wikilink_action {
            match wla {
                productivity::WikiLinkAction::OpenNote(nr) => {
                    self.selected_book = Some(nr.book_id);
                    self.selected_section = Some(nr.section_id);
                    self.select_page(Some(nr.page_id));
                }
                productivity::WikiLinkAction::CreateLinkedNote(title) => {
                    self.create_linked_note(title);
                }
            }
        }
        if trigger_open_claude {
            self.open_modal(Modal::ClaudeFormat {
                selected_prompt_idx: 0,
                show_api_key: false,
                generating: false,
                generated_output: None,
                generated_prompt_name: String::new(),
                error: None,
            });
        }
        if trigger_stt_click {
            if self.stt_live.is_some() {
                self.stop_stt_live();
            } else if !self.stt_transcribing {
                let backend = stt::detect_backend(self.stt_model);
                self.open_modal(Modal::SpeechToText {
                    backend,
                    installing: false,
                    status: None,
                });
            }
        }
        if let Some(pid) = tab_activate {
            self.open_page_tab(pid);
        }
        if let Some(pid) = tab_close_one {
            self.close_tab_by_id(&pid);
        }
        if let Some(keep_pid) = tab_close_others_keep {
            tab_close_others(&mut self.open_tabs, &keep_pid);
            if self.selected_page.as_deref() != Some(keep_pid.as_str()) {
                self.open_page_tab(keep_pid);
            }
        }
        if let Some(pivot_pid) = tab_close_right_of {
            if let Some(next_pid) = tab_close_to_right(
                &mut self.open_tabs,
                &pivot_pid,
                self.selected_page.as_deref(),
            ) {
                self.open_page_tab(next_pid);
            }
        }
        if tab_close_all_flag {
            tab_close_all(&mut self.open_tabs);
            self.select_page(None);
        }
    }

    fn render_modal(&mut self, ctx: &egui::Context, pal: &Palette) {
        if self.modal.is_none() {
            return;
        }
        let lang = self.store.lang;

        // Dim backdrop behind modal
        let screen = ctx.screen_rect();
        egui::Area::new(Id::new("modal_backdrop"))
            .fixed_pos(screen.min)
            .order(egui::Order::Middle)
            .show(ctx, |ui| {
                let resp = ui.allocate_rect(screen, Sense::click());
                ui.painter().rect_filled(
                    screen,
                    CornerRadius::ZERO,
                    Color32::from_black_alpha(if pal.dark { 160 } else { 95 }),
                );
                if resp.clicked() {
                    self.modal = None;
                }
            });

        let mut modal = match self.modal.take() {
            Some(m) => m,
            None => return,
        };
        let just_opened = std::mem::take(&mut self.modal_just_opened);
        let mut keep_open = true;
        let modal_width = match &modal {
            Modal::SmartImport { .. } => 700.0_f32,
            Modal::ClaudeFormat { .. } => 720.0_f32,
            Modal::Archive { .. } => 560.0_f32,
            Modal::Trash { .. } => 560.0_f32,
            Modal::BackupRestore { .. } => 520.0_f32,
            Modal::SpeechToText { .. } => 500.0_f32,
            Modal::GlobalGantt => 920.0_f32,
            Modal::VersionHistory => 600.0_f32,
            Modal::SyncFolder { .. } => 560.0_f32,
            Modal::About => 440.0_f32,
            Modal::SetReminder { .. } => 420.0_f32,
            _ => 400.0_f32,
        }
        .min((screen.width() - 48.0).max(320.0));
        let modal_max_h = (screen.height() - 48.0).max(260.0);
        let modal_id = match &modal {
            Modal::NewBook { .. } => "modal_new_book",
            Modal::RenameBook { .. } => "modal_rename_book",
            Modal::NewSection { .. } => "modal_new_section",
            Modal::RenameSection { .. } => "modal_rename_section",
            Modal::LockPage { .. } => "modal_lock_page",
            Modal::LockBulk { .. } => "modal_lock_bulk",
            Modal::ChangePassword { .. } => "modal_change_pw",
            Modal::ConfirmDelete { .. } => "modal_confirm_delete",
            Modal::UbuntuSetup { .. } => "modal_ubuntu_setup",
            Modal::SmartImport { .. } => "modal_smart_import",
            Modal::ClaudeFormat { .. } => "modal_claude_format",
            Modal::SetReminder { .. } => "modal_set_reminder",
            Modal::Archive { .. } => "modal_archive",
            Modal::Trash { .. } => "modal_trash",
            Modal::BackupRestore { .. } => "modal_backup_restore",
            Modal::SpeechToText { .. } => "modal_speech_to_text",
            Modal::GlobalGantt => "modal_global_gantt",
            Modal::VersionHistory => "modal_version_history",
            Modal::SyncFolder { .. } => "modal_sync_folder",
            Modal::About => "modal_about",
        };
        let mut trigger_scan_folder = false;
        let mut trigger_scan_files = false;
        let mut trigger_scan_ubuntu = false;
        let mut trigger_claude_gen: Option<usize> = None;
        let mut trigger_backup_now = false;
        let mut trigger_restore_now: Option<backup::RestoreMode> = None;
        let mut trigger_stt_record = false;
        let mut trigger_stt_file = false;
        let mut trigger_stt_install_now = false;

        egui::Window::new(modal_id)
            .title_bar(false)
            .resizable(false)
            .collapsible(false)
            .auto_sized()
            .max_height(modal_max_h)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .order(egui::Order::Foreground)
            .frame(
                Frame::new()
                    .fill(pal.bg_modal)
                    .stroke(Stroke::new(1.0_f32, pal.border_strong))
                    .corner_radius(CornerRadius::same(16))
                    .inner_margin(Margin::same(22))
                    .shadow(ctx.style().visuals.window_shadow),
            )
            .show(ctx, |ui| {
                ui.set_width(modal_width);

                match &mut modal {
                    Modal::NewBook { name, color } => {
                        ui.label(
                            RichText::new(t(lang, "Buku Catatan Baru", "New Notebook"))
                                .size(18.0)
                                .strong()
                                .color(pal.text_primary),
                        );
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(t(
                                lang,
                                "Kelompokkan catatan berdasarkan topik atau proyek.",
                                "Group your notes by topic or project.",
                            ))
                            .size(12.5)
                            .color(pal.text_secondary),
                        );
                        ui.add_space(16.0);

                        let enter = styled_input_field(
                            ui,
                            pal,
                            t(lang, "Nama buku", "Notebook name"),
                            t(lang, "Contoh: Kuliah, Kerja, Jurnal...", "e.g. Work, Study, Journal..."),
                            name,
                            just_opened,
                        );
                        ui.add_space(14.0);
                        color_picker_row(ui, pal, color);
                        ui.add_space(20.0);

                        let submit = modal_footer_buttons(
                            ui,
                            pal,
                            t(lang, "Buat Buku", "Create"),
                            pal.accent,
                            !name.trim().is_empty(),
                            &mut keep_open,
                        );
                        if (submit || enter) && !name.trim().is_empty() {
                            let bid = model::new_id();
                            let sid = model::new_id();
                            self.store.books.push(Book {
                                id: bid.clone(),
                                name: name.trim().to_string(),
                                color: color.clone(),
                                sections: vec![Section {
                                    id: sid.clone(),
                                    name: t(lang, "Bagian Umum", "General").into(),
                                    color: "#38BDF8".into(),
                                    icon: None,
                                    parent_id: None,
                                    is_divider: false,
                                    pages: Vec::new(),
                                }],
                            });
                            self.select_book(bid);
                            self.dirty = true;
                            self.save_now();
                            keep_open = false;
                        }
                    }

                    Modal::RenameBook {
                        book_id,
                        name,
                        color,
                    } => {
                        ui.label(
                            RichText::new(t(lang, "Ubah Buku Catatan", "Edit Notebook"))
                                .size(18.0)
                                .strong()
                                .color(pal.text_primary),
                        );
                        ui.add_space(14.0);
                        let enter = styled_input_field(
                            ui,
                            pal,
                            t(lang, "Nama buku", "Notebook name"),
                            "",
                            name,
                            just_opened,
                        );
                        ui.add_space(14.0);
                        color_picker_row(ui, pal, color);
                        ui.add_space(20.0);

                        let submit = modal_footer_buttons(
                            ui,
                            pal,
                            t(lang, "Simpan", "Save"),
                            pal.accent,
                            !name.trim().is_empty(),
                            &mut keep_open,
                        );
                        if (submit || enter) && !name.trim().is_empty() {
                            if let Some(b) = self.store.books.iter_mut().find(|b| b.id == *book_id)
                            {
                                b.name = name.trim().to_string();
                                b.color = color.clone();
                                self.dirty = true;
                                self.save_now();
                            }
                            keep_open = false;
                        }
                    }

                    Modal::NewSection {
                        book_id,
                        parent_id,
                        parent_name,
                        is_divider,
                        name,
                        color,
                        icon,
                    } => {
                        let (title_txt, desc_txt, field_lbl, hint_txt, btn_txt) = if *is_divider {
                            (
                                t(lang, "Pembatas Sub-Bab Baru", "New Section Divider"),
                                t(
                                    lang,
                                    "Buat garis pemisah & label judul untuk mengelompokkan bagian.",
                                    "Create a chapter divider header to organize sections.",
                                ),
                                t(lang, "Judul pembatas", "Divider title"),
                                t(lang, "Contoh: BAB 2 — ARSIP, PROYEK...", "e.g. ARCHIVE, PROJECTS..."),
                                t(lang, "Buat Pembatas", "Add Divider"),
                            )
                        } else if let Some(pname) = parent_name.as_deref() {
                            let _ = pname;
                            (
                                t(lang, "Sub-Bagian Baru (Sub-Bab)", "New Sub-Section"),
                                t(
                                    lang,
                                    "Sub-bagian akan muncul menjorok di bawah bagian induknya.",
                                    "Sub-sections appear indented beneath their parent section.",
                                ),
                                t(lang, "Nama sub-bagian", "Sub-section name"),
                                t(lang, "Contoh: Bab 1.1, Catatan Harian...", "e.g. Chapter 1.1, Daily..."),
                                t(lang, "Buat Sub-Bagian", "Create Sub-Section"),
                            )
                        } else {
                            (
                                t(lang, "Bagian Baru", "New Section"),
                                t(
                                    lang,
                                    "Tambahkan tab bagian berwarna ke buku catatan aktif.",
                                    "Add a colored section tab to the active notebook.",
                                ),
                                t(lang, "Nama bagian", "Section name"),
                                t(lang, "Contoh: Catatan Rapat, Riset...", "e.g. Meeting Notes, Research..."),
                                t(lang, "Buat Bagian", "Create Section"),
                            )
                        };

                        ui.label(
                            RichText::new(title_txt)
                                .size(18.0)
                                .strong()
                                .color(pal.text_primary),
                        );
                        ui.add_space(4.0);
                        if let Some(pname) = parent_name.as_deref() {
                            ui.label(
                                RichText::new(format!(
                                    "{}: {}",
                                    t(lang, "Di bawah bagian", "Inside section"),
                                    pname
                                ))
                                .size(12.5)
                                .strong()
                                .color(pal.accent),
                            );
                        } else {
                            ui.label(
                                RichText::new(desc_txt)
                                    .size(12.5)
                                    .color(pal.text_secondary),
                            );
                        }
                        ui.add_space(14.0);

                        let enter = styled_input_field(
                            ui,
                            pal,
                            field_lbl,
                            hint_txt,
                            name,
                            just_opened,
                        );
                        ui.add_space(12.0);
                        color_picker_row(ui, pal, color);
                        if !*is_divider {
                            ui.add_space(12.0);
                            icon_picker_row(ui, pal, lang, parse_hex(color), icon);
                        }
                        ui.add_space(18.0);

                        let submit = modal_footer_buttons(
                            ui,
                            pal,
                            btn_txt,
                            pal.accent,
                            !name.trim().is_empty(),
                            &mut keep_open,
                        );
                        if (submit || enter) && !name.trim().is_empty() {
                            let sid = model::new_id();
                            let is_div = *is_divider;
                            let pid_parent = parent_id.clone();
                            let icon_opt = if is_div || icon == "auto" {
                                None
                            } else {
                                Some(icon.clone())
                            };
                            if let Some(b) = self.store.books.iter_mut().find(|b| b.id == *book_id)
                            {
                                b.sections.push(Section {
                                    id: sid.clone(),
                                    name: name.trim().to_string(),
                                    color: color.clone(),
                                    icon: icon_opt,
                                    parent_id: pid_parent.clone(),
                                    is_divider: is_div,
                                    pages: Vec::new(),
                                });
                                if let Some(p_id) = pid_parent {
                                    self.collapsed_sections.remove(&p_id);
                                }
                                if !is_div {
                                    self.selected_section = Some(sid);
                                    self.select_page(None);
                                }
                                self.dirty = true;
                                self.save_now();
                            }
                            keep_open = false;
                        }
                    }

                    Modal::RenameSection {
                        book_id,
                        section_id,
                        name,
                        color,
                        icon,
                    } => {
                        let is_div = self
                            .store
                            .books
                            .iter()
                            .find(|b| b.id == *book_id)
                            .and_then(|b| b.sections.iter().find(|s| s.id == *section_id))
                            .map(|s| s.is_divider)
                            .unwrap_or(false);
                        ui.label(
                            RichText::new(t(
                                lang,
                                "Ubah Bagian, Ikon & Warna",
                                "Edit Section, Icon & Color",
                            ))
                            .size(18.0)
                            .strong()
                            .color(pal.text_primary),
                        );
                        ui.add_space(14.0);
                        let enter = styled_input_field(
                            ui,
                            pal,
                            t(lang, "Nama bagian", "Section name"),
                            "",
                            name,
                            just_opened,
                        );
                        ui.add_space(12.0);
                        color_picker_row(ui, pal, color);
                        if !is_div {
                            ui.add_space(12.0);
                            icon_picker_row(ui, pal, lang, parse_hex(color), icon);
                        }
                        ui.add_space(18.0);

                        let submit = modal_footer_buttons(
                            ui,
                            pal,
                            t(lang, "Simpan", "Save"),
                            pal.accent,
                            !name.trim().is_empty(),
                            &mut keep_open,
                        );
                        if (submit || enter) && !name.trim().is_empty() {
                            if let Some(b) = self.store.books.iter_mut().find(|b| b.id == *book_id)
                            {
                                if let Some(s) =
                                    b.sections.iter_mut().find(|s| s.id == *section_id)
                                {
                                    s.name = name.trim().to_string();
                                    s.color = color.clone();
                                    s.icon = if is_div || icon == "auto" {
                                        None
                                    } else {
                                        Some(icon.clone())
                                    };
                                    self.dirty = true;
                                    self.save_now();
                                }
                            }
                            keep_open = false;
                        }
                    }

                    Modal::LockPage {
                        page_id,
                        pw1,
                        pw2,
                        show_pw,
                        error,
                    } => {
                        ui.label(
                            RichText::new("Kunci Halaman dengan Kata Sandi")
                                .size(18.0)
                                .strong()
                                .color(pal.text_primary),
                        );
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(
                                "Isi halaman dienkripsi dengan AES-256-GCM. Jangan sampai lupa kata sandi Anda.",
                            )
                            .size(12.5)
                            .color(pal.text_secondary),
                        );
                        ui.add_space(16.0);

                        styled_password_field(
                            ui,
                            pal,
                            "Kata sandi baru",
                            pw1,
                            *show_pw,
                            just_opened,
                        );
                        ui.add_space(10.0);
                        let enter = styled_password_field(
                            ui,
                            pal,
                            "Ulangi kata sandi",
                            pw2,
                            *show_pw,
                            false,
                        );
                        ui.add_space(8.0);
                        ui.checkbox(show_pw, "Tampilkan kata sandi");

                        if let Some(err) = error.as_deref() {
                            ui.add_space(6.0);
                            ui.label(RichText::new(err).size(12.5).color(pal.danger));
                        }

                        ui.add_space(18.0);
                        let submit = modal_footer_buttons(
                            ui,
                            pal,
                            "Kunci & Enkripsi",
                            pal.emerald,
                            !pw1.is_empty() && !pw2.is_empty(),
                            &mut keep_open,
                        );
                        if submit || enter {
                            if pw1.len() < 3 {
                                *error = Some("Gunakan kata sandi minimal 3 karakter.".into());
                            } else if pw1 != pw2 {
                                *error = Some("Konfirmasi kata sandi tidak sama.".into());
                            } else {
                                let pid_c = page_id.clone();
                                let pw_c = pw1.clone();
                                let mut locked_ok = false;
                                'outer: for b in &mut self.store.books {
                                    for s in &mut b.sections {
                                        if let Some(p) =
                                            s.pages.iter_mut().find(|p| p.id == pid_c)
                                        {
                                            match crypto::encrypt_text(&p.body, &pw_c) {
                                                Ok((salt, cipher)) => {
                                                    p.salt = Some(salt);
                                                    p.body = cipher;
                                                    p.locked = true;
                                                    p.plain = None;
                                                    locked_ok = true;
                                                }
                                                Err(e) => *error = Some(e),
                                            }
                                            break 'outer;
                                        }
                                    }
                                }
                                if locked_ok {
                                    self.unlocked_pws.remove(&pid_c);
                                    self.dirty = true;
                                    self.save_now();
                                    self.show_toast("Halaman berhasil dikunci dan dienkripsi.", false);
                                    keep_open = false;
                                }
                            }
                        }
                    }

                    Modal::LockBulk {
                        target,
                        pw1,
                        pw2,
                        show_pw,
                        error,
                    } => {
                        let what = match target {
                            LockBulkTarget::Book(_) => {
                                t(lang, "Kunci Seluruh Buku", "Lock Entire Notebook")
                            }
                            LockBulkTarget::Section { .. } => {
                                t(lang, "Kunci Seluruh Bagian", "Lock Entire Section")
                            }
                        };
                        ui.label(
                            RichText::new(what)
                                .size(18.0)
                                .strong()
                                .color(pal.text_primary),
                        );
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(t(
                                lang,
                                "Setiap halaman yang belum terkunci akan dienkripsi dengan kata sandi yang sama (AES-256-GCM). Halaman yang sudah terkunci dilewati.",
                                "Every not-yet-locked page gets encrypted with this same password (AES-256-GCM). Already-locked pages are skipped.",
                            ))
                            .size(12.5)
                            .color(pal.text_secondary),
                        );
                        ui.add_space(16.0);

                        // Poll background bulk-encryption job if running
                        let mut bulk_finished: Option<Vec<(String, String, String)>> = None;
                        if let Some(job) = &self.lock_bulk_job {
                            if let Ok(results) = job.rx.try_recv() {
                                bulk_finished = Some(results);
                            } else {
                                ctx.request_repaint_after(Duration::from_millis(50));
                            }
                        }
                        if let Some(results) = bulk_finished {
                            self.lock_bulk_job = None;
                            let mut locked_count = 0usize;
                            for (pid, salt, cipher) in results {
                                for b in &mut self.store.books {
                                    for s in &mut b.sections {
                                        if let Some(p) = s.pages.iter_mut().find(|p| p.id == pid) {
                                            p.salt = Some(salt.clone());
                                            p.body = cipher.clone();
                                            p.locked = true;
                                            p.plain = None;
                                            self.unlocked_pws.remove(&pid);
                                            locked_count += 1;
                                        }
                                    }
                                }
                            }
                            if locked_count > 0 {
                                self.dirty = true;
                                self.save_now();
                                self.show_toast(
                                    match lang {
                                        Lang::Id => format!("{locked_count} halaman berhasil dikunci."),
                                        Lang::En => format!("{locked_count} page(s) locked."),
                                    },
                                    false,
                                );
                            }
                            keep_open = false;
                        }

                        if let Some(job) = &self.lock_bulk_job {
                            let done = job.done.load(Ordering::Relaxed);
                            let total = job.total.max(1);
                            let frac = (done as f32 / total as f32).clamp(0.0, 1.0);
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label(
                                    RichText::new(match lang {
                                        Lang::Id => format!(
                                            "Mengenkripsi halaman {done} / {total} ({:.0}%)...",
                                            frac * 100.0
                                        ),
                                        Lang::En => format!(
                                            "Encrypting page {done} / {total} ({:.0}%)...",
                                            frac * 100.0
                                        ),
                                    })
                                    .size(12.5)
                                    .strong()
                                    .color(pal.accent),
                                );
                            });
                            ui.add_space(8.0);
                            ui.add(
                                egui::ProgressBar::new(frac)
                                    .desired_width(ui.available_width())
                                    .desired_height(10.0)
                                    .animate(true),
                            );
                            ui.add_space(12.0);
                            ui.label(
                                RichText::new(t(
                                    lang,
                                    "Mohon tunggu, enkripsi PBKDF2 + AES-256-GCM sedang berjalan di latar belakang...",
                                    "Please wait, PBKDF2 + AES-256-GCM encryption is running in the background...",
                                ))
                                .size(11.2)
                                .color(pal.text_secondary),
                            );
                        } else {
                            styled_password_field(
                                ui,
                                pal,
                                t(lang, "Kata sandi baru", "New password"),
                                pw1,
                                *show_pw,
                                just_opened,
                            );
                            ui.add_space(10.0);
                            let enter = styled_password_field(
                                ui,
                                pal,
                                t(lang, "Ulangi kata sandi", "Repeat password"),
                                pw2,
                                *show_pw,
                                false,
                            );
                            ui.add_space(8.0);
                            ui.checkbox(show_pw, t(lang, "Tampilkan kata sandi", "Show password"));

                            if let Some(err) = error.as_deref() {
                                ui.add_space(6.0);
                                ui.label(RichText::new(err).size(12.5).color(pal.danger));
                            }

                            ui.add_space(18.0);
                            let submit = modal_footer_buttons(
                                ui,
                                pal,
                                t(lang, "Kunci & Enkripsi", "Lock & Encrypt"),
                                pal.emerald,
                                !pw1.is_empty() && !pw2.is_empty(),
                                &mut keep_open,
                            );
                            if submit || enter {
                                if pw1.len() < 3 {
                                    *error = Some(
                                        t(
                                            lang,
                                            "Gunakan kata sandi minimal 3 karakter.",
                                            "Use a password of at least 3 characters.",
                                        )
                                        .into(),
                                    );
                                } else if pw1 != pw2 {
                                    *error = Some(
                                        t(
                                            lang,
                                            "Konfirmasi kata sandi tidak sama.",
                                            "Password confirmation doesn't match.",
                                        )
                                        .into(),
                                    );
                                } else {
                                    let items: Vec<(String, String)> = match target {
                                        LockBulkTarget::Book(bid) => self
                                            .store
                                            .books
                                            .iter()
                                            .filter(|b| b.id == *bid)
                                            .flat_map(|b| b.sections.iter())
                                            .flat_map(|s| s.pages.iter())
                                            .filter(|p| !p.locked)
                                            .map(|p| (p.id.clone(), p.body.clone()))
                                            .collect(),
                                        LockBulkTarget::Section {
                                            book_id,
                                            section_id,
                                        } => self
                                            .store
                                            .books
                                            .iter()
                                            .filter(|b| b.id == *book_id)
                                            .flat_map(|b| b.sections.iter())
                                            .filter(|s| s.id == *section_id)
                                            .flat_map(|s| s.pages.iter())
                                            .filter(|p| !p.locked)
                                            .map(|p| (p.id.clone(), p.body.clone()))
                                            .collect(),
                                    };
                                    if items.is_empty() {
                                        *error = Some(
                                            t(
                                                lang,
                                                "Tidak ada halaman yang perlu dikunci di sini.",
                                                "There are no pages here left to lock.",
                                            )
                                            .into(),
                                        );
                                    } else {
                                        let pw_c = pw1.clone();
                                        let total = items.len();
                                        let done = Arc::new(AtomicUsize::new(0));
                                        let done_bg = Arc::clone(&done);
                                        let (tx, rx) = mpsc::channel();
                                        std::thread::spawn(move || {
                                            let mut out = Vec::with_capacity(items.len());
                                            for (pid, body) in items {
                                                if let Ok((salt, cipher)) =
                                                    crypto::encrypt_text(&body, &pw_c)
                                                {
                                                    out.push((pid, salt, cipher));
                                                }
                                                done_bg.fetch_add(1, Ordering::Relaxed);
                                            }
                                            let _ = tx.send(out);
                                        });
                                        self.lock_bulk_job = Some(LockBulkJob { done, total, rx });
                                        *error = None;
                                        ctx.request_repaint();
                                    }
                                }
                            }
                        }
                    }

                    Modal::ChangePassword {
                        page_id,
                        pw1,
                        pw2,
                        show_pw,
                        error,
                    } => {
                        ui.label(
                            RichText::new("Ganti Kata Sandi Halaman")
                                .size(18.0)
                                .strong()
                                .color(pal.text_primary),
                        );
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(
                                "Masukkan kata sandi baru untuk mengenkripsi ulang halaman ini.",
                            )
                            .size(12.5)
                            .color(pal.text_secondary),
                        );
                        ui.add_space(16.0);

                        styled_password_field(
                            ui,
                            pal,
                            "Kata sandi baru",
                            pw1,
                            *show_pw,
                            just_opened,
                        );
                        ui.add_space(10.0);
                        let enter = styled_password_field(
                            ui,
                            pal,
                            "Ulangi kata sandi baru",
                            pw2,
                            *show_pw,
                            false,
                        );
                        ui.add_space(8.0);
                        ui.checkbox(show_pw, "Tampilkan kata sandi");

                        if let Some(err) = error.as_deref() {
                            ui.add_space(6.0);
                            ui.label(RichText::new(err).size(12.5).color(pal.danger));
                        }

                        ui.add_space(18.0);
                        let submit = modal_footer_buttons(
                            ui,
                            pal,
                            "Simpan Sandi",
                            pal.emerald,
                            !pw1.is_empty() && !pw2.is_empty(),
                            &mut keep_open,
                        );
                        if submit || enter {
                            if pw1.len() < 3 {
                                *error = Some("Gunakan kata sandi minimal 3 karakter.".into());
                            } else if pw1 != pw2 {
                                *error = Some("Konfirmasi kata sandi tidak sama.".into());
                            } else {
                                let pid_c = page_id.clone();
                                let pw_c = pw1.clone();
                                let mut re_ok = false;
                                'outer_chg: for b in &mut self.store.books {
                                    for s in &mut b.sections {
                                        if let Some(p) =
                                            s.pages.iter_mut().find(|p| p.id == pid_c)
                                        {
                                            let plain = p
                                                .plain
                                                .clone()
                                                .unwrap_or_else(|| p.body.clone());
                                            match crypto::encrypt_text(&plain, &pw_c) {
                                                Ok((salt, cipher)) => {
                                                    p.salt = Some(salt);
                                                    p.body = cipher;
                                                    p.plain = Some(plain);
                                                    p.locked = true;
                                                    re_ok = true;
                                                }
                                                Err(e) => *error = Some(e),
                                            }
                                            break 'outer_chg;
                                        }
                                    }
                                }
                                if re_ok {
                                    self.unlocked_pws.insert(pid_c, pw_c);
                                    self.dirty = true;
                                    self.save_now();
                                    self.show_toast("Kata sandi halaman berhasil diganti.", false);
                                    keep_open = false;
                                }
                            }
                        }
                    }

                    Modal::ConfirmDelete {
                        title,
                        message,
                        target,
                    } => {
                        ui.label(
                            RichText::new(title.as_str())
                                .size(18.0)
                                .strong()
                                .color(pal.text_primary),
                        );
                        ui.add_space(8.0);
                        ui.label(
                            RichText::new(message.as_str())
                                .size(13.5)
                                .color(pal.text_secondary),
                        );
                        ui.add_space(20.0);

                        let action_label = match target {
                            DeleteTarget::RemoveLock(_) => "Hapus Kunci",
                            _ => "Hapus",
                        };
                        let submit = modal_footer_buttons(
                            ui,
                            pal,
                            action_label,
                            pal.danger,
                            true,
                            &mut keep_open,
                        );
                        if submit {
                            match target {
                                DeleteTarget::Book(bid) => {
                                    self.store.trash_book(bid);
                                    if let Some(first) = self.store.books.first() {
                                        let id = first.id.clone();
                                        self.select_book(id);
                                    } else {
                                        self.selected_book = None;
                                        self.selected_section = None;
                                        self.selected_page = None;
                                    }
                                    self.dirty = true;
                                    self.save_now();
                                    self.show_toast(
                                        t(
                                            lang,
                                            "Buku dipindahkan ke Sampah (30 hari).",
                                            "Notebook moved to Trash (30 days).",
                                        ),
                                        false,
                                    );
                                }
                                DeleteTarget::Section {
                                    book_id,
                                    section_id,
                                } => {
                                    if let Some(b) =
                                        self.store.books.iter_mut().find(|b| b.id == *book_id)
                                    {
                                        // Promote any child sub-sections safely to top-level so no notes are lost
                                        for s in &mut b.sections {
                                            if s.parent_id.as_deref() == Some(section_id.as_str()) {
                                                s.parent_id = None;
                                            }
                                        }
                                    }
                                    self.store.trash_section(book_id, section_id);
                                    let bid = book_id.clone();
                                    self.select_book(bid);
                                    self.dirty = true;
                                    self.save_now();
                                    self.show_toast(
                                        t(
                                            lang,
                                            "Bagian dipindahkan ke Sampah (30 hari).",
                                            "Section moved to Trash (30 days).",
                                        ),
                                        false,
                                    );
                                }
                                DeleteTarget::Page {
                                    section_id,
                                    page_id,
                                } => {
                                    self.store.trash_page(section_id, page_id);
                                    self.unlocked_pws.remove(page_id);
                                    let sid = section_id.clone();
                                    self.select_section(sid);
                                    self.dirty = true;
                                    self.save_now();
                                    self.show_toast(
                                        t(
                                            lang,
                                            "Catatan dipindahkan ke Sampah (30 hari).",
                                            "Note moved to Trash (30 days).",
                                        ),
                                        false,
                                    );
                                }
                                DeleteTarget::PagesBulk {
                                    section_id,
                                    page_ids,
                                } => {
                                    let mut moved = 0usize;
                                    for pid in page_ids.iter() {
                                        if self.store.trash_page(section_id, pid) {
                                            self.unlocked_pws.remove(pid);
                                            moved += 1;
                                        }
                                    }
                                    self.selected_pages.clear();
                                    let sid = section_id.clone();
                                    self.select_section(sid);
                                    self.dirty = true;
                                    self.save_now();
                                    self.show_toast(
                                        match lang {
                                            Lang::Id => {
                                                format!("{moved} catatan dipindahkan ke Sampah (30 hari).")
                                            }
                                            Lang::En => {
                                                format!("{moved} note(s) moved to Trash (30 days).")
                                            }
                                        },
                                        false,
                                    );
                                }
                                DeleteTarget::RemoveLock(pid) => {
                                    'outer2: for b in &mut self.store.books {
                                        for s in &mut b.sections {
                                            if let Some(p) =
                                                s.pages.iter_mut().find(|p| p.id == *pid)
                                            {
                                                if let Some(plain) = p.plain.take() {
                                                    p.body = plain;
                                                    p.locked = false;
                                                    p.salt = None;
                                                }
                                                break 'outer2;
                                            }
                                        }
                                    }
                                    self.unlocked_pws.remove(pid);
                                    self.dirty = true;
                                    self.save_now();
                                    self.show_toast("Proteksi kata sandi dihapus.", false);
                                }
                                DeleteTarget::TrashPurge(trash_id) => {
                                    self.store.purge_trash_item(trash_id);
                                    self.dirty = true;
                                    self.save_now();
                                    self.show_toast(
                                        t(
                                            lang,
                                            "Item dihapus permanen dari Sampah.",
                                            "Item permanently deleted from Trash.",
                                        ),
                                        false,
                                    );
                                }
                            }
                            keep_open = false;
                        }
                    }

                    Modal::UbuntuSetup { status } => {
                        ui.horizontal(|ui| {
                            if let Some(tex) = &self.header_icon {
                                ui.add(
                                    egui::Image::new((tex.id(), Vec2::splat(42.0)))
                                        .corner_radius(CornerRadius::same(10)),
                                );
                            }
                            ui.vertical(|ui| {
                                ui.label(
                                    RichText::new("Integrasi Native Ubuntu")
                                        .size(18.0)
                                        .strong()
                                        .color(pal.text_primary),
                                );
                                ui.label(
                                    RichText::new("Ikon aplikasi & pintasan menu desktop GNOME")
                                        .size(12.5)
                                        .color(pal.text_secondary),
                                );
                            });
                        });
                        ui.add_space(14.0);
                        ui.label(
                            RichText::new(
                                "Memasang My Only Notes ke ~/.local/bin, mendaftarkan ikon resolusi tinggi (SVG & PNG), dan menambahkan entri ke menu aplikasi Ubuntu Anda sehingga bisa dibuka langsung dari Dock atau Activities.",
                            )
                            .size(13.0)
                            .color(pal.text_secondary),
                        );

                        if let Some(res) = status.as_ref() {
                            ui.add_space(12.0);
                            match res {
                                Ok(msg) => {
                                    Frame::new()
                                        .fill(pal.emerald_soft)
                                        .corner_radius(CornerRadius::same(8))
                                        .inner_margin(Margin::same(10))
                                        .show(ui, |ui| {
                                            ui.label(
                                                RichText::new(msg).size(12.5).color(pal.emerald),
                                            );
                                        });
                                }
                                Err(err) => {
                                    Frame::new()
                                        .fill(pal.danger_soft)
                                        .corner_radius(CornerRadius::same(8))
                                        .inner_margin(Margin::same(10))
                                        .show(ui, |ui| {
                                            ui.label(
                                                RichText::new(err).size(12.5).color(pal.danger),
                                            );
                                        });
                                }
                            }
                        }

                        ui.add_space(20.0);
                        let submit = modal_footer_buttons(
                            ui,
                            pal,
                            "Pasang Sekarang",
                            pal.accent,
                            true,
                            &mut keep_open,
                        );
                        if submit {
                            let res = ubuntu::install_desktop_integration();
                            if let Ok(msg) = &res {
                                self.show_toast(msg.clone(), false);
                            }
                            *status = Some(res);
                        }
                    }

                    Modal::SmartImport {
                        scanning,
                        plan,
                        message,
                    } => {
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.label(
                                    RichText::new("Impor & Sortir Catatan Otomatis")
                                        .size(19.0)
                                        .strong()
                                        .color(pal.text_primary),
                                );
                                ui.label(
                                    RichText::new(
                                        "Sortir otomatis berkas .txt, .md, .html, dan .note lokal ke bagian yang tepat atau sarankan buku & bagian baru.",
                                    )
                                    .size(12.5)
                                    .color(pal.text_secondary),
                                );
                            });
                        });

                        ui.add_space(10.0);

                        // 100% Offline & Zero-Leak privacy shield banner
                        Frame::new()
                            .fill(pal.emerald_soft)
                            .stroke(Stroke::new(1.0_f32, pal.emerald.linear_multiply(0.45)))
                            .corner_radius(CornerRadius::same(10))
                            .inner_margin(Margin::symmetric(12, 8))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    let (lr, _) = ui.allocate_exact_size(
                                        Vec2::splat(14.0),
                                        Sense::hover(),
                                    );
                                    draw_lock_icon(ui.painter(), lr, pal.emerald, true);
                                    ui.add_space(4.0);
                                    ui.label(
                                        RichText::new(
                                            "100% Offline & Aman — Tanpa koneksi internet, tanpa API luar. Semua analisis berjalan lokal di komputer Anda.",
                                        )
                                        .size(12.0)
                                        .strong()
                                        .color(pal.emerald),
                                    );
                                });
                            });

                        ui.add_space(12.0);

                        // Source selection buttons
                        ui.horizontal(|ui| {
                            let b1 = egui::Button::new(
                                RichText::new("Pilih Folder Catatan...")
                                    .size(12.5)
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(pal.accent)
                            .stroke(Stroke::NONE)
                            .corner_radius(CornerRadius::same(8))
                            .min_size(Vec2::new(155.0, 34.0));
                            if ui.add_enabled(!*scanning, b1).clicked() {
                                *scanning = true;
                                *message = None;
                                trigger_scan_folder = true;
                            }

                            let b2 = egui::Button::new(
                                RichText::new("Pilih Beberapa Berkas...")
                                    .size(12.5)
                                    .color(pal.text_primary),
                            )
                            .fill(pal.bg_card)
                            .stroke(Stroke::new(1.0_f32, pal.border_strong))
                            .corner_radius(CornerRadius::same(8))
                            .min_size(Vec2::new(160.0, 34.0));
                            if ui.add_enabled(!*scanning, b2).clicked() {
                                *scanning = true;
                                *message = None;
                                trigger_scan_files = true;
                            }

                            let b3 = egui::Button::new(
                                RichText::new(t(lang, "Pindai Folder Lokal", "Scan Local Folders"))
                                    .size(12.5)
                                    .color(pal.text_primary),
                            )
                            .fill(pal.bg_card)
                            .stroke(Stroke::new(1.0_f32, pal.border_strong))
                            .corner_radius(CornerRadius::same(8))
                            .min_size(Vec2::new(160.0, 34.0));
                            if ui
                                .add_enabled(!*scanning, b3)
                                .on_hover_text("Pindai otomatis ~/Notes, ~/Catatan, ~/Documents, ~/Desktop secara lokal")
                                .clicked()
                            {
                                *scanning = true;
                                *message = None;
                                trigger_scan_ubuntu = true;
                            }
                        });

                        ui.add_space(12.0);

                        if *scanning {
                            Frame::new()
                                .fill(pal.bg_input)
                                .corner_radius(CornerRadius::same(10))
                                .inner_margin(Margin::same(18))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.vertical_centered(|ui| {
                                        ui.label(
                                            RichText::new("Memindai & menganalisis catatan secara lokal...")
                                                .size(13.5)
                                                .color(pal.text_secondary),
                                        );
                                    });
                                });
                        } else if let Some(p) = plan.as_mut() {
                            let (selected_n, new_books_n, new_secs_n, sens_n) = p.summary_counts();

                            // Summary pills bar
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    RichText::new(&p.source_summary)
                                        .size(12.0)
                                        .color(pal.text_muted),
                                );
                            });
                            ui.add_space(6.0);
                            ui.horizontal_wrapped(|ui| {
                                stat_pill(
                                    ui,
                                    &format!("{selected_n} catatan dipilih"),
                                    pal.bg_card,
                                    pal.text_primary,
                                );
                                if new_books_n > 0 {
                                    stat_pill(
                                        ui,
                                        &format!("+{new_books_n} Saran Buku Baru"),
                                        pal.accent_soft,
                                        pal.accent,
                                    );
                                }
                                if new_secs_n > 0 {
                                    stat_pill(
                                        ui,
                                        &format!("+{new_secs_n} Saran Bagian Baru"),
                                        pal.bg_card_hover,
                                        parse_hex("#38BDF8"),
                                    );
                                }
                                if sens_n > 0 {
                                    stat_pill(
                                        ui,
                                        &format!("{sens_n} terdeteksi sensitif (sarankan kunci)"),
                                        pal.emerald_soft,
                                        pal.emerald,
                                    );
                                }
                            });

                            ui.add_space(10.0);

                            // Scrollable review list with inline editable target Book & Section
                            let mut any_target_edited = false;
                            let import_list_h = (screen.height() - 360.0).clamp(140.0, 300.0);
                            ScrollArea::vertical()
                                .id_salt("smart_import_scroll")
                                .max_height(import_list_h)
                                .show(ui, |ui| {
                                    for item in &mut p.items {
                                        Frame::new()
                                            .fill(pal.bg_card)
                                            .stroke(Stroke::new(1.0_f32, pal.border))
                                            .corner_radius(CornerRadius::same(10))
                                            .inner_margin(Margin::symmetric(12, 9))
                                            .show(ui, |ui| {
                                                ui.set_width(ui.available_width());
                                                ui.horizontal(|ui| {
                                                    ui.checkbox(&mut item.included, "");
                                                    ui.vertical(|ui| {
                                                        ui.horizontal_wrapped(|ui| {
                                                            ui.label(
                                                                RichText::new(&item.page.title)
                                                                    .size(13.5)
                                                                    .strong()
                                                                    .color(pal.text_primary),
                                                            )
                                                            .on_hover_text(
                                                                item.source_path.display().to_string(),
                                                            );
                                                            match item.kind {
                                                                sorter::SuggestionKind::SuggestedNewBook => {
                                                                    stat_pill(
                                                                        ui,
                                                                        "Saran Buku Baru",
                                                                        pal.accent_soft,
                                                                        pal.accent,
                                                                    );
                                                                }
                                                                sorter::SuggestionKind::SuggestedNewSection => {
                                                                    stat_pill(
                                                                        ui,
                                                                        "Saran Bagian Baru",
                                                                        pal.bg_card_hover,
                                                                        parse_hex("#38BDF8"),
                                                                    );
                                                                }
                                                                sorter::SuggestionKind::ExistingSection => {
                                                                    stat_pill(
                                                                        ui,
                                                                        "Bagian Tersedia",
                                                                        pal.bg_input,
                                                                        pal.text_secondary,
                                                                    );
                                                                }
                                                            }
                                                            if item.sensitive {
                                                                stat_pill(
                                                                    ui,
                                                                    "Sensitif",
                                                                    pal.emerald_soft,
                                                                    pal.emerald,
                                                                );
                                                            }
                                                        });
                                                        ui.label(
                                                            RichText::new(&item.reason)
                                                                .size(11.5)
                                                                .color(pal.text_muted),
                                                        );
                                                        ui.add_space(4.0);
                                                        ui.horizontal(|ui| {
                                                            ui.label(
                                                                RichText::new("Buku:")
                                                                    .size(11.5)
                                                                    .color(pal.text_secondary),
                                                            );
                                                            let b_ed = ui.add(
                                                                TextEdit::singleline(
                                                                    &mut item.target_book,
                                                                )
                                                                .desired_width(175.0),
                                                            );
                                                            if b_ed.changed() {
                                                                any_target_edited = true;
                                                            }
                                                            ui.label(
                                                                RichText::new("› Bagian:")
                                                                    .size(11.5)
                                                                    .color(pal.text_secondary),
                                                            );
                                                            let s_ed = ui.add(
                                                                TextEdit::singleline(
                                                                    &mut item.target_section,
                                                                )
                                                                .desired_width(195.0),
                                                            );
                                                            if s_ed.changed() {
                                                                any_target_edited = true;
                                                            }
                                                        });
                                                    });
                                                });
                                            });
                                        ui.add_space(6.0);
                                    }
                                });

                            if any_target_edited {
                                p.recompute_kinds(&self.store);
                            }

                            ui.add_space(16.0);
                            let btn_lbl = format!("Impor & Sortir ({selected_n})");
                            let submit = modal_footer_buttons(
                                ui,
                                pal,
                                &btn_lbl,
                                pal.accent,
                                selected_n > 0,
                                &mut keep_open,
                            );
                            if submit && selected_n > 0 {
                                let (imp, nb, ns, first_loc) =
                                    sorter::apply_sort_plan(&mut self.store, p);
                                if let Some((bid, sid, pid)) = first_loc {
                                    self.selected_book = Some(bid);
                                    self.selected_section = Some(sid);
                                    self.select_page(Some(pid));
                                }
                                self.dirty = true;
                                self.save_now();
                                let mut summary = format!("{imp} catatan berhasil diimpor & disortir");
                                if nb > 0 || ns > 0 {
                                    summary.push_str(&format!(
                                        " (+{nb} buku baru, +{ns} bagian baru)"
                                    ));
                                }
                                self.show_toast(summary, false);
                                keep_open = false;
                            }
                        } else {
                            Frame::new()
                                .fill(pal.bg_input)
                                .stroke(Stroke::new(1.0_f32, pal.border))
                                .corner_radius(CornerRadius::same(12))
                                .inner_margin(Margin::same(18))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    if let Some(msg) = message.as_deref() {
                                        ui.label(
                                            RichText::new(msg)
                                                .size(13.0)
                                                .color(pal.amber),
                                        );
                                        ui.add_space(6.0);
                                    }
                                    ui.label(
                                        RichText::new(
                                            "Pilih folder, beberapa berkas catatan, atau klik 'Pindai Folder Lokal' untuk melihat pratinjau sortir otomatis.\n\nAnda dapat meninjau dan mengubah saran Buku atau Bagian baru sebelum catatan benar-benar dimasukkan.",
                                        )
                                        .size(12.5)
                                        .color(pal.text_secondary),
                                    );
                                });
                            ui.add_space(16.0);
                            modal_footer_buttons(
                                ui,
                                pal,
                                "Impor & Sortir",
                                pal.accent,
                                false,
                                &mut keep_open,
                            );
                        }
                    }

                    Modal::ClaudeFormat {
                        selected_prompt_idx,
                        show_api_key,
                        generating,
                        generated_output,
                        generated_prompt_name,
                        error,
                    } => {
                        if self.claude_cfg.prompts.is_empty() {
                            self.claude_cfg.prompts = claude::default_master_prompts();
                        }
                        if *selected_prompt_idx >= self.claude_cfg.prompts.len() {
                            *selected_prompt_idx = 0;
                        }

                        let active_page_title = self
                            .current_page()
                            .map(|p| p.title.clone())
                            .unwrap_or_else(|| "(Tidak ada halaman dipilih)".into());

                        ui.label(
                            RichText::new("Format Catatan dengan Claude AI")
                                .size(19.0)
                                .strong()
                                .color(pal.text_primary),
                        );
                        ui.label(
                            RichText::new(format!(
                                "Halaman aktif: '{}' — pilih Master Prompt lalu tekan Generate.",
                                active_page_title
                            ))
                            .size(12.5)
                            .color(pal.text_secondary),
                        );

                        ui.add_space(8.0);

                        // Scrollable middle body capped to screen height so footer buttons ALWAYS stay visible!
                        let body_max_h = (screen.height() - 210.0).clamp(200.0, 500.0);
                        ScrollArea::vertical()
                            .id_salt("claude_modal_body_scroll")
                            .max_height(body_max_h)
                            .show(ui, |ui| {
                        // Privacy note banner
                        Frame::new()
                            .fill(pal.emerald_soft)
                            .stroke(Stroke::new(1.0_f32, pal.emerald.linear_multiply(0.4)))
                            .corner_radius(CornerRadius::same(10))
                            .inner_margin(Margin::symmetric(12, 7))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.label(
                                    RichText::new(
                                        "Opsional & Aman — Catatan hanya dikirim ke Claude saat Anda menekan tombol Generate. Kunci API & pengaturan tersimpan di folder sistem (chmod 600), tidak pernah di folder kode.",
                                    )
                                    .size(11.5)
                                    .color(pal.emerald),
                                );
                            });

                        ui.add_space(10.0);

                        // Connection mode switcher: Claude CLI Lokal vs Anthropic API Key
                        let cli_available = claude::find_claude_cli().is_some();
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("Koneksi:")
                                    .size(12.5)
                                    .strong()
                                    .color(pal.text_secondary),
                            );
                            let cli_sel = self.claude_cfg.mode == claude::ClaudeMode::ClaudeCli;
                            let cli_lbl = if cli_available {
                                "Claude CLI Lokal (Terdeteksi)"
                            } else {
                                "Claude CLI Lokal"
                            };
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(cli_lbl).size(12.0).color(if cli_sel {
                                            Color32::WHITE
                                        } else {
                                            pal.text_secondary
                                        }),
                                    )
                                    .fill(if cli_sel { pal.accent } else { pal.bg_card })
                                    .stroke(Stroke::new(1.0_f32, pal.border))
                                    .corner_radius(CornerRadius::same(7)),
                                )
                                .clicked()
                            {
                                self.claude_cfg.mode = claude::ClaudeMode::ClaudeCli;
                                let _ = self.claude_cfg.save();
                            }

                            let api_sel = self.claude_cfg.mode == claude::ClaudeMode::AnthropicApi;
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("Anthropic API Key").size(12.0).color(
                                            if api_sel {
                                                Color32::WHITE
                                            } else {
                                                pal.text_secondary
                                            },
                                        ),
                                    )
                                    .fill(if api_sel { pal.accent } else { pal.bg_card })
                                    .stroke(Stroke::new(1.0_f32, pal.border))
                                    .corner_radius(CornerRadius::same(7)),
                                )
                                .clicked()
                            {
                                self.claude_cfg.mode = claude::ClaudeMode::AnthropicApi;
                                let _ = self.claude_cfg.save();
                            }
                        });

                        if self.claude_cfg.mode == claude::ClaudeMode::AnthropicApi {
                            ui.add_space(8.0);
                            Frame::new()
                                .fill(pal.bg_input)
                                .stroke(Stroke::new(1.0_f32, pal.border))
                                .corner_radius(CornerRadius::same(10))
                                .inner_margin(Margin::symmetric(12, 8))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label(
                                            RichText::new("API Key:")
                                                .size(12.0)
                                                .color(pal.text_secondary),
                                        );
                                        if ui
                                            .add(
                                                TextEdit::singleline(&mut self.claude_cfg.api_key)
                                                    .password(!*show_api_key)
                                                    .hint_text("sk-ant-...")
                                                    .desired_width(240.0),
                                            )
                                            .changed()
                                        {
                                            let _ = self.claude_cfg.save();
                                        }
                                        ui.checkbox(show_api_key, "Lihat");
                                        ui.add_space(8.0);
                                        ui.label(
                                            RichText::new("Model:")
                                                .size(12.0)
                                                .color(pal.text_secondary),
                                        );
                                        if ui
                                            .add(
                                                TextEdit::singleline(&mut self.claude_cfg.model)
                                                    .desired_width(175.0),
                                            )
                                            .changed()
                                        {
                                            let _ = self.claude_cfg.save();
                                        }
                                    });
                                });
                        }

                        ui.add_space(10.0);

                        // Master Prompts selector bar (A, B, C + Add new)
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new("MASTER PROMPT:")
                                    .size(11.0)
                                    .strong()
                                    .color(pal.text_muted),
                            );
                            for (idx, pr) in self.claude_cfg.prompts.iter().enumerate() {
                                let is_sel = *selected_prompt_idx == idx;
                                let b = egui::Button::new(
                                    RichText::new(truncate_chars(&pr.name, 26))
                                        .size(12.0)
                                        .color(if is_sel {
                                            Color32::WHITE
                                        } else {
                                            pal.text_primary
                                        }),
                                )
                                .fill(if is_sel { pal.accent } else { pal.bg_card })
                                .stroke(Stroke::new(1.0_f32, pal.border))
                                .corner_radius(CornerRadius::same(8));
                                if ui.add(b).clicked() {
                                    *selected_prompt_idx = idx;
                                }
                            }
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("+ Prompt Baru")
                                            .size(12.0)
                                            .color(pal.emerald),
                                    )
                                    .fill(pal.emerald_soft)
                                    .stroke(Stroke::NONE)
                                    .corner_radius(CornerRadius::same(8)),
                                )
                                .clicked()
                            {
                                let n = self.claude_cfg.prompts.len() + 1;
                                self.claude_cfg.prompts.push(claude::MasterPrompt {
                                    id: model::new_id(),
                                    name: format!("Master Prompt #{n}"),
                                    instruction: "Ubah format catatan berikut menjadi rapi dalam Bahasa Indonesia sesuai struktur:\n# Judul\n## Poin Utama\n- [ ] Tindak Lanjut".into(),
                                });
                                *selected_prompt_idx = self.claude_cfg.prompts.len() - 1;
                                let _ = self.claude_cfg.save();
                            }
                        });

                        ui.add_space(8.0);

                        // Editable selected Master Prompt card (compact when result is already shown)
                        let mut delete_prompt = false;
                        let can_delete_prompt = self.claude_cfg.prompts.len() > 1;
                        let prompt_box_h = if generated_output.is_some() { 64.0 } else { 96.0 };
                        if let Some(pr) = self.claude_cfg.prompts.get_mut(*selected_prompt_idx) {
                            Frame::new()
                                .fill(pal.bg_card)
                                .stroke(Stroke::new(1.0_f32, pal.border))
                                .corner_radius(CornerRadius::same(10))
                                .inner_margin(Margin::same(10))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new("Nama:")
                                                .size(12.0)
                                                .color(pal.text_secondary),
                                        );
                                        ui.add(
                                            TextEdit::singleline(&mut pr.name)
                                                .desired_width((ui.available_width() - 90.0).max(200.0)),
                                        );
                                        if can_delete_prompt {
                                            ui.with_layout(
                                                Layout::right_to_left(Align::Center),
                                                |ui| {
                                                    if ui
                                                        .add(
                                                            egui::Button::new(
                                                                RichText::new("Hapus")
                                                                    .size(11.5)
                                                                    .color(pal.danger),
                                                            )
                                                            .fill(pal.danger_soft)
                                                            .stroke(Stroke::NONE)
                                                            .corner_radius(CornerRadius::same(6)),
                                                        )
                                                        .clicked()
                                                    {
                                                        delete_prompt = true;
                                                    }
                                                },
                                            );
                                        }
                                    });
                                    ui.add_space(5.0);
                                    ui.label(
                                        RichText::new("Instruksi Master Prompt:")
                                            .size(11.5)
                                            .color(pal.text_muted),
                                    );
                                    ScrollArea::vertical()
                                        .id_salt("claude_prompt_edit")
                                        .max_height(prompt_box_h)
                                        .show(ui, |ui| {
                                            ui.add(
                                                TextEdit::multiline(&mut pr.instruction)
                                                    .desired_width(f32::INFINITY)
                                                    .desired_rows(3),
                                            );
                                        });
                                });
                        }
                        if delete_prompt {
                            self.claude_cfg.prompts.remove(*selected_prompt_idx);
                            if *selected_prompt_idx >= self.claude_cfg.prompts.len() {
                                *selected_prompt_idx = self.claude_cfg.prompts.len().saturating_sub(1);
                            }
                            let _ = self.claude_cfg.save();
                        }

                        ui.add_space(10.0);

                        // Generate action row
                        ui.horizontal(|ui| {
                            let gen_btn = egui::Button::new(
                                RichText::new(if *generating {
                                    "Sedang memproses di Claude..."
                                } else {
                                    "Generate dengan Claude"
                                })
                                .size(13.5)
                                .strong()
                                .color(Color32::WHITE),
                            )
                            .fill(if *generating {
                                pal.border_strong
                            } else {
                                pal.accent
                            })
                            .stroke(Stroke::NONE)
                            .corner_radius(CornerRadius::same(9))
                            .min_size(Vec2::new(205.0, 34.0));
                            if ui.add_enabled(!*generating, gen_btn).clicked() {
                                *generating = true;
                                *error = None;
                                trigger_claude_gen = Some(*selected_prompt_idx);
                            }

                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("Simpan Master Prompt")
                                            .size(12.5)
                                            .color(pal.text_secondary),
                                    )
                                    .fill(pal.bg_card)
                                    .stroke(Stroke::new(1.0_f32, pal.border))
                                    .corner_radius(CornerRadius::same(8))
                                    .min_size(Vec2::new(145.0, 34.0)),
                                )
                                .clicked()
                            {
                                match self.claude_cfg.save() {
                                    Ok(()) => {
                                        self.show_toast("Master Prompt tersimpan di folder sistem.", false);
                                    }
                                    Err(e) => *error = Some(e),
                                }
                            }
                        });

                        if let Some(err) = error.as_deref() {
                            ui.add_space(8.0);
                            Frame::new()
                                .fill(pal.danger_soft)
                                .corner_radius(CornerRadius::same(8))
                                .inner_margin(Margin::same(10))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.label(RichText::new(err).size(12.5).color(pal.danger));
                                });
                        }

                        if let Some(result_text) = generated_output.as_mut() {
                            ui.add_space(10.0);
                            ui.label(
                                RichText::new(format!("Hasil ({generated_prompt_name}):"))
                                    .size(12.5)
                                    .strong()
                                    .color(pal.emerald),
                            );
                            let res_h = (screen.height() * 0.24).clamp(110.0, 210.0);
                            Frame::new()
                                .fill(pal.bg_input)
                                .stroke(Stroke::new(1.0_f32, pal.emerald.linear_multiply(0.5)))
                                .corner_radius(CornerRadius::same(10))
                                .inner_margin(Margin::same(10))
                                .show(ui, |ui| {
                                    ScrollArea::vertical()
                                        .id_salt("claude_result_scroll")
                                        .max_height(res_h)
                                        .show(ui, |ui| {
                                            ui.add(
                                                TextEdit::multiline(result_text)
                                                    .desired_width(f32::INFINITY)
                                                    .desired_rows(6),
                                            );
                                        });
                                });
                        }
                        }); // end scrollable body

                        // Pinned footer bar — ALWAYS visible regardless of screen height!
                        ui.add_space(10.0);
                        ui.add(egui::Separator::default().spacing(6.0));
                        ui.add_space(6.0);

                        if let Some(result_clone) = generated_output.clone() {
                            let pname_clone = generated_prompt_name.clone();
                            ui.allocate_ui_with_layout(
                                Vec2::new(ui.available_width(), 38.0),
                                Layout::right_to_left(Align::Center),
                                |ui| {
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new("Terapkan ke Halaman Ini")
                                                    .size(13.0)
                                                    .strong()
                                                    .color(Color32::WHITE),
                                            )
                                            .fill(pal.emerald)
                                            .stroke(Stroke::NONE)
                                            .corner_radius(CornerRadius::same(9))
                                            .min_size(Vec2::new(170.0, 36.0)),
                                        )
                                        .clicked()
                                    {
                                        if let Some(p) = self.current_page_mut() {
                                            if p.locked {
                                                p.plain = Some(result_clone.clone());
                                            } else {
                                                p.body = result_clone.clone();
                                            }
                                            p.is_html = richtext::looks_like_html(&result_clone);
                                            p.updated = Some(model::now_stamp());
                                        }
                                        self.dirty = true;
                                        self.save_now();
                                        self.show_toast("Format dari Claude diterapkan ke halaman.", false);
                                        keep_open = false;
                                    }

                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new("Simpan sbg Halaman Baru")
                                                    .size(13.0)
                                                    .color(pal.text_primary),
                                            )
                                            .fill(pal.bg_card)
                                            .stroke(Stroke::new(1.0_f32, pal.border_strong))
                                            .corner_radius(CornerRadius::same(9))
                                            .min_size(Vec2::new(170.0, 36.0)),
                                        )
                                        .clicked()
                                    {
                                        let new_title = format!("{active_page_title} ({pname_clone})");
                                        let mut new_p = model::new_page(new_title, &result_clone);
                                        new_p.is_html = richtext::looks_like_html(&result_clone);
                                        let new_pid = new_p.id.clone();
                                        if let (Some(bid), Some(sid)) =
                                            (self.selected_book.clone(), self.selected_section.clone())
                                        {
                                            if let Some(b) =
                                                self.store.books.iter_mut().find(|b| b.id == bid)
                                            {
                                                if let Some(s) = b
                                                    .sections
                                                    .iter_mut()
                                                    .find(|s| s.id == sid)
                                                {
                                                    s.pages.insert(0, new_p);
                                                    self.select_page(Some(new_pid));
                                                    self.dirty = true;
                                                    self.save_now();
                                                    self.show_toast(
                                                        "Hasil Claude disimpan sebagai halaman baru.",
                                                        false,
                                                    );
                                                }
                                            }
                                        }
                                        keep_open = false;
                                    }

                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new("Tutup")
                                                    .size(13.0)
                                                    .color(pal.text_secondary),
                                            )
                                            .fill(pal.bg_card)
                                            .stroke(Stroke::new(1.0_f32, pal.border))
                                            .corner_radius(CornerRadius::same(9))
                                            .min_size(Vec2::new(76.0, 36.0)),
                                        )
                                        .clicked()
                                    {
                                        keep_open = false;
                                    }
                                },
                            );
                        } else {
                            ui.allocate_ui_with_layout(
                                Vec2::new(ui.available_width(), 38.0),
                                Layout::right_to_left(Align::Center),
                                |ui| {
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new("Tutup")
                                                    .size(13.0)
                                                    .color(pal.text_secondary),
                                            )
                                            .fill(pal.bg_card)
                                            .stroke(Stroke::new(1.0_f32, pal.border))
                                            .corner_radius(CornerRadius::same(9))
                                            .min_size(Vec2::new(84.0, 36.0)),
                                        )
                                        .clicked()
                                    {
                                        keep_open = false;
                                    }
                                },
                            );
                        }
                    }

                    Modal::SetReminder {
                        page_id,
                        date_str,
                        time_str,
                        note_str,
                        has_existing,
                        error,
                    } => {
                        ui.label(
                            RichText::new("Atur Pengingat Waktu")
                                .size(18.0)
                                .strong()
                                .color(pal.text_primary),
                        );
                        ui.label(
                            RichText::new(
                                "Aplikasi akan menampilkan notifikasi desktop dan banner saat waktunya tiba.",
                            )
                            .size(12.5)
                            .color(pal.text_secondary),
                        );
                        ui.add_space(12.0);

                        // Quick preset pills
                        ui.horizontal_wrapped(|ui| {
                            for (lbl, mins) in [
                                ("+15 Menit", 15i64),
                                ("+30 Menit", 30),
                                ("+1 Jam", 60),
                                ("+3 Jam", 180),
                            ] {
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new(lbl).size(11.5).color(pal.accent),
                                        )
                                        .fill(pal.accent_soft)
                                        .stroke(Stroke::NONE)
                                        .corner_radius(CornerRadius::same(8)),
                                    )
                                    .clicked()
                                {
                                    let dt = chrono::Local::now() + chrono::Duration::minutes(mins);
                                    *date_str = dt.format("%Y-%m-%d").to_string();
                                    *time_str = dt.format("%H:%M").to_string();
                                }
                            }
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("Besok 09:00").size(11.5).color(pal.accent),
                                    )
                                    .fill(pal.accent_soft)
                                    .stroke(Stroke::NONE)
                                    .corner_radius(CornerRadius::same(8)),
                                )
                                .clicked()
                            {
                                let dt = chrono::Local::now() + chrono::Duration::days(1);
                                *date_str = dt.format("%Y-%m-%d").to_string();
                                *time_str = "09:00".to_string();
                            }
                        });

                        ui.add_space(12.0);
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.set_width(195.0);
                                styled_input_field(
                                    ui,
                                    pal,
                                    "Tanggal (YYYY-MM-DD)",
                                    "2026-12-15",
                                    date_str,
                                    just_opened,
                                );
                            });
                            ui.add_space(10.0);
                            ui.vertical(|ui| {
                                ui.set_width(175.0);
                                styled_input_field(ui, pal, "Jam (HH:MM)", "09:00", time_str, false);
                            });
                        });

                        ui.add_space(10.0);
                        let enter = styled_input_field(
                            ui,
                            pal,
                            "Pesan pengingat (opsional)",
                            "Contoh: Follow up rapat proyek...",
                            note_str,
                            false,
                        );

                        if let Some(err) = error.as_deref() {
                            ui.add_space(6.0);
                            ui.label(RichText::new(err).size(12.0).color(pal.danger));
                        }

                        ui.add_space(16.0);
                        let mut save_rem = enter;
                        let mut remove_rem = false;
                        ui.allocate_ui_with_layout(
                            Vec2::new(ui.available_width(), 38.0),
                            Layout::right_to_left(Align::Center),
                            |ui| {
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new("Simpan Pengingat")
                                                .size(13.0)
                                                .strong()
                                                .color(Color32::WHITE),
                                        )
                                        .fill(pal.accent)
                                        .stroke(Stroke::NONE)
                                        .corner_radius(CornerRadius::same(9))
                                        .min_size(Vec2::new(136.0, 36.0)),
                                    )
                                    .clicked()
                                {
                                    save_rem = true;
                                }
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new("Batal")
                                                .size(13.0)
                                                .color(pal.text_secondary),
                                        )
                                        .fill(pal.bg_card)
                                        .stroke(Stroke::new(1.0_f32, pal.border))
                                        .corner_radius(CornerRadius::same(9))
                                        .min_size(Vec2::new(76.0, 36.0)),
                                    )
                                    .clicked()
                                {
                                    keep_open = false;
                                }
                                if *has_existing {
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new("Hapus")
                                                    .size(13.0)
                                                    .color(pal.danger),
                                            )
                                            .fill(pal.danger_soft)
                                            .stroke(Stroke::NONE)
                                            .corner_radius(CornerRadius::same(9))
                                            .min_size(Vec2::new(76.0, 36.0)),
                                        )
                                        .clicked()
                                    {
                                        remove_rem = true;
                                    }
                                }
                            },
                        );

                        if remove_rem {
                            let pid_c = page_id.clone();
                            'rem_del: for b in &mut self.store.books {
                                for s in &mut b.sections {
                                    if let Some(p) = s.pages.iter_mut().find(|p| p.id == pid_c) {
                                        p.reminder = None;
                                        break 'rem_del;
                                    }
                                }
                            }
                            self.dirty = true;
                            self.save_now();
                            self.show_toast("Pengingat dihapus.", false);
                            keep_open = false;
                        } else if save_rem {
                            let combined = format!("{} {}", date_str.trim(), time_str.trim());
                            if chrono::NaiveDateTime::parse_from_str(&combined, "%Y-%m-%d %H:%M")
                                .is_err()
                            {
                                *error = Some(
                                    "Format tanggal/jam harus YYYY-MM-DD dan HH:MM (contoh: 2026-12-15 & 14:30)."
                                        .into(),
                                );
                            } else {
                                let pid_c = page_id.clone();
                                let rem = model::PageReminder {
                                    at: combined.clone(),
                                    note: note_str.trim().to_string(),
                                    fired: false,
                                };
                                'rem_set: for b in &mut self.store.books {
                                    for s in &mut b.sections {
                                        if let Some(p) =
                                            s.pages.iter_mut().find(|p| p.id == pid_c)
                                        {
                                            p.reminder = Some(rem);
                                            p.updated = Some(model::now_stamp());
                                            break 'rem_set;
                                        }
                                    }
                                }
                                self.dirty = true;
                                self.save_now();
                                self.show_toast(
                                    format!("Pengingat diatur untuk {combined}"),
                                    false,
                                );
                                keep_open = false;
                            }
                        }
                    }

                    Modal::Archive { query } => {
                        ui.horizontal(|ui| {
                            let (ar, _) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::hover());
                            draw_archive_icon(ui.painter(), ar, pal.amber);
                            ui.label(
                                RichText::new(t(lang, "Arsip Catatan", "Archived Notes"))
                                    .size(18.0)
                                    .strong()
                                    .color(pal.text_primary),
                            );
                        });
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(t(
                                lang,
                                "Catatan lama tersimpan rapi di sini agar buku catatan Anda tetap bersih. Pulihkan kapan saja.",
                                "Older notes stay safely tucked here to keep your notebooks clean. Restore anytime.",
                            ))
                            .size(12.5)
                            .color(pal.text_secondary),
                        );
                        ui.add_space(12.0);

                        Frame::new()
                            .fill(pal.bg_input)
                            .stroke(Stroke::new(1.0_f32, pal.border))
                            .corner_radius(CornerRadius::same(10))
                            .inner_margin(Margin::symmetric(10, 7))
                            .show(ui, |ui| {
                                ui.add(
                                    TextEdit::singleline(query)
                                        .hint_text(t(
                                            lang,
                                            "Filter arsip berdasarkan judul atau bagian...",
                                            "Filter archived notes by title or section...",
                                        ))
                                        .frame(false)
                                        .desired_width(f32::INFINITY),
                                );
                            });
                        ui.add_space(10.0);

                        let q_low = query.trim().to_lowercase();
                        let archived_list: Vec<(String, String, String, String, String, String, String)> =
                            self.store
                                .books
                                .iter()
                                .flat_map(|b| {
                                    b.sections.iter().flat_map(move |s| {
                                        s.pages
                                            .iter()
                                            .filter(|p| p.archived)
                                            .map(move |p| {
                                                (
                                                    b.id.clone(),
                                                    b.name.clone(),
                                                    s.id.clone(),
                                                    s.name.clone(),
                                                    p.id.clone(),
                                                    if p.title.trim().is_empty() {
                                                        t(lang, "(Tanpa judul)", "(Untitled)")
                                                            .to_string()
                                                    } else {
                                                        p.title.clone()
                                                    },
                                                    p.updated
                                                        .clone()
                                                        .unwrap_or_else(|| p.created.clone()),
                                                )
                                            })
                                    })
                                })
                                .filter(|(_, bn, _, sn, _, title, _)| {
                                    q_low.is_empty()
                                        || title.to_lowercase().contains(&q_low)
                                        || bn.to_lowercase().contains(&q_low)
                                        || sn.to_lowercase().contains(&q_low)
                                })
                                .collect();

                        let mut restore_target: Option<(String, String, String)> = None;
                        let mut perm_delete_target: Option<(String, String)> = None;

                        let list_h = (modal_max_h - 210.0).clamp(160.0, 360.0);
                        ScrollArea::vertical()
                            .id_salt("archive_modal_scroll")
                            .max_height(list_h)
                            .show(ui, |ui| {
                                if archived_list.is_empty() {
                                    ui.add_space(28.0);
                                    ui.vertical_centered(|ui| {
                                        ui.label(
                                            RichText::new(t(
                                                lang,
                                                "Belum ada catatan di arsip.",
                                                "No archived notes yet.",
                                            ))
                                            .size(13.5)
                                            .color(pal.text_muted),
                                        );
                                        ui.add_space(4.0);
                                        ui.label(
                                            RichText::new(t(
                                                lang,
                                                "Klik kanan catatan atau tekan tombol 'Arsipkan' di editor.",
                                                "Right-click any note or click 'Archive' in the editor.",
                                            ))
                                            .size(11.5)
                                            .color(pal.text_muted),
                                        );
                                    });
                                }
                                for (bid, bname, sid, sname, pid, title, stamp) in &archived_list {
                                    Frame::new()
                                        .fill(pal.bg_card)
                                        .stroke(Stroke::new(1.0_f32, pal.border))
                                        .corner_radius(CornerRadius::same(10))
                                        .inner_margin(Margin::symmetric(12, 10))
                                        .show(ui, |ui| {
                                            ui.set_width(ui.available_width());
                                            ui.horizontal(|ui| {
                                                ui.vertical(|ui| {
                                                    ui.label(
                                                        RichText::new(truncate_chars(title, 44))
                                                            .size(13.5)
                                                            .strong()
                                                            .color(pal.text_primary),
                                                    );
                                                    ui.label(
                                                        RichText::new(format!(
                                                            "{bname} › {sname}  •  {stamp}"
                                                        ))
                                                        .size(11.0)
                                                        .color(pal.text_muted),
                                                    );
                                                });
                                                ui.with_layout(
                                                    Layout::right_to_left(Align::Center),
                                                    |ui| {
                                                        if ui
                                                            .add(
                                                                egui::Button::new(
                                                                    RichText::new(t(
                                                                        lang, "Hapus", "Delete",
                                                                    ))
                                                                    .size(11.5)
                                                                    .color(pal.danger),
                                                                )
                                                                .fill(pal.danger_soft)
                                                                .stroke(Stroke::NONE)
                                                                .corner_radius(CornerRadius::same(7)),
                                                            )
                                                            .clicked()
                                                        {
                                                            perm_delete_target =
                                                                Some((sid.clone(), pid.clone()));
                                                        }
                                                        if ui
                                                            .add(
                                                                egui::Button::new(
                                                                    RichText::new(t(
                                                                        lang, "Pulihkan", "Restore",
                                                                    ))
                                                                    .size(11.5)
                                                                    .strong()
                                                                    .color(Color32::WHITE),
                                                                )
                                                                .fill(pal.accent)
                                                                .stroke(Stroke::NONE)
                                                                .corner_radius(CornerRadius::same(7)),
                                                            )
                                                            .clicked()
                                                        {
                                                            restore_target = Some((
                                                                bid.clone(),
                                                                sid.clone(),
                                                                pid.clone(),
                                                            ));
                                                        }
                                                    },
                                                );
                                            });
                                        });
                                    ui.add_space(6.0);
                                }
                            });

                        if let Some((bid, sid, pid)) = restore_target {
                            for b in &mut self.store.books {
                                if let Some(s) = b.sections.iter_mut().find(|s| s.id == sid) {
                                    if let Some(p) = s.pages.iter_mut().find(|p| p.id == pid) {
                                        p.archived = false;
                                        break;
                                    }
                                }
                            }
                            self.selected_book = Some(bid);
                            self.selected_section = Some(sid);
                            self.select_page(Some(pid));
                            self.dirty = true;
                            self.save_now();
                            self.show_toast(
                                t(
                                    lang,
                                    "Catatan dipulihkan ke buku catatan.",
                                    "Note restored to notebook.",
                                ),
                                false,
                            );
                            keep_open = false;
                        }
                        if let Some((sid, pid)) = perm_delete_target {
                            // Always confirm before deleting a page, even from the Archive list.
                            self.modal = Some(Modal::ConfirmDelete {
                                title: t(lang, "Hapus Catatan Arsip", "Delete Archived Note").into(),
                                message: t(
                                    lang,
                                    "Pindahkan catatan ini ke Sampah? Bisa dipulihkan selama 30 hari.",
                                    "Move this note to Trash? It can be restored within 30 days.",
                                )
                                .into(),
                                target: DeleteTarget::Page {
                                    section_id: sid,
                                    page_id: pid,
                                },
                            });
                            keep_open = false;
                        }

                        ui.add_space(12.0);
                        ui.allocate_ui_with_layout(
                            Vec2::new(ui.available_width(), 36.0),
                            Layout::right_to_left(Align::Center),
                            |ui| {
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new(t(lang, "Tutup", "Close"))
                                                .size(13.0)
                                                .color(pal.text_secondary),
                                        )
                                        .fill(pal.bg_card)
                                        .stroke(Stroke::new(1.0_f32, pal.border))
                                        .corner_radius(CornerRadius::same(9))
                                        .min_size(Vec2::new(86.0, 34.0)),
                                    )
                                    .clicked()
                                {
                                    keep_open = false;
                                }
                            },
                        );
                    }

                    Modal::Trash { query } => {
                        ui.horizontal(|ui| {
                            let (tr, _) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::hover());
                            draw_archive_icon(ui.painter(), tr, pal.danger);
                            ui.label(
                                RichText::new(t(lang, "Sampah", "Trash"))
                                    .size(18.0)
                                    .strong()
                                    .color(pal.text_primary),
                            );
                        });
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(t(
                                lang,
                                "Buku, bagian, dan catatan yang dihapus disimpan di sini selama 30 hari sebelum dihapus otomatis.",
                                "Deleted notebooks, sections, and notes stay here for 30 days before being purged automatically.",
                            ))
                            .size(12.5)
                            .color(pal.text_secondary),
                        );
                        ui.add_space(12.0);

                        Frame::new()
                            .fill(pal.bg_input)
                            .stroke(Stroke::new(1.0_f32, pal.border))
                            .corner_radius(CornerRadius::same(10))
                            .inner_margin(Margin::symmetric(10, 7))
                            .show(ui, |ui| {
                                ui.add(
                                    TextEdit::singleline(query)
                                        .hint_text(t(
                                            lang,
                                            "Filter sampah berdasarkan nama...",
                                            "Filter trash by name...",
                                        ))
                                        .frame(false)
                                        .desired_width(f32::INFINITY),
                                );
                            });
                        ui.add_space(10.0);

                        let q_low = query.trim().to_lowercase();
                        // (trash_id, kind_label, title, path, days_left)
                        let trash_list: Vec<(String, &'static str, String, String, i64)> = self
                            .store
                            .trash
                            .iter()
                            .map(|item| match item {
                                model::TrashItem::Book { id, book, .. } => (
                                    id.clone(),
                                    t(lang, "Buku", "Notebook"),
                                    book.name.clone(),
                                    String::new(),
                                    item.days_left(),
                                ),
                                model::TrashItem::Section {
                                    id,
                                    book_name,
                                    section,
                                    ..
                                } => (
                                    id.clone(),
                                    t(lang, "Bagian", "Section"),
                                    section.name.clone(),
                                    book_name.clone(),
                                    item.days_left(),
                                ),
                                model::TrashItem::Page {
                                    id,
                                    book_name,
                                    section_name,
                                    page,
                                    ..
                                } => (
                                    id.clone(),
                                    t(lang, "Halaman", "Page"),
                                    if page.title.trim().is_empty() {
                                        t(lang, "(Tanpa judul)", "(Untitled)").to_string()
                                    } else {
                                        page.title.clone()
                                    },
                                    format!("{book_name} › {section_name}"),
                                    item.days_left(),
                                ),
                            })
                            .filter(|(_, _, title, path, _)| {
                                q_low.is_empty()
                                    || title.to_lowercase().contains(&q_low)
                                    || path.to_lowercase().contains(&q_low)
                            })
                            .collect();

                        let mut restore_trash_id: Option<String> = None;
                        let mut purge_trash_id: Option<String> = None;

                        let list_h = (modal_max_h - 210.0).clamp(160.0, 360.0);
                        ScrollArea::vertical()
                            .id_salt("trash_modal_scroll")
                            .max_height(list_h)
                            .show(ui, |ui| {
                                if trash_list.is_empty() {
                                    ui.add_space(28.0);
                                    ui.vertical_centered(|ui| {
                                        ui.label(
                                            RichText::new(t(
                                                lang,
                                                "Sampah kosong.",
                                                "Trash is empty.",
                                            ))
                                            .size(13.5)
                                            .color(pal.text_muted),
                                        );
                                    });
                                }
                                for (tid, kind, title, path, days_left) in &trash_list {
                                    Frame::new()
                                        .fill(pal.bg_card)
                                        .stroke(Stroke::new(1.0_f32, pal.border))
                                        .corner_radius(CornerRadius::same(10))
                                        .inner_margin(Margin::symmetric(12, 10))
                                        .show(ui, |ui| {
                                            ui.set_width(ui.available_width());
                                            ui.horizontal(|ui| {
                                                ui.vertical(|ui| {
                                                    ui.horizontal(|ui| {
                                                        stat_pill(ui, kind, pal.bg_input, pal.text_muted);
                                                        ui.label(
                                                            RichText::new(truncate_chars(title, 40))
                                                                .size(13.5)
                                                                .strong()
                                                                .color(pal.text_primary),
                                                        );
                                                    });
                                                    let meta = if path.is_empty() {
                                                        match lang {
                                                            Lang::Id => format!(
                                                                "Terhapus dalam {days_left} hari lagi"
                                                            ),
                                                            Lang::En => {
                                                                format!("Purges in {days_left} days")
                                                            }
                                                        }
                                                    } else {
                                                        match lang {
                                                            Lang::Id => format!(
                                                                "{path}  •  Terhapus dalam {days_left} hari lagi"
                                                            ),
                                                            Lang::En => format!(
                                                                "{path}  •  Purges in {days_left} days"
                                                            ),
                                                        }
                                                    };
                                                    ui.label(
                                                        RichText::new(meta)
                                                            .size(11.0)
                                                            .color(pal.text_muted),
                                                    );
                                                });
                                                ui.with_layout(
                                                    Layout::right_to_left(Align::Center),
                                                    |ui| {
                                                        if ui
                                                            .add(
                                                                egui::Button::new(
                                                                    RichText::new(t(
                                                                        lang,
                                                                        "Hapus Permanen",
                                                                        "Delete Forever",
                                                                    ))
                                                                    .size(11.5)
                                                                    .color(pal.danger),
                                                                )
                                                                .fill(pal.danger_soft)
                                                                .stroke(Stroke::NONE)
                                                                .corner_radius(CornerRadius::same(7)),
                                                            )
                                                            .clicked()
                                                        {
                                                            purge_trash_id = Some(tid.clone());
                                                        }
                                                        if ui
                                                            .add(
                                                                egui::Button::new(
                                                                    RichText::new(t(
                                                                        lang, "Pulihkan", "Restore",
                                                                    ))
                                                                    .size(11.5)
                                                                    .strong()
                                                                    .color(Color32::WHITE),
                                                                )
                                                                .fill(pal.accent)
                                                                .stroke(Stroke::NONE)
                                                                .corner_radius(CornerRadius::same(7)),
                                                            )
                                                            .clicked()
                                                        {
                                                            restore_trash_id = Some(tid.clone());
                                                        }
                                                    },
                                                );
                                            });
                                        });
                                    ui.add_space(6.0);
                                }
                            });

                        if let Some(tid) = restore_trash_id {
                            if let Some((bid, sid, pid)) = self.store.restore_trash_item(&tid) {
                                if let Some(bid) = bid {
                                    self.selected_book = Some(bid);
                                }
                                if let Some(sid) = sid {
                                    self.selected_section = Some(sid);
                                }
                                self.select_page(pid);
                                self.dirty = true;
                                self.save_now();
                                self.show_toast(
                                    t(
                                        lang,
                                        "Item dipulihkan dari Sampah.",
                                        "Item restored from Trash.",
                                    ),
                                    false,
                                );
                            }
                            keep_open = false;
                        }
                        if let Some(tid) = purge_trash_id {
                            self.modal = Some(Modal::ConfirmDelete {
                                title: t(lang, "Hapus Permanen", "Delete Forever").into(),
                                message: t(
                                    lang,
                                    "Item ini akan dihapus permanen dan tidak bisa dipulihkan lagi. Lanjutkan?",
                                    "This item will be permanently deleted and cannot be recovered. Continue?",
                                )
                                .into(),
                                target: DeleteTarget::TrashPurge(tid),
                            });
                            keep_open = false;
                        }

                        ui.add_space(12.0);
                        ui.allocate_ui_with_layout(
                            Vec2::new(ui.available_width(), 36.0),
                            Layout::right_to_left(Align::Center),
                            |ui| {
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new(t(lang, "Tutup", "Close"))
                                                .size(13.0)
                                                .color(pal.text_secondary),
                                        )
                                        .fill(pal.bg_card)
                                        .stroke(Stroke::new(1.0_f32, pal.border))
                                        .corner_radius(CornerRadius::same(9))
                                        .min_size(Vec2::new(86.0, 34.0)),
                                    )
                                    .clicked()
                                {
                                    keep_open = false;
                                }
                            },
                        );
                    }

                    Modal::BackupRestore { mode, busy, status } => {
                        let (books_n, pages_n, locked_n) = backup::count_store_items(&self.store);
                        ui.label(
                            RichText::new(t(
                                lang,
                                "Cadangkan & Pulihkan Data",
                                "Backup & Restore Data",
                            ))
                            .size(18.0)
                            .strong()
                            .color(pal.text_primary),
                        );
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(t(
                                lang,
                                "Simpan seluruh buku, catatan, metadata, dan gambar dalam satu file portabel lintas OS.",
                                "Save all books, notes, metadata, and images into one portable cross-platform file.",
                            ))
                            .size(12.5)
                            .color(pal.text_muted),
                        );
                        ui.add_space(10.0);

                        // Stats summary card
                        Frame::new()
                            .fill(pal.bg_card)
                            .stroke(Stroke::new(1.0_f32, pal.border))
                            .corner_radius(CornerRadius::same(10))
                            .inner_margin(Margin::symmetric(12, 10))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal_wrapped(|ui| {
                                    stat_pill(
                                        ui,
                                        &format!(
                                            "{books_n} {}",
                                            t(lang, "Buku", "Books")
                                        ),
                                        pal.accent_soft,
                                        pal.accent,
                                    );
                                    stat_pill(
                                        ui,
                                        &format!(
                                            "{pages_n} {}",
                                            t(lang, "Catatan", "Notes")
                                        ),
                                        pal.bg_input,
                                        pal.text_primary,
                                    );
                                    stat_pill(
                                        ui,
                                        &format!(
                                            "{locked_n} {}",
                                            t(lang, "Terenkripsi AES-256", "AES-256 Encrypted")
                                        ),
                                        pal.emerald_soft,
                                        pal.emerald,
                                    );
                                });
                                ui.add_space(6.0);
                                ui.label(
                                    RichText::new(t(
                                        lang,
                                        "Catatan yang dikunci tetap tersimpan sebagai ciphertext AES-256-GCM + salt PBKDF2 di file cadangan (tidak pernah teks biasa) dan dilengkapi verifikasi checksum SHA-256.",
                                        "Locked notes stay AES-256-GCM encrypted with their PBKDF2 salt inside the backup file (never plaintext) and are protected by a SHA-256 integrity checksum.",
                                    ))
                                    .size(11.5)
                                    .color(pal.text_secondary),
                                );
                            });

                        ui.add_space(12.0);

                        // Backup action section
                        Frame::new()
                            .fill(pal.bg_input)
                            .stroke(Stroke::new(1.0_f32, pal.border))
                            .corner_radius(CornerRadius::same(10))
                            .inner_margin(Margin::symmetric(12, 10))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.label(
                                    RichText::new(t(
                                        lang,
                                        "1. Buat Cadangan (Backup)",
                                        "1. Create Backup",
                                    ))
                                    .size(13.0)
                                    .strong()
                                    .color(pal.text_primary),
                                );
                                ui.add_space(4.0);
                                ui.label(
                                    RichText::new(t(
                                        lang,
                                        "Mencadangkan semua buku, bagian, catatan, metadata, sampah, dan gambar terlampir ke satu file .monbackup.",
                                        "Backs up all books, sections, notes, metadata, trash, and attached images into a single .monbackup file.",
                                    ))
                                    .size(11.5)
                                    .color(pal.text_muted),
                                );
                                ui.add_space(8.0);
                                if ui
                                    .add_enabled(
                                        !*busy,
                                        egui::Button::new(
                                            RichText::new(t(
                                                lang,
                                                "Simpan File Cadangan (.monbackup)...",
                                                "Save Backup File (.monbackup)...",
                                            ))
                                            .size(12.5)
                                            .strong()
                                            .color(Color32::WHITE),
                                        )
                                        .fill(pal.accent)
                                        .stroke(Stroke::NONE)
                                        .corner_radius(CornerRadius::same(8))
                                        .min_size(Vec2::new(220.0, 34.0)),
                                    )
                                    .clicked()
                                {
                                    *status = None;
                                    trigger_backup_now = true;
                                }
                            });

                        ui.add_space(10.0);

                        // Restore action section
                        Frame::new()
                            .fill(pal.bg_input)
                            .stroke(Stroke::new(1.0_f32, pal.border))
                            .corner_radius(CornerRadius::same(10))
                            .inner_margin(Margin::symmetric(12, 10))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.label(
                                    RichText::new(t(
                                        lang,
                                        "2. Pulihkan dari Cadangan (Restore)",
                                        "2. Restore from Backup",
                                    ))
                                    .size(13.0)
                                    .strong()
                                    .color(pal.text_primary),
                                );
                                ui.add_space(6.0);
                                ui.horizontal(|ui| {
                                    ui.radio_value(
                                        mode,
                                        backup::RestoreMode::Merge,
                                        t(
                                            lang,
                                            "Gabungkan (pertahankan catatan sekarang)",
                                            "Merge (keep current notes)",
                                        ),
                                    );
                                });
                                ui.horizontal(|ui| {
                                    ui.radio_value(
                                        mode,
                                        backup::RestoreMode::Replace,
                                        t(
                                            lang,
                                            "Ganti semua (buat salinan pengaman otomatis dulu)",
                                            "Replace all (auto-saves a safety snapshot first)",
                                        ),
                                    );
                                });
                                ui.add_space(8.0);
                                let restore_btn_col = if *mode == backup::RestoreMode::Replace {
                                    pal.amber
                                } else {
                                    pal.emerald
                                };
                                if ui
                                    .add_enabled(
                                        !*busy,
                                        egui::Button::new(
                                            RichText::new(t(
                                                lang,
                                                "Pilih File Cadangan & Pulihkan...",
                                                "Choose Backup File & Restore...",
                                            ))
                                            .size(12.5)
                                            .strong()
                                            .color(Color32::from_rgb(15, 23, 42)),
                                        )
                                        .fill(restore_btn_col)
                                        .stroke(Stroke::NONE)
                                        .corner_radius(CornerRadius::same(8))
                                        .min_size(Vec2::new(220.0, 34.0)),
                                    )
                                    .clicked()
                                {
                                    *status = None;
                                    trigger_restore_now = Some(*mode);
                                }
                            });

                        if let Some(res) = status.as_ref() {
                            ui.add_space(10.0);
                            let (bg, fg, msg) = match res {
                                Ok(m) => (pal.emerald_soft, pal.emerald, m.as_str()),
                                Err(e) => (pal.danger_soft, pal.danger, e.as_str()),
                            };
                            Frame::new()
                                .fill(bg)
                                .corner_radius(CornerRadius::same(8))
                                .inner_margin(Margin::symmetric(12, 8))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.label(RichText::new(msg).size(12.0).color(fg));
                                });
                        }

                        ui.add_space(14.0);
                        ui.allocate_ui_with_layout(
                            Vec2::new(ui.available_width(), 36.0),
                            Layout::right_to_left(Align::Center),
                            |ui| {
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new(t(lang, "Tutup", "Close"))
                                                .size(12.5)
                                                .color(pal.text_secondary),
                                        )
                                        .fill(pal.bg_card)
                                        .stroke(Stroke::new(1.0_f32, pal.border))
                                        .corner_radius(CornerRadius::same(8))
                                        .min_size(Vec2::new(86.0, 34.0)),
                                    )
                                    .clicked()
                                {
                                    keep_open = false;
                                }
                            },
                        );
                    }

                    Modal::SpeechToText {
                        backend,
                        installing,
                        status,
                    } => {
                        ui.label(
                            RichText::new(t(
                                lang,
                                "Suara ke Teks (Offline Whisper)",
                                "Speech-to-Text (Offline Whisper)",
                            ))
                            .size(18.0)
                            .strong()
                            .color(pal.text_primary),
                        );
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(t(
                                lang,
                                "Dikte langsung dari mikrofon atau transkrip file audio ke catatan Anda 100% lokal (mendukung Bahasa Indonesia & Inggris).",
                                "Dictate from your microphone or transcribe audio files directly into your note 100% locally (Indonesian & English).",
                            ))
                            .size(12.5)
                            .color(pal.text_muted),
                        );
                        ui.add_space(10.0);

                        // Engine status card
                        let ready = backend.is_available();
                        Frame::new()
                            .fill(pal.bg_card)
                            .stroke(Stroke::new(
                                1.0_f32,
                                if ready { pal.emerald } else { pal.amber },
                            ))
                            .corner_radius(CornerRadius::same(10))
                            .inner_margin(Margin::symmetric(12, 10))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(t(lang, "Mesin STT:", "STT Engine:"))
                                            .size(12.0)
                                            .strong()
                                            .color(pal.text_secondary),
                                    );
                                    stat_pill(
                                        ui,
                                        &backend.display_name(),
                                        if ready {
                                            pal.emerald_soft
                                        } else {
                                            Color32::from_rgba_unmultiplied(251, 191, 36, 28)
                                        },
                                        if ready { pal.emerald } else { pal.amber },
                                    );
                                });
                                if !ready {
                                    ui.add_space(6.0);
                                    ui.label(
                                        RichText::new(t(
                                            lang,
                                            "Belum ada mesin Whisper lokal terdeteksi. Anda dapat memasang Faster-Whisper otomatis (1 klik, terisolasi di folder data aplikasi).",
                                            "No local Whisper engine detected yet. Install Faster-Whisper automatically in 1 click (isolated inside the app data folder).",
                                        ))
                                        .size(11.5)
                                        .color(pal.text_muted),
                                    );
                                    ui.add_space(8.0);
                                    if ui
                                        .add_enabled(
                                            !*installing,
                                            egui::Button::new(
                                                RichText::new(if *installing {
                                                    t(
                                                        lang,
                                                        "Memasang Faster-Whisper...",
                                                        "Installing Faster-Whisper...",
                                                    )
                                                } else {
                                                    t(
                                                        lang,
                                                        "Pasang Mesin Whisper Offline (1 Klik)",
                                                        "Install Offline Whisper Engine (1-Click)",
                                                    )
                                                })
                                                .size(12.0)
                                                .strong()
                                                .color(Color32::from_rgb(15, 23, 42)),
                                            )
                                            .fill(pal.amber)
                                            .corner_radius(CornerRadius::same(8))
                                            .min_size(Vec2::new(230.0, 32.0)),
                                        )
                                        .clicked()
                                    {
                                        *installing = true;
                                        *status = None;
                                        trigger_stt_install_now = true;
                                    }
                                }
                            });

                        ui.add_space(10.0);

                        // Language & Model quality settings
                        Frame::new()
                            .fill(pal.bg_input)
                            .stroke(Stroke::new(1.0_f32, pal.border))
                            .corner_radius(CornerRadius::same(10))
                            .inner_margin(Margin::symmetric(12, 10))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(t(lang, "Bahasa:", "Language:"))
                                            .size(12.0)
                                            .strong()
                                            .color(pal.text_secondary),
                                    );
                                    for l in [
                                        stt::SttLanguage::Auto,
                                        stt::SttLanguage::Indonesian,
                                        stt::SttLanguage::English,
                                    ] {
                                        ui.selectable_value(&mut self.stt_lang, l, l.label());
                                    }
                                });
                                ui.add_space(6.0);
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(t(lang, "Model:", "Model:"))
                                            .size(12.0)
                                            .strong()
                                            .color(pal.text_secondary),
                                    );
                                    for m in [
                                        stt::WhisperModel::Tiny,
                                        stt::WhisperModel::Base,
                                        stt::WhisperModel::Small,
                                    ] {
                                        ui.selectable_value(&mut self.stt_model, m, m.label());
                                    }
                                });
                            });

                        ui.add_space(12.0);

                        // Primary actions: Live Microphone vs Audio File
                        ui.horizontal(|ui| {
                            if ui
                                .add_enabled(
                                    ready && !*installing,
                                    egui::Button::new(
                                        RichText::new(t(
                                            lang,
                                            "● Mulai Dikte Live",
                                            "● Start Live Dictation",
                                        ))
                                        .size(12.5)
                                        .strong()
                                        .color(Color32::WHITE),
                                    )
                                    .fill(if ready { pal.danger } else { pal.bg_card })
                                    .corner_radius(CornerRadius::same(8))
                                    .min_size(Vec2::new(190.0, 36.0)),
                                )
                                .clicked()
                            {
                                trigger_stt_record = true;
                                keep_open = false;
                            }
                            ui.add_space(6.0);
                            if ui
                                .add_enabled(
                                    ready && !*installing,
                                    egui::Button::new(
                                        RichText::new(t(
                                            lang,
                                            "Transkrip File Audio...",
                                            "Transcribe Audio File...",
                                        ))
                                        .size(12.5)
                                        .strong()
                                        .color(Color32::WHITE),
                                    )
                                    .fill(if ready { pal.accent } else { pal.bg_card })
                                    .corner_radius(CornerRadius::same(8))
                                    .min_size(Vec2::new(180.0, 36.0)),
                                )
                                .clicked()
                            {
                                trigger_stt_file = true;
                                keep_open = false;
                            }
                        });

                        if let Some(res) = status.as_ref() {
                            ui.add_space(10.0);
                            let (bg, fg, msg) = match res {
                                Ok(m) => (pal.emerald_soft, pal.emerald, m.as_str()),
                                Err(e) => (pal.danger_soft, pal.danger, e.as_str()),
                            };
                            Frame::new()
                                .fill(bg)
                                .corner_radius(CornerRadius::same(8))
                                .inner_margin(Margin::symmetric(12, 8))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.label(RichText::new(msg).size(12.0).color(fg));
                                });
                        }

                        ui.add_space(14.0);
                        ui.allocate_ui_with_layout(
                            Vec2::new(ui.available_width(), 36.0),
                            Layout::right_to_left(Align::Center),
                            |ui| {
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new(t(lang, "Tutup", "Close"))
                                                .size(12.5)
                                                .color(pal.text_secondary),
                                        )
                                        .fill(pal.bg_card)
                                        .stroke(Stroke::new(1.0_f32, pal.border))
                                        .corner_radius(CornerRadius::same(8))
                                        .min_size(Vec2::new(86.0, 34.0)),
                                    )
                                    .clicked()
                                {
                                    keep_open = false;
                                }
                            },
                        );
                    }

                    Modal::GlobalGantt => {
                        let (changed, gantt_action) = gantt::render_global_gantt_modal(
                            ui,
                            pal,
                            lang,
                            &mut self.store,
                            &mut self.gantt_ui,
                        );
                        if changed {
                            self.dirty = true;
                            self.save_now();
                        }
                        if let Some(gantt::GlobalGanttAction::JumpToPage {
                            book_id,
                            sec_id,
                            page_id,
                        }) = gantt_action
                        {
                            self.show_home = false;
                            self.show_board = false;
                            self.selected_book = Some(book_id);
                            self.selected_section = Some(sec_id);
                            self.select_page(Some(page_id));
                            self.show_note_gantt = true;
                            self.scroll_to_selected_page = true;
                            keep_open = false;
                        }
                        ui.add_space(12.0);
                        ui.allocate_ui_with_layout(
                            Vec2::new(ui.available_width(), 36.0),
                            Layout::right_to_left(Align::Center),
                            |ui| {
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new(t(lang, "Tutup", "Close"))
                                                .size(12.5)
                                                .color(pal.text_secondary),
                                        )
                                        .fill(pal.bg_card)
                                        .stroke(Stroke::new(1.0_f32, pal.border))
                                        .corner_radius(CornerRadius::same(8))
                                        .min_size(Vec2::new(86.0, 34.0)),
                                    )
                                    .clicked()
                                {
                                    keep_open = false;
                                }
                            },
                        );
                    }

                    Modal::VersionHistory => {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(t(
                                    lang,
                                    "Riwayat Versi Halaman (Snapshots)",
                                    "Page Version History (Snapshots)",
                                ))
                                .size(18.0)
                                .strong()
                                .color(pal.text_primary),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new(t(lang, "Tutup", "Close"))
                                                .size(12.0)
                                                .color(pal.text_primary),
                                        )
                                        .fill(pal.bg_card)
                                        .stroke(Stroke::new(1.0_f32, pal.border))
                                        .corner_radius(CornerRadius::same(8)),
                                    )
                                    .clicked()
                                {
                                    keep_open = false;
                                }
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new(t(
                                                lang,
                                                "+ Simpan Snapshot",
                                                "+ Save Snapshot",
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
                                    if let Some(p) = self.current_page_mut() {
                                        p.record_snapshot();
                                        self.dirty = true;
                                    }
                                    self.save_now();
                                }
                            });
                        });
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new(t(
                                lang,
                                "Hingga 10 revisi terakhir disimpan otomatis untuk halaman non-terenkripsi.",
                                "Up to 10 recent revisions are saved automatically for non-encrypted pages.",
                            ))
                            .size(11.5)
                            .color(pal.text_secondary),
                        );
                        ui.add_space(10.0);

                        let snapshots = self
                            .current_page()
                            .map(|p| p.snapshots.clone())
                            .unwrap_or_default();
                        let mut restore_idx: Option<usize> = None;

                        if snapshots.is_empty() {
                            Frame::new()
                                .fill(pal.bg_card)
                                .stroke(Stroke::new(1.0_f32, pal.border))
                                .corner_radius(CornerRadius::same(10))
                                .inner_margin(Margin::same(20))
                                .show(ui, |ui| {
                                    ui.vertical_centered(|ui| {
                                        ui.label(
                                            RichText::new(t(
                                                lang,
                                                "Belum ada snapshot tersimpan untuk halaman ini.",
                                                "No snapshots saved for this page yet.",
                                            ))
                                            .size(12.5)
                                            .color(pal.text_secondary),
                                        );
                                    });
                                });
                        } else {
                            ScrollArea::vertical()
                                .max_height(360.0)
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    ui.spacing_mut().item_spacing.y = 8.0;
                                    for (idx, snap) in snapshots.iter().enumerate() {
                                        Frame::new()
                                            .fill(pal.bg_card)
                                            .stroke(Stroke::new(1.0_f32, pal.border))
                                            .corner_radius(CornerRadius::same(10))
                                            .inner_margin(Margin::symmetric(12, 9))
                                            .show(ui, |ui| {
                                                ui.horizontal(|ui| {
                                                    ui.label(
                                                        RichText::new(&snap.saved_at)
                                                            .size(11.5)
                                                            .monospace()
                                                            .strong()
                                                            .color(pal.accent),
                                                    );
                                                    ui.label(
                                                        RichText::new(&snap.title)
                                                            .size(12.5)
                                                            .strong()
                                                            .color(pal.text_primary),
                                                    );
                                                    ui.with_layout(
                                                        Layout::right_to_left(Align::Center),
                                                        |ui| {
                                                            if ui
                                                                .add(
                                                                    egui::Button::new(
                                                                        RichText::new(t(
                                                                            lang,
                                                                            "Pulihkan",
                                                                            "Restore",
                                                                        ))
                                                                        .size(11.5)
                                                                        .strong()
                                                                        .color(pal.emerald),
                                                                    )
                                                                    .fill(pal.emerald_soft)
                                                                    .corner_radius(
                                                                        CornerRadius::same(7),
                                                                    ),
                                                                )
                                                                .on_hover_cursor(
                                                                    egui::CursorIcon::PointingHand,
                                                                )
                                                                .clicked()
                                                            {
                                                                restore_idx = Some(idx);
                                                            }
                                                        },
                                                    );
                                                });
                                                ui.add_space(4.0);
                                                let preview: String = snap
                                                    .body
                                                    .lines()
                                                    .take(2)
                                                    .collect::<Vec<_>>()
                                                    .join(" · ");
                                                let short: String =
                                                    preview.chars().take(120).collect();
                                                ui.label(
                                                    RichText::new(if short.is_empty() {
                                                        t(lang, "(kosong)", "(empty)")
                                                    } else {
                                                        short.as_str()
                                                    })
                                                    .size(11.0)
                                                    .color(pal.text_secondary),
                                                );
                                            });
                                    }
                                });
                        }

                        if let Some(idx) = restore_idx {
                            if let Some(snap) = snapshots.get(idx) {
                                if let Some(p) = self.current_page_mut() {
                                    p.record_snapshot();
                                    p.title = snap.title.clone();
                                    p.body = snap.body.clone();
                                    p.updated = Some(model::now_stamp());
                                }
                                self.dirty = true;
                                self.save_now();
                                self.show_toast(
                                    t(
                                        lang,
                                        "Versi halaman berhasil dipulihkan!",
                                        "Page version restored!",
                                    ),
                                    false,
                                );
                                keep_open = false;
                            }
                        }
                    }

                    Modal::SyncFolder { status } => {
                        ui.label(
                            RichText::new(t(
                                lang,
                                "Folder Sync & Keamanan Brankas",
                                "Sync Folder & Vault Security",
                            ))
                            .size(18.0)
                            .strong()
                            .color(pal.text_primary),
                        );
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new(t(
                                lang,
                                "Pilih folder sinkronisasi (Google Drive, Syncthing, Nextcloud, Dropbox, atau repo Git) agar catatan otomatis sinkron antar perangkat.",
                                "Choose a synced folder (Google Drive, Syncthing, Nextcloud, Dropbox, or Git repo) to sync notes across devices.",
                            ))
                            .size(11.5)
                            .color(pal.text_secondary),
                        );
                        ui.add_space(10.0);

                        Frame::new()
                            .fill(pal.bg_card)
                            .stroke(Stroke::new(1.0_f32, pal.border))
                            .corner_radius(CornerRadius::same(10))
                            .inner_margin(Margin::symmetric(12, 10))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(t(
                                        lang,
                                        "Lokasi data aktif saat ini:",
                                        "Current active data location:",
                                    ))
                                    .size(11.2)
                                    .strong()
                                    .color(pal.text_secondary),
                                );
                                ui.add_space(3.0);
                                let cur_dir = self
                                    .data_file
                                    .parent()
                                    .map(|p| p.display().to_string())
                                    .unwrap_or_else(|| self.data_file.display().to_string());
                                ui.label(
                                    RichText::new(cur_dir)
                                        .size(11.5)
                                        .monospace()
                                        .color(pal.accent),
                                );
                                ui.add_space(8.0);
                                ui.horizontal(|ui| {
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new(t(
                                                    lang,
                                                    "Pilih Folder Sync...",
                                                    "Choose Sync Folder...",
                                                ))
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
                                        if let Some(dir) = ubuntu::pick_import_folder() {
                                            match model::set_custom_data_dir(Some(&dir)) {
                                                Ok(()) => {
                                                    let new_file = dir.join("notebooks.json");
                                                    if new_file.exists() {
                                                        self.store = NotebookStore::load(&new_file);
                                                        self.data_file = new_file;
                                                        *status = Some(Ok(t(
                                                            lang,
                                                            "Terhubung ke folder sync & data yang sudah ada dimuat!",
                                                            "Connected to sync folder & loaded existing notes!",
                                                        )
                                                        .into()));
                                                    } else {
                                                        self.data_file = new_file;
                                                        self.save_now();
                                                        *status = Some(Ok(t(
                                                            lang,
                                                            "Folder sync aktif & seluruh catatan disalin ke lokasi baru!",
                                                            "Sync folder active & all notes saved to the new folder!",
                                                        )
                                                        .into()));
                                                    }
                                                }
                                                Err(e) => *status = Some(Err(e)),
                                            }
                                        }
                                    }
                                    if model::custom_data_dir().is_some()
                                        && ui
                                            .add(
                                                egui::Button::new(
                                                    RichText::new(t(
                                                        lang,
                                                        "Kembalikan ke Default",
                                                        "Reset to Default",
                                                    ))
                                                    .size(12.0)
                                                    .color(pal.text_primary),
                                                )
                                                .fill(pal.bg_input)
                                                .stroke(Stroke::new(1.0_f32, pal.border))
                                                .corner_radius(CornerRadius::same(8)),
                                            )
                                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                                            .clicked()
                                    {
                                        match model::set_custom_data_dir(None) {
                                            Ok(()) => {
                                                self.data_file = model::default_data_file();
                                                self.save_now();
                                                *status = Some(Ok(t(
                                                    lang,
                                                    "Dikembalikan ke folder data bawaan.",
                                                    "Reset back to default data folder.",
                                                )
                                                .into()));
                                            }
                                            Err(e) => *status = Some(Err(e)),
                                        }
                                    }
                                });
                            });

                        ui.add_space(12.0);

                        // Auto-Lock Vault on Idle setting
                        Frame::new()
                            .fill(pal.bg_card)
                            .stroke(Stroke::new(1.0_f32, pal.border))
                            .corner_radius(CornerRadius::same(10))
                            .inner_margin(Margin::symmetric(12, 10))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(t(
                                        lang,
                                        "Auto-Lock Brankas saat Idle",
                                        "Vault Auto-Lock on Inactivity",
                                    ))
                                    .size(12.5)
                                    .strong()
                                    .color(pal.text_primary),
                                );
                                ui.label(
                                    RichText::new(t(
                                        lang,
                                        "Kunci otomatis semua catatan terenkripsi setelah tidak ada aktivitas:",
                                        "Automatically re-lock unlocked encrypted notes after inactivity:",
                                    ))
                                    .size(11.2)
                                    .color(pal.text_secondary),
                                );
                                ui.add_space(6.0);
                                ui.horizontal(|ui| {
                                    for (mins, lbl_id, lbl_en) in [
                                        (0u32, "Nonaktif", "Off"),
                                        (5, "5 menit", "5 min"),
                                        (10, "10 menit", "10 min"),
                                        (15, "15 menit", "15 min"),
                                        (30, "30 menit", "30 min"),
                                    ] {
                                        let sel = self.store.vault_auto_lock_mins == mins;
                                        if ui
                                            .add(
                                                egui::Button::new(
                                                    RichText::new(t(lang, lbl_id, lbl_en))
                                                        .size(11.5)
                                                        .strong()
                                                        .color(if sel {
                                                            Color32::WHITE
                                                        } else {
                                                            pal.text_primary
                                                        }),
                                                )
                                                .fill(if sel { pal.accent } else { pal.bg_input })
                                                .stroke(Stroke::new(1.0_f32, pal.border))
                                                .corner_radius(CornerRadius::same(7)),
                                            )
                                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                                            .clicked()
                                        {
                                            self.store.vault_auto_lock_mins = mins;
                                            self.dirty = true;
                                            self.save_now();
                                        }
                                    }
                                });
                            });

                        if let Some(res) = status {
                            ui.add_space(8.0);
                            match res {
                                Ok(msg) => {
                                    ui.label(
                                        RichText::new(msg.as_str())
                                            .size(11.5)
                                            .strong()
                                            .color(pal.emerald),
                                    );
                                }
                                Err(err) => {
                                    ui.label(
                                        RichText::new(err.as_str())
                                            .size(11.5)
                                            .strong()
                                            .color(pal.danger),
                                    );
                                }
                            }
                        }

                        ui.add_space(12.0);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(t(lang, "Selesai", "Done"))
                                            .size(12.0)
                                            .strong()
                                            .color(Color32::WHITE),
                                    )
                                    .fill(pal.accent)
                                    .corner_radius(CornerRadius::same(8)),
                                )
                                .clicked()
                            {
                                keep_open = false;
                            }
                        });
                    }

                    Modal::About => {
                        ui.vertical_centered(|ui| {
                            if let Some(tex) = &self.header_icon {
                                ui.add(
                                    egui::Image::new((tex.id(), Vec2::splat(72.0)))
                                        .corner_radius(CornerRadius::same(16)),
                                );
                            }
                            ui.add_space(10.0);
                            ui.label(
                                RichText::new("My Only Notes")
                                    .size(22.0)
                                    .strong()
                                    .color(pal.text_primary),
                            );
                            #[cfg(target_os = "windows")]
                            let os_label = "Windows";
                            #[cfg(target_os = "macos")]
                            let os_label = "macOS";
                            #[cfg(target_os = "linux")]
                            let os_label = "Ubuntu / Linux";
                            #[cfg(not(any(
                                target_os = "windows",
                                target_os = "macos",
                                target_os = "linux"
                            )))]
                            let os_label = "Desktop";
                            ui.label(
                                RichText::new(format!(
                                    "Versi {}  •  Native Rust untuk {os_label}",
                                    env!("CARGO_PKG_VERSION")
                                ))
                                .size(12.5)
                                .color(pal.text_muted),
                            );
                            ui.add_space(10.0);
                            Frame::new()
                                .fill(pal.accent_soft)
                                .corner_radius(CornerRadius::same(10))
                                .inner_margin(Margin::symmetric(14, 6))
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new("Dibuat oleh Abdul Rachmat")
                                            .size(13.5)
                                            .strong()
                                            .color(pal.accent),
                                    );
                                });
                            ui.add_space(14.0);
                            ui.label(
                                RichText::new(
                                    "Aplikasi buku catatan modern ala OneNote dengan enkripsi AES-256-GCM, sortir impor otomatis 100% offline, rich editor & tampilan Split, dukungan emoji berwarna, gambar lokal, pengingat waktu, serta integrasi opsional Claude AI.",
                                )
                                .size(12.5)
                                .color(pal.text_secondary),
                            );
                            ui.add_space(12.0);
                            Frame::new()
                                .fill(pal.bg_input)
                                .stroke(Stroke::new(1.0_f32, pal.border))
                                .corner_radius(CornerRadius::same(8))
                                .inner_margin(Margin::symmetric(12, 8))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.label(
                                        RichText::new(format!(
                                            "Lokasi data aman (sistem): {}",
                                            self.data_file
                                                .parent()
                                                .map(|p| p.display().to_string())
                                                .unwrap_or_default()
                                        ))
                                        .size(11.0)
                                        .color(pal.text_muted),
                                    );
                                });
                        });
                        ui.add_space(16.0);
                        ui.allocate_ui_with_layout(
                            Vec2::new(ui.available_width(), 38.0),
                            Layout::right_to_left(Align::Center),
                            |ui| {
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new("Tutup")
                                                .size(13.0)
                                                .strong()
                                                .color(Color32::WHITE),
                                        )
                                        .fill(pal.accent)
                                        .stroke(Stroke::NONE)
                                        .corner_radius(CornerRadius::same(9))
                                        .min_size(Vec2::new(92.0, 36.0)),
                                    )
                                    .clicked()
                                {
                                    keep_open = false;
                                }
                            },
                        );
                    }
                }
            });

        if keep_open {
            self.modal = Some(modal);
        }
        if trigger_scan_folder {
            self.trigger_smart_scan_folder(ctx);
        }
        if trigger_scan_files {
            self.trigger_smart_scan_files(ctx);
        }
        if trigger_scan_ubuntu {
            self.trigger_smart_scan_ubuntu(ctx);
        }
        if let Some(pidx) = trigger_claude_gen {
            self.trigger_claude_generate(ctx, pidx);
        }
        if trigger_backup_now {
            self.trigger_backup_save(ctx);
        }
        if let Some(mode) = trigger_restore_now {
            self.trigger_backup_restore(ctx, mode);
        }
        if trigger_stt_record {
            self.start_stt_live(ctx);
        }
        if trigger_stt_file {
            self.trigger_stt_transcribe_file(ctx);
        }
        if trigger_stt_install_now {
            self.trigger_stt_install(ctx);
        }
    }

    /// Sleek UX bottom bar showing Today's Focus progress bar + daily/session random quote.
    fn render_bottom_bar(&mut self, ctx: &egui::Context, pal: &Palette) {
        let lang = self.store.lang;
        let bar_bg = if pal.dark {
            Color32::from_rgb(20, 24, 34)
        } else {
            Color32::from_rgb(245, 244, 252)
        };
        let focus_target: u32 = 4;
        let focus_done = self.coolby.pomodoro.completed_focus;
        let live_frac = if self.coolby.pomodoro.running && !self.coolby.pomodoro.is_break {
            self.coolby.pomodoro.progress()
        } else {
            0.0
        };
        let progress = ((focus_done as f32 + live_frac) / focus_target as f32).clamp(0.0, 1.0);
        let (board_done, board_total) = board::board_progress(&self.store);
        let quote = DAILY_QUOTES[self.daily_quote_idx % DAILY_QUOTES.len()];

        egui::TopBottomPanel::bottom("ux_bottom_bar")
            .exact_height(32.0)
            .frame(
                Frame::new()
                    .fill(bar_bg)
                    .stroke(Stroke::new(1.0_f32, pal.border))
                    .inner_margin(Margin::symmetric(14, 0)),
            )
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    // Left: Today's Focus icon + label + smooth pill progress bar
                    let focus_accent = Color32::from_rgb(139, 92, 246);
                    let track_bg = if pal.dark {
                        Color32::from_rgba_unmultiplied(139, 92, 246, 48)
                    } else {
                        Color32::from_rgb(218, 210, 248)
                    };

                    let (ic_rect, ic_resp) =
                        ui.allocate_exact_size(Vec2::splat(16.0), Sense::click());
                    draw_focus_target_icon(ui.painter(), ic_rect, focus_accent);

                    let focus_lbl = match lang {
                        Lang::Id => format!("Fokus Hari Ini : {focus_done} / {focus_target} sesi"),
                        Lang::En => format!("Today's Focus : {focus_done} / {focus_target} sessions"),
                    };
                    let lbl_resp = ui
                        .add(
                            egui::Label::new(
                                RichText::new(focus_lbl)
                                    .size(11.5)
                                    .strong()
                                    .color(pal.text_primary),
                            )
                            .selectable(false)
                            .sense(Sense::click()),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(t(
                            lang,
                            "Klik untuk membuka Pomodoro Focus di Home",
                            "Click to open Pomodoro Focus on Home",
                        ));

                    ui.add_space(4.0);
                    let (bar_rect, bar_resp) =
                        ui.allocate_exact_size(Vec2::new(112.0, 7.0), Sense::click());
                    ui.painter()
                        .rect_filled(bar_rect, CornerRadius::same(4), track_bg);
                    let fill_w = if progress > 0.0 {
                        (bar_rect.width() * progress).max(7.0)
                    } else {
                        0.0
                    };
                    if fill_w > 0.0 {
                        let fill_rect = Rect::from_min_size(
                            bar_rect.min,
                            Vec2::new(fill_w, bar_rect.height()),
                        );
                        ui.painter()
                            .rect_filled(fill_rect, CornerRadius::same(4), focus_accent);
                    }
                    if ic_resp
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                        || lbl_resp.clicked()
                        || bar_resp
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                    {
                        self.show_home = true;
                        self.show_board = false;
                        self.home_state.active_tool = Some(home::ActiveTool::Pomodoro);
                    }

                    if board_total > 0 {
                        ui.add_space(8.0);
                        ui.label(RichText::new("•").size(11.0).color(pal.text_muted));
                        ui.add_space(4.0);
                        let b_resp = ui
                            .add(
                                egui::Label::new(
                                    RichText::new(format!("Board: {board_done}/{board_total}"))
                                        .size(11.0)
                                        .color(pal.text_secondary),
                                )
                                .selectable(false)
                                .sense(Sense::click()),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(t(lang, "Buka Kanban Board", "Open Kanban Board"));
                        if b_resp.clicked() {
                            self.show_board = true;
                            self.show_home = false;
                        }
                    }

                    // Middle: Compact Now Playing Mini-Player (Spotify / YouTube / VLC)
                    music::render_bottom_mini_player(ui, ctx, pal, lang, &mut self.music);

                    // Right: Stylized quote icon + random daily/session inspirational words
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let q_resp = ui
                            .add(
                                egui::Label::new(
                                    RichText::new(quote)
                                        .size(11.6)
                                        .italics()
                                        .color(pal.text_secondary),
                                )
                                .selectable(false)
                                .sense(Sense::click()),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(t(
                                lang,
                                "Klik untuk menampilkan kata inspirasi lainnya",
                                "Click for another inspiring quote",
                            ));
                        ui.label(
                            RichText::new("❝")
                                .size(13.5)
                                .strong()
                                .color(focus_accent.linear_multiply(0.8)),
                        );
                        if q_resp.clicked() {
                            self.daily_quote_idx =
                                (self.daily_quote_idx + 1) % DAILY_QUOTES.len();
                        }
                    });
                });
            });
    }

    fn render_coolby_overlay(&mut self, ctx: &egui::Context, pal: &Palette, draw_avatar: bool) {
        let lang = self.store.lang;
        let mut upcoming = Vec::new();
        for book in &self.store.books {
            for sec in &book.sections {
                if sec.is_divider {
                    continue;
                }
                for page in &sec.pages {
                    if let Some(rem) = &page.reminder {
                        if !rem.fired {
                            upcoming.push((
                                book.id.clone(),
                                sec.id.clone(),
                                page.id.clone(),
                                page.title.clone(),
                                rem.at.clone(),
                            ));
                        }
                    }
                }
            }
        }
        upcoming.sort_by(|a, b| a.4.cmp(&b.4));

        let fired_clone = self.fired_reminder_banner.clone();
        let ev = self.coolby.render(
            ctx,
            pal,
            lang,
            self.store.coolby_float_on_close,
            &upcoming,
            fired_clone.as_ref(),
            self.shot_path.is_none(),
            draw_avatar,
        );

        if let Some(ev) = ev {
            match ev {
                coolby::CoolbyEvent::CreateQuickNote { title, body } => {
                    let target_book_id = self
                        .selected_book
                        .clone()
                        .or_else(|| self.store.books.first().map(|b| b.id.clone()));
                    if let Some(bid) = target_book_id {
                        let page = model::new_page(title, body);
                        let pid = page.id.clone();
                        let mut target_sid = self.selected_section.clone();
                        if let Some(b) = self.store.books.iter_mut().find(|b| b.id == bid) {
                            let sec_idx = target_sid
                                .as_deref()
                                .and_then(|sid| {
                                    b.sections
                                        .iter()
                                        .position(|s| s.id == sid && !s.is_divider)
                                })
                                .or_else(|| b.sections.iter().position(|s| !s.is_divider));
                            if let Some(idx) = sec_idx {
                                let s = &mut b.sections[idx];
                                target_sid = Some(s.id.clone());
                                s.pages.insert(0, page);
                            }
                        }
                        self.selected_book = Some(bid);
                        if let Some(sid) = target_sid {
                            self.selected_section = Some(sid);
                        }
                        self.select_page(Some(pid));
                        self.editor_mode = EditorMode::Editor;
                        self.dirty = true;
                        self.save_now();
                        self.show_toast(
                            t(
                                lang,
                                "Catatan cepat dari Coolby tersimpan.",
                                "Quick note from Coolby saved.",
                            ),
                            false,
                        );
                    }
                }
                coolby::CoolbyEvent::CreateQuickReminder { minutes, text } => {
                    let due = (chrono::Local::now() + chrono::Duration::minutes(minutes))
                        .format("%Y-%m-%d %H:%M")
                        .to_string();
                    let rem = model::PageReminder {
                        at: due.clone(),
                        note: text.clone(),
                        fired: false,
                    };
                    if let Some(p) = self.current_page_mut() {
                        p.reminder = Some(rem);
                        p.updated = Some(model::now_stamp());
                    } else if let Some(b) = self.store.books.first_mut() {
                        if let Some(s) = b.sections.iter_mut().find(|s| !s.is_divider) {
                            let mut p = model::new_page(
                                format!("{}: {text}", t(lang, "Pengingat", "Reminder")),
                                &text,
                            );
                            p.reminder = Some(rem);
                            let pid = p.id.clone();
                            let bid = b.id.clone();
                            let sid = s.id.clone();
                            s.pages.insert(0, p);
                            self.selected_book = Some(bid);
                            self.selected_section = Some(sid);
                            self.select_page(Some(pid));
                        }
                    }
                    self.dirty = true;
                    self.save_now();
                    self.show_toast(
                        match lang {
                            Lang::Id => format!("Pengingat Coolby diatur untuk {due}"),
                            Lang::En => format!("Coolby reminder set for {due}"),
                        },
                        false,
                    );
                }
                coolby::CoolbyEvent::OpenReminderPage {
                    book_id,
                    sec_id,
                    page_id,
                } => {
                    self.selected_book = Some(book_id);
                    self.selected_section = Some(sec_id);
                    self.select_page(Some(page_id));
                    self.fired_reminder_banner = None;
                }
                coolby::CoolbyEvent::OpenFullReminderModal => {
                    self.open_reminder_modal();
                }
                coolby::CoolbyEvent::DetachToDesktop => {
                    coolby::spawn_floating_desktop_pet();
                    self.coolby_floating_active = true;
                    self.show_toast(
                        t(
                            lang,
                            "Coolby kini melayang Always-on-Top di desktop Anda!",
                            "Coolby is now floating Always-on-Top on your desktop!",
                        ),
                        false,
                    );
                }
                coolby::CoolbyEvent::ToggleFloatOnClose(val) => {
                    self.store.coolby_float_on_close = val;
                    self.dirty = true;
                    self.save_now();
                    self.show_toast(
                        if val {
                            t(
                                lang,
                                "Coolby akan tetap melayang saat My Only Notes ditutup.",
                                "Coolby will stay floating when My Only Notes closes.",
                            )
                        } else {
                            t(
                                lang,
                                "Coolby ikut ditutup bersama My Only Notes.",
                                "Coolby will close together with My Only Notes.",
                            )
                        },
                        false,
                    );
                }
                coolby::CoolbyEvent::HideCoolby => {
                    self.store.show_coolby = false;
                    self.dirty = true;
                    self.save_now();
                    self.show_toast(
                        t(
                            lang,
                            "Coolby disembunyikan. Tampilkan kembali lewat Menu.",
                            "Coolby hidden. Show again from Menu.",
                        ),
                        false,
                    );
                }
            }
        }
    }

    fn render_drag_overlay(&mut self, ctx: &egui::Context, pal: &Palette) {
        let label_info = if let Some((_, _, title)) = &self.dragging_page {
            Some((title.clone(), "Lepaskan di Buku atau Bagian"))
        } else if let Some((_, _, name)) = &self.dragging_section {
            Some((format!("Bagian: {name}"), "Lepaskan di Buku tujuan"))
        } else {
            None
        };

        let Some((title, subtitle)) = label_info else {
            return;
        };

        ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
        if let Some(pos) = ctx.input(|i| i.pointer.hover_pos().or(i.pointer.interact_pos())) {
            egui::Area::new(Id::new("drag_ghost_overlay"))
                .fixed_pos(Pos2::new(pos.x + 14.0, pos.y + 12.0))
                .order(egui::Order::Tooltip)
                .interactable(false)
                .show(ctx, |ui| {
                    Frame::new()
                        .fill(pal.bg_modal)
                        .stroke(Stroke::new(1.5_f32, pal.accent))
                        .corner_radius(CornerRadius::same(10))
                        .inner_margin(Margin::symmetric(12, 8))
                        .shadow(ctx.style().visuals.popup_shadow)
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(truncate_chars(&title, 34))
                                    .size(13.0)
                                    .strong()
                                    .color(pal.text_primary),
                            );
                            ui.label(
                                RichText::new(subtitle)
                                    .size(11.0)
                                    .color(pal.accent),
                            );
                        });
                });
        }

        // Release drag if pointer was released outside any drop target
        if ctx.input(|i| i.pointer.any_released() || !i.pointer.primary_down()) {
            self.dragging_page = None;
            self.dragging_section = None;
        }
    }

    fn render_toast(&mut self, ctx: &egui::Context, pal: &Palette) {
        let Some(toast) = &self.toast else {
            return;
        };
        if Instant::now() >= toast.until {
            self.toast = None;
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(200));

        let text = toast.text.clone();
        let is_err = toast.is_error;
        let mut dismiss = false;
        // Keep flash banner neatly positioned at bottom-right without colliding with Coolby or squishing!
        let y_off = if self.store.show_coolby && !self.coolby_floating_active {
            -152.0
        } else {
            -22.0
        };
        let desired_w = (text.chars().count() as f32 * 7.2 + 76.0).clamp(240.0, 420.0);

        egui::Area::new(Id::new("toast_overlay"))
            .anchor(Align2::RIGHT_BOTTOM, Vec2::new(-20.0, y_off))
            .order(egui::Order::Tooltip)
            .show(ctx, |ui| {
                let (accent_col, fg) = if is_err {
                    (pal.danger, pal.danger)
                } else {
                    (pal.emerald, pal.text_primary)
                };
                Frame::new()
                    .fill(pal.bg_modal)
                    .stroke(Stroke::new(1.1_f32, accent_col.linear_multiply(0.75)))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(Margin::symmetric(14, 11))
                    .shadow(ctx.style().visuals.popup_shadow)
                    .show(ui, |ui| {
                        ui.set_min_width(desired_w);
                        ui.set_max_width(420.0);
                        ui.horizontal(|ui| {
                            let (dot_r, _) =
                                ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
                            ui.painter()
                                .circle_filled(dot_r.center(), 4.5, accent_col);
                            ui.add_space(4.0);
                            ui.add(
                                egui::Label::new(RichText::new(&text).size(12.8).color(fg)).wrap(),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new("×").size(14.0).color(pal.text_muted),
                                        )
                                        .frame(false),
                                    )
                                    .clicked()
                                {
                                    dismiss = true;
                                }
                            });
                        });
                    });
            });
        if dismiss {
            self.toast = None;
        }
    }
}

// ============================================================================
// CUSTOM WIDGETS & VECTOR ICONS
// ============================================================================

fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let mut bold_chain: Vec<String> = Vec::new();

    if let Some(bytes) = ubuntu::find_system_bold_font() {
        fonts.font_data.insert(
            "ubuntu_sys_bold".to_owned(),
            FontData::from_owned(bytes).into(),
        );
        bold_chain.push("ubuntu_sys_bold".to_owned());
    }

    if let Some(bytes) = ubuntu::find_system_font() {
        fonts
            .font_data
            .insert("ubuntu_sys".to_owned(), FontData::from_owned(bytes).into());
        if let Some(fam) = fonts.families.get_mut(&FontFamily::Proportional) {
            fam.insert(0, "ubuntu_sys".to_owned());
        }
        bold_chain.push("ubuntu_sys".to_owned());
    }

    // Inherit default proportional fallbacks so Bold never misses glyphs
    if let Some(prop) = fonts.families.get(&FontFamily::Proportional).cloned() {
        for f in prop {
            if !bold_chain.contains(&f) {
                bold_chain.push(f);
            }
        }
    }

    // Add Ubuntu symbol & emoji fallback fonts so symbols/emojis render cleanly even inside TextEdit
    for (name, bytes) in ubuntu::find_symbol_fallback_fonts() {
        fonts
            .font_data
            .insert(name.clone(), FontData::from_owned(bytes).into());
        if let Some(fam) = fonts.families.get_mut(&FontFamily::Proportional) {
            fam.push(name.clone());
        }
        if let Some(fam) = fonts.families.get_mut(&FontFamily::Monospace) {
            fam.push(name.clone());
        }
        bold_chain.push(name);
    }

    fonts
        .families
        .insert(FontFamily::Name("Bold".into()), bold_chain);
    ctx.set_fonts(fonts);
}

fn make_preview(text: &str, lang: Lang) -> String {
    let raw = if richtext::looks_like_html(text) {
        model::html_to_text(text)
    } else {
        text.to_string()
    };
    let no_vs = emoji::strip_tofu_variation_selectors(&raw);
    let cleaned = no_vs
        .lines()
        .map(|l| l.trim().trim_start_matches('#').trim())
        .filter(|l| !l.is_empty() && *l != "---")
        .take(2)
        .collect::<Vec<_>>()
        .join(" ");
    let mut s: String = cleaned.chars().take(72).collect();
    if cleaned.chars().count() > 72 {
        s.push('…');
    }
    if s.is_empty() {
        t(lang, "Catatan kosong", "Empty note").into()
    } else {
        s
    }
}

fn sidebar_divider_row(
    ui: &mut egui::Ui,
    pal: &Palette,
    name: &str,
    color: Color32,
) -> egui::Response {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 20.0), Sense::click());
    let y = rect.center().y;
    let label = name.to_uppercase();
    let p = ui.painter();

    // Small colored pill dot + uppercase divider title + horizontal rule line
    p.rect_filled(
        Rect::from_min_size(Pos2::new(rect.left() + 5.0, y - 3.0), Vec2::new(2.5, 6.0)),
        CornerRadius::same(2),
        color,
    );
    let galley = p.layout_no_wrap(label, FontId::proportional(9.4), pal.text_muted);
    let text_w = galley.size().x;
    p.galley(
        Pos2::new(rect.left() + 12.0, y - galley.size().y * 0.5),
        galley,
        pal.text_muted,
    );
    let line_x = (rect.left() + 17.0 + text_w).min(rect.right() - 8.0);
    if line_x < rect.right() - 5.0 {
        p.line_segment(
            [Pos2::new(line_x, y), Pos2::new(rect.right() - 5.0, y)],
            Stroke::new(1.0_f32, pal.border_strong),
        );
    }
    resp
}

#[allow(clippy::too_many_arguments)]
fn sidebar_row(
    ui: &mut egui::Ui,
    pal: &Palette,
    name: &str,
    count: usize,
    color: Color32,
    icon_key: Option<&str>,
    active: bool,
    is_section: bool,
    indent: f32,
    collapse_state: Option<bool>,
    can_drop: bool,
    pointer_pos: Option<Pos2>,
) -> (egui::Response, bool, bool) {
    let w = ui.available_width();
    let sense = if is_section {
        Sense::click_and_drag()
    } else {
        Sense::click()
    };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 26.0), sense);
    let hovered_drop = can_drop && pointer_pos.map(|p| rect.contains(p)).unwrap_or(false);

    // Subtle tree connector for sub-sections (Sub-Bab)
    if indent > 0.0 {
        let gx = rect.left() + indent * 0.42;
        ui.painter().line_segment(
            [Pos2::new(gx, rect.top()), Pos2::new(gx, rect.center().y)],
            Stroke::new(1.1_f32, pal.border_strong),
        );
        ui.painter().line_segment(
            [
                Pos2::new(gx, rect.center().y),
                Pos2::new(rect.left() + indent - 2.0, rect.center().y),
            ],
            Stroke::new(1.1_f32, pal.border_strong),
        );
    }

    let row_rect = Rect::from_min_max(Pos2::new(rect.left() + indent, rect.top()), rect.max);

    let bg = if hovered_drop {
        pal.accent_soft
    } else if active {
        pal.bg_card_active
    } else if resp.hovered() {
        pal.bg_card_hover
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(row_rect, CornerRadius::same(7), bg);
    if hovered_drop {
        ui.painter().rect_stroke(
            row_rect,
            CornerRadius::same(7),
            Stroke::new(1.8_f32, pal.accent),
            egui::StrokeKind::Inside,
        );
    } else if active {
        ui.painter().rect_stroke(
            row_rect,
            CornerRadius::same(7),
            Stroke::new(1.0_f32, pal.accent.linear_multiply(0.45)),
            egui::StrokeKind::Inside,
        );
    }

    let mut chevron_clicked = false;
    let mut left_cursor = row_rect.left() + 8.0;

    // Optional collapse toggle arrow for parent sections that contain sub-sections
    if let Some(collapsed) = collapse_state {
        let chev_rect = Rect::from_center_size(
            Pos2::new(left_cursor + 3.5, row_rect.center().y),
            Vec2::new(12.0, 18.0),
        );
        let c = chev_rect.center();
        let tri = if collapsed {
            vec![
                Pos2::new(c.x - 2.2, c.y - 3.5),
                Pos2::new(c.x - 2.2, c.y + 3.5),
                Pos2::new(c.x + 3.0, c.y),
            ]
        } else {
            vec![
                Pos2::new(c.x - 3.5, c.y - 2.2),
                Pos2::new(c.x + 3.5, c.y - 2.2),
                Pos2::new(c.x, c.y + 3.0),
            ]
        };
        ui.painter().add(egui::Shape::convex_polygon(
            tri,
            pal.text_muted,
            Stroke::NONE,
        ));
        if resp.clicked() {
            if let Some(pos) = resp.interact_pointer_pos() {
                if chev_rect.expand(3.0).contains(pos) {
                    chevron_clicked = true;
                }
            }
        }
        left_cursor += 11.0;
    }

    let icon_rect = Rect::from_center_size(
        Pos2::new(left_cursor + 6.0, row_rect.center().y),
        Vec2::splat(12.5),
    );
    if is_section {
        let ic_col = if active { pal.text_primary } else { color };
        draw_section_icon(ui.painter(), icon_rect, ic_col, icon_key, name);
        left_cursor += 17.5;
    } else {
        let ic_col = if active { pal.text_primary } else { pal.text_secondary };
        draw_book_icon(ui.painter(), icon_rect, ic_col, active);
        left_cursor += 17.5;
    }

    let text_color = if active || hovered_drop {
        pal.text_primary
    } else {
        pal.text_secondary
    };
    let name_font = FontId::proportional(if indent > 0.0 { 11.5 } else { 12.2 });
    let max_name_w = (row_rect.right() - left_cursor - 30.0).max(24.0);
    let display_name = fit_text_to_width(ui, name, name_font.clone(), max_name_w);
    ui.painter().text(
        Pos2::new(left_cursor, row_rect.center().y),
        Align2::LEFT_CENTER,
        display_name,
        name_font,
        text_color,
    );

    // Count pill on right
    let badge_rect = Rect::from_center_size(
        Pos2::new(row_rect.right() - 15.0, row_rect.center().y),
        Vec2::new(20.0, 16.0),
    );
    ui.painter().rect_filled(
        badge_rect,
        CornerRadius::same(8),
        if active || hovered_drop {
            pal.accent_soft
        } else {
            pal.bg_input
        },
    );
    ui.painter().text(
        badge_rect.center(),
        Align2::CENTER_CENTER,
        count.to_string(),
        FontId::proportional(10.0),
        if active || hovered_drop {
            pal.accent
        } else {
            pal.text_muted
        },
    );

    (resp.on_hover_cursor(egui::CursorIcon::PointingHand), hovered_drop, chevron_clicked)
}

#[allow(clippy::too_many_arguments)]
fn page_card(
    ui: &mut egui::Ui,
    pal: &Palette,
    title: &str,
    preview: &str,
    date: &str,
    locked: bool,
    unlocked: bool,
    pinned: bool,
    note_color: Option<Color32>,
    active: bool,
    is_dragging: bool,
) -> egui::Response {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 74.0), Sense::click_and_drag());

    // Blend subtle card tint if the user colored this note!
    let base_bg = if is_dragging {
        pal.bg_input
    } else if active {
        pal.bg_card_active
    } else if resp.hovered() {
        pal.bg_card_hover
    } else {
        pal.bg_card
    };
    let bg = if let Some(nc) = note_color {
        let alpha = if pal.dark { 0.14 } else { 0.10 };
        Color32::from_rgb(
            (base_bg.r() as f32 * (1.0 - alpha) + nc.r() as f32 * alpha) as u8,
            (base_bg.g() as f32 * (1.0 - alpha) + nc.g() as f32 * alpha) as u8,
            (base_bg.b() as f32 * (1.0 - alpha) + nc.b() as f32 * alpha) as u8,
        )
    } else {
        base_bg
    };

    let stroke = if is_dragging {
        Stroke::new(1.5_f32, pal.accent.linear_multiply(0.6))
    } else if active {
        Stroke::new(1.5_f32, note_color.unwrap_or(pal.accent))
    } else if let Some(nc) = note_color {
        Stroke::new(1.0_f32, nc.linear_multiply(0.5))
    } else {
        Stroke::new(1.0_f32, pal.border)
    };
    ui.painter().rect_filled(rect, CornerRadius::same(12), bg);
    ui.painter()
        .rect_stroke(rect, CornerRadius::same(12), stroke, egui::StrokeKind::Inside);

    // Vibrant left accent stripe for colored notes (subtle when active purple already frames card)
    let left_pad = if let Some(nc) = note_color {
        let stripe = Rect::from_min_size(
            Pos2::new(rect.left() + 5.0, rect.top() + 10.0),
            Vec2::new(3.5, rect.height() - 20.0),
        );
        ui.painter().rect_filled(stripe, CornerRadius::same(2), nc);
        16.0
    } else {
        14.0
    };

    // Right-side crisp vector icons (Violet Pushpin + Emerald Lock)
    let mut right_used = 12.0;
    if locked {
        let lr = Rect::from_min_size(
            Pos2::new(rect.right() - right_used - 13.0, rect.top() + 10.0),
            Vec2::splat(13.0),
        );
        draw_lock_icon(ui.painter(), lr, pal.emerald, !unlocked);
        right_used += 18.0;
    }
    if pinned {
        let pr = Rect::from_min_size(
            Pos2::new(rect.right() - right_used - 14.0, rect.top() + 9.0),
            Vec2::splat(14.0),
        );
        draw_pin_icon(ui.painter(), pr, pal.accent);
        right_used += 20.0;
    }

    let title_x = rect.left() + left_pad;
    let max_t = ((w - left_pad - right_used - 6.0) / 7.8).max(8.0) as usize;
    ui.painter().text(
        Pos2::new(title_x, rect.top() + 10.0),
        Align2::LEFT_TOP,
        truncate_chars(title, max_t),
        FontId::proportional(13.5),
        pal.text_primary,
    );

    let max_p = ((w - left_pad - 12.0) / 6.7).max(12.0) as usize;
    ui.painter().text(
        Pos2::new(title_x, rect.top() + 31.0),
        Align2::LEFT_TOP,
        truncate_chars(preview, max_p),
        FontId::proportional(11.5),
        if locked && !unlocked {
            pal.emerald
        } else {
            pal.text_secondary
        },
    );

    // Truncate so a long "Updated ... • Reminder ..." tag never leaks past the card edge.
    let max_date = ((w - left_pad - 12.0) / 5.8).max(10.0) as usize;
    ui.painter().text(
        Pos2::new(title_x, rect.bottom() - 10.0),
        Align2::LEFT_BOTTOM,
        truncate_chars(date, max_date),
        FontId::proportional(10.5),
        pal.text_muted,
    );

    resp
}

fn small_plus_btn(ui: &mut egui::Ui, pal: &Palette, tip: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::click());
    let bg = if resp.hovered() {
        pal.accent_soft
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(rect, CornerRadius::same(6), bg);
    let c = if resp.hovered() {
        pal.accent
    } else {
        pal.text_secondary
    };
    let mid = rect.center();
    ui.painter().line_segment(
        [Pos2::new(mid.x - 5.0, mid.y), Pos2::new(mid.x + 5.0, mid.y)],
        Stroke::new(1.6_f32, c),
    );
    ui.painter().line_segment(
        [Pos2::new(mid.x, mid.y - 5.0), Pos2::new(mid.x, mid.y + 5.0)],
        Stroke::new(1.6_f32, c),
    );
    resp.on_hover_text(tip)
}

fn icon_btn(
    ui: &mut egui::Ui,
    pal: &Palette,
    tip: &str,
    draw_fn: impl FnOnce(&egui::Painter, Rect, Color32),
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(32.0), Sense::click());
    let bg = if resp.hovered() {
        pal.bg_card_hover
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(rect, CornerRadius::same(8), bg);
    draw_fn(ui.painter(), rect.shrink(8.0), pal.text_secondary);
    resp.on_hover_text(tip)
}

fn pill_icon_btn(
    ui: &mut egui::Ui,
    pal: &Palette,
    label: &str,
    bg: Color32,
    fg: Color32,
    tip: &str,
    draw_fn: impl FnOnce(&egui::Painter, Rect, Color32),
) -> egui::Response {
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), FontId::proportional(12.5), fg);
    let w = (galley.size().x + 42.0).max(82.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 34.0), Sense::click());
    let fill = if resp.hovered() {
        pal.bg_card_hover
    } else {
        bg
    };
    ui.painter().rect_filled(rect, CornerRadius::same(10), fill);
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(10),
        Stroke::new(1.0_f32, pal.border),
        egui::StrokeKind::Inside,
    );
    let content_w = 14.0 + 6.0 + galley.size().x;
    let start_x = rect.center().x - content_w * 0.5;
    let icon_rect = Rect::from_center_size(
        Pos2::new(start_x + 7.0, rect.center().y),
        Vec2::splat(14.0),
    );
    draw_fn(ui.painter(), icon_rect, fg);
    ui.painter().galley(
        Pos2::new(start_x + 20.0, rect.center().y - galley.size().y * 0.5),
        galley,
        fg,
    );
    resp.on_hover_text(tip)
}

fn styled_input_field(
    ui: &mut egui::Ui,
    pal: &Palette,
    label: &str,
    hint: &str,
    value: &mut String,
    request_focus: bool,
) -> bool {
    ui.label(RichText::new(label).size(12.5).color(pal.text_secondary));
    ui.add_space(4.0);
    let mut enter = false;
    Frame::new()
        .fill(pal.bg_input)
        .stroke(Stroke::new(1.0_f32, pal.border_strong))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(12, 9))
        .show(ui, |ui| {
            let te = ui.add(
                TextEdit::singleline(value)
                    .hint_text(RichText::new(hint).color(pal.text_muted))
                    .frame(false)
                    .desired_width(f32::INFINITY),
            );
            if request_focus {
                te.request_focus();
            }
            if te.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                enter = true;
            }
        });
    enter
}

fn styled_password_field(
    ui: &mut egui::Ui,
    pal: &Palette,
    label: &str,
    value: &mut String,
    show: bool,
    request_focus: bool,
) -> bool {
    ui.label(RichText::new(label).size(12.5).color(pal.text_secondary));
    ui.add_space(4.0);
    let mut enter = false;
    Frame::new()
        .fill(pal.bg_input)
        .stroke(Stroke::new(1.0_f32, pal.border_strong))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(12, 9))
        .show(ui, |ui| {
            let te = ui.add(
                TextEdit::singleline(value)
                    .password(!show)
                    .frame(false)
                    .desired_width(f32::INFINITY),
            );
            if request_focus {
                te.request_focus();
            }
            if te.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                enter = true;
            }
        });
    enter
}

fn color_picker_row(ui: &mut egui::Ui, pal: &Palette, selected_hex: &mut String) {
    ui.label(
        RichText::new("Warna aksen")
            .size(12.5)
            .color(pal.text_secondary),
    );
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        for (name, hex) in SWATCH_COLORS {
            let col = parse_hex(hex);
            let is_sel = selected_hex.eq_ignore_ascii_case(hex);
            let (rect, resp) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
            if is_sel {
                ui.painter().circle_stroke(
                    rect.center(),
                    13.0,
                    Stroke::new(2.0_f32, pal.text_primary),
                );
            }
            ui.painter().circle_filled(rect.center(), 9.5, col);
            if resp.on_hover_text(*name).clicked() {
                *selected_hex = (*hex).to_string();
            }
        }
    });
}

fn icon_picker_row(
    ui: &mut egui::Ui,
    pal: &Palette,
    lang: Lang,
    accent_color: Color32,
    selected_icon: &mut String,
) {
    ui.label(
        RichText::new(t(lang, "Ikon bagian", "Section icon"))
            .size(12.5)
            .color(pal.text_secondary),
    );
    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
        for (key, label) in SECTION_ICONS {
            let is_sel = selected_icon.eq_ignore_ascii_case(key);
            let (rect, resp) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::click());
            let bg = if is_sel {
                pal.accent_soft
            } else if resp.hovered() {
                pal.bg_card_hover
            } else {
                pal.bg_input
            };
            ui.painter().rect_filled(rect, CornerRadius::same(8), bg);
            ui.painter().rect_stroke(
                rect,
                CornerRadius::same(8),
                Stroke::new(
                    if is_sel { 1.5_f32 } else { 1.0_f32 },
                    if is_sel { pal.accent } else { pal.border },
                ),
                egui::StrokeKind::Inside,
            );
            if *key == "auto" {
                ui.painter().text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    "A",
                    FontId::proportional(12.0),
                    if is_sel { pal.accent } else { pal.text_secondary },
                );
            } else {
                draw_section_icon(
                    ui.painter(),
                    rect.shrink(7.5),
                    if is_sel { accent_color } else { pal.text_secondary },
                    Some(key),
                    "",
                );
            }
            if resp.on_hover_text(*label).clicked() {
                *selected_icon = (*key).to_string();
            }
        }
    });
}

fn modal_footer_buttons(
    ui: &mut egui::Ui,
    pal: &Palette,
    primary_label: &str,
    primary_color: Color32,
    enabled: bool,
    keep_open: &mut bool,
) -> bool {
    let mut submitted = false;
    ui.allocate_ui_with_layout(
        Vec2::new(ui.available_width(), 38.0),
        Layout::right_to_left(Align::Center),
        |ui| {
            let primary = egui::Button::new(
                RichText::new(primary_label)
                    .size(13.5)
                    .strong()
                    .color(Color32::WHITE),
            )
            .fill(if enabled {
                primary_color
            } else {
                pal.border_strong
            })
            .stroke(Stroke::NONE)
            .corner_radius(CornerRadius::same(9))
            .min_size(Vec2::new(108.0, 36.0));
            if ui.add_enabled(enabled, primary).clicked() {
                submitted = true;
            }

            let cancel = egui::Button::new(
                RichText::new("Batal")
                    .size(13.5)
                    .color(pal.text_secondary),
            )
            .fill(pal.bg_card)
            .stroke(Stroke::new(1.0_f32, pal.border))
            .corner_radius(CornerRadius::same(9))
            .min_size(Vec2::new(82.0, 36.0));
            if ui.add(cancel).clicked() {
                *keep_open = false;
            }
        },
    );
    submitted
}

fn stat_pill(ui: &mut egui::Ui, text: &str, bg: Color32, fg: Color32) {
    Frame::new()
        .fill(bg)
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(8, 3))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(11.0).strong().color(fg));
        });
}

fn char_to_byte_idx(s: &str, char_idx: usize) -> usize {
    s.char_indices()
        .nth(char_idx)
        .map(|(b, _)| b)
        .unwrap_or(s.len())
}

/// Finds the `(start_char, end_char)` word boundaries around `char_idx`.
fn word_bounds_at(text: &str, char_idx: usize) -> (usize, usize) {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() {
        return (0, 0);
    }
    let idx = char_idx.min(chars.len().saturating_sub(1));
    let is_word = |c: char| c.is_alphanumeric() || c == '_' || c == '-';
    if !is_word(chars[idx]) {
        return (idx, (idx + 1).min(chars.len()));
    }
    let mut start = idx;
    while start > 0 && is_word(chars[start - 1]) {
        start -= 1;
    }
    let mut end = idx + 1;
    while end < chars.len() && is_word(chars[end]) {
        end += 1;
    }
    (start, end)
}

/// Enhances `egui::TextEdit` so double-clicking a word immediately selects it AND keeping the
/// mouse button pressed while dragging left or right smoothly expands the selection word-by-word!
#[allow(clippy::too_many_arguments)]
fn handle_word_drag_selection(
    ui: &egui::Ui,
    text: &str,
    resp: &egui::Response,
    galley: &std::sync::Arc<egui::Galley>,
    galley_pos: Pos2,
    cursor_range: Option<egui::text::CursorRange>,
    anchor: &mut Option<(usize, usize)>,
    state: &mut egui::text_edit::TextEditState,
    editor_cursor: &mut Option<(usize, usize)>,
) -> bool {
    let primary_down = ui.ctx().input(|i| i.pointer.primary_down());
    let ptr = ui
        .ctx()
        .input(|i| i.pointer.interact_pos().or(i.pointer.hover_pos()));

    if resp.double_clicked() {
        let click_idx = ptr
            .map(|p| galley.cursor_from_pos(p - galley_pos).ccursor.index)
            .or_else(|| cursor_range.map(|cr| cr.primary.ccursor.index))
            .unwrap_or(0);
        let (ws, we) = word_bounds_at(text, click_idx);
        *anchor = Some((ws, we));
        *editor_cursor = Some((ws, we));
        state.cursor.set_char_range(Some(egui::text::CCursorRange::two(
            egui::text::CCursor::new(ws),
            egui::text::CCursor::new(we),
        )));
        resp.request_focus();
        return true;
    }

    if let Some((a_start, a_end)) = *anchor {
        if primary_down {
            if let Some(p) = ptr {
                let drag_idx = galley.cursor_from_pos(p - galley_pos).ccursor.index;
                let (ds, de) = word_bounds_at(text, drag_idx);
                let (sel_start, sel_end) = if drag_idx < a_start {
                    (ds.min(a_start), a_end)
                } else if drag_idx >= a_end {
                    (a_start, de.max(a_end))
                } else {
                    (a_start, a_end)
                };
                *editor_cursor = Some((sel_start, sel_end));
                state.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                    egui::text::CCursor::new(sel_start),
                    egui::text::CCursor::new(sel_end),
                )));
                return true;
            }
        } else {
            *anchor = None;
        }
    }
    false
}

/// Inserts text, wraps the current selection, or prefixes every selected line cleanly
/// WITHOUT ever deleting selected text when applying bullets, numbering, quotes, or headings!
/// Returns the new character cursor index right after the formatted text.
fn apply_editor_insert(
    body: &mut String,
    cursor: Option<(usize, usize)>,
    action: EditorInsert,
) -> usize {
    let total_chars = body.chars().count();
    let (start_c, end_c) = cursor
        .map(|(a, b)| (a.min(total_chars), b.min(total_chars)))
        .unwrap_or((total_chars, total_chars));
    let start_b = char_to_byte_idx(body, start_c);
    let end_b = char_to_byte_idx(body, end_c);

    match action {
        EditorInsert::Raw(text) => {
            let inserted_chars = text.chars().count();
            body.replace_range(start_b..end_b, &text);
            start_c + inserted_chars
        }
        EditorInsert::Wrap {
            before,
            after,
            placeholder,
        } => {
            let selected = if end_b > start_b {
                body[start_b..end_b].to_string()
            } else {
                placeholder.to_string()
            };
            let replacement = format!("{before}{selected}{after}");
            let new_pos = start_c + replacement.chars().count();
            body.replace_range(start_b..end_b, &replacement);
            new_pos
        }
        EditorInsert::PrefixLines { prefix, numbered } => {
            // Expand to full lines intersecting [start_b..end_b] so selected text is NEVER deleted!
            let line_start_b = body[..start_b]
                .rfind('\n')
                .map(|i| i + 1)
                .unwrap_or(0);
            let line_end_b = body[end_b..]
                .find('\n')
                .map(|i| end_b + i)
                .unwrap_or(body.len());

            let block = body[line_start_b..line_end_b].to_string();
            let mut formatted_lines = Vec::new();
            let mut num = 1usize;
            for line in block.split('\n') {
                if numbered {
                    // Strip existing bullet/number prefix cleanly if re-formatting
                    let stripped = strip_list_prefix(line);
                    if stripped.is_empty() && block.contains('\n') {
                        formatted_lines.push(String::new());
                    } else {
                        formatted_lines.push(format!("{num}. {stripped}"));
                        num += 1;
                    }
                } else {
                    let stripped = line.trim_start();
                    if let Some(rest) = stripped.strip_prefix(prefix) {
                        // Toggle off if already prefixed with the same marker
                        formatted_lines.push(rest.to_string());
                    } else {
                        formatted_lines.push(format!("{prefix}{line}"));
                    }
                }
            }
            let replacement = formatted_lines.join("\n");
            let line_start_c = body[..line_start_b].chars().count();
            let new_pos = line_start_c + replacement.chars().count();
            body.replace_range(line_start_b..line_end_b, &replacement);
            new_pos
        }
    }
}

fn strip_list_prefix(line: &str) -> &str {
    let t = line.trim_start();
    if let Some(rest) = t.strip_prefix("• ").or_else(|| t.strip_prefix("- ")).or_else(|| t.strip_prefix("* ")) {
        return rest;
    }
    let digits = t.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digits > 0 && t[digits..].starts_with(". ") {
        return &t[digits + 2..];
    }
    line
}

fn render_highlighted_snippet(
    ui: &mut egui::Ui,
    pal: &Palette,
    snippet: &str,
    terms: &[String],
) {
    let lower = snippet.to_lowercase();
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = ui.available_width();

    let normal_fmt = egui::TextFormat {
        font_id: FontId::proportional(11.5),
        color: pal.text_secondary,
        ..Default::default()
    };
    let hit_fmt = egui::TextFormat {
        font_id: FontId::proportional(11.5),
        color: pal.amber,
        background: pal.accent_soft,
        ..Default::default()
    };

    let mut pos = 0usize;
    while pos < snippet.len() {
        let mut best: Option<(usize, usize)> = None;
        for t in terms {
            if t.is_empty() {
                continue;
            }
            if let Some(rel) = lower[pos..].find(t.as_str()) {
                let abs = pos + rel;
                if best.map(|(p, _)| abs < p).unwrap_or(true) {
                    best = Some((abs, t.len()));
                }
            }
        }
        let Some((match_start, match_len)) = best else {
            job.append(&snippet[pos..], 0.0, normal_fmt.clone());
            break;
        };
        // Ensure valid UTF-8 boundaries in original `snippet`
        if !snippet.is_char_boundary(match_start)
            || !snippet.is_char_boundary((match_start + match_len).min(snippet.len()))
        {
            job.append(&snippet[pos..], 0.0, normal_fmt.clone());
            break;
        }
        if match_start > pos {
            job.append(&snippet[pos..match_start], 0.0, normal_fmt.clone());
        }
        let end = (match_start + match_len).min(snippet.len());
        job.append(&snippet[match_start..end], 0.0, hit_fmt.clone());
        pos = end;
    }

    ui.label(job);
}

/// Truncates `text` to fit within `max_width` pixels using real glyph measurement, so wide
/// characters (color emoji prefixes in Book/Section names) never overflow past a fixed-width
/// row and collide with whatever is drawn next to it (e.g. the count badge).
fn fit_text_to_width(ui: &egui::Ui, text: &str, font: FontId, max_width: f32) -> String {
    let measure = |s: &str| {
        ui.fonts(|f| f.layout_no_wrap(s.to_string(), font.clone(), Color32::WHITE).size().x)
    };
    if measure(text) <= max_width {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut end = chars.len();
    while end > 1 {
        end -= 1;
        let candidate: String = chars[..end].iter().collect::<String>() + "…";
        if measure(&candidate) <= max_width {
            return candidate;
        }
    }
    "…".to_string()
}

pub(crate) fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

// --- Vector Icon Painters (crisp at any DPI, zero missing font glyphs!) ---

fn draw_sidebar_icon(painter: &egui::Painter, r: Rect, color: Color32) {
    painter.rect_stroke(
        r,
        CornerRadius::same(3),
        Stroke::new(1.5_f32, color),
        egui::StrokeKind::Inside,
    );
    let div_x = r.left() + r.width() * 0.36;
    painter.line_segment(
        [Pos2::new(div_x, r.top() + 1.0), Pos2::new(div_x, r.bottom() - 1.0)],
        Stroke::new(1.4_f32, color),
    );
}

fn draw_search_icon(painter: &egui::Painter, r: Rect, color: Color32) {
    let center = Pos2::new(r.left() + r.width() * 0.42, r.top() + r.height() * 0.42);
    let rad = r.width() * 0.34;
    painter.circle_stroke(center, rad, Stroke::new(1.6_f32, color));
    painter.line_segment(
        [
            Pos2::new(center.x + rad * 0.72, center.y + rad * 0.72),
            Pos2::new(r.right(), r.bottom()),
        ],
        Stroke::new(1.8_f32, color),
    );
}

fn draw_lock_icon(painter: &egui::Painter, r: Rect, color: Color32, closed: bool) {
    let body = Rect::from_min_max(
        Pos2::new(r.left() + r.width() * 0.12, r.top() + r.height() * 0.44),
        Pos2::new(r.right() - r.width() * 0.12, r.bottom()),
    );
    painter.rect_filled(body, CornerRadius::same(3), color);

    let cx = r.center().x;
    let sw = r.width() * 0.24;
    let top_y = r.top() + r.height() * 0.16;
    let shackle_bottom = body.top() + 1.0;
    let stroke = Stroke::new((r.width() * 0.12).max(1.5), color);

    // Left vertical leg
    painter.line_segment(
        [Pos2::new(cx - sw, shackle_bottom), Pos2::new(cx - sw, top_y + sw)],
        stroke,
    );
    // Top arc approximated with 5 segments
    let steps = 6;
    let mut prev = Pos2::new(cx - sw, top_y + sw);
    for i in 1..=steps {
        let t = std::f32::consts::PI * (i as f32 / steps as f32);
        let pt = Pos2::new(cx - sw * t.cos(), top_y + sw - sw * t.sin());
        painter.line_segment([prev, pt], stroke);
        prev = pt;
    }
    // Right vertical leg (shorter when unlocked)
    let right_end = if closed {
        shackle_bottom
    } else {
        top_y + sw + (shackle_bottom - (top_y + sw)) * 0.35
    };
    painter.line_segment([Pos2::new(cx + sw, top_y + sw), Pos2::new(cx + sw, right_end)], stroke);
}

fn draw_moon_icon(painter: &egui::Painter, r: Rect, color: Color32) {
    let c = r.center();
    let rad = r.width() * 0.44;
    painter.circle_filled(c, rad, color);
    // Carve crescent using dark header/card cutout hint
    painter.circle_filled(
        Pos2::new(c.x + rad * 0.45, c.y - rad * 0.32),
        rad * 0.78,
        Color32::from_rgb(30, 34, 46),
    );
}

fn draw_sun_icon(painter: &egui::Painter, r: Rect, color: Color32) {
    let c = r.center();
    let rad = r.width() * 0.24;
    painter.circle_filled(c, rad, color);
    let inner = r.width() * 0.36;
    let outer = r.width() * 0.48;
    for i in 0..8 {
        let a = i as f32 * std::f32::consts::FRAC_PI_4;
        painter.line_segment(
            [
                Pos2::new(c.x + a.cos() * inner, c.y + a.sin() * inner),
                Pos2::new(c.x + a.cos() * outer, c.y + a.sin() * outer),
            ],
            Stroke::new(1.5_f32, color),
        );
    }
}

fn circle_icon_btn(
    ui: &mut egui::Ui,
    pal: &Palette,
    tip: &str,
    draw_fn: impl FnOnce(&egui::Painter, Rect),
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(34.0), Sense::click());
    let bg = if resp.hovered() {
        pal.bg_card_hover
    } else {
        pal.bg_card
    };
    ui.painter().circle_filled(rect.center(), 16.5, bg);
    ui.painter()
        .circle_stroke(rect.center(), 16.5, Stroke::new(1.0_f32, pal.border));
    draw_fn(ui.painter(), rect.shrink(9.0));
    resp.on_hover_text(tip)
}

fn draw_import_icon(p: &egui::Painter, r: Rect, c: Color32) {
    let st = Stroke::new(1.4_f32, c);
    // Crisp open tray + downward arrow
    let bot = r.bottom() - 1.5;
    let left = r.left() + 1.0;
    let right = r.right() - 1.0;
    let cx = r.center().x;
    p.line_segment([Pos2::new(left, r.center().y + 1.0), Pos2::new(left, bot)], st);
    p.line_segment([Pos2::new(left, bot), Pos2::new(right, bot)], st);
    p.line_segment([Pos2::new(right, bot), Pos2::new(right, r.center().y + 1.0)], st);
    p.line_segment([Pos2::new(cx, r.top() + 1.0), Pos2::new(cx, bot - 3.0)], st);
    p.line_segment([Pos2::new(cx - 3.2, bot - 6.0), Pos2::new(cx, bot - 3.0)], st);
    p.line_segment([Pos2::new(cx + 3.2, bot - 6.0), Pos2::new(cx, bot - 3.0)], st);
}

fn draw_dots_icon(p: &egui::Painter, r: Rect, c: Color32) {
    let cy = r.center().y;
    let cx = r.center().x;
    for dx in [-4.5_f32, 0.0, 4.5] {
        p.circle_filled(Pos2::new(cx + dx, cy), 1.5, c);
    }
}

fn draw_archive_icon(p: &egui::Painter, r: Rect, c: Color32) {
    let st = Stroke::new(1.35_f32, c);
    let lid = Rect::from_min_max(
        Pos2::new(r.left() + 0.5, r.top() + 1.5),
        Pos2::new(r.right() - 0.5, r.top() + 5.2),
    );
    let body = Rect::from_min_max(
        Pos2::new(r.left() + 1.8, r.top() + 5.2),
        Pos2::new(r.right() - 1.8, r.bottom() - 1.2),
    );
    p.rect_stroke(lid, CornerRadius::same(1), st, egui::StrokeKind::Inside);
    p.rect_stroke(body, CornerRadius::same(2), st, egui::StrokeKind::Inside);
    p.line_segment(
        [
            Pos2::new(r.center().x - 2.6, body.center().y),
            Pos2::new(r.center().x + 2.6, body.center().y),
        ],
        st,
    );
}

fn draw_trash_icon(p: &egui::Painter, r: Rect, c: Color32) {
    let st = Stroke::new(1.35_f32, c);
    p.line_segment(
        [
            Pos2::new(r.left() + 1.0, r.top() + 2.8),
            Pos2::new(r.right() - 1.0, r.top() + 2.8),
        ],
        st,
    );
    p.line_segment(
        [
            Pos2::new(r.center().x - 2.2, r.top() + 2.8),
            Pos2::new(r.center().x - 1.4, r.top() + 0.8),
        ],
        st,
    );
    p.line_segment(
        [
            Pos2::new(r.center().x - 1.4, r.top() + 0.8),
            Pos2::new(r.center().x + 1.4, r.top() + 0.8),
        ],
        st,
    );
    p.line_segment(
        [
            Pos2::new(r.center().x + 1.4, r.top() + 0.8),
            Pos2::new(r.center().x + 2.2, r.top() + 2.8),
        ],
        st,
    );
    let body = Rect::from_min_max(
        Pos2::new(r.left() + 1.8, r.top() + 2.8),
        Pos2::new(r.right() - 1.8, r.bottom() - 0.8),
    );
    p.rect_stroke(body, CornerRadius::same(1), st, egui::StrokeKind::Inside);
    p.line_segment(
        [
            Pos2::new(r.center().x - 1.1, body.top() + 1.4),
            Pos2::new(r.center().x - 1.1, body.bottom() - 1.4),
        ],
        st,
    );
    p.line_segment(
        [
            Pos2::new(r.center().x + 1.1, body.top() + 1.4),
            Pos2::new(r.center().x + 1.1, body.bottom() - 1.4),
        ],
        st,
    );
}

fn toolbar_vsep(ui: &mut egui::Ui, pal: &Palette) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(8.0, 22.0), Sense::hover());
    ui.painter().line_segment(
        [
            Pos2::new(r.center().x, r.top() + 3.0),
            Pos2::new(r.center().x, r.bottom() - 3.0),
        ],
        Stroke::new(1.0_f32, pal.border),
    );
}

fn toolbar_icon_btn(
    ui: &mut egui::Ui,
    pal: &Palette,
    enabled: bool,
    highlighted: bool,
    tip: &str,
    draw_fn: impl FnOnce(&egui::Painter, Rect, Color32),
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(27.0), Sense::click());
    let bg = if highlighted {
        pal.accent_soft
    } else if enabled && resp.hovered() {
        pal.bg_card_hover
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(rect, CornerRadius::same(6), bg);
    let col = if !enabled {
        pal.text_muted.linear_multiply(0.55)
    } else if highlighted {
        pal.accent
    } else if resp.hovered() {
        pal.text_primary
    } else {
        pal.text_secondary
    };
    draw_fn(ui.painter(), rect.shrink(6.5), col);
    resp.on_hover_text(tip)
}

fn ai_pill_btn(ui: &mut egui::Ui, pal: &Palette, tip: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(56.0, 34.0), Sense::click());
    let bg = if resp.hovered() {
        pal.accent_soft
    } else if pal.dark {
        Color32::from_rgb(31, 27, 52)
    } else {
        pal.accent_soft
    };
    ui.painter().rect_filled(rect, CornerRadius::same(10), bg);
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(10),
        Stroke::new(1.1_f32, pal.accent.linear_multiply(0.8)),
        egui::StrokeKind::Inside,
    );
    let sp = Rect::from_center_size(
        Pos2::new(rect.left() + 14.0, rect.center().y),
        Vec2::splat(13.0),
    );
    draw_sparkle_icon(ui.painter(), sp, Color32::from_rgb(176, 140, 255));
    ui.painter().text(
        Pos2::new(rect.left() + 25.0, rect.center().y),
        Align2::LEFT_CENTER,
        "AI",
        FontId::proportional(13.0),
        pal.text_primary,
    );
    resp.on_hover_text(tip)
}

fn mic_pill_btn(
    ui: &mut egui::Ui,
    pal: &Palette,
    lang: Lang,
    live_state: Option<(bool, u64)>,
    transcribing: bool,
    tip: &str,
) -> egui::Response {
    let (label, bg, stroke_col, icon_col, txt_col, is_live_dot) =
        if let Some((ready, secs)) = live_state {
            if ready {
                let lbl = format!("Live {:02}:{:02}", secs / 60, secs % 60);
                (lbl, pal.danger_soft, pal.danger, pal.danger, pal.danger, true)
            } else {
                (
                    t(lang, "Memuat...", "Loading...").to_string(),
                    pal.accent_soft,
                    pal.accent,
                    pal.accent,
                    pal.text_primary,
                    false,
                )
            }
        } else if transcribing {
            (
                t(lang, "Menyalin...", "Transcribing...").to_string(),
                pal.accent_soft,
                pal.accent,
                pal.accent,
                pal.text_primary,
                false,
            )
        } else {
            (
                t(lang, "Suara", "Voice").to_string(),
                pal.bg_card,
                pal.border_strong,
                pal.emerald,
                pal.text_primary,
                false,
            )
        };

    // Dynamically measure the label width so text NEVER overflows the button border
    // in any language or state ("Suara", "Voice", "Live 00:05", "Transcribing...").
    let galley = ui
        .painter()
        .layout_no_wrap(label, FontId::proportional(12.5), txt_col);
    let w = (galley.size().x + 38.0).max(70.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 34.0), Sense::click());
    let fill = if resp.hovered() && live_state.is_none() && !transcribing {
        pal.bg_card_hover
    } else {
        bg
    };
    ui.painter().rect_filled(rect, CornerRadius::same(10), fill);
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(10),
        Stroke::new(1.1_f32, stroke_col),
        egui::StrokeKind::Inside,
    );
    let icon_r = Rect::from_center_size(
        Pos2::new(rect.left() + 15.0, rect.center().y),
        Vec2::splat(13.0),
    );
    if is_live_dot {
        ui.painter()
            .circle_filled(icon_r.center(), 4.5, pal.danger);
    } else {
        draw_mic_icon(ui.painter(), icon_r, icon_col);
    }
    let text_pos = Pos2::new(rect.left() + 26.0, rect.center().y - galley.size().y * 0.5);
    ui.painter().galley(text_pos, galley, txt_col);
    resp.on_hover_text(tip)
}

fn draw_mic_icon(p: &egui::Painter, r: Rect, c: Color32) {
    let cx = r.center().x;
    let capsule = Rect::from_min_max(
        Pos2::new(cx - 2.6, r.top() + 0.5),
        Pos2::new(cx + 2.6, r.center().y + 1.8),
    );
    p.rect_filled(capsule, CornerRadius::same(3), c);
    // U-shaped cradle around capsule
    let arc_y = r.center().y + 1.5;
    let pts = [
        Pos2::new(cx - 4.6, arc_y - 1.5),
        Pos2::new(cx - 4.0, arc_y + 1.8),
        Pos2::new(cx, arc_y + 3.2),
        Pos2::new(cx + 4.0, arc_y + 1.8),
        Pos2::new(cx + 4.6, arc_y - 1.5),
    ];
    p.add(egui::Shape::line(pts.to_vec(), Stroke::new(1.3_f32, c)));
    p.line_segment(
        [Pos2::new(cx, arc_y + 3.2), Pos2::new(cx, r.bottom() - 0.5)],
        Stroke::new(1.3_f32, c),
    );
    p.line_segment(
        [
            Pos2::new(cx - 3.0, r.bottom() - 0.5),
            Pos2::new(cx + 3.0, r.bottom() - 0.5),
        ],
        Stroke::new(1.3_f32, c),
    );
}

fn draw_gantt_icon(p: &egui::Painter, r: Rect, c: Color32) {
    let h = (r.height() * 0.22).max(2.2);
    let bars = [
        (0.05, 0.55, 0.14),
        (0.28, 0.85, 0.44),
        (0.45, 0.95, 0.74),
    ];
    for (x0f, x1f, yf) in bars {
        let br = Rect::from_min_max(
            Pos2::new(r.left() + r.width() * x0f, r.top() + r.height() * yf),
            Pos2::new(r.left() + r.width() * x1f, r.top() + r.height() * yf + h),
        );
        p.rect_filled(br, CornerRadius::same(2), c);
    }
}

fn draw_sparkle_icon(p: &egui::Painter, r: Rect, c: Color32) {
    let mid = r.center();
    let rx = r.width() * 0.48;
    let ry = r.height() * 0.48;
    let ir = r.width() * 0.14;
    let pts = vec![
        Pos2::new(mid.x, mid.y - ry),
        Pos2::new(mid.x + ir, mid.y - ir),
        Pos2::new(mid.x + rx, mid.y),
        Pos2::new(mid.x + ir, mid.y + ir),
        Pos2::new(mid.x, mid.y + ry),
        Pos2::new(mid.x - ir, mid.y + ir),
        Pos2::new(mid.x - rx, mid.y),
        Pos2::new(mid.x - ir, mid.y - ir),
    ];
    p.add(egui::Shape::convex_polygon(pts, c, Stroke::NONE));
}

fn draw_book_icon(p: &egui::Painter, r: Rect, c: Color32, filled_doc: bool) {
    let st = Stroke::new(1.3_f32, c);
    if filled_doc {
        let doc = Rect::from_min_max(
            Pos2::new(r.left() + 2.0, r.top() + 1.0),
            Pos2::new(r.right() - 2.0, r.bottom() - 1.0),
        );
        p.rect_stroke(doc, CornerRadius::same(2), st, egui::StrokeKind::Inside);
        p.line_segment(
            [Pos2::new(doc.left() + 2.5, doc.top() + 4.5), Pos2::new(doc.right() - 2.5, doc.top() + 4.5)],
            st,
        );
        p.line_segment(
            [Pos2::new(doc.left() + 2.5, doc.top() + 8.0), Pos2::new(doc.right() - 3.5, doc.top() + 8.0)],
            st,
        );
    } else {
        // Folder outline
        let body = Rect::from_min_max(
            Pos2::new(r.left() + 1.0, r.top() + 3.5),
            Pos2::new(r.right() - 1.0, r.bottom() - 1.5),
        );
        p.rect_stroke(body, CornerRadius::same(2), st, egui::StrokeKind::Inside);
        p.line_segment(
            [Pos2::new(r.left() + 1.5, r.top() + 3.5), Pos2::new(r.left() + 6.0, r.top() + 1.5)],
            st,
        );
        p.line_segment(
            [Pos2::new(r.left() + 6.0, r.top() + 1.5), Pos2::new(r.left() + 8.0, r.top() + 3.5)],
            st,
        );
    }
}

fn draw_section_icon(p: &egui::Painter, r: Rect, c: Color32, icon_key: Option<&str>, name: &str) {
    let st = Stroke::new(1.4_f32, c);
    let resolved = match icon_key {
        Some(k) if !k.is_empty() && k != "auto" => k,
        _ => {
            let low = name.to_lowercase();
            if low.contains("cepat") || low.contains("quick") || low.contains("sprint") {
                "bolt"
            } else if low.contains("brankas") || low.contains("vault") || low.contains("rahasia") {
                "bookmark"
            } else if low.contains("harian") || low.contains("jadwal") || low.contains("daily") {
                "calendar"
            } else if low.contains("kode") || low.contains("code") || low.contains("dev") {
                "code"
            } else {
                "layers"
            }
        }
    };

    match resolved {
        "bolt" => {
            let pts = [
                Pos2::new(r.center().x + 1.5, r.top() + 0.5),
                Pos2::new(r.left() + 2.5, r.center().y + 1.0),
                Pos2::new(r.center().x + 0.5, r.center().y + 1.0),
                Pos2::new(r.center().x - 1.5, r.bottom() - 0.5),
                Pos2::new(r.right() - 2.5, r.center().y - 1.0),
                Pos2::new(r.center().x - 0.5, r.center().y - 1.0),
            ];
            for w in pts.windows(2) {
                p.line_segment([w[0], w[1]], st);
            }
            p.line_segment([pts[5], pts[0]], st);
        }
        "bookmark" => {
            let left = r.left() + 2.5;
            let right = r.right() - 2.5;
            let top = r.top() + 1.0;
            let bot = r.bottom() - 1.0;
            p.line_segment([Pos2::new(left, top), Pos2::new(right, top)], st);
            p.line_segment([Pos2::new(left, top), Pos2::new(left, bot)], st);
            p.line_segment([Pos2::new(right, top), Pos2::new(right, bot)], st);
            p.line_segment([Pos2::new(left, bot), Pos2::new(r.center().x, bot - 3.5)], st);
            p.line_segment([Pos2::new(r.center().x, bot - 3.5), Pos2::new(right, bot)], st);
        }
        "folder" => {
            draw_book_icon(p, r, c, false);
        }
        "book" => {
            draw_book_icon(p, r, c, true);
        }
        "code" => {
            draw_code_icon(p, r, c);
        }
        "lock" => {
            draw_lock_icon(p, r.shrink(0.5), c, true);
        }
        "calendar" => {
            draw_calendar_icon(p, r, c);
        }
        "star" => {
            let mid = r.center();
            let ro = r.width() * 0.46;
            let ri = r.width() * 0.21;
            let mut pts = Vec::with_capacity(10);
            for i in 0..10 {
                let a = -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::PI / 5.0;
                let rad = if i % 2 == 0 { ro } else { ri };
                pts.push(Pos2::new(mid.x + a.cos() * rad, mid.y + a.sin() * rad));
            }
            for i in 0..10 {
                p.line_segment([pts[i], pts[(i + 1) % 10]], st);
            }
        }
        _ => {
            // "layers": stacked diamond layers icon
            let cx = r.center().x;
            let top = Pos2::new(cx, r.top() + 1.0);
            let right = Pos2::new(r.right() - 1.0, r.center().y - 1.5);
            let bot = Pos2::new(cx, r.center().y + 1.5);
            let left = Pos2::new(r.left() + 1.0, r.center().y - 1.5);
            p.line_segment([top, right], st);
            p.line_segment([right, bot], st);
            p.line_segment([bot, left], st);
            p.line_segment([left, top], st);
            p.line_segment(
                [Pos2::new(r.left() + 1.5, r.center().y + 2.5), Pos2::new(cx, r.bottom() - 1.0)],
                st,
            );
            p.line_segment(
                [Pos2::new(cx, r.bottom() - 1.0), Pos2::new(r.right() - 1.5, r.center().y + 2.5)],
                st,
            );
        }
    }
}

/// Crisp, unmistakably recognizable 45°-tilted classic pushpin icon!
fn draw_pin_icon(p: &egui::Painter, r: Rect, c: Color32) {
    let cx = r.center().x;
    let cy = r.center().y;
    let s = r.width().min(r.height()) / 14.0;
    // Rotate local upright pushpin coords (x right, y down) by +45 degrees
    let rot = |lx: f32, ly: f32| {
        let ang = std::f32::consts::FRAC_PI_4;
        let rx = lx * ang.cos() - ly * ang.sin();
        let ry = lx * ang.sin() + ly * ang.cos();
        Pos2::new(cx + rx * s, cy + ry * s)
    };
    // 1. Top rounded pin cap bar
    p.line_segment([rot(-3.0, -5.5), rot(3.0, -5.5)], Stroke::new(2.2 * s, c));
    // 2. Tapered pushpin cylinder body
    let body = vec![
        rot(-2.0, -5.0),
        rot(2.0, -5.0),
        rot(2.5, 0.2),
        rot(-2.5, 0.2),
    ];
    p.add(egui::Shape::convex_polygon(body, c, Stroke::NONE));
    // 3. Wide flat collar flange above the needle
    p.line_segment([rot(-4.4, 0.8), rot(4.4, 0.8)], Stroke::new(2.2 * s, c));
    // 4. Sharp pointed needle tip
    p.line_segment([rot(0.0, 1.0), rot(0.0, 6.2)], Stroke::new(1.6 * s, c));
}

fn draw_home_icon(p: &egui::Painter, r: Rect, c: Color32) {
    let cx = r.center().x;
    let st = Stroke::new(1.5_f32, c);
    // Roof triangle
    let apex = Pos2::new(cx, r.top() + 1.0);
    let left_eave = Pos2::new(r.left() + 0.5, r.top() + r.height() * 0.48);
    let right_eave = Pos2::new(r.right() - 0.5, r.top() + r.height() * 0.48);
    p.line_segment([left_eave, apex], st);
    p.line_segment([apex, right_eave], st);
    // Walls + floor
    let wall_l = r.left() + 2.5;
    let wall_r = r.right() - 2.5;
    let wall_t = r.top() + r.height() * 0.44;
    let wall_b = r.bottom() - 1.0;
    p.line_segment([Pos2::new(wall_l, wall_t), Pos2::new(wall_l, wall_b)], st);
    p.line_segment([Pos2::new(wall_r, wall_t), Pos2::new(wall_r, wall_b)], st);
    p.line_segment([Pos2::new(wall_l, wall_b), Pos2::new(wall_r, wall_b)], st);
    // Small door
    let door = Rect::from_min_max(
        Pos2::new(cx - 2.0, wall_b - 4.5),
        Pos2::new(cx + 2.0, wall_b),
    );
    p.rect_stroke(door, CornerRadius::same(1), Stroke::new(1.2_f32, c), egui::StrokeKind::Inside);
}

#[allow(dead_code)]
fn draw_gear_icon(p: &egui::Painter, r: Rect, c: Color32) {
    let mid = r.center();
    let rad = r.width() * 0.28;
    p.circle_stroke(mid, rad, Stroke::new(1.4_f32, c));
    for i in 0..8 {
        let a = i as f32 * std::f32::consts::FRAC_PI_4;
        p.line_segment(
            [
                Pos2::new(mid.x + a.cos() * (rad + 0.8), mid.y + a.sin() * (rad + 0.8)),
                Pos2::new(mid.x + a.cos() * (rad + 2.8), mid.y + a.sin() * (rad + 2.8)),
            ],
            Stroke::new(1.6_f32, c),
        );
    }
}

fn draw_coolby_mini_avatar(p: &egui::Painter, r: Rect) {
    let cx = r.center().x;
    let cy = r.center().y;
    let s = (r.width().min(r.height()) / 30.0).clamp(0.55, 1.5);
    // Antenna stalk + mint orb
    p.line_segment(
        [Pos2::new(cx, r.top() + 4.5 * s), Pos2::new(cx, r.top() + 1.5 * s)],
        Stroke::new(1.5 * s, Color32::from_rgb(140, 155, 180)),
    );
    p.circle_filled(
        Pos2::new(cx, r.top() + 1.2 * s),
        2.2 * s,
        Color32::from_rgb(41, 245, 158),
    );
    // White ceramic squircle head
    let head = Rect::from_center_size(Pos2::new(cx, cy + 2.0 * s), Vec2::new(25.0 * s, 19.0 * s));
    p.rect_filled(
        head,
        CornerRadius::same((8.0 * s).round().max(4.0) as u8),
        Color32::from_rgb(240, 244, 252),
    );
    // Dark obsidian visor
    let visor = head.shrink2(Vec2::new(3.0 * s, 3.0 * s));
    p.rect_filled(
        visor,
        CornerRadius::same((5.0 * s).round().max(3.0) as u8),
        Color32::from_rgb(14, 22, 34),
    );
    // Two glowing mint LED eyes
    p.circle_filled(
        Pos2::new(cx - 4.2 * s, visor.center().y),
        2.3 * s,
        Color32::from_rgb(41, 245, 158),
    );
    p.circle_filled(
        Pos2::new(cx + 4.2 * s, visor.center().y),
        2.3 * s,
        Color32::from_rgb(41, 245, 158),
    );
}

/// Smooth circular-arc Undo icon (`↶`) with clean curved sweep and chevron arrowhead.
fn draw_undo_icon(p: &egui::Painter, r: Rect, c: Color32) {
    let st = Stroke::new(1.55_f32, c);
    let rad = r.height() * 0.30;
    let top_y = r.top() + r.height() * 0.30;
    let arc_cx = r.right() - rad - 1.5;
    let arc_cy = top_y + rad;
    let tip = Pos2::new(r.left() + 1.5, top_y);

    // Top horizontal stem into smooth 12-segment semicircle U-turn
    let mut pts = Vec::with_capacity(16);
    pts.push(tip);
    pts.push(Pos2::new(arc_cx, top_y));
    for i in 1..=12 {
        let a = -std::f32::consts::FRAC_PI_2 + std::f32::consts::PI * (i as f32 / 12.0);
        pts.push(Pos2::new(arc_cx + a.cos() * rad, arc_cy + a.sin() * rad));
    }
    pts.push(Pos2::new(r.center().x - 1.0, arc_cy + rad));
    p.add(egui::Shape::line(pts, st));

    // Crisp angled arrowhead pointing left
    p.line_segment([tip, Pos2::new(tip.x + 3.8, tip.y - 3.0)], st);
    p.line_segment([tip, Pos2::new(tip.x + 3.8, tip.y + 3.0)], st);
}

/// Smooth circular-arc Redo icon (`↷`) with clean curved sweep and chevron arrowhead.
fn draw_redo_icon(p: &egui::Painter, r: Rect, c: Color32) {
    let st = Stroke::new(1.55_f32, c);
    let rad = r.height() * 0.30;
    let top_y = r.top() + r.height() * 0.30;
    let arc_cx = r.left() + rad + 1.5;
    let arc_cy = top_y + rad;
    let tip = Pos2::new(r.right() - 1.5, top_y);

    let mut pts = Vec::with_capacity(16);
    pts.push(tip);
    pts.push(Pos2::new(arc_cx, top_y));
    for i in 1..=12 {
        let a = -std::f32::consts::FRAC_PI_2 - std::f32::consts::PI * (i as f32 / 12.0);
        pts.push(Pos2::new(arc_cx + a.cos() * rad, arc_cy + a.sin() * rad));
    }
    pts.push(Pos2::new(r.center().x + 1.0, arc_cy + rad));
    p.add(egui::Shape::line(pts, st));

    // Crisp angled arrowhead pointing right
    p.line_segment([tip, Pos2::new(tip.x - 3.8, tip.y - 3.0)], st);
    p.line_segment([tip, Pos2::new(tip.x - 3.8, tip.y + 3.0)], st);
}

fn draw_bullet_list_icon(p: &egui::Painter, r: Rect, c: Color32) {
    let st = Stroke::new(1.4_f32, c);
    for i in 0..3 {
        let y = r.top() + 2.0 + i as f32 * (r.height() - 4.0) * 0.5;
        p.circle_filled(Pos2::new(r.left() + 2.0, y), 1.4, c);
        p.line_segment([Pos2::new(r.left() + 6.0, y), Pos2::new(r.right() - 1.0, y)], st);
    }
}

fn draw_num_list_icon(p: &egui::Painter, r: Rect, c: Color32) {
    let st = Stroke::new(1.4_f32, c);
    for i in 0..3 {
        let y = r.top() + 2.0 + i as f32 * (r.height() - 4.0) * 0.5;
        p.line_segment([Pos2::new(r.left() + 1.0, y), Pos2::new(r.left() + 3.5, y)], st);
        p.line_segment([Pos2::new(r.left() + 6.0, y), Pos2::new(r.right() - 1.0, y)], st);
    }
}

fn draw_checkbox_icon(p: &egui::Painter, r: Rect, c: Color32) {
    let st = Stroke::new(1.4_f32, c);
    p.rect_stroke(r.shrink(0.5), CornerRadius::same(3), st, egui::StrokeKind::Inside);
    p.line_segment(
        [Pos2::new(r.left() + 3.0, r.center().y), Pos2::new(r.center().x - 0.5, r.bottom() - 3.5)],
        st,
    );
    p.line_segment(
        [Pos2::new(r.center().x - 0.5, r.bottom() - 3.5), Pos2::new(r.right() - 3.0, r.top() + 3.5)],
        st,
    );
}

fn draw_quote_icon(p: &egui::Painter, r: Rect, c: Color32) {
    p.text(r.center(), Align2::CENTER_CENTER, "”", FontId::proportional(19.0), c);
}

fn draw_code_icon(p: &egui::Painter, r: Rect, c: Color32) {
    let st = Stroke::new(1.4_f32, c);
    let cy = r.center().y;
    // <
    p.line_segment([Pos2::new(r.left() + 4.5, r.top() + 3.0), Pos2::new(r.left() + 1.0, cy)], st);
    p.line_segment([Pos2::new(r.left() + 1.0, cy), Pos2::new(r.left() + 4.5, r.bottom() - 3.0)], st);
    // >
    p.line_segment([Pos2::new(r.right() - 4.5, r.top() + 3.0), Pos2::new(r.right() - 1.0, cy)], st);
    p.line_segment([Pos2::new(r.right() - 1.0, cy), Pos2::new(r.right() - 4.5, r.bottom() - 3.0)], st);
    // /
    p.line_segment([Pos2::new(r.center().x + 1.5, r.top() + 2.0), Pos2::new(r.center().x - 1.5, r.bottom() - 2.0)], st);
}

fn draw_link_icon(p: &egui::Painter, r: Rect, c: Color32) {
    let st = Stroke::new(1.4_f32, c);
    let cy = r.center().y;
    let left = Rect::from_min_max(Pos2::new(r.left() + 0.5, cy - 3.0), Pos2::new(r.center().x + 1.5, cy + 3.0));
    let right = Rect::from_min_max(Pos2::new(r.center().x - 1.5, cy - 3.0), Pos2::new(r.right() - 0.5, cy + 3.0));
    p.rect_stroke(left, CornerRadius::same(3), st, egui::StrokeKind::Inside);
    p.rect_stroke(right, CornerRadius::same(3), st, egui::StrokeKind::Inside);
}

fn draw_table_icon(p: &egui::Painter, r: Rect, c: Color32) {
    let st = Stroke::new(1.3_f32, c);
    let box_r = r.shrink(0.5);
    p.rect_stroke(box_r, CornerRadius::same(2), st, egui::StrokeKind::Inside);
    p.line_segment([Pos2::new(box_r.left(), box_r.center().y), Pos2::new(box_r.right(), box_r.center().y)], st);
    p.line_segment([Pos2::new(box_r.center().x, box_r.top()), Pos2::new(box_r.center().x, box_r.bottom())], st);
}

fn draw_image_icon(p: &egui::Painter, r: Rect, c: Color32) {
    let st = Stroke::new(1.3_f32, c);
    let box_r = r.shrink(0.5);
    p.rect_stroke(box_r, CornerRadius::same(2), st, egui::StrokeKind::Inside);
    p.circle_filled(Pos2::new(box_r.left() + 4.0, box_r.top() + 4.0), 1.4, c);
    p.line_segment([Pos2::new(box_r.left() + 1.5, box_r.bottom() - 2.0), Pos2::new(box_r.center().x - 1.0, box_r.center().y + 1.0)], st);
    p.line_segment([Pos2::new(box_r.center().x - 1.0, box_r.center().y + 1.0), Pos2::new(box_r.center().x + 1.5, box_r.bottom() - 3.0)], st);
    p.line_segment([Pos2::new(box_r.center().x + 1.5, box_r.bottom() - 3.0), Pos2::new(box_r.right() - 2.0, box_r.center().y + 2.0)], st);
}

fn draw_bell_icon(p: &egui::Painter, r: Rect, c: Color32) {
    let st = Stroke::new(1.4_f32, c);
    let cx = r.center().x;
    p.line_segment([Pos2::new(r.left() + 2.0, r.bottom() - 3.5), Pos2::new(r.right() - 2.0, r.bottom() - 3.5)], st);
    p.line_segment([Pos2::new(r.left() + 3.0, r.bottom() - 3.5), Pos2::new(cx - 3.0, r.top() + 3.5)], st);
    p.line_segment([Pos2::new(r.right() - 3.0, r.bottom() - 3.5), Pos2::new(cx + 3.0, r.top() + 3.5)], st);
    p.line_segment([Pos2::new(cx - 3.0, r.top() + 3.5), Pos2::new(cx + 3.0, r.top() + 3.5)], st);
    p.circle_filled(Pos2::new(cx, r.bottom() - 1.5), 1.4, c);
}

fn draw_calendar_icon(p: &egui::Painter, r: Rect, c: Color32) {
    let st = Stroke::new(1.2_f32, c);
    let box_r = Rect::from_min_max(Pos2::new(r.left() + 1.0, r.top() + 2.5), Pos2::new(r.right() - 1.0, r.bottom() - 1.0));
    p.rect_stroke(box_r, CornerRadius::same(2), st, egui::StrokeKind::Inside);
    p.line_segment([Pos2::new(box_r.left(), box_r.top() + 3.5), Pos2::new(box_r.right(), box_r.top() + 3.5)], st);
    p.line_segment([Pos2::new(box_r.left() + 3.0, r.top() + 0.5), Pos2::new(box_r.left() + 3.0, box_r.top() + 1.0)], st);
    p.line_segment([Pos2::new(box_r.right() - 3.0, r.top() + 0.5), Pos2::new(box_r.right() - 3.0, box_r.top() + 1.0)], st);
}

fn draw_clock_icon(p: &egui::Painter, r: Rect, c: Color32) {
    let st = Stroke::new(1.2_f32, c);
    let mid = r.center();
    p.circle_stroke(mid, r.width() * 0.42, st);
    p.line_segment([mid, Pos2::new(mid.x, mid.y - r.height() * 0.26)], st);
    p.line_segment([mid, Pos2::new(mid.x + r.width() * 0.22, mid.y + 1.0)], st);
}

const DAILY_QUOTES: &[&str] = &[
    "Small notes, big results.",
    "Write it down, clear your mind.",
    "Catatan kecil hari ini, lompatan besar esok hari.",
    "One focused step beats a hundred rushed plans.",
    "Progress grows where clarity lives.",
    "Mulai dari satu tugas kecil, selesaikan dengan tenang.",
    "Ideas stay alive the moment you capture them.",
    "Fokus pada satu hal penting, bukan semua hal sekaligus.",
    "Consistency quietly builds extraordinary outcomes.",
    "Simpan idemu hari ini sebelum berlalu begitu saja.",
    "Clarity comes from putting thoughts on paper.",
    "Setiap checklist yang selesai adalah kemenangan kecil.",
    "Slow down to think clearly, then move with purpose.",
    "Kerapian catatan mencerminkan ketenangan pikiran.",
    "Done well is better than endlessly postponed.",
    "Tulis singkat, bertindak nyata, evaluasi berkala.",
    "Great projects start as a single rough note.",
    "Konsistensi kecil mengalahkan rencana sempurna yang tertunda.",
    "Organize your ideas so your energy goes to creating.",
    "Satu sesi fokus yang utuh lebih berharga dari berjam-jam terpecah.",
    "Capture the spark, refine it later.",
    "Langkah kecil yang terukur selalu membawa sampai tujuan.",
    "Turn today's thoughts into tomorrow's momentum.",
    "Jadikan setiap catatan sebagai pijakan aksi berikutnya.",
];

fn pick_random_quote_index() -> usize {
    use std::time::{SystemTime, UNIX_EPOCH};
    let dur = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let mix = dur.as_secs().wrapping_mul(6364136223846793005)
        ^ (dur.subsec_nanos() as u64).wrapping_mul(1442695040888963407);
    (mix as usize) % DAILY_QUOTES.len()
}

/// Draws a crisp concentric bullseye + dart icon for the Bottom Bar's "Today's Focus".
fn draw_focus_target_icon(p: &egui::Painter, r: Rect, color: Color32) {
    let c = r.center();
    let rad = r.width().min(r.height()) * 0.44;
    p.circle_stroke(c, rad, Stroke::new(1.5_f32, color));
    p.circle_stroke(c, rad * 0.56, Stroke::new(1.3_f32, color.linear_multiply(0.85)));
    p.circle_filled(c, rad * 0.22, Color32::from_rgb(244, 63, 94));
    // Mini dart arrow entering top-right
    let tip = Pos2::new(c.x + rad * 0.15, c.y - rad * 0.15);
    let tail = Pos2::new(c.x + rad * 0.92, c.y - rad * 0.92);
    p.line_segment([tip, tail], Stroke::new(1.4_f32, color));
}

// ============================================================================
// ENTRYPOINT
// ============================================================================

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().collect();

    // Standalone Always-on-Top Floating Coolby Desktop Pet mode!
    if args.iter().any(|a| a == "--coolby-float") {
        return coolby::CoolbyDesktopApp::run();
    }

    let mut shot_path: Option<PathBuf> = None;
    let mut force_light = false;
    let mut start_rich = false;
    let mut start_home = false;
    let mut start_board = false;
    let mut start_tool: Option<home::ActiveTool> = None;
    let mut start_terminal = false;

    let mut i = 1;
    while i < args.len() {
        if args[i] == "--screenshot" {
            let p = args
                .get(i + 1)
                .cloned()
                .unwrap_or_else(|| "screenshot.png".to_string());
            shot_path = Some(PathBuf::from(p));
            i += 2;
            continue;
        }
        if args[i] == "--tool" {
            if let Some(tok) = args.get(i + 1).map(|s| s.as_str()) {
                start_tool = match tok {
                    "calc" => Some(home::ActiveTool::Calculator),
                    "alarm" => Some(home::ActiveTool::Alarm),
                    "agenda" => Some(home::ActiveTool::Agenda),
                    "launcher" => Some(home::ActiveTool::AppLauncher),
                    "recorder" => Some(home::ActiveTool::SoundRecord),
                    _ => None,
                };
            }
            i += 2;
            continue;
        }
        if args[i] == "--light" {
            force_light = true;
        }
        if args[i] == "--rich" {
            start_rich = true;
        }
        if args[i] == "--home" {
            start_home = true;
        }
        if args[i] == "--board" {
            start_board = true;
        }
        if args[i] == "--terminal" {
            start_terminal = true;
        }
        i += 1;
    }

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("My Only Notes")
        .with_app_id("catatan")
        .with_inner_size([1240.0, 780.0])
        .with_min_inner_size([860.0, 560.0]);

    if let Some(icon) = ubuntu::load_window_icon() {
        viewport = viewport.with_icon(std::sync::Arc::new(icon));
    }

    if shot_path.is_some() {
        viewport = viewport.with_active(false);
        #[cfg(target_os = "windows")]
        {
            viewport = viewport.with_window_level(egui::WindowLevel::AlwaysOnBottom);
        }
    }

    let options = eframe::NativeOptions {
        viewport,
        // In --screenshot mode the window never gets a compositor frame callback (it's
        // inactive/unfocused, and may be fully stalled behind a locked screen), so with
        // vsync left on the GL buffer swap blocks forever waiting for one and the picture
        // never comes. Turning vsync off lets frames render on their own schedule instead.
        vsync: shot_path.is_none(),
        ..Default::default()
    };

    let data_file = model::default_data_file();
    eframe::run_native(
        "My Only Notes",
        options,
        Box::new(move |cc| {
            Ok(Box::new(CatatanApp::new(
                cc,
                data_file,
                shot_path,
                force_light,
                start_rich,
                start_home,
                start_board,
                start_tool,
                start_terminal,
            )))
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inserts_emoji_at_cursor_and_wraps_selection() {
        let mut s = "Halo dunia catatan".to_string();
        let pos = apply_editor_insert(&mut s, Some((5, 5)), EditorInsert::Raw("🚀 ".into()));
        assert_eq!(s, "Halo 🚀 dunia catatan");
        assert_eq!(pos, 7);

        let pos2 = apply_editor_insert(
            &mut s,
            Some((7, 12)),
            EditorInsert::Wrap {
                before: "**",
                after: "**",
                placeholder: "tebal",
            },
        );
        assert_eq!(s, "Halo 🚀 **dunia** catatan");
        assert_eq!(pos2, 16);
    }

    #[test]
    fn undo_and_redo_work_after_backspace_and_delete() {
        let mut hist = UndoHistory::new();
        let mut text = "Catatan penting hari ini".to_string();

        // Simulate typing then immediately hitting Backspace/Delete
        let before_del = text.clone();
        text.truncate(text.len() - 8); // deleted "hari ini"
        hist.record(&before_del, &text, false);
        assert_eq!(text, "Catatan penting ");

        // Undo must restore deleted text!
        text = hist.undo(&text).expect("undo restores deleted text");
        assert_eq!(text, "Catatan penting hari ini");

        // Redo must reapply the deletion!
        text = hist.redo(&text).expect("redo reapplies delete");
        assert_eq!(text, "Catatan penting ");
    }

    #[test]
    fn prefix_lines_formats_selected_text_without_deleting_it() {
        let mut s = "Baris satu\nBaris dua\nBaris tiga".to_string();
        // Highlight "Baris satu\nBaris dua" and click Numbered List
        let end_sel = "Baris satu\nBaris dua".chars().count();
        apply_editor_insert(
            &mut s,
            Some((0, end_sel)),
            EditorInsert::PrefixLines {
                prefix: "",
                numbered: true,
            },
        );
        assert_eq!(s, "1. Baris satu\n2. Baris dua\nBaris tiga");

        // Highlight first line and apply Bullet List
        let mut b = "Ide penting".to_string();
        let b_len = b.chars().count();
        apply_editor_insert(
            &mut b,
            Some((0, b_len)),
            EditorInsert::PrefixLines {
                prefix: "• ",
                numbered: false,
            },
        );
        assert_eq!(b, "• Ide penting");
    }

    #[test]
    fn word_bounds_finds_full_word_for_double_click() {
        let s = "Halo dunia catatan modern";
        assert_eq!(word_bounds_at(s, 7), (5, 10)); // "dunia"
        assert_eq!(&s[5..10], "dunia");
    }

    #[test]
    fn note_tabs_open_close_and_cycle_predictably() {
        let mut tabs = Vec::new();
        tab_ensure_open(&mut tabs, "p1");
        tab_ensure_open(&mut tabs, "p2");
        tab_ensure_open(&mut tabs, "p3");
        tab_ensure_open(&mut tabs, "p2"); // no duplicate, keeps order
        assert_eq!(tabs, vec!["p1", "p2", "p3"]);

        // Cycling forward and backward wraps around
        assert_eq!(tab_cycle(&tabs, Some("p2"), 1), Some("p3".into()));
        assert_eq!(tab_cycle(&tabs, Some("p3"), 1), Some("p1".into()));
        assert_eq!(tab_cycle(&tabs, Some("p1"), -1), Some("p3".into()));

        // Closing an inactive tab leaves the active tab untouched
        assert_eq!(tab_close(&mut tabs, Some("p2"), "p1"), None);
        assert_eq!(tabs, vec!["p2", "p3"]);

        // Closing the active tab picks its neighbor
        assert_eq!(
            tab_close(&mut tabs, Some("p2"), "p2"),
            Some(Some("p3".into()))
        );
        assert_eq!(tabs, vec!["p3"]);

        // Closing the final tab clears active selection
        assert_eq!(tab_close(&mut tabs, Some("p3"), "p3"), Some(None));
        assert!(tabs.is_empty());

        // Close-to-right & close-others helpers
        let mut tabs2 = vec!["a".into(), "b".into(), "c".into(), "d".into()];
        assert_eq!(
            tab_close_to_right(&mut tabs2, "b", Some("d")),
            Some("b".into())
        );
        assert_eq!(tabs2, vec!["a", "b"]);
        tab_close_others(&mut tabs2, "b");
        assert_eq!(tabs2, vec!["b"]);
        tab_close_all(&mut tabs2);
        assert!(tabs2.is_empty());
    }

    #[test]
    fn smart_enter_continues_numbered_bullet_and_checklist_and_exits_on_empty() {
        // Numbered list auto-increments on Enter
        let prev = "1. Langkah pertama";
        let mut body = "1. Langkah pertama\n".to_string();
        let cur = body.chars().count();
        let next = apply_smart_enter_continuation(prev, &mut body, cur).unwrap();
        assert_eq!(body, "1. Langkah pertama\n2. ");
        assert_eq!(next, body.chars().count());

        // Pressing Enter on empty "2. " exits the numbered list cleanly
        let prev2 = "1. Langkah pertama\n2. ";
        let mut body2 = "1. Langkah pertama\n2. \n".to_string();
        let cur2 = body2.chars().count();
        let next2 = apply_smart_enter_continuation(prev2, &mut body2, cur2).unwrap();
        assert_eq!(body2, "1. Langkah pertama\n");
        assert_eq!(next2, body2.chars().count());

        // Bullet list auto-continues on Enter
        let prev_b = "• Poin satu";
        let mut body_b = "• Poin satu\n".to_string();
        let cur_b = body_b.chars().count();
        let next_b = apply_smart_enter_continuation(prev_b, &mut body_b, cur_b).unwrap();
        assert_eq!(body_b, "• Poin satu\n• ");
        assert_eq!(next_b, body_b.chars().count());

        // Checklist auto-continues as unchecked "- [ ] " even after a checked item
        let prev_c = "- [x] Selesai";
        let mut body_c = "- [x] Selesai\n".to_string();
        let cur_c = body_c.chars().count();
        let next_c = apply_smart_enter_continuation(prev_c, &mut body_c, cur_c).unwrap();
        assert_eq!(body_c, "- [x] Selesai\n- [ ] ");
        assert_eq!(next_c, body_c.chars().count());
    }
}

/// SunEditor-style automatic list continuation when the user presses Enter inside a numbered list
/// (`1. ` -> `2. `), bullet list (`• `, `- `, `* `), or checklist (`- [ ] `). Pressing Enter on an
/// empty list item cleanly exits the list by removing the trailing empty prefix.
/// Returns `Some(new_cursor_char_index)` when `body` was updated.
fn apply_smart_enter_continuation(
    prev: &str,
    body: &mut String,
    cursor_char: usize,
) -> Option<usize> {
    if cursor_char == 0 || body.chars().count() != prev.chars().count() + 1 {
        return None;
    }
    let nl_byte = char_idx_to_byte(body, cursor_char - 1);
    if !body[nl_byte..].starts_with('\n') {
        return None;
    }
    let line_start = body[..nl_byte].rfind('\n').map(|p| p + 1).unwrap_or(0);
    let prev_line = &body[line_start..nl_byte];
    let indent_len = prev_line.len() - prev_line.trim_start_matches([' ', '\t']).len();
    let indent = prev_line[..indent_len].to_string();
    let rest = &prev_line[indent_len..];

    // 1. Checklist: `- [ ] `, `- [x] `, `* [ ] `, `* [x] `
    let ck_prefix = ["- [ ] ", "- [x] ", "- [X] ", "* [ ] ", "* [x] ", "* [X] "]
        .into_iter()
        .find(|p| rest.starts_with(p));
    if let Some(pfx) = ck_prefix {
        let item = rest[pfx.len()..].trim();
        if item.is_empty() {
            body.replace_range(line_start..=nl_byte, "");
            return Some(body[..line_start].chars().count());
        }
        let ins = format!("{indent}- [ ] ");
        let insert_at = nl_byte + 1;
        body.insert_str(insert_at, &ins);
        return Some(body[..insert_at + ins.len()].chars().count());
    }

    // 2. Bullet list: `• `, `- `, `* `
    let bullet_prefix = ["• ", "- ", "* "].into_iter().find(|p| rest.starts_with(p));
    if let Some(pfx) = bullet_prefix {
        let item = rest[pfx.len()..].trim();
        if item.is_empty() {
            body.replace_range(line_start..=nl_byte, "");
            return Some(body[..line_start].chars().count());
        }
        let ins = format!("{indent}{pfx}");
        let insert_at = nl_byte + 1;
        body.insert_str(insert_at, &ins);
        return Some(body[..insert_at + ins.len()].chars().count());
    }

    // 3. Numbered list: `1. `, `2. `, ...
    let digits = rest.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digits > 0 && digits <= 5 && rest[digits..].starts_with(". ") {
        if let Ok(num) = rest[..digits].parse::<usize>() {
            let item = rest[digits + 2..].trim();
            if item.is_empty() {
                body.replace_range(line_start..=nl_byte, "");
                return Some(body[..line_start].chars().count());
            }
            let ins = format!("{indent}{}. ", num + 1);
            let insert_at = nl_byte + 1;
            body.insert_str(insert_at, &ins);
            return Some(body[..insert_at + ins.len()].chars().count());
        }
    }

    None
}

fn char_idx_to_byte(s: &str, char_idx: usize) -> usize {
    s.char_indices()
        .nth(char_idx)
        .map(|(b, _)| b)
        .unwrap_or(s.len())
}

/// Closes every open tab.
fn tab_close_all(tabs: &mut Vec<String>) {
    tabs.clear();
}

/// Ensures `page_id` is present in the open tabs list without creating duplicates.
fn tab_ensure_open(tabs: &mut Vec<String>, page_id: &str) {
    if !tabs.iter().any(|id| id == page_id) {
        tabs.push(page_id.to_string());
    }
}

/// Closes `target_id` from `tabs`. Returns `Some(next_active)` if `target_id` was the active tab
/// (so the caller should switch to `next_active`), or `None` if active selection does not change.
fn tab_close(
    tabs: &mut Vec<String>,
    active: Option<&str>,
    target_id: &str,
) -> Option<Option<String>> {
    let idx = tabs.iter().position(|id| id == target_id)?;
    tabs.remove(idx);
    if active == Some(target_id) {
        let next = if idx < tabs.len() {
            Some(tabs[idx].clone())
        } else if !tabs.is_empty() {
            Some(tabs[idx - 1].clone())
        } else {
            None
        };
        Some(next)
    } else {
        None
    }
}

/// Closes every open tab except `keep_id`.
fn tab_close_others(tabs: &mut Vec<String>, keep_id: &str) {
    tabs.retain(|id| id == keep_id);
}

/// Closes all tabs to the right of `pivot_id`. Returns `Some(pivot_id)` if the active tab was
/// among the closed tabs and needs to fall back to `pivot_id`.
fn tab_close_to_right(
    tabs: &mut Vec<String>,
    pivot_id: &str,
    active: Option<&str>,
) -> Option<String> {
    let idx = tabs.iter().position(|id| id == pivot_id)?;
    tabs.truncate(idx + 1);
    if let Some(act) = active {
        if !tabs.iter().any(|id| id == act) {
            return Some(pivot_id.to_string());
        }
    }
    None
}

/// Steps through open tabs by `delta` (`+1` next, `-1` previous) with wrap-around.
fn tab_cycle(tabs: &[String], active: Option<&str>, delta: isize) -> Option<String> {
    let len = tabs.len();
    if len < 2 {
        return None;
    }
    let cur = active
        .and_then(|a| tabs.iter().position(|id| id == a))
        .unwrap_or(0) as isize;
    let next = (cur + delta).rem_euclid(len as isize) as usize;
    Some(tabs[next].clone())
}
