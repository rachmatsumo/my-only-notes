//! Integrated Terminal-style Claude CLI Chat for My Only Notes.
//!
//! Features:
//! - True `claude` CLI streaming integration (`--print --output-format stream-json --verbose
//!   --include-partial-messages`) with automatic multi-turn `--resume <session_id>` memory.
//! - Fallback to Anthropic Messages API when `claude` CLI is absent and an API key is configured.
//! - Built-in terminal commands: `/help`, `/note [instruksi]`, `/insert`, `/new [judul]`,
//!   `/cd <path>`, `/pwd`, `/model <name>`, `/reset`, `/clear`, and `!<shell-cmd>`.
//! - Terminal Up/Down command history, `Stop` cancellation, optional active-note context toggle,
//!   and 1-click "Sisipkan ke Catatan" (Insert into Note) for any Claude response.

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};

use eframe::egui::{
    self, Align, Color32, CornerRadius, FontFamily, FontId, Frame, Key, Layout, Margin, RichText,
    ScrollArea, Stroke, TextEdit, TextFormat, Vec2,
};

use crate::claude::{self, ClaudeConfig, ClaudeMode};
use crate::coolby::CoolbyPet;
use crate::i18n::{t, Lang};
use crate::media;
use crate::stt;
use crate::theme::Palette;
use crate::ubuntu;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TermRole {
    User,
    Claude,
    System,
    Shell,
    Error,
}

#[derive(Debug, Clone)]
pub struct TermEntry {
    pub role: TermRole,
    pub text: String,
}

#[derive(Debug, Clone)]
pub enum TermStreamEvent {
    SessionId(String),
    Delta(String),
    FullFallback(String),
    Error(String),
    Done,
}

/// Specification for a note to be created & saved into My Only Notes from Claude Terminal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreatedNoteSpec {
    pub title: String,
    pub body: String,
    pub book_hint: Option<String>,
    pub section_hint: Option<String>,
}

/// Actions emitted by the Claude Terminal back to the main app (e.g. insert into active note,
/// create & save a brand-new note, or flush pending saves).
pub enum TermAppAction {
    InsertIntoActiveNote(String),
    CreateNotes(Vec<CreatedNoteSpec>),
    SaveNow,
}

/// System prompt appended to Claude CLI / API so Claude can directly create & save notes in
/// My Only Notes whenever the user asks in natural language (e.g. "buatkan catatan ... dan simpan").
const CLAUDE_NOTE_SYSTEM_PROMPT: &str = "\
You are running inside the integrated Claude Terminal of My Only Notes.\n\
When the user explicitly asks you to create, write, or save a note (for example: 'buatkan catatan', 'simpan ke notes', 'create a note', 'save this as a note'), include a block in this exact format so the app saves it automatically:\n\
:::CREATE_NOTE\n\
TITLE: <concise note title>\n\
BOOK: <optional target book name, or leave empty>\n\
SECTION: <optional target section name, or leave empty>\n\
---\n\
<full markdown note content>\n\
:::END_NOTE\n\
Only emit :::CREATE_NOTE when the user asks to create or save a note. For normal questions, reply concisely as usual.";

/// Extracts any `:::CREATE_NOTE ... :::END_NOTE` blocks emitted by Claude and returns
/// `(created_notes, cleaned_display_text)`.
pub fn extract_create_note_blocks(raw: &str) -> (Vec<CreatedNoteSpec>, String) {
    const START: &str = ":::CREATE_NOTE";
    const END: &str = ":::END_NOTE";

    let mut notes = Vec::new();
    let mut display = String::new();
    let mut rest = raw;

    while let Some(s_idx) = rest.find(START) {
        display.push_str(&rest[..s_idx]);
        let after_start = &rest[s_idx + START.len()..];
        let Some(e_idx) = after_start.find(END) else {
            // Incomplete block — keep as raw text
            display.push_str(&rest[s_idx..]);
            return (notes, display);
        };
        let block = after_start[..e_idx].trim();
        rest = &after_start[e_idx + END.len()..];

        let mut title = String::new();
        let mut book_hint = None;
        let mut section_hint = None;
        let mut body = String::new();
        let mut in_body = false;

        for line in block.lines() {
            if !in_body {
                let t = line.trim();
                if t == "---" {
                    in_body = true;
                    continue;
                }
                if let Some(v) = t.strip_prefix("TITLE:") {
                    title = v.trim().to_string();
                } else if let Some(v) = t.strip_prefix("BOOK:") {
                    let v = v.trim();
                    if !v.is_empty() {
                        book_hint = Some(v.to_string());
                    }
                } else if let Some(v) = t.strip_prefix("SECTION:") {
                    let v = v.trim();
                    if !v.is_empty() {
                        section_hint = Some(v.to_string());
                    }
                } else if !t.is_empty() {
                    // If Claude omitted `---`, treat remaining lines as body
                    in_body = true;
                    body.push_str(line);
                    body.push('\n');
                }
            } else {
                body.push_str(line);
                body.push('\n');
            }
        }
        let body = body.trim().to_string();
        if title.is_empty() {
            title = infer_title_from_body(&body);
        }
        if !title.is_empty() || !body.is_empty() {
            notes.push(CreatedNoteSpec {
                title,
                body,
                book_hint,
                section_hint,
            });
        }
    }
    display.push_str(rest);
    (notes, display.trim().to_string())
}

fn infer_title_from_body(body: &str) -> String {
    for line in body.lines() {
        let cleaned = line.trim().trim_start_matches('#').trim();
        if !cleaned.is_empty() {
            return crate::truncate_chars(cleaned, 48);
        }
    }
    "Catatan dari Claude".to_string()
}

/// Parsed user command entered at the terminal prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParsedCommand {
    Help,
    Clear,
    ResetSession,
    Pwd,
    Cd(String),
    Model(String),
    InsertLast,
    /// Create a note directly (`/new Judul | Isi` or `/create Judul | Isi`) or from Claude's last reply (`/new [Judul]`).
    NewNote { title: Option<String>, body: Option<String> },
    /// Save Claude's last reply as a note (`/save [Judul]`) or flush saves if no reply exists.
    SaveNote(Option<String>),
    /// Manage tool permissions (e.g. `/permissions`, `/permissions allow WebSearch`, `/permissions deny WebSearch`, `/permissions web`).
    Permissions(String),
    /// Copy Claude's last reply straight to the system clipboard.
    CopyLast,
    NotePrompt(String),
    Shell(String),
    Chat(String),
}

pub fn parse_terminal_input(raw: &str) -> Option<ParsedCommand> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(shell_cmd) = trimmed.strip_prefix('!') {
        let cmd = shell_cmd.trim();
        if cmd.is_empty() {
            return None;
        }
        return Some(ParsedCommand::Shell(cmd.to_string()));
    }
    if trimmed.starts_with('/') {
        let mut parts = trimmed.splitn(2, char::is_whitespace);
        let cmd = parts.next().unwrap_or("").to_lowercase();
        let arg = parts.next().map(str::trim).unwrap_or("");
        return match cmd.as_str() {
            "/help" | "/?" => Some(ParsedCommand::Help),
            "/clear" | "/cls" => Some(ParsedCommand::Clear),
            "/reset" | "/newchat" => Some(ParsedCommand::ResetSession),
            "/pwd" => Some(ParsedCommand::Pwd),
            "/cd" => Some(ParsedCommand::Cd(arg.to_string())),
            "/model" => Some(ParsedCommand::Model(arg.to_string())),
            "/insert" | "/sisip" => Some(ParsedCommand::InsertLast),
            "/new" | "/baru" | "/create" | "/buat" => {
                if arg.is_empty() {
                    Some(ParsedCommand::NewNote {
                        title: None,
                        body: None,
                    })
                } else if let Some((t_part, b_part)) = arg.split_once('|') {
                    let t_clean = t_part.trim();
                    let b_clean = b_part.trim();
                    Some(ParsedCommand::NewNote {
                        title: if t_clean.is_empty() {
                            None
                        } else {
                            Some(t_clean.to_string())
                        },
                        body: Some(b_clean.to_string()),
                    })
                } else {
                    Some(ParsedCommand::NewNote {
                        title: Some(arg.to_string()),
                        body: None,
                    })
                }
            }
            "/save" | "/simpan" => Some(ParsedCommand::SaveNote(if arg.is_empty() {
                None
            } else {
                Some(arg.to_string())
            })),
            "/permissions" | "/permission" | "/perm" | "/izin" => {
                Some(ParsedCommand::Permissions(arg.to_string()))
            }
            "/copy" | "/salin" => Some(ParsedCommand::CopyLast),
            "/note" | "/catatan" => Some(ParsedCommand::NotePrompt(arg.to_string())),
            _ => Some(ParsedCommand::Chat(trimmed.to_string())),
        };
    }
    Some(ParsedCommand::Chat(trimmed.to_string()))
}

/// Extracts streaming text delta, assistant fallback text, or session ID from a single
/// `claude --print --output-format stream-json --verbose --include-partial-messages` JSON line.
pub fn parse_claude_stream_line(line: &str) -> Vec<TermStreamEvent> {
    let mut events = Vec::new();
    let Ok(val) = serde_json::from_str::<serde_json::Value>(line) else {
        return events;
    };
    if let Some(sid) = val.get("session_id").and_then(|v| v.as_str()) {
        if !sid.is_empty() {
            events.push(TermStreamEvent::SessionId(sid.to_string()));
        }
    }
    let kind = val.get("type").and_then(|v| v.as_str()).unwrap_or("");
    match kind {
        "stream_event" => {
            // Partial streaming chunk: {"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"..."}}}
            if let Some(delta_txt) = val
                .pointer("/event/delta/text")
                .and_then(|v| v.as_str())
            {
                if !delta_txt.is_empty() {
                    events.push(TermStreamEvent::Delta(delta_txt.to_string()));
                }
            }
        }
        "assistant" => {
            // Full assistant message block (used as fallback if partial chunks weren't emitted)
            let mut full = String::new();
            if let Some(arr) = val.pointer("/message/content").and_then(|v| v.as_array()) {
                for blk in arr {
                    if blk.get("type").and_then(|v| v.as_str()) == Some("text") {
                        if let Some(t) = blk.get("text").and_then(|v| v.as_str()) {
                            full.push_str(t);
                        }
                    }
                }
            }
            if !full.is_empty() {
                events.push(TermStreamEvent::FullFallback(full));
            }
        }
        "result" => {
            let is_err = val
                .get("is_error")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            if let Some(res_txt) = val.get("result").and_then(|v| v.as_str()) {
                if !res_txt.trim().is_empty() {
                    if is_err {
                        events.push(TermStreamEvent::Error(res_txt.trim().to_string()));
                    } else {
                        events.push(TermStreamEvent::FullFallback(res_txt.to_string()));
                    }
                }
            }
        }
        _ => {}
    }
    events
}

pub struct ClaudeTerminal {
    pub open: bool,
    pub height: f32,
    pub maximized: bool,
    restore_height: f32,
    pub input: String,
    pub entries: Vec<TermEntry>,
    pub history: Vec<String>,
    pub history_idx: Option<usize>,
    pub cwd: PathBuf,
    pub session_id: Option<String>,
    pub model_override: String,
    pub include_active_note: bool,
    /// Allows `WebSearch` and `WebFetch` automatically via `--allowedTools` when enabled.
    pub web_search_enabled: bool,
    /// Additional Claude CLI tools allowed via `/permissions allow <Tool>` (also synced to `~/.claude/settings.json`).
    pub allowed_tools: Vec<String>,
    pub running: bool,
    turn_started_at: Option<std::time::Instant>,
    pub focus_input: bool,
    pub scroll_to_bottom: bool,
    drag_select_in_output: bool,
    copied_entry_until: Option<(usize, std::time::Instant)>,
    got_delta_this_turn: bool,
    rx: Option<Receiver<TermStreamEvent>>,
    cancel_flag: Arc<AtomicBool>,
    child_pid: Arc<Mutex<Option<u32>>>,
    /// Attached local files / images / screen captures to include in the next Claude prompt.
    pub attachments: Vec<PathBuf>,
    screen_capture_rx: Option<Receiver<Result<PathBuf, String>>>,
    /// Optional Whisper Live Streaming STT handle for voice-to-prompt dictation.
    stt_live: Option<stt::LiveSttHandle>,
    stt_rx: Option<Receiver<stt::LiveSttEvent>>,
}

fn terminal_height_file() -> PathBuf {
    let base = dirs::data_local_dir().unwrap_or_else(|| PathBuf::from("."));
    base.join("catatan-notebook").join("terminal_height.txt")
}

fn load_saved_terminal_height() -> f32 {
    std::fs::read_to_string(terminal_height_file())
        .ok()
        .and_then(|s| s.trim().parse::<f32>().ok())
        .filter(|h| h.is_finite() && *h >= 160.0 && *h <= 900.0)
        .unwrap_or(260.0)
}

fn save_terminal_height(h: f32) {
    let path = terminal_height_file();
    if let Some(p) = path.parent() {
        let _ = std::fs::create_dir_all(p);
    }
    let _ = std::fs::write(path, format!("{h:.0}"));
}

impl Default for ClaudeTerminal {
    fn default() -> Self {
        let cwd = dirs::home_dir()
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from("."));
        let saved_h = load_saved_terminal_height();
        let cli_ready = claude::find_claude_cli().is_some();
        let welcome = if cli_ready {
            "Claude Terminal siap (terhubung ke Claude CLI lokal). Ketik pesan atau /help untuk daftar perintah."
        } else {
            "Claude Terminal siap. Claude CLI belum terdeteksi di PATH — akan memakai Anthropic API Key jika diatur, atau pasang `claude` CLI. Ketik /help untuk bantuan."
        };
        let allowed_tools = load_claude_settings_allowed_tools();
        Self {
            open: false,
            height: saved_h,
            maximized: false,
            restore_height: saved_h,
            input: String::new(),
            entries: vec![TermEntry {
                role: TermRole::System,
                text: welcome.to_string(),
            }],
            history: Vec::new(),
            history_idx: None,
            cwd,
            session_id: None,
            model_override: String::new(),
            include_active_note: false,
            web_search_enabled: true,
            allowed_tools,
            running: false,
            turn_started_at: None,
            focus_input: false,
            scroll_to_bottom: false,
            drag_select_in_output: false,
            copied_entry_until: None,
            got_delta_this_turn: false,
            rx: None,
            cancel_flag: Arc::new(AtomicBool::new(false)),
            child_pid: Arc::new(Mutex::new(None)),
            attachments: Vec::new(),
            screen_capture_rx: None,
            stt_live: None,
            stt_rx: None,
        }
    }
}

impl ClaudeTerminal {
    pub fn toggle(&mut self) {
        self.open = !self.open;
        if self.open {
            self.focus_input = true;
            self.scroll_to_bottom = true;
        }
    }

    pub fn stop_running(&mut self) {
        self.cancel_flag.store(true, Ordering::SeqCst);
        if let Ok(mut g) = self.child_pid.lock() {
            if let Some(pid) = g.take() {
                kill_pid(pid);
            }
        }
        if let Some(live) = self.stt_live.take() {
            live.stop();
        }
        self.stt_rx = None;
        self.running = false;
        self.turn_started_at = None;
        self.rx = None;
    }

    fn toggle_voice_input(&mut self, ctx: &egui::Context, lang: Lang) {
        if let Some(live) = self.stt_live.take() {
            live.stop();
            self.stt_rx = None;
            self.entries.push(TermEntry {
                role: TermRole::System,
                text: t(
                    lang,
                    "🎤 Dikte suara berhenti. Tekan Enter atau Kirim untuk mengirim ke Claude.",
                    "🎤 Voice dictation stopped. Press Enter or Send to submit to Claude.",
                )
                .into(),
            });
            self.focus_input = true;
            self.scroll_to_bottom = true;
            return;
        }
        match stt::start_live_streaming(
            "claude_term".into(),
            stt::SttLanguage::Auto,
            stt::WhisperModel::Base,
            ctx.clone(),
        ) {
            Ok((handle, rx)) => {
                self.stt_live = Some(handle);
                self.stt_rx = Some(rx);
                self.entries.push(TermEntry {
                    role: TermRole::System,
                    text: t(
                        lang,
                        "🎤 Menyiapkan mikrofon Whisper... silakan bicara, teks akan masuk otomatis ke kolom prompt.",
                        "🎤 Starting Whisper microphone... speak naturally and text will stream into the prompt box.",
                    )
                    .into(),
                });
                self.scroll_to_bottom = true;
            }
            Err(err) => {
                self.entries.push(TermEntry {
                    role: TermRole::Error,
                    text: format!("🎤 {err}"),
                });
                self.scroll_to_bottom = true;
            }
        }
    }

    fn poll_attachments_and_voice(&mut self, ctx: &egui::Context, lang: Lang) {
        // 1. Poll background screen capture result
        if let Some(rx) = &self.screen_capture_rx {
            if let Ok(res) = rx.try_recv() {
                self.screen_capture_rx = None;
                match res {
                    Ok(path) => {
                        let name = path
                            .file_name()
                            .map(|n| n.to_string_lossy().to_string())
                            .unwrap_or_else(|| "screenshot.png".into());
                        self.attachments.push(path);
                        self.entries.push(TermEntry {
                            role: TermRole::System,
                            text: format!(
                                "📷 {} ({name})",
                                t(lang, "Tangkapan layar dilampirkan", "Screenshot attached")
                            ),
                        });
                        self.focus_input = true;
                        self.scroll_to_bottom = true;
                    }
                    Err(e) => {
                        self.entries.push(TermEntry {
                            role: TermRole::Error,
                            text: format!("📷 {e}"),
                        });
                        self.scroll_to_bottom = true;
                    }
                }
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
            }
        }

        // 2. Poll live Whisper voice-to-prompt events
        let mut stt_done = false;
        let mut stt_err: Option<String> = None;
        let mut stt_phrases: Vec<String> = Vec::new();
        let mut stt_ready = false;
        if let Some(rx) = &self.stt_rx {
            while let Ok(ev) = rx.try_recv() {
                match ev {
                    stt::LiveSttEvent::Ready => stt_ready = true,
                    stt::LiveSttEvent::Transcript(text) => {
                        let clean = text.trim();
                        if !clean.is_empty() {
                            stt_phrases.push(clean.to_string());
                        }
                    }
                    stt::LiveSttEvent::Error(e) => {
                        stt_err = Some(e);
                        stt_done = true;
                    }
                    stt::LiveSttEvent::Stopped => stt_done = true,
                }
            }
        }
        if stt_ready {
            if let Some(h) = self.stt_live.as_mut() {
                h.ready = true;
            }
        }
        for phrase in stt_phrases {
            if !self.input.is_empty() && !self.input.ends_with(' ') {
                self.input.push(' ');
            }
            self.input.push_str(&phrase);
            self.focus_input = true;
        }
        if let Some(e) = stt_err {
            self.entries.push(TermEntry {
                role: TermRole::Error,
                text: format!("🎤 {e}"),
            });
            self.scroll_to_bottom = true;
        }
        if stt_done {
            if let Some(live) = self.stt_live.take() {
                live.stop();
            }
            self.stt_rx = None;
        }
        if self.stt_live.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(120));
        }
    }

    pub fn last_claude_reply(&self) -> Option<String> {
        self.entries
            .iter()
            .rev()
            .find(|e| e.role == TermRole::Claude && !e.text.trim().is_empty())
            .map(|e| e.text.trim().to_string())
    }

    pub fn navigate_history(&mut self, up: bool) {
        if self.history.is_empty() {
            return;
        }
        if up {
            let next = match self.history_idx {
                None => self.history.len() - 1,
                Some(0) => 0,
                Some(i) => i - 1,
            };
            self.history_idx = Some(next);
            self.input = self.history[next].clone();
        } else if let Some(i) = self.history_idx {
            if i + 1 < self.history.len() {
                self.history_idx = Some(i + 1);
                self.input = self.history[i + 1].clone();
            } else {
                self.history_idx = None;
                self.input.clear();
            }
        }
    }

    /// Drains streaming Claude CLI output tokens live every frame.
    /// Returns any auto-created notes emitted by Claude via `:::CREATE_NOTE ... :::END_NOTE`.
    pub fn poll(&mut self) -> Option<TermAppAction> {
        let mut pending = Vec::new();
        if let Some(rx) = self.rx.as_ref() {
            while let Ok(ev) = rx.try_recv() {
                pending.push(ev);
            }
        }
        if pending.is_empty() {
            return None;
        }
        let mut auto_action = None;
        for ev in pending {
            match ev {
                TermStreamEvent::SessionId(sid) => {
                    self.session_id = Some(sid);
                }
                TermStreamEvent::Delta(chunk) => {
                    self.got_delta_this_turn = true;
                    if let Some(last) = self.entries.last_mut() {
                        if last.role == TermRole::Claude {
                            last.text.push_str(&chunk);
                        } else {
                            self.entries.push(TermEntry {
                                role: TermRole::Claude,
                                text: chunk,
                            });
                        }
                    } else {
                        self.entries.push(TermEntry {
                            role: TermRole::Claude,
                            text: chunk,
                        });
                    }
                    self.scroll_to_bottom = true;
                }
                TermStreamEvent::FullFallback(full) => {
                    if !self.got_delta_this_turn {
                        if let Some(last) = self.entries.last_mut() {
                            if last.role == TermRole::Claude && last.text.is_empty() {
                                last.text = full;
                            } else {
                                self.entries.push(TermEntry {
                                    role: TermRole::Claude,
                                    text: full,
                                });
                            }
                        } else {
                            self.entries.push(TermEntry {
                                role: TermRole::Claude,
                                text: full,
                            });
                        }
                        self.scroll_to_bottom = true;
                    }
                }
                TermStreamEvent::Error(err) => {
                    // Remove empty placeholder Claude entry if nothing streamed before error
                    if self
                        .entries
                        .last()
                        .map(|e| e.role == TermRole::Claude && e.text.is_empty())
                        .unwrap_or(false)
                    {
                        self.entries.pop();
                    }
                    self.entries.push(TermEntry {
                        role: TermRole::Error,
                        text: err,
                    });
                    self.scroll_to_bottom = true;
                }
                TermStreamEvent::Done => {
                    self.running = false;
                    self.rx = None;
                    if self.open {
                        self.focus_input = true;
                    }
                    // Check if Claude's completed reply contains `:::CREATE_NOTE` blocks
                    if let Some(last) = self.entries.last_mut() {
                        if last.role == TermRole::Claude && last.text.contains(":::CREATE_NOTE") {
                            let (created, cleaned) = extract_create_note_blocks(&last.text);
                            if !created.is_empty() {
                                let titles: Vec<String> = created
                                    .iter()
                                    .map(|n| format!("'{}'", n.title))
                                    .collect();
                                if cleaned.is_empty() {
                                    last.text = format!(
                                        "Catatan {} berhasil dibuat dan disimpan.",
                                        titles.join(", ")
                                    );
                                } else {
                                    last.text = cleaned;
                                    self.entries.push(TermEntry {
                                        role: TermRole::System,
                                        text: format!(
                                            "✓ Catatan {} otomatis dibuat & disimpan ke My Only Notes.",
                                            titles.join(", ")
                                        ),
                                    });
                                }
                                auto_action = Some(TermAppAction::CreateNotes(created));
                            }
                        }
                    }
                    self.scroll_to_bottom = true;
                }
            }
        }
        auto_action
    }

    /// Renders the integrated bottom Claude Terminal panel inside the editor workspace,
    /// including Markdown rich rendering (headings, bold, code, tables) and a dedicated
    /// non-overlapping bottom-right Coolby companion pocket.
    #[allow(clippy::too_many_arguments)]
    pub fn render_panel(
        &mut self,
        ctx: &egui::Context,
        pal: &Palette,
        lang: Lang,
        claude_cfg: &ClaudeConfig,
        active_note: Option<(&str, &str)>,
        coolby: &mut CoolbyPet,
        animate_coolby: bool,
    ) -> Option<TermAppAction> {
        let mut app_action = self.poll();
        self.poll_attachments_and_voice(ctx, lang);
        if !self.open {
            return app_action;
        }
        if self.running {
            ctx.request_repaint_after(std::time::Duration::from_millis(80));
        }
        let term_bg = if pal.dark {
            Color32::from_rgb(10, 14, 22)
        } else {
            Color32::from_rgb(244, 247, 251)
        };
        let term_hdr = if pal.dark {
            Color32::from_rgb(16, 22, 34)
        } else {
            Color32::from_rgb(232, 238, 246)
        };
        let mint = Color32::from_rgb(41, 245, 158);
        let cyan = Color32::from_rgb(56, 189, 248);

        let max_panel_h = (ctx.screen_rect().height() * 0.78).max(240.0);
        let effective_h = if self.maximized {
            max_panel_h
        } else {
            self.height = self.height.clamp(160.0, max_panel_h);
            self.height
        };

        egui::TopBottomPanel::bottom("claude_terminal_panel")
            .resizable(false)
            .exact_height(effective_h)
            .frame(
                Frame::new()
                    .fill(term_bg)
                    .stroke(Stroke::new(1.0_f32, pal.border_strong))
                    .inner_margin(Margin::ZERO),
            )
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;

                // 0. Smooth, deterministic top drag-resize handle (remembers last height!)
                let (handle_rect, handle_resp) = ui.allocate_exact_size(
                    Vec2::new(ui.available_width(), 6.0),
                    egui::Sense::drag(),
                );
                if handle_resp.hovered() || handle_resp.dragged() {
                    ctx.set_cursor_icon(egui::CursorIcon::ResizeVertical);
                    ui.painter().rect_filled(
                        egui::Rect::from_center_size(
                            handle_rect.center(),
                            Vec2::new(handle_rect.width(), 2.5),
                        ),
                        CornerRadius::ZERO,
                        pal.accent,
                    );
                } else {
                    ui.painter().rect_filled(
                        egui::Rect::from_center_size(handle_rect.center(), Vec2::new(42.0, 2.5)),
                        CornerRadius::same(2),
                        pal.border_strong,
                    );
                }
                if handle_resp.dragged() {
                    self.maximized = false;
                    self.height = (self.height - handle_resp.drag_delta().y).clamp(160.0, max_panel_h);
                    self.restore_height = self.height;
                    ctx.request_repaint();
                }
                if handle_resp.drag_stopped() {
                    save_terminal_height(self.height);
                }

                // 1. Terminal Header Strip
                Frame::new()
                    .fill(term_hdr)
                    .inner_margin(Margin::symmetric(12, 6))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(">_")
                                    .font(FontId::monospace(13.0))
                                    .strong()
                                    .color(mint),
                            );
                            ui.label(
                                RichText::new("Claude Terminal")
                                    .size(12.5)
                                    .strong()
                                    .color(pal.text_primary),
                            );
                            let mode_badge = if claude::find_claude_cli().is_some()
                                && claude_cfg.mode == ClaudeMode::ClaudeCli
                            {
                                "CLI"
                            } else {
                                "API"
                            };
                            ui.label(
                                RichText::new(format!("[{mode_badge}]"))
                                    .font(FontId::monospace(11.0))
                                    .color(cyan),
                            );
                            let cwd_short = self
                                .cwd
                                .file_name()
                                .and_then(|s| s.to_str())
                                .unwrap_or("~");
                            ui.label(
                                RichText::new(format!("📁 {cwd_short}"))
                                    .font(FontId::monospace(11.0))
                                    .color(pal.text_muted),
                            )
                            .on_hover_text(self.cwd.display().to_string());

                            if self.running {
                                let elapsed = self
                                    .turn_started_at
                                    .map(|t0| t0.elapsed().as_secs())
                                    .unwrap_or(0);
                                ui.add_space(4.0);
                                ui.spinner();
                                ui.label(
                                    RichText::new(format!(
                                        "{} ({elapsed}s)",
                                        if self.got_delta_this_turn {
                                            t(lang, "Menjawab...", "Streaming...")
                                        } else {
                                            t(lang, "Berpikir...", "Thinking...")
                                        }
                                    ))
                                    .size(11.0)
                                    .strong()
                                    .color(pal.amber),
                                );
                            }

                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new("×").size(14.0).color(pal.text_secondary),
                                        )
                                        .frame(false),
                                    )
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .on_hover_text(t(
                                        lang,
                                        "Tutup Claude Terminal (Ctrl+`)",
                                        "Close Claude Terminal (Ctrl+`)",
                                    ))
                                    .clicked()
                                {
                                    self.open = false;
                                }

                                // Maximize / Restore terminal height button
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new(if self.maximized { "▾" } else { "▴" })
                                                .size(13.0)
                                                .strong()
                                                .color(pal.text_secondary),
                                        )
                                        .fill(pal.bg_card)
                                        .stroke(Stroke::new(1.0_f32, pal.border))
                                        .corner_radius(CornerRadius::same(5))
                                        .min_size(Vec2::new(22.0, 20.0)),
                                    )
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .on_hover_text(if self.maximized {
                                        t(lang, "Kembalikan ukuran terminal", "Restore terminal height")
                                    } else {
                                        t(lang, "Perbesar panel terminal", "Maximize terminal panel")
                                    })
                                    .clicked()
                                {
                                    if self.maximized {
                                        self.maximized = false;
                                        self.height = self.restore_height.clamp(160.0, max_panel_h);
                                    } else {
                                        self.restore_height = self.height;
                                        self.maximized = true;
                                    }
                                }

                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new(t(lang, "Bersihkan", "Clear"))
                                                .size(11.0)
                                                .color(pal.text_secondary),
                                        )
                                        .fill(pal.bg_card)
                                        .stroke(Stroke::new(1.0_f32, pal.border))
                                        .corner_radius(CornerRadius::same(6)),
                                    )
                                    .clicked()
                                {
                                    self.entries.clear();
                                }

                                if let Some(last) = self.last_claude_reply() {
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new(t(
                                                    lang,
                                                    "+ Simpan Catatan",
                                                    "+ Save as Note",
                                                ))
                                                .size(11.0)
                                                .color(cyan),
                                            )
                                            .fill(pal.accent_soft)
                                            .stroke(Stroke::new(1.0_f32, cyan.linear_multiply(0.45)))
                                            .corner_radius(CornerRadius::same(6)),
                                        )
                                        .on_hover_text(t(
                                            lang,
                                            "Buat & simpan catatan baru dari balasan terakhir Claude",
                                            "Create & save a new note from Claude's last reply",
                                        ))
                                        .clicked()
                                    {
                                        let title = infer_title_from_body(&last);
                                        app_action = Some(TermAppAction::CreateNotes(vec![
                                            CreatedNoteSpec {
                                                title,
                                                body: last.clone(),
                                                book_hint: None,
                                                section_hint: None,
                                            },
                                        ]));
                                    }

                                    if active_note.is_some()
                                        && ui
                                            .add(
                                                egui::Button::new(
                                                    RichText::new(t(
                                                        lang,
                                                        "Sisipkan → Catatan",
                                                        "Insert → Note",
                                                    ))
                                                    .size(11.0)
                                                    .color(mint),
                                                )
                                                .fill(pal.emerald_soft)
                                                .stroke(Stroke::new(
                                                    1.0_f32,
                                                    mint.linear_multiply(0.4),
                                                ))
                                                .corner_radius(CornerRadius::same(6)),
                                            )
                                            .clicked()
                                    {
                                        app_action = Some(TermAppAction::InsertIntoActiveNote(last));
                                    }
                                }

                                if self.running {
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new(t(lang, "■ Stop", "■ Stop"))
                                                    .size(11.0)
                                                    .strong()
                                                    .color(pal.danger),
                                            )
                                            .fill(pal.danger_soft)
                                            .corner_radius(CornerRadius::same(6)),
                                        )
                                        .clicked()
                                    {
                                        self.stop_running();
                                        self.entries.push(TermEntry {
                                            role: TermRole::System,
                                            text: t(
                                                lang,
                                                "Perintah dihentikan.",
                                                "Command cancelled.",
                                            )
                                            .into(),
                                        });
                                    }
                                }

                                ui.checkbox(
                                    &mut self.include_active_note,
                                    RichText::new(t(lang, "Sertakan catatan aktif", "Include note"))
                                        .size(11.0)
                                        .color(pal.text_secondary),
                                );

                                // Quick 1-click Web Search permission toggle (`WebSearch`, `WebFetch`)
                                let web_lbl = if self.web_search_enabled {
                                    t(lang, "🌐 Web: ON", "🌐 Web: ON")
                                } else {
                                    t(lang, "🌐 Web: OFF", "🌐 Web: OFF")
                                };
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new(web_lbl).size(11.0).color(
                                                if self.web_search_enabled {
                                                    cyan
                                                } else {
                                                    pal.text_muted
                                                },
                                            ),
                                        )
                                        .fill(if self.web_search_enabled {
                                            pal.accent_soft
                                        } else {
                                            pal.bg_card
                                        })
                                        .stroke(Stroke::new(
                                            1.0_f32,
                                            if self.web_search_enabled {
                                                cyan.linear_multiply(0.55)
                                            } else {
                                                pal.border
                                            },
                                        ))
                                        .corner_radius(CornerRadius::same(6)),
                                    )
                                    .on_hover_text(t(
                                        lang,
                                        "Izinkan Claude CLI memakai WebSearch & WebFetch (atau ketik /permissions)",
                                        "Allow Claude CLI WebSearch & WebFetch (or type /permissions)",
                                    ))
                                    .clicked()
                                {
                                    self.web_search_enabled = !self.web_search_enabled;
                                    let _ = sync_web_permissions_to_settings(self.web_search_enabled);
                                    self.allowed_tools = load_claude_settings_allowed_tools();
                                }
                            });
                        });
                    });

                // 2. Scrollable Terminal Output Transcript + Dedicated Non-Overlapping Coolby Pocket
                // Reserve exact space for the bottom prompt bar (48px) + transcript vertical
                // padding (16px) so the input bar and Send button ALWAYS have comfortable bottom
                // breathing room and never clip against the bottom window edge.
                // Reserve exact height for the bottom prompt bar (top 10 + 26px buttons + bottom 10 + 2px stroke = 48px)
                let prompt_bar_reserve = if self.attachments.is_empty() {
                    50.0_f32
                } else {
                    80.0_f32
                };
                let mid_h = (ui.available_height() - prompt_bar_reserve).max(64.0);
                let scroll_h = (mid_h - 16.0).max(48.0);
                let coolby_pocket_w = 104.0_f32;
                let total_mid_w = ui.available_width();
                let show_coolby_pocket = total_mid_w >= 420.0;
                let transcript_col_w = if show_coolby_pocket {
                    (total_mid_w - coolby_pocket_w - 6.0).max(240.0)
                } else {
                    total_mid_w
                };

                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;

                    // Left Column: Scrollable Terminal Output (NEVER overlaps Coolby!)
                    let mut copy_text_now: Option<(usize, String)> = None;
                    ui.allocate_ui_with_layout(
                        Vec2::new(transcript_col_w, scroll_h + 16.0),
                        Layout::top_down(Align::LEFT),
                        |ui| {
                            Frame::new()
                                .inner_margin(Margin::symmetric(14, 8))
                                .show(ui, |ui| {
                                    let scroll_id = ui.make_persistent_id("claude_terminal_output");
                                    let mut sa = ScrollArea::vertical()
                                        .id_salt("claude_terminal_output")
                                        .max_height(scroll_h)
                                        .min_scrolled_height(scroll_h)
                                        .auto_shrink([false, false]);
                                    if self.scroll_to_bottom {
                                        sa = sa.stick_to_bottom(true);
                                    }
                                    let sa_out = sa.show(ui, |ui| {
                                        let content_w = (ui.available_width() - 4.0).max(180.0);
                                        ui.set_width(content_w);
                                        for (idx, entry) in self.entries.iter().enumerate() {
                                            let (prefix, p_col, t_col) = match entry.role {
                                                TermRole::User => ("❯", mint, pal.text_primary),
                                                TermRole::Claude => ("✦", cyan, pal.text_primary),
                                                TermRole::Shell => {
                                                    ("$", pal.amber, pal.text_secondary)
                                                }
                                                TermRole::System => {
                                                    ("⚙", pal.text_muted, pal.text_muted)
                                                }
                                                TermRole::Error => ("✗", pal.danger, pal.danger),
                                            };
                                            ui.horizontal_top(|ui| {
                                                ui.label(
                                                    RichText::new(prefix)
                                                        .font(FontId::monospace(12.5))
                                                        .strong()
                                                        .color(p_col),
                                                );
                                                let body_w = (content_w - 22.0).max(150.0);
                                                if entry.role == TermRole::Claude {
                                                    let is_last_entry = idx + 1 == self.entries.len();
                                                    ui.vertical(|ui| {
                                                        ui.set_max_width(body_w);
                                                        if entry.text.trim().is_empty()
                                                            && self.running
                                                            && is_last_entry
                                                        {
                                                            // Animated waiting / thinking indicator while Claude prepares the first token
                                                            let secs = self
                                                                .turn_started_at
                                                                .map(|t0| t0.elapsed().as_secs())
                                                                .unwrap_or(0);
                                                            let phase = (ctx.input(|i| i.time) * 3.0) as usize % 4;
                                                            let dots = match phase {
                                                                0 => "",
                                                                1 => ".",
                                                                2 => "..",
                                                                _ => "...",
                                                            };
                                                            ui.horizontal(|ui| {
                                                                ui.spinner();
                                                                ui.label(
                                                                    RichText::new(format!(
                                                                        "{}{dots}  ({secs}s)",
                                                                        t(
                                                                            lang,
                                                                            "Claude sedang berpikir",
                                                                            "Claude is thinking"
                                                                        )
                                                                    ))
                                                                    .size(12.2)
                                                                    .italics()
                                                                    .color(cyan),
                                                                );
                                                            });
                                                            ctx.request_repaint_after(
                                                                std::time::Duration::from_millis(120),
                                                            );
                                                        } else {
                                                            render_term_claude_markdown(
                                                                ui,
                                                                pal,
                                                                &entry.text,
                                                                body_w,
                                                                idx,
                                                            );
                                                            if self.running && is_last_entry {
                                                                let blink_on = ((ctx.input(|i| i.time) * 2.5) as usize) % 2 == 0;
                                                                if blink_on {
                                                                    ui.label(
                                                                        RichText::new("▍")
                                                                            .font(FontId::monospace(12.5))
                                                                            .color(mint),
                                                                    );
                                                                }
                                                            }
                                                        }
                                                        if !entry.text.trim().is_empty() && !self.running {
                                                            let recently_copied = self
                                                                .copied_entry_until
                                                                .map(|(ci, until)| {
                                                                    ci == idx
                                                                        && std::time::Instant::now()
                                                                            < until
                                                                })
                                                                .unwrap_or(false);
                                                            let c_lbl = if recently_copied {
                                                                t(lang, "✓ Tersalin", "✓ Copied")
                                                            } else {
                                                                t(lang, "Salin jawaban", "Copy reply")
                                                            };
                                                            ui.horizontal(|ui| {
                                                                if ui
                                                                    .add(
                                                                        egui::Button::new(
                                                                            RichText::new(c_lbl)
                                                                                .size(10.5)
                                                                                .color(if recently_copied {
                                                                                    mint
                                                                                } else {
                                                                                    pal.text_primary
                                                                                }),
                                                                        )
                                                                        .fill(pal.bg_card)
                                                                        .stroke(Stroke::new(
                                                                            1.0_f32,
                                                                            pal.border,
                                                                        ))
                                                                        .corner_radius(
                                                                            CornerRadius::same(5),
                                                                        )
                                                                        .min_size(Vec2::new(
                                                                            0.0, 20.0,
                                                                        )),
                                                                    )
                                                                    .clicked()
                                                                {
                                                                    copy_text_now = Some((
                                                                        idx,
                                                                        entry.text.clone(),
                                                                    ));
                                                                }
                                                            });
                                                        }
                                                    });
                                                } else {
                                                    ui.add(
                                                        egui::Label::new(
                                                            RichText::new(&entry.text)
                                                                .font(FontId::monospace(12.2))
                                                                .color(t_col),
                                                        )
                                                        .wrap()
                                                        .selectable(true),
                                                    );
                                                }
                                            });
                                            ui.add_space(6.0);
                                        }
                                        if self.scroll_to_bottom {
                                            ui.scroll_to_cursor(Some(Align::BOTTOM));
                                            self.scroll_to_bottom = false;
                                        }
                                    });

                                    // Auto-scroll smoothly when drag-selecting text upward or downward!
                                    let vp = sa_out.inner_rect;
                                    let (pressed, down, released, pos) = ctx.input(|i| {
                                        (
                                            i.pointer.primary_pressed(),
                                            i.pointer.primary_down(),
                                            i.pointer.primary_released(),
                                            i.pointer.interact_pos(),
                                        )
                                    });
                                    if pressed {
                                        self.drag_select_in_output =
                                            pos.map(|p| vp.contains(p)).unwrap_or(false);
                                    }
                                    if released || !down {
                                        self.drag_select_in_output = false;
                                    }
                                    if self.drag_select_in_output && down {
                                        if let Some(p) = pos {
                                            let edge = 28.0_f32;
                                            let mut delta_y = 0.0_f32;
                                            if p.y < vp.top() + edge {
                                                let dist = (vp.top() + edge - p.y).clamp(2.0, 60.0);
                                                delta_y = -(dist * 0.45).clamp(3.0, 22.0);
                                            } else if p.y > vp.bottom() - edge {
                                                let dist =
                                                    (p.y - (vp.bottom() - edge)).clamp(2.0, 60.0);
                                                delta_y = (dist * 0.45).clamp(3.0, 22.0);
                                            }
                                            if delta_y.abs() > 0.1 {
                                                let max_y = (sa_out.content_size.y - vp.height())
                                                    .max(0.0);
                                                let mut state = sa_out.state;
                                                state.offset.y =
                                                    (state.offset.y + delta_y).clamp(0.0, max_y);
                                                state.store(ctx, scroll_id);
                                                ctx.request_repaint();
                                            }
                                        }
                                    }
                                });
                        },
                    );
                    if let Some((idx, txt)) = copy_text_now {
                        ctx.copy_text(txt);
                        self.copied_entry_until = Some((
                            idx,
                            std::time::Instant::now() + std::time::Duration::from_secs(2),
                        ));
                    }

                    // Right Column: Dedicated Non-Overlapping Animated Coolby Pocket (bottom-right above prompt!)
                    if show_coolby_pocket {
                        let pocket_h = scroll_h + 16.0;
                        ui.allocate_ui_with_layout(
                            Vec2::new(coolby_pocket_w, pocket_h),
                            Layout::top_down(Align::Center),
                            |ui| {
                                ui.set_min_size(Vec2::new(coolby_pocket_w, pocket_h));
                                // Subtle vertical separator along left edge of pocket
                                let r = ui.available_rect_before_wrap();
                                ui.painter().line_segment(
                                    [
                                        egui::Pos2::new(r.left(), r.top() + 8.0),
                                        egui::Pos2::new(r.left(), r.bottom() - 8.0),
                                    ],
                                    Stroke::new(
                                        1.0_f32,
                                        pal.border.linear_multiply(0.55),
                                    ),
                                );
                                if coolby.render_docked_in_terminal(
                                    ctx,
                                    ui,
                                    pal,
                                    lang,
                                    self.running,
                                    animate_coolby,
                                ) {
                                    coolby.panel_open = !coolby.panel_open;
                                }
                            },
                        );
                    }
                });

                // 3. Bottom Command Prompt Input Line (with Attachments, Screen Capture & Voice Input)
                Frame::new()
                    .fill(term_hdr)
                    .stroke(Stroke::new(1.0_f32, pal.border))
                    .inner_margin(Margin {
                        left: 12,
                        right: 12,
                        top: 10,
                        bottom: 10,
                    })
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());

                        // Attached files / screenshots chips strip
                        if !self.attachments.is_empty() {
                            let mut remove_idx: Option<usize> = None;
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = Vec2::new(6.0, 4.0);
                                for (idx, path) in self.attachments.iter().enumerate() {
                                    let fname = path
                                        .file_name()
                                        .map(|n| n.to_string_lossy().to_string())
                                        .unwrap_or_else(|| path.display().to_string());
                                    Frame::new()
                                        .fill(pal.accent_soft)
                                        .stroke(Stroke::new(1.0_f32, pal.accent.linear_multiply(0.6)))
                                        .corner_radius(CornerRadius::same(7))
                                        .inner_margin(Margin::symmetric(7, 2))
                                        .show(ui, |ui| {
                                            ui.horizontal(|ui| {
                                                ui.spacing_mut().item_spacing.x = 4.0;
                                                ui.label(
                                                    RichText::new(format!("📎 {fname}"))
                                                        .size(11.0)
                                                        .color(pal.text_primary),
                                                );
                                                if ui
                                                    .add(
                                                        egui::Button::new(
                                                            RichText::new("×")
                                                                .size(11.5)
                                                                .strong()
                                                                .color(pal.text_secondary),
                                                        )
                                                        .fill(Color32::TRANSPARENT)
                                                        .min_size(Vec2::new(14.0, 14.0)),
                                                    )
                                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                                    .clicked()
                                                {
                                                    remove_idx = Some(idx);
                                                }
                                            });
                                        });
                                }
                            });
                            if let Some(i) = remove_idx {
                                self.attachments.remove(i);
                            }
                            ui.add_space(6.0);
                        }

                        let mut submit = false;
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            ui.label(
                                RichText::new("❯")
                                    .font(FontId::monospace(14.0))
                                    .strong()
                                    .color(mint),
                            );
                            let controls_w = 196.0_f32;
                            let input_w = (ui.available_width() - controls_w).max(120.0);
                            let te = ui.add_enabled(
                                !self.running,
                                TextEdit::singleline(&mut self.input)
                                    .id_salt("claude_terminal_input")
                                    .font(FontId::monospace(12.5))
                                    .frame(false)
                                    .hint_text(
                                        RichText::new(t(
                                            lang,
                                            "Tanya Claude, Ctrl+V tempel gambar, /note, /insert, !cmd...",
                                            "Ask Claude, Ctrl+V paste image, /note, /insert, !cmd...",
                                        ))
                                        .font(FontId::monospace(12.0))
                                        .color(pal.text_muted),
                                    )
                                    .desired_width(input_w),
                            );
                            // Only consume `focus_input` when the widget is enabled so focus is
                            // reliably restored both after instant commands AND after Claude finishes!
                            if self.focus_input && !self.running {
                                te.request_focus();
                                self.focus_input = false;
                            }
                            if te.has_focus() {
                                if ui.input(|i| i.key_pressed(Key::ArrowUp)) {
                                    self.navigate_history(true);
                                } else if ui.input(|i| i.key_pressed(Key::ArrowDown)) {
                                    self.navigate_history(false);
                                }
                                // Support Ctrl+V clipboard image paste straight into Claude Terminal attachments!
                                if ui.input(|i| {
                                    i.key_pressed(Key::V) && i.modifiers.command
                                }) {
                                    if let Ok(Some((fname, _))) = media::try_paste_clipboard_image() {
                                        if let Some(full_path) = media::resolve_local_image_path(&fname) {
                                            self.attachments.push(full_path);
                                            self.entries.push(TermEntry {
                                                role: TermRole::System,
                                                text: format!(
                                                    "📎 {} ({fname})",
                                                    t(
                                                        lang,
                                                        "Gambar clipboard dilampirkan",
                                                        "Clipboard image attached"
                                                    )
                                                ),
                                            });
                                            self.scroll_to_bottom = true;
                                        }
                                    }
                                }
                            }
                            if te.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                                submit = true;
                            }

                            // 1. Attach File / Image button
                            if ui
                                .add_enabled(
                                    !self.running,
                                    egui::Button::new(
                                        RichText::new("📎")
                                            .size(13.0)
                                            .color(pal.text_primary),
                                    )
                                    .fill(pal.bg_card)
                                    .stroke(Stroke::new(1.0_f32, pal.border))
                                    .corner_radius(CornerRadius::same(7))
                                    .min_size(Vec2::new(30.0, 26.0)),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text(t(
                                    lang,
                                    "Lampirkan file / gambar / PDF (atau Ctrl+V tempel gambar)",
                                    "Attach files / images / PDF (or Ctrl+V paste image)",
                                ))
                                .clicked()
                            {
                                let files = ubuntu::pick_attachment_files();
                                for f in files {
                                    if !self.attachments.contains(&f) {
                                        self.attachments.push(f);
                                    }
                                }
                                self.focus_input = true;
                            }

                            // 2. Capture Screen / Area button
                            let capturing = self.screen_capture_rx.is_some();
                            if ui
                                .add_enabled(
                                    !self.running && !capturing,
                                    egui::Button::new(
                                        RichText::new(if capturing { "…" } else { "📷" })
                                            .size(13.0)
                                            .color(pal.text_primary),
                                    )
                                    .fill(pal.bg_card)
                                    .stroke(Stroke::new(1.0_f32, pal.border))
                                    .corner_radius(CornerRadius::same(7))
                                    .min_size(Vec2::new(30.0, 26.0)),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text(t(
                                    lang,
                                    "Tangkap layar/area agar Claude bisa melihatnya",
                                    "Capture screen/area so Claude can see it",
                                ))
                                .clicked()
                            {
                                let (tx, rx) = mpsc::channel();
                                self.screen_capture_rx = Some(rx);
                                let ctx_c = ctx.clone();
                                std::thread::spawn(move || {
                                    let res = ubuntu::capture_screen_to_png();
                                    let _ = tx.send(res);
                                    ctx_c.request_repaint();
                                });
                            }

                            // 3. Voice Input (Whisper Live STT) button
                            let mic_active = self.stt_live.is_some();
                            let mic_lbl = if let Some(h) = &self.stt_live {
                                format!("● {}s", h.elapsed_secs())
                            } else {
                                "🎤".to_string()
                            };
                            if ui
                                .add_enabled(
                                    !self.running,
                                    egui::Button::new(
                                        RichText::new(mic_lbl)
                                            .size(if mic_active { 10.5 } else { 13.0 })
                                            .strong()
                                            .color(if mic_active {
                                                Color32::WHITE
                                            } else {
                                                pal.text_primary
                                            }),
                                    )
                                    .fill(if mic_active { pal.danger } else { pal.bg_card })
                                    .stroke(Stroke::new(
                                        1.0_f32,
                                        if mic_active { pal.danger } else { pal.border },
                                    ))
                                    .corner_radius(CornerRadius::same(7))
                                    .min_size(Vec2::new(if mic_active { 46.0 } else { 30.0 }, 26.0)),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text(if mic_active {
                                    t(lang, "Hentikan dikte suara", "Stop voice dictation")
                                } else {
                                    t(
                                        lang,
                                        "Input suara ke teks (Whisper Offline)",
                                        "Voice-to-text input (Offline Whisper)",
                                    )
                                })
                                .clicked()
                            {
                                self.toggle_voice_input(ctx, lang);
                            }

                            if self.running {
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new(t(lang, "■ Stop", "■ Stop"))
                                                .size(11.5)
                                                .strong()
                                                .color(Color32::WHITE),
                                        )
                                        .fill(pal.danger)
                                        .corner_radius(CornerRadius::same(7))
                                        .min_size(Vec2::new(62.0, 26.0)),
                                    )
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .clicked()
                                {
                                    self.stop_running();
                                }
                            } else {
                                let can_send =
                                    !self.input.trim().is_empty() || !self.attachments.is_empty();
                                if ui
                                    .add_enabled(
                                        can_send,
                                        egui::Button::new(
                                            RichText::new(t(lang, "Kirim", "Send"))
                                                .size(11.5)
                                                .strong()
                                                .color(if can_send {
                                                    Color32::BLACK
                                                } else {
                                                    pal.text_muted
                                                }),
                                        )
                                        .fill(if can_send { mint } else { pal.bg_card })
                                        .corner_radius(CornerRadius::same(7))
                                        .min_size(Vec2::new(62.0, 26.0)),
                                    )
                                    .clicked()
                                {
                                    submit = true;
                                }
                            }
                        });

                        if submit {
                            if let Some(act) =
                                self.execute_input(ctx, lang, claude_cfg, active_note)
                            {
                                app_action = Some(act);
                            }
                            // Always keep/restore prompt focus right after pressing Enter
                            self.focus_input = true;
                            ctx.request_repaint();
                        }
                    });
            });

        app_action
    }

    fn execute_input(
        &mut self,
        ctx: &egui::Context,
        lang: Lang,
        claude_cfg: &ClaudeConfig,
        active_note: Option<(&str, &str)>,
    ) -> Option<TermAppAction> {
        // Stop voice dictation cleanly when user submits the prompt
        if let Some(live) = self.stt_live.take() {
            live.stop();
            self.stt_rx = None;
        }
        let mut raw = std::mem::take(&mut self.input);
        let attached_files = std::mem::take(&mut self.attachments);
        if raw.trim().is_empty() && !attached_files.is_empty() {
            raw = t(
                lang,
                "Tolong analisis file/gambar terlampir ini.",
                "Please analyze the attached file(s)/image(s).",
            )
            .to_string();
        }
        let Some(cmd) = parse_terminal_input(&raw) else {
            return None;
        };
        self.history.push(raw.trim().to_string());
        self.history_idx = None;
        let display_user = if attached_files.is_empty() {
            raw.trim().to_string()
        } else {
            let names: Vec<String> = attached_files
                .iter()
                .map(|p| {
                    format!(
                        "📎 {}",
                        p.file_name()
                            .map(|n| n.to_string_lossy().to_string())
                            .unwrap_or_else(|| p.display().to_string())
                    )
                })
                .collect();
            format!("{}\n{}", raw.trim(), names.join("  "))
        };
        self.entries.push(TermEntry {
            role: TermRole::User,
            text: display_user,
        });
        self.scroll_to_bottom = true;

        match cmd {
            ParsedCommand::Help => {
                let help = t(
                    lang,
                    "Perintah Claude Terminal:\n\
                     • <pesan apa saja>       — Chat dengan Claude CLI (bisa minta: 'buatkan catatan ... dan simpan')\n\
                     • /permissions           — Lihat/atur izin tool Claude (mis. /permissions allow WebSearch | /permissions web)\n\
                     • /copy                  — Salin balasan terakhir Claude ke clipboard\n\
                     • /new Judul | Isi       — Buat & simpan catatan baru langsung dari terminal\n\
                     • /save [Judul]          — Simpan balasan terakhir Claude sebagai catatan baru\n\
                     • /note [instruksi]      — Kirim catatan aktif ke Claude untuk diringkas/diedit\n\
                     • /insert                — Sisipkan balasan terakhir Claude ke catatan aktif\n\
                     • /cd <folder>           — Pindah folder kerja Claude CLI\n\
                     • /pwd                   — Tampilkan folder kerja saat ini\n\
                     • /model <nama>          — Ganti model (sonnet / opus / haiku / default)\n\
                     • /reset                 — Mulai sesi percakapan baru\n\
                     • /clear                 — Bersihkan layar terminal\n\
                     • !<perintah>            — Jalankan perintah shell langsung (mis. !ls, !git status)",
                    "Claude Terminal Commands:\n\
                     • <any message>          — Chat with Claude CLI (even ask: 'create a note about ... and save')\n\
                     • /permissions           — View/manage Claude tool permissions (e.g. /permissions allow WebSearch | /permissions web)\n\
                     • /copy                  — Copy Claude's last reply to clipboard\n\
                     • /new Title | Body      — Create & save a new note directly from the terminal\n\
                     • /save [Title]          — Save Claude's last reply as a new note\n\
                     • /note [prompt]         — Send active note to Claude to summarize/edit\n\
                     • /insert                — Insert Claude's last reply into the active note\n\
                     • /cd <folder>           — Change working directory for Claude CLI\n\
                     • /pwd                   — Print current working directory\n\
                     • /model <name>          — Switch model (sonnet / opus / haiku / default)\n\
                     • /reset                 — Start a fresh Claude session\n\
                     • /clear                 — Clear terminal output\n\
                     • !<command>             — Run a local shell command (e.g. !ls, !git status)",
                );
                self.entries.push(TermEntry {
                    role: TermRole::System,
                    text: help.to_string(),
                });
                None
            }
            ParsedCommand::Clear => {
                self.entries.clear();
                None
            }
            ParsedCommand::ResetSession => {
                self.session_id = None;
                self.entries.push(TermEntry {
                    role: TermRole::System,
                    text: t(
                        lang,
                        "Sesi percakapan Claude direset. Pesan berikutnya memulai sesi baru.",
                        "Claude session reset. Next message starts a fresh session.",
                    )
                    .into(),
                });
                None
            }
            ParsedCommand::Pwd => {
                self.entries.push(TermEntry {
                    role: TermRole::System,
                    text: self.cwd.display().to_string(),
                });
                None
            }
            ParsedCommand::Cd(arg) => {
                let target = if arg.is_empty() || arg == "~" {
                    dirs::home_dir().unwrap_or_else(|| PathBuf::from("."))
                } else if let Some(rest) = arg.strip_prefix("~/") {
                    dirs::home_dir()
                        .unwrap_or_else(|| PathBuf::from("."))
                        .join(rest)
                } else {
                    let p = PathBuf::from(&arg);
                    if p.is_absolute() {
                        p
                    } else {
                        self.cwd.join(p)
                    }
                };
                if let Ok(canon) = std::fs::canonicalize(&target) {
                    if canon.is_dir() {
                        self.cwd = canon.clone();
                        self.entries.push(TermEntry {
                            role: TermRole::System,
                            text: format!("cwd → {}", canon.display()),
                        });
                        return None;
                    }
                }
                self.entries.push(TermEntry {
                    role: TermRole::Error,
                    text: format!("Folder tidak ditemukan: {}", target.display()),
                });
                None
            }
            ParsedCommand::Model(m) => {
                if m.is_empty() || m.eq_ignore_ascii_case("default") {
                    self.model_override.clear();
                    self.entries.push(TermEntry {
                        role: TermRole::System,
                        text: "Model diatur ke default Claude CLI.".into(),
                    });
                } else {
                    self.model_override = m.clone();
                    self.entries.push(TermEntry {
                        role: TermRole::System,
                        text: format!("Model diatur ke: {m}"),
                    });
                }
                None
            }
            ParsedCommand::InsertLast => {
                if let Some(reply) = self.last_claude_reply() {
                    self.entries.push(TermEntry {
                        role: TermRole::System,
                        text: t(
                            lang,
                            "Balasan terakhir Claude disisipkan ke catatan aktif.",
                            "Inserted Claude's last reply into the active note.",
                        )
                        .into(),
                    });
                    Some(TermAppAction::InsertIntoActiveNote(reply))
                } else {
                    self.entries.push(TermEntry {
                        role: TermRole::Error,
                        text: t(
                            lang,
                            "Belum ada balasan Claude untuk disisipkan.",
                            "No Claude reply available to insert yet.",
                        )
                        .into(),
                    });
                    None
                }
            }
            ParsedCommand::NewNote { title, body } => {
                let final_body = match body {
                    Some(b) => b,
                    None => self.last_claude_reply().unwrap_or_default(),
                };
                let final_title = title.unwrap_or_else(|| {
                    if final_body.is_empty() {
                        t(lang, "Catatan Baru", "New Note").to_string()
                    } else {
                        infer_title_from_body(&final_body)
                    }
                });
                self.entries.push(TermEntry {
                    role: TermRole::System,
                    text: format!("✓ Membuat & menyimpan catatan baru: '{final_title}'"),
                });
                Some(TermAppAction::CreateNotes(vec![CreatedNoteSpec {
                    title: final_title,
                    body: final_body,
                    book_hint: None,
                    section_hint: None,
                }]))
            }
            ParsedCommand::SaveNote(title_opt) => {
                if let Some(reply) = self.last_claude_reply() {
                    let final_title = title_opt.unwrap_or_else(|| infer_title_from_body(&reply));
                    self.entries.push(TermEntry {
                        role: TermRole::System,
                        text: format!(
                            "✓ Menyimpan balasan terakhir Claude ke catatan: '{final_title}'"
                        ),
                    });
                    Some(TermAppAction::CreateNotes(vec![CreatedNoteSpec {
                        title: final_title,
                        body: reply,
                        book_hint: None,
                        section_hint: None,
                    }]))
                } else {
                    self.entries.push(TermEntry {
                        role: TermRole::System,
                        text: t(
                            lang,
                            "✓ Seluruh perubahan catatan telah disimpan ke disk.",
                            "✓ All pending note changes saved to disk.",
                        )
                        .into(),
                    });
                    Some(TermAppAction::SaveNow)
                }
            }
            ParsedCommand::Permissions(arg) => {
                self.handle_permissions_command(&arg, lang);
                None
            }
            ParsedCommand::CopyLast => {
                if let Some(reply) = self.last_claude_reply() {
                    ctx.copy_text(reply);
                    self.entries.push(TermEntry {
                        role: TermRole::System,
                        text: t(
                            lang,
                            "✓ Balasan terakhir Claude berhasil disalin ke clipboard.",
                            "✓ Claude's last reply copied to clipboard.",
                        )
                        .into(),
                    });
                } else {
                    self.entries.push(TermEntry {
                        role: TermRole::Error,
                        text: t(
                            lang,
                            "Belum ada balasan Claude untuk disalin.",
                            "No Claude reply available to copy yet.",
                        )
                        .into(),
                    });
                }
                None
            }
            ParsedCommand::Shell(shell_cmd) => {
                self.spawn_shell_command(ctx, shell_cmd);
                None
            }
            ParsedCommand::NotePrompt(instruction) => {
                let Some((title, body)) = active_note else {
                    self.entries.push(TermEntry {
                        role: TermRole::Error,
                        text: t(
                            lang,
                            "Buka catatan terlebih dahulu sebelum menggunakan perintah /note.",
                            "Open a note first before using /note.",
                        )
                        .into(),
                    });
                    return None;
                };
                let task = if instruction.is_empty() {
                    "Ringkas catatan ini dan berikan poin penting serta saran tindak lanjut."
                } else {
                    instruction.as_str()
                };
                let full_prompt = format!(
                    "Konteks catatan aktif di My Only Notes:\nJudul: {title}\n---\n{body}\n---\n\nPermintaan pengguna:\n{task}"
                );
                self.spawn_claude_turn(ctx, claude_cfg, full_prompt);
                None
            }
            ParsedCommand::Chat(msg) => {
                let mut prompt = if self.include_active_note {
                    if let Some((title, body)) = active_note {
                        format!(
                            "[Konteks catatan aktif: \"{title}\"]\n{body}\n\n[Pertanyaan/Perintah pengguna]\n{msg}"
                        )
                    } else {
                        msg
                    }
                } else {
                    msg
                };
                if !attached_files.is_empty() {
                    let list: String = attached_files
                        .iter()
                        .map(|p| format!("- {}", p.display()))
                        .collect::<Vec<_>>()
                        .join("\n");
                    prompt = format!(
                        "[File/Gambar terlampir — baca/analisis file berikut menggunakan tool Read:]\n{list}\n\n{prompt}"
                    );
                    if !self.allowed_tools.iter().any(|t| t == "Read") {
                        self.allowed_tools.push("Read".into());
                    }
                }
                self.spawn_claude_turn(ctx, claude_cfg, prompt);
                None
            }
        }
    }

    fn spawn_shell_command(&mut self, ctx: &egui::Context, shell_cmd: String) {
        self.running = true;
        self.turn_started_at = Some(std::time::Instant::now());
        self.got_delta_this_turn = true;
        self.cancel_flag.store(false, Ordering::SeqCst);
        let cwd = self.cwd.clone();
        let pid_slot = self.child_pid.clone();
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        let ctx_c = ctx.clone();

        self.entries.push(TermEntry {
            role: TermRole::Shell,
            text: String::new(),
        });

        std::thread::spawn(move || {
            #[cfg(windows)]
            let mut cmd = {
                let mut c = Command::new("cmd");
                c.args(["/C", &shell_cmd]);
                c
            };
            #[cfg(not(windows))]
            let mut cmd = {
                let mut c = Command::new("sh");
                c.args(["-c", &shell_cmd]);
                c
            };

            match cmd
                .current_dir(&cwd)
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
            {
                Ok(child) => {
                    if let Ok(mut g) = pid_slot.lock() {
                        *g = Some(child.id());
                    }
                    if let Ok(out) = child.wait_with_output() {
                        let stdout = String::from_utf8_lossy(&out.stdout);
                        let stderr = String::from_utf8_lossy(&out.stderr);
                        let combined = match (stdout.trim().is_empty(), stderr.trim().is_empty()) {
                            (false, true) => stdout.trim_end().to_string(),
                            (true, false) => stderr.trim_end().to_string(),
                            (false, false) => {
                                format!("{}\n{}", stdout.trim_end(), stderr.trim_end())
                            }
                            (true, true) => "(selesai tanpa keluaran)".to_string(),
                        };
                        if out.status.success() {
                            let _ = tx.send(TermStreamEvent::Delta(combined));
                        } else {
                            let _ = tx.send(TermStreamEvent::Error(combined));
                        }
                    }
                }
                Err(e) => {
                    let _ = tx.send(TermStreamEvent::Error(format!(
                        "Gagal menjalankan perintah shell: {e}"
                    )));
                }
            }
            if let Ok(mut g) = pid_slot.lock() {
                *g = None;
            }
            let _ = tx.send(TermStreamEvent::Done);
            ctx_c.request_repaint();
        });
    }

    fn spawn_claude_turn(
        &mut self,
        ctx: &egui::Context,
        claude_cfg: &ClaudeConfig,
        prompt: String,
    ) {
        self.running = true;
        self.turn_started_at = Some(std::time::Instant::now());
        self.got_delta_this_turn = false;
        self.cancel_flag.store(false, Ordering::SeqCst);
        self.entries.push(TermEntry {
            role: TermRole::Claude,
            text: String::new(),
        });

        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        let ctx_c = ctx.clone();
        let cwd = self.cwd.clone();
        let session_id = self.session_id.clone();
        let model_override = self.model_override.clone();
        let effective_allowed = self.effective_allowed_tools();
        let cfg_clone = claude_cfg.clone();
        let pid_slot = self.child_pid.clone();
        let cancel_bg = self.cancel_flag.clone();

        std::thread::spawn(move || {
            let cli_bin = if cfg_clone.mode == ClaudeMode::ClaudeCli {
                claude::find_claude_cli()
            } else {
                None
            };

            if let Some(bin) = cli_bin {
                let mut cmd = Command::new(&bin);
                cmd.current_dir(&cwd).args([
                    "-p",
                    "--output-format",
                    "stream-json",
                    "--verbose",
                    "--include-partial-messages",
                    "--append-system-prompt",
                    CLAUDE_NOTE_SYSTEM_PROMPT,
                ]);
                if !effective_allowed.is_empty() {
                    cmd.args(["--allowedTools", &effective_allowed.join(",")]);
                }
                if let Some(ref sid) = session_id {
                    cmd.args(["--resume", sid]);
                }
                if !model_override.trim().is_empty() {
                    cmd.args(["--model", model_override.trim()]);
                }
                cmd.stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped());

                match cmd.spawn() {
                    Ok(mut child) => {
                        if let Ok(mut g) = pid_slot.lock() {
                            *g = Some(child.id());
                        }
                        if let Some(mut stdin) = child.stdin.take() {
                            let _ = stdin.write_all(prompt.as_bytes());
                        }
                        if let Some(stdout) = child.stdout.take() {
                            let reader = BufReader::new(stdout);
                            for line in reader.lines().map_while(Result::ok) {
                                if cancel_bg.load(Ordering::SeqCst) {
                                    break;
                                }
                                for ev in parse_claude_stream_line(&line) {
                                    let _ = tx.send(ev);
                                    ctx_c.request_repaint();
                                }
                            }
                        }
                        let output = child.wait_with_output();
                        if !cancel_bg.load(Ordering::SeqCst) {
                            if let Ok(out) = output {
                                if !out.status.success() {
                                    let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
                                    if !err.is_empty() {
                                        let _ = tx.send(TermStreamEvent::Error(format!(
                                            "Claude CLI: {err}"
                                        )));
                                    }
                                }
                            }
                        }
                    }
                    Err(e) => {
                        let _ = tx.send(TermStreamEvent::Error(format!(
                            "Gagal menjalankan Claude CLI: {e}"
                        )));
                    }
                }
            } else {
                // Fallback to Anthropic Messages API via existing claude.rs helper
                let ad_hoc = claude::MasterPrompt {
                    id: "term".into(),
                    name: "Claude Terminal".into(),
                    instruction: CLAUDE_NOTE_SYSTEM_PROMPT.into(),
                };
                match claude::generate_with_claude(&cfg_clone, &ad_hoc, "Claude Terminal", &prompt) {
                    Ok(reply) => {
                        let _ = tx.send(TermStreamEvent::FullFallback(reply));
                    }
                    Err(e) => {
                        let _ = tx.send(TermStreamEvent::Error(e));
                    }
                }
            }

            if let Ok(mut g) = pid_slot.lock() {
                *g = None;
            }
            let _ = tx.send(TermStreamEvent::Done);
            ctx_c.request_repaint();
        });
    }

    /// Returns the combined list of allowed Claude CLI tools (`--allowedTools`) for this session.
    pub fn effective_allowed_tools(&self) -> Vec<String> {
        let mut out = self.allowed_tools.clone();
        if self.web_search_enabled {
            for tool in ["WebSearch", "WebFetch"] {
                if !out.iter().any(|t| t == tool) {
                    out.push(tool.to_string());
                }
            }
        }
        out
    }

    fn handle_permissions_command(&mut self, arg: &str, lang: Lang) {
        let trimmed = arg.trim();
        if trimmed.is_empty() {
            let eff = self.effective_allowed_tools();
            let list = if eff.is_empty() {
                t(lang, "(belum ada tool diizinkan)", "(no allowed tools)").to_string()
            } else {
                eff.join(", ")
            };
            let msg = format!(
                "{}: {list}\n\
                 {}\n\
                 • /permissions web              — {}\n\
                 • /permissions allow WebSearch  — {}\n\
                 • /permissions deny WebSearch   — {}",
                t(lang, "Izin Claude CLI aktif", "Active Claude CLI permissions"),
                t(lang, "Contoh penggunaan:", "Usage:"),
                t(lang, "Aktifkan/matikan izin pencarian web (WebSearch & WebFetch)", "Toggle web search (WebSearch & WebFetch)"),
                t(lang, "Izinkan tool & simpan ke ~/.claude/settings.json", "Allow a tool & persist to ~/.claude/settings.json"),
                t(lang, "Cabut izin tool dari daftar", "Remove a tool from the allow list"),
            );
            self.entries.push(TermEntry {
                role: TermRole::System,
                text: msg,
            });
            return;
        }

        let mut parts = trimmed.splitn(2, char::is_whitespace);
        let sub = parts.next().unwrap_or("").to_lowercase();
        let rest = parts.next().map(str::trim).unwrap_or("");

        match sub.as_str() {
            "web" => {
                self.web_search_enabled = !self.web_search_enabled;
                let _ = sync_web_permissions_to_settings(self.web_search_enabled);
                self.allowed_tools = load_claude_settings_allowed_tools();
                let st = if self.web_search_enabled {
                    t(
                        lang,
                        "✓ Izin pencarian web (WebSearch & WebFetch) AKTIF dan disimpan ke ~/.claude/settings.json.",
                        "✓ Web search (WebSearch & WebFetch) ENABLED and saved to ~/.claude/settings.json.",
                    )
                } else {
                    t(
                        lang,
                        "Izin pencarian web (WebSearch & WebFetch) dinonaktifkan.",
                        "Web search (WebSearch & WebFetch) disabled.",
                    )
                };
                self.entries.push(TermEntry {
                    role: TermRole::System,
                    text: st.into(),
                });
            }
            "allow" | "add" | "izinkan" => {
                let tools: Vec<String> = rest
                    .split([',', ' '])
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|s| s.to_string())
                    .collect();
                if tools.is_empty() {
                    self.entries.push(TermEntry {
                        role: TermRole::Error,
                        text: "Sebutkan nama tool, mis. /permissions allow WebSearch WebFetch".into(),
                    });
                    return;
                }
                for tool in &tools {
                    if tool.eq_ignore_ascii_case("web")
                        || tool.eq_ignore_ascii_case("websearch")
                        || tool.eq_ignore_ascii_case("webfetch")
                    {
                        self.web_search_enabled = true;
                    }
                    let _ = update_claude_settings_permission(tool, true);
                    if !self.allowed_tools.iter().any(|t| t == tool) {
                        self.allowed_tools.push(tool.clone());
                    }
                }
                self.entries.push(TermEntry {
                    role: TermRole::System,
                    text: format!(
                        "✓ Tool diizinkan & disimpan ke ~/.claude/settings.json: {}",
                        tools.join(", ")
                    ),
                });
            }
            "deny" | "remove" | "hapus" | "tolak" => {
                let tools: Vec<String> = rest
                    .split([',', ' '])
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|s| s.to_string())
                    .collect();
                if tools.is_empty() {
                    self.entries.push(TermEntry {
                        role: TermRole::Error,
                        text: "Sebutkan nama tool, mis. /permissions deny WebSearch".into(),
                    });
                    return;
                }
                for tool in &tools {
                    if tool.eq_ignore_ascii_case("websearch") || tool.eq_ignore_ascii_case("web") {
                        self.web_search_enabled = false;
                    }
                    let _ = update_claude_settings_permission(tool, false);
                    self.allowed_tools.retain(|t| t != tool);
                }
                self.entries.push(TermEntry {
                    role: TermRole::System,
                    text: format!("✓ Izin dicabut: {}", tools.join(", ")),
                });
            }
            _ => {
                // Shorthand: `/permissions WebSearch` allows it directly
                let _ = update_claude_settings_permission(trimmed, true);
                if trimmed.eq_ignore_ascii_case("websearch") || trimmed.eq_ignore_ascii_case("webfetch") {
                    self.web_search_enabled = true;
                }
                if !self.allowed_tools.iter().any(|t| t == trimmed) {
                    self.allowed_tools.push(trimmed.to_string());
                }
                self.entries.push(TermEntry {
                    role: TermRole::System,
                    text: format!("✓ Tool '{trimmed}' diizinkan & disimpan ke ~/.claude/settings.json."),
                });
            }
        }
    }

    /// Populates a sample Markdown reply (heading, bold, table) for `--terminal` visual checks.
    pub fn load_demo_markdown_sample(&mut self) {
        self.open = true;
        self.height = 310.0;
        self.entries = vec![
            TermEntry {
                role: TermRole::User,
                text: "perbedaan wisma dan vila".into(),
            },
            TermEntry {
                role: TermRole::Claude,
                text: "## Perbedaan Wisma dan Vila\n\n\
                       **Wisma** dan **vila** sama-sama bangunan, tetapi berbeda fungsi dan suasana.\n\n\
                       | Aspek | Wisma | Vila |\n\
                       |---|---|---|\n\
                       | **Arti** | Bangunan untuk tempat tinggal, menginap, atau kantor | Rumah peristirahatan, biasanya di luar kota |\n\
                       | **Fungsi** | Penginapan tamu atau pegawai, asrama, gedung pertemuan | Tempat berlibur dan bersantai |\n\
                       | **Lokasi** | Umumnya di kota atau dekat instansi, kampus, dan pusat kegiatan | Umumnya di pegunungan, pantai, atau pedesaan |\n\
                       | **Pengelola** | Sering milik instansi, perusahaan, organisasi, atau swasta | Milik pribadi atau disewakan |"
                    .into(),
            },
        ];
    }
}

// ============================================================================
// RICH MARKDOWN RENDERER FOR CLAUDE TERMINAL (HEADINGS, BOLD, CODE, TABLES)
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TermMdBlock {
    Heading { level: u8, text: String },
    Paragraph(String),
    Bullet { indent: usize, marker: String, text: String },
    CodeBlock { lang: String, code: String },
    Table { headers: Vec<String>, rows: Vec<Vec<String>> },
    Rule,
}

fn is_table_separator_line(line: &str) -> bool {
    let t = line.trim();
    if !t.contains('-') || !t.contains('|') {
        return false;
    }
    t.chars()
        .all(|c| matches!(c, '|' | '-' | ':' | ' ' | '\t'))
}

fn split_table_cells(line: &str) -> Vec<String> {
    let trimmed = line.trim();
    let stripped = trimmed.strip_prefix('|').unwrap_or(trimmed);
    let stripped = stripped.strip_suffix('|').unwrap_or(stripped);
    stripped
        .split('|')
        .map(|cell| cell.trim().to_string())
        .collect()
}

/// Parses Claude's Markdown output into structured blocks (headings, tables, code blocks,
/// lists, paragraphs, and rules) so the terminal renders clean rich typography & bordered tables.
pub fn parse_term_markdown_blocks(input: &str) -> Vec<TermMdBlock> {
    let lines: Vec<&str> = input.lines().collect();
    let mut blocks = Vec::new();
    let mut i = 0usize;

    while i < lines.len() {
        let raw = lines[i];
        let trimmed = raw.trim();

        if trimmed.is_empty() {
            i += 1;
            continue;
        }

        // 1. Fenced code block (```lang ... ```)
        if let Some(rest) = trimmed.strip_prefix("```") {
            let lang = rest.trim().to_string();
            i += 1;
            let mut code_lines = Vec::new();
            while i < lines.len() && !lines[i].trim().starts_with("```") {
                code_lines.push(lines[i]);
                i += 1;
            }
            if i < lines.len() {
                i += 1; // skip closing fence
            }
            blocks.push(TermMdBlock::CodeBlock {
                lang,
                code: code_lines.join("\n"),
            });
            continue;
        }

        // 2. Markdown Table (header row with `|` followed by `|---|---|` separator)
        if trimmed.contains('|')
            && i + 1 < lines.len()
            && is_table_separator_line(lines[i + 1])
        {
            let headers = split_table_cells(trimmed);
            let ncols = headers.len().max(1);
            i += 2; // skip header + separator
            let mut rows = Vec::new();
            while i < lines.len() {
                let row_line = lines[i].trim();
                if row_line.is_empty() || !row_line.contains('|') {
                    break;
                }
                let mut cells = split_table_cells(row_line);
                cells.resize(ncols, String::new());
                rows.push(cells);
                i += 1;
            }
            blocks.push(TermMdBlock::Table { headers, rows });
            continue;
        }

        // 3. Headings (#, ##, ###, ####)
        if let Some((lvl, htxt)) = parse_heading_line(trimmed) {
            blocks.push(TermMdBlock::Heading {
                level: lvl,
                text: htxt.to_string(),
            });
            i += 1;
            continue;
        }

        // 4. Horizontal rule (---, ***, ___)
        if trimmed.len() >= 3
            && (trimmed.chars().all(|c| c == '-' || c == ' ')
                || trimmed.chars().all(|c| c == '*' || c == ' ')
                || trimmed.chars().all(|c| c == '_' || c == ' '))
        {
            blocks.push(TermMdBlock::Rule);
            i += 1;
            continue;
        }

        // 5. Bullet / Numbered list item
        let leading_spaces = raw.len().saturating_sub(raw.trim_start().len());
        if let Some((marker, body)) = parse_list_line(trimmed) {
            blocks.push(TermMdBlock::Bullet {
                indent: leading_spaces / 2,
                marker,
                text: body.to_string(),
            });
            i += 1;
            continue;
        }

        // 6. Regular paragraph (merge consecutive plain lines that aren't special blocks)
        let mut para = trimmed.to_string();
        i += 1;
        while i < lines.len() {
            let next = lines[i].trim();
            if next.is_empty()
                || next.starts_with("```")
                || parse_heading_line(next).is_some()
                || parse_list_line(next).is_some()
                || (next.contains('|')
                    && i + 1 < lines.len()
                    && is_table_separator_line(lines[i + 1]))
            {
                break;
            }
            para.push('\n');
            para.push_str(next);
            i += 1;
        }
        blocks.push(TermMdBlock::Paragraph(para));
    }

    blocks
}

fn parse_heading_line(trimmed: &str) -> Option<(u8, &str)> {
    let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
    if (1..=4).contains(&hashes) && trimmed.as_bytes().get(hashes) == Some(&b' ') {
        Some((hashes as u8, trimmed[hashes + 1..].trim()))
    } else {
        None
    }
}

fn parse_list_line(trimmed: &str) -> Option<(String, &str)> {
    if let Some(rest) = trimmed
        .strip_prefix("- ")
        .or_else(|| trimmed.strip_prefix("* "))
        .or_else(|| trimmed.strip_prefix("• "))
    {
        return Some(("•".into(), rest.trim()));
    }
    let digits = trimmed.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digits > 0 && digits <= 3 {
        let after = &trimmed[digits..];
        if let Some(rest) = after.strip_prefix(". ").or_else(|| after.strip_prefix(") ")) {
            return Some((format!("{}.", &trimmed[..digits]), rest.trim()));
        }
    }
    None
}

fn bold_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("Bold".into()))
}

/// Builds a rich `LayoutJob` rendering `**bold**`, `__bold__`, `*italic*`, `` `code` ``,
/// and `~~strike~~` cleanly with crisp bold typography (no literal `**` clutter).
fn build_term_inline_job(
    text: &str,
    size: f32,
    base_color: Color32,
    pal: &Palette,
    force_bold: bool,
) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    let chars: Vec<char> = text.chars().collect();
    let n = chars.len();
    let mut i = 0usize;

    let normal_fmt = TextFormat {
        font_id: if force_bold {
            bold_font(size)
        } else {
            FontId::proportional(size)
        },
        color: base_color,
        ..Default::default()
    };
    let bold_fmt = TextFormat {
        font_id: bold_font(size),
        color: if pal.dark {
            Color32::from_rgb(248, 250, 252)
        } else {
            Color32::from_rgb(15, 23, 42)
        },
        ..Default::default()
    };
    let italic_fmt = TextFormat {
        font_id: FontId::proportional(size),
        italics: true,
        color: base_color,
        ..Default::default()
    };
    let code_fmt = TextFormat {
        font_id: FontId::monospace((size - 0.6).max(10.5)),
        color: if pal.dark {
            Color32::from_rgb(125, 211, 252)
        } else {
            Color32::from_rgb(24, 88, 186)
        },
        background: if pal.dark {
            Color32::from_rgb(22, 46, 66)
        } else {
            Color32::from_rgb(226, 238, 255)
        },
        ..Default::default()
    };
    let strike_fmt = TextFormat {
        font_id: FontId::proportional(size),
        strikethrough: Stroke::new(1.0_f32, pal.text_muted),
        color: pal.text_muted,
        ..Default::default()
    };

    let mut buf = String::new();
    let flush = |job: &mut egui::text::LayoutJob, buf: &mut String, fmt: &TextFormat| {
        if !buf.is_empty() {
            job.append(buf, 0.0, fmt.clone());
            buf.clear();
        }
    };

    while i < n {
        // Inline code: `...`
        if chars[i] == '`' {
            if let Some(end) = (i + 1..n).find(|&k| chars[k] == '`') {
                flush(&mut job, &mut buf, &normal_fmt);
                let inner: String = chars[i + 1..end].iter().collect();
                job.append(&format!(" {inner} "), 0.0, code_fmt.clone());
                i = end + 1;
                continue;
            }
        }
        // Bold: **...** or __...__ (also renders nested `code` cleanly without raw backticks!)
        if i + 1 < n && ((chars[i] == '*' && chars[i + 1] == '*') || (chars[i] == '_' && chars[i + 1] == '_')) {
            let delim = chars[i];
            if let Some(end) = (i + 2..n.saturating_sub(1))
                .find(|&k| chars[k] == delim && chars[k + 1] == delim)
            {
                flush(&mut job, &mut buf, &normal_fmt);
                let inner_chars = &chars[i + 2..end];
                let mut j = 0;
                let mut bbuf = String::new();
                while j < inner_chars.len() {
                    if inner_chars[j] == '`' {
                        if let Some(cend) = (j + 1..inner_chars.len()).find(|&k| inner_chars[k] == '`') {
                            if !bbuf.is_empty() {
                                job.append(&bbuf, 0.0, bold_fmt.clone());
                                bbuf.clear();
                            }
                            let code_inner: String = inner_chars[j + 1..cend].iter().collect();
                            job.append(&format!(" {code_inner} "), 0.0, code_fmt.clone());
                            j = cend + 1;
                            continue;
                        }
                    }
                    bbuf.push(inner_chars[j]);
                    j += 1;
                }
                if !bbuf.is_empty() {
                    job.append(&bbuf, 0.0, bold_fmt.clone());
                }
                i = end + 2;
                continue;
            }
        }
        // Strikethrough: ~~...~~
        if i + 1 < n && chars[i] == '~' && chars[i + 1] == '~' {
            if let Some(end) = (i + 2..n.saturating_sub(1))
                .find(|&k| chars[k] == '~' && chars[k + 1] == '~')
            {
                flush(&mut job, &mut buf, &normal_fmt);
                let inner: String = chars[i + 2..end].iter().collect();
                job.append(&inner, 0.0, strike_fmt.clone());
                i = end + 2;
                continue;
            }
        }
        // Italic: *...*
        if chars[i] == '*' && i + 1 < n && !chars[i + 1].is_whitespace() {
            if let Some(end) = (i + 1..n).find(|&k| chars[k] == '*') {
                flush(&mut job, &mut buf, &normal_fmt);
                let inner: String = chars[i + 1..end].iter().collect();
                job.append(&inner, 0.0, italic_fmt.clone());
                i = end + 1;
                continue;
            }
        }

        buf.push(chars[i]);
        i += 1;
    }
    flush(&mut job, &mut buf, &normal_fmt);
    job
}

fn render_term_claude_markdown(
    ui: &mut egui::Ui,
    pal: &Palette,
    text: &str,
    max_w: f32,
    entry_idx: usize,
) {
    let blocks = parse_term_markdown_blocks(text);
    if blocks.is_empty() {
        return;
    }
    let cyan = Color32::from_rgb(56, 189, 248);

    for (bidx, block) in blocks.iter().enumerate() {
        match block {
            TermMdBlock::Heading { level, text } => {
                if bidx > 0 {
                    ui.add_space(6.0);
                }
                let (sz, col) = match level {
                    1 => (17.5, pal.text_primary),
                    2 => (15.2, pal.text_primary),
                    3 => (13.6, cyan),
                    _ => (12.8, pal.text_primary),
                };
                let job = build_term_inline_job(text, sz, col, pal, true);
                ui.add(egui::Label::new(job).wrap().selectable(true));
                ui.add_space(3.0);
            }
            TermMdBlock::Paragraph(p) => {
                let job = build_term_inline_job(p, 12.6, pal.text_primary, pal, false);
                ui.add(egui::Label::new(job).wrap().selectable(true));
                ui.add_space(4.0);
            }
            TermMdBlock::Bullet {
                indent,
                marker,
                text,
            } => {
                ui.horizontal_top(|ui| {
                    if *indent > 0 {
                        ui.add_space((*indent as f32 * 14.0).min(42.0));
                    }
                    ui.add_space(10.0);
                    ui.label(
                        RichText::new(marker)
                            .font(bold_font(12.6))
                            .color(cyan),
                    );
                    ui.add_space(6.0);
                    let job = build_term_inline_job(text, 12.6, pal.text_primary, pal, false);
                    ui.add(egui::Label::new(job).wrap().selectable(true));
                });
                ui.add_space(3.0);
            }
            TermMdBlock::CodeBlock { lang, code } => {
                let code_bg = if pal.dark {
                    Color32::from_rgb(16, 22, 34)
                } else {
                    Color32::from_rgb(235, 240, 248)
                };
                Frame::new()
                    .fill(code_bg)
                    .stroke(Stroke::new(1.0_f32, pal.border))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::symmetric(10, 7))
                    .show(ui, |ui| {
                        ui.set_max_width((max_w - 6.0).max(160.0));
                        if !lang.is_empty() {
                            ui.label(
                                RichText::new(lang)
                                    .font(FontId::monospace(10.0))
                                    .color(pal.text_muted),
                            );
                            ui.add_space(2.0);
                        }
                        ui.add(
                            egui::Label::new(
                                RichText::new(code)
                                    .font(FontId::monospace(11.8))
                                    .color(pal.text_primary),
                            )
                            .wrap()
                            .selectable(true),
                        );
                    });
                ui.add_space(5.0);
            }
            TermMdBlock::Table { headers, rows } => {
                render_term_markdown_table(
                    ui,
                    pal,
                    headers,
                    rows,
                    max_w,
                    (entry_idx, bidx),
                );
                ui.add_space(6.0);
            }
            TermMdBlock::Rule => {
                ui.add_space(3.0);
                ui.add(egui::Separator::default().spacing(4.0));
                ui.add_space(3.0);
            }
        }
    }
}

fn render_term_markdown_table(
    ui: &mut egui::Ui,
    pal: &Palette,
    headers: &[String],
    rows: &[Vec<String>],
    max_w: f32,
    salt: (usize, usize),
) {
    let ncols = headers.len().max(1);
    let table_w = (max_w - 6.0).max(200.0);

    // Estimate natural column weights based on content length so narrow label columns
    // (like "Aspek") stay compact while descriptive columns get generous wrapping width.
    let mut weights = vec![10usize; ncols];
    for (c, h) in headers.iter().enumerate() {
        weights[c] = weights[c].max(h.chars().count().clamp(8, 26));
    }
    for row in rows {
        for (c, cell) in row.iter().enumerate().take(ncols) {
            let clean_len = cell.replace("**", "").chars().count();
            weights[c] = weights[c].max(clean_len.clamp(10, 44));
        }
    }
    let total_weight: f32 = weights.iter().sum::<usize>().max(1) as f32;
    let inner_table_w = (table_w - 2.0).max(200.0);
    let col_widths: Vec<f32> = weights
        .iter()
        .map(|&w| ((w as f32 / total_weight) * inner_table_w).max(88.0))
        .collect();
    // Normalize if min-clamping exceeded inner_table_w
    let sum_w: f32 = col_widths.iter().sum();
    let col_widths: Vec<f32> = if sum_w > inner_table_w && sum_w > 0.0 {
        col_widths
            .into_iter()
            .map(|w| w * (inner_table_w / sum_w))
            .collect()
    } else {
        col_widths
    };

    let hdr_bg = if pal.dark {
        Color32::from_rgb(24, 34, 52)
    } else {
        Color32::from_rgb(226, 236, 249)
    };
    let row_even = if pal.dark {
        Color32::from_rgb(15, 20, 31)
    } else {
        Color32::from_rgb(252, 253, 255)
    };
    let row_odd = if pal.dark {
        Color32::from_rgb(19, 25, 38)
    } else {
        Color32::from_rgb(243, 247, 252)
    };

    Frame::new()
        .fill(row_even)
        .stroke(Stroke::new(1.0_f32, pal.border_strong))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::ZERO)
        .show(ui, |ui| {
            ui.set_min_width(inner_table_w);
            ui.set_max_width(inner_table_w);
            ui.spacing_mut().item_spacing = Vec2::ZERO;

            // Header Row
            let hdr_resp = Frame::new()
                .fill(hdr_bg)
                .corner_radius(CornerRadius {
                    nw: 7,
                    ne: 7,
                    sw: 0,
                    se: 0,
                })
                .inner_margin(Margin::ZERO)
                .show(ui, |ui| {
                    ui.set_min_width(inner_table_w);
                    ui.set_max_width(inner_table_w);
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::ZERO;
                        for (c, h) in headers.iter().enumerate() {
                            let cw = col_widths[c];
                            ui.allocate_ui_with_layout(
                                Vec2::new(cw, 26.0),
                                Layout::top_down(Align::LEFT),
                                |ui| {
                                    ui.set_min_width(cw);
                                    ui.set_max_width(cw);
                                    Frame::new()
                                        .inner_margin(Margin::symmetric(10, 6))
                                        .show(ui, |ui| {
                                            ui.set_min_width((cw - 20.0).max(36.0));
                                            ui.set_max_width((cw - 20.0).max(36.0));
                                            let job = build_term_inline_job(
                                                h,
                                                12.2,
                                                pal.text_primary,
                                                pal,
                                                true,
                                            );
                                            ui.add(egui::Label::new(job).wrap().selectable(true));
                                        });
                                },
                            );
                        }
                    });
                });

            // Header vertical dividers + bottom hairline
            let hr = hdr_resp.response.rect;
            ui.painter().line_segment(
                [
                    egui::Pos2::new(hr.left(), hr.bottom()),
                    egui::Pos2::new(hr.right(), hr.bottom()),
                ],
                Stroke::new(1.0_f32, pal.border_strong),
            );
            let mut hvx = hr.left();
            for cw in col_widths.iter().take(ncols.saturating_sub(1)) {
                hvx += *cw;
                ui.painter().line_segment(
                    [
                        egui::Pos2::new(hvx, hr.top()),
                        egui::Pos2::new(hvx, hr.bottom()),
                    ],
                    Stroke::new(1.0_f32, pal.border.linear_multiply(0.65)),
                );
            }

            // Data Rows
            let row_count = rows.len();
            for (ridx, row) in rows.iter().enumerate() {
                let bg = if ridx % 2 == 0 { row_even } else { row_odd };
                let cr = if ridx + 1 == row_count {
                    CornerRadius {
                        nw: 0,
                        ne: 0,
                        sw: 7,
                        se: 7,
                    }
                } else {
                    CornerRadius::ZERO
                };
                let _ = salt;
                let resp = Frame::new()
                    .fill(bg)
                    .corner_radius(cr)
                    .inner_margin(Margin::ZERO)
                    .show(ui, |ui| {
                        ui.set_min_width(inner_table_w);
                        ui.set_max_width(inner_table_w);
                        ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::ZERO;
                            for (c, cell) in row.iter().enumerate().take(ncols) {
                                let cw = col_widths[c];
                                ui.allocate_ui_with_layout(
                                    Vec2::new(cw, 24.0),
                                    Layout::top_down(Align::LEFT),
                                    |ui| {
                                        ui.set_min_width(cw);
                                        ui.set_max_width(cw);
                                        Frame::new()
                                            .inner_margin(Margin::symmetric(10, 5))
                                            .show(ui, |ui| {
                                                ui.set_min_width((cw - 20.0).max(36.0));
                                                ui.set_max_width((cw - 20.0).max(36.0));
                                                let job = build_term_inline_job(
                                                    cell,
                                                    12.0,
                                                    pal.text_primary,
                                                    pal,
                                                    false,
                                                );
                                                ui.add(
                                                    egui::Label::new(job).wrap().selectable(true),
                                                );
                                            });
                                    },
                                );
                            }
                        });
                    });
                // Subtle horizontal row divider + vertical column dividers
                let rr = resp.response.rect;
                if ridx + 1 < row_count {
                    ui.painter().line_segment(
                        [
                            egui::Pos2::new(rr.left(), rr.bottom()),
                            egui::Pos2::new(rr.right(), rr.bottom()),
                        ],
                        Stroke::new(1.0_f32, pal.border.linear_multiply(0.65)),
                    );
                }
                let mut vx = rr.left();
                for cw in col_widths.iter().take(ncols.saturating_sub(1)) {
                    vx += *cw;
                    ui.painter().line_segment(
                        [
                            egui::Pos2::new(vx, rr.top()),
                            egui::Pos2::new(vx, rr.bottom()),
                        ],
                        Stroke::new(1.0_f32, pal.border.linear_multiply(0.55)),
                    );
                }
            }
        });
}

fn claude_settings_path() -> Option<PathBuf> {
    Some(dirs::home_dir()?.join(".claude").join("settings.json"))
}

fn load_claude_settings_allowed_tools() -> Vec<String> {
    let Some(path) = claude_settings_path() else {
        return Vec::new();
    };
    let Ok(raw) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return Vec::new();
    };
    val.pointer("/permissions/allow")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|s| s.as_str().map(|x| x.to_string()))
                .collect()
        })
        .unwrap_or_default()
}

/// Safely adds or removes `tool` in `permissions.allow` inside a Claude settings JSON string
/// while preserving all existing fields.
pub fn merge_permission_in_json(raw_json: &str, tool: &str, allow: bool) -> Result<String, String> {
    let mut root: serde_json::Value = if raw_json.trim().is_empty() {
        serde_json::json!({})
    } else {
        serde_json::from_str(raw_json).map_err(|e| format!("JSON settings.json tidak valid: {e}"))?
    };
    let obj = root
        .as_object_mut()
        .ok_or_else(|| "Root settings.json bukan objek JSON".to_string())?;
    let perms = obj
        .entry("permissions")
        .or_insert_with(|| serde_json::json!({}));
    if !perms.is_object() {
        *perms = serde_json::json!({});
    }
    let allow_arr = perms
        .as_object_mut()
        .unwrap()
        .entry("allow")
        .or_insert_with(|| serde_json::json!([]));
    if !allow_arr.is_array() {
        *allow_arr = serde_json::json!([]);
    }
    let list = allow_arr.as_array_mut().unwrap();
    if allow {
        if !list.iter().any(|v| v.as_str() == Some(tool)) {
            list.push(serde_json::Value::String(tool.to_string()));
        }
    } else {
        list.retain(|v| v.as_str() != Some(tool));
    }
    serde_json::to_string_pretty(&root).map_err(|e| format!("Gagal menyusun JSON: {e}"))
}

fn update_claude_settings_permission(tool: &str, allow: bool) -> Result<(), String> {
    let path = claude_settings_path().ok_or("Folder ~/.claude tidak ditemukan")?;
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let existing = std::fs::read_to_string(&path).unwrap_or_default();
    let updated = merge_permission_in_json(&existing, tool, allow)?;
    std::fs::write(&path, updated).map_err(|e| format!("Gagal menulis settings.json: {e}"))
}

fn sync_web_permissions_to_settings(enabled: bool) -> Result<(), String> {
    update_claude_settings_permission("WebSearch", enabled)?;
    update_claude_settings_permission("WebFetch", enabled)
}

fn kill_pid(pid: u32) {
    #[cfg(unix)]
    {
        let _ = Command::new("kill")
            .args(["-TERM", &pid.to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    #[cfg(windows)]
    {
        let _ = Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/F"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_terminal_slash_shell_and_chat_commands() {
        assert_eq!(parse_terminal_input("/help"), Some(ParsedCommand::Help));
        assert_eq!(parse_terminal_input("/clear"), Some(ParsedCommand::Clear));
        assert_eq!(parse_terminal_input("/reset"), Some(ParsedCommand::ResetSession));
        assert_eq!(parse_terminal_input("/cd ~/Documents"), Some(ParsedCommand::Cd("~/Documents".into())));
        assert_eq!(parse_terminal_input("/model sonnet"), Some(ParsedCommand::Model("sonnet".into())));
        assert_eq!(parse_terminal_input("/insert"), Some(ParsedCommand::InsertLast));
        assert_eq!(
            parse_terminal_input("/new Ringkasan"),
            Some(ParsedCommand::NewNote {
                title: Some("Ringkasan".into()),
                body: None,
            })
        );
        assert_eq!(
            parse_terminal_input("/create Belanja | Susu dan kopi"),
            Some(ParsedCommand::NewNote {
                title: Some("Belanja".into()),
                body: Some("Susu dan kopi".into()),
            })
        );
        assert_eq!(
            parse_terminal_input("/save Rapat Q2"),
            Some(ParsedCommand::SaveNote(Some("Rapat Q2".into())))
        );
        assert_eq!(parse_terminal_input("/note ringkas 3 poin"), Some(ParsedCommand::NotePrompt("ringkas 3 poin".into())));
        assert_eq!(parse_terminal_input("!git status"), Some(ParsedCommand::Shell("git status".into())));
        assert_eq!(parse_terminal_input("Halo Claude"), Some(ParsedCommand::Chat("Halo Claude".into())));
        assert_eq!(parse_terminal_input("   "), None);
    }

    #[test]
    fn extracts_claude_create_note_blocks_cleanly() {
        let reply = "Baik, saya buatkan catatannya!\n\
            :::CREATE_NOTE\n\
            TITLE: Jadwal Rilis v0.4\n\
            BOOK: Kerja\n\
            SECTION: Rapat\n\
            ---\n\
            # Jadwal Rilis\n\
            - [ ] Uji Windows\n\
            - [ ] Uji macOS\n\
            :::END_NOTE\n\
            Sudah saya simpan.";
        let (notes, cleaned) = extract_create_note_blocks(reply);
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].title, "Jadwal Rilis v0.4");
        assert_eq!(notes[0].book_hint.as_deref(), Some("Kerja"));
        assert_eq!(notes[0].section_hint.as_deref(), Some("Rapat"));
        assert!(notes[0].body.contains("Uji Windows"));
        assert!(!cleaned.contains(":::CREATE_NOTE"));
        assert!(cleaned.contains("Sudah saya simpan."));
    }

    #[test]
    fn parses_claude_cli_stream_json_deltas_and_session_id() {
        let delta_line = r#"{"type":"stream_event","session_id":"sess-123","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"Halo "}}}"#;
        let evs = parse_claude_stream_line(delta_line);
        assert!(evs.iter().any(|e| matches!(e, TermStreamEvent::SessionId(s) if s == "sess-123")));
        assert!(evs.iter().any(|e| matches!(e, TermStreamEvent::Delta(t) if t == "Halo ")));

        let result_line = r#"{"type":"result","session_id":"sess-123","is_error":false,"result":"Halo dunia!"}"#;
        let evs2 = parse_claude_stream_line(result_line);
        assert!(evs2.iter().any(|e| matches!(e, TermStreamEvent::FullFallback(t) if t == "Halo dunia!")));
    }

    #[test]
    fn terminal_history_navigates_up_and_down() {
        let mut term = ClaudeTerminal::default();
        term.history = vec!["satu".into(), "dua".into(), "tiga".into()];
        term.navigate_history(true);
        assert_eq!(term.input, "tiga");
        term.navigate_history(true);
        assert_eq!(term.input, "dua");
        term.navigate_history(false);
        assert_eq!(term.input, "tiga");
        term.navigate_history(false);
        assert_eq!(term.input, "");
    }

    #[test]
    fn parses_markdown_headings_tables_and_code_blocks_for_terminal() {
        let md = "## Perbedaan Wisma dan Vila\n\n\
                  **Wisma** dan **vila** berbeda fungsi.\n\n\
                  | Aspek | Wisma | Vila |\n\
                  |---|---|---|\n\
                  | **Arti** | Penginapan | Rumah liburan |\n\
                  | **Lokasi** | Di kota | Di pegunungan |\n\n\
                  ```rust\n\
                  println!(\"ok\");\n\
                  ```";
        let blocks = parse_term_markdown_blocks(md);
        assert!(matches!(
            &blocks[0],
            TermMdBlock::Heading { level: 2, text } if text == "Perbedaan Wisma dan Vila"
        ));
        assert!(matches!(&blocks[1], TermMdBlock::Paragraph(p) if p.contains("**Wisma**")));
        match &blocks[2] {
            TermMdBlock::Table { headers, rows } => {
                assert_eq!(headers, &vec!["Aspek", "Wisma", "Vila"]);
                assert_eq!(rows.len(), 2);
                assert_eq!(rows[0][0], "**Arti**");
                assert_eq!(rows[1][2], "Di pegunungan");
            }
            other => panic!("expected Table block, got {other:?}"),
        }
        assert!(matches!(
            &blocks[3],
            TermMdBlock::CodeBlock { lang, code } if lang == "rust" && code.contains("println!")
        ));
    }

    #[test]
    fn permissions_command_and_settings_json_merge_cleanly() {
        assert_eq!(
            parse_terminal_input("/permissions"),
            Some(ParsedCommand::Permissions(String::new()))
        );
        assert_eq!(
            parse_terminal_input("/permissions allow WebSearch"),
            Some(ParsedCommand::Permissions("allow WebSearch".into()))
        );
        assert_eq!(parse_terminal_input("/copy"), Some(ParsedCommand::CopyLast));

        let initial = r#"{"theme":"dark","permissions":{"allow":["Read"]}}"#;
        let added = merge_permission_in_json(initial, "WebSearch", true).unwrap();
        assert!(added.contains("\"theme\": \"dark\""));
        assert!(added.contains("\"Read\""));
        assert!(added.contains("\"WebSearch\""));

        let removed = merge_permission_in_json(&added, "WebSearch", false).unwrap();
        assert!(removed.contains("\"Read\""));
        assert!(!removed.contains("\"WebSearch\""));
    }
}
