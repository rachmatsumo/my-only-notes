use chrono::Local;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use uuid::Uuid;

use crate::i18n::Lang;

pub const NOTE_EXTS: &[&str] = &[
    "txt", "md", "markdown", "html", "htm", "org", "rst", "log", "csv",
];

// "Biru" (blue) leads the list so new books/sections auto-cycle through non-purple colors
// first; "Ungu" (purple) is still available for anyone who wants to pick it manually.
pub const SWATCH_COLORS: &[(&str, &str)] = &[
    ("Biru", "#38BDF8"),
    ("Teal", "#2DD4BF"),
    ("Hijau", "#34D399"),
    ("Kuning", "#FBBF24"),
    ("Oranye", "#FB923C"),
    ("Merah Muda", "#FB7185"),
    ("Indigo", "#818CF8"),
    ("Ungu", "#8B5CF6"),
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NotebookStore {
    pub books: Vec<Book>,
    #[serde(default = "default_dark_mode")]
    pub dark_mode: bool,
    #[serde(default = "default_show_coolby")]
    pub show_coolby: bool,
    #[serde(default)]
    pub coolby_float_on_close: bool,
    /// Floating Coolby pet size: 0=XS, 1=S, 2=M (default), 3=XL.
    #[serde(default = "default_coolby_size")]
    pub coolby_size: u8,
    #[serde(default)]
    pub lang: Lang,
    /// Deleted Books/Sections/Pages kept for `TRASH_RETENTION_DAYS` days before auto-purge.
    #[serde(default)]
    pub trash: Vec<TrashItem>,
}

/// How long a deleted item stays recoverable in the Trash before it is purged for good.
pub const TRASH_RETENTION_DAYS: i64 = 30;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum TrashItem {
    Page {
        id: String,
        book_id: String,
        book_name: String,
        section_id: String,
        section_name: String,
        page: Page,
        trashed_at: String,
    },
    Section {
        id: String,
        book_id: String,
        book_name: String,
        section: Section,
        trashed_at: String,
    },
    Book {
        id: String,
        book: Book,
        trashed_at: String,
    },
}

impl TrashItem {
    pub fn id(&self) -> &str {
        match self {
            TrashItem::Page { id, .. } => id,
            TrashItem::Section { id, .. } => id,
            TrashItem::Book { id, .. } => id,
        }
    }

    pub fn trashed_at(&self) -> &str {
        match self {
            TrashItem::Page { trashed_at, .. } => trashed_at,
            TrashItem::Section { trashed_at, .. } => trashed_at,
            TrashItem::Book { trashed_at, .. } => trashed_at,
        }
    }

    /// Days remaining before this item is auto-purged, floored at 0.
    pub fn days_left(&self) -> i64 {
        let elapsed = chrono::NaiveDateTime::parse_from_str(self.trashed_at(), "%Y-%m-%d %H:%M")
            .ok()
            .map(|t| Local::now().naive_local().signed_duration_since(t).num_days())
            .unwrap_or(0);
        (TRASH_RETENTION_DAYS - elapsed).max(0)
    }
}

fn default_dark_mode() -> bool {
    true
}

fn default_show_coolby() -> bool {
    true
}

fn default_coolby_size() -> u8 {
    2 // M
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Book {
    pub id: String,
    pub name: String,
    #[serde(default = "default_book_color")]
    pub color: String,
    pub sections: Vec<Section>,
}

fn default_book_color() -> String {
    "#38BDF8".to_string()
}

pub const SECTION_ICONS: &[(&str, &str)] = &[
    ("auto", "Otomatis"),
    ("bolt", "Petir"),
    ("layers", "Lapisan"),
    ("bookmark", "Penanda"),
    ("folder", "Folder"),
    ("star", "Bintang"),
    ("code", "Kode"),
    ("lock", "Brankas"),
    ("book", "Buku"),
    ("calendar", "Jadwal"),
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Section {
    pub id: String,
    pub name: String,
    #[serde(default = "default_section_color")]
    pub color: String,
    /// Optional custom icon key (`"bolt"`, `"layers"`, `"bookmark"`, `"folder"`, `"star"`, `"code"`, `"lock"`, `"book"`, `"calendar"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// Optional parent section ID so a section acts as a Sub-Section (Sub-Bab) under a parent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
    /// Optional visual Divider header separating groups of sections inside a Book.
    #[serde(default)]
    pub is_divider: bool,
    pub pages: Vec<Page>,
}

fn default_section_color() -> String {
    "#38BDF8".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PageReminder {
    /// Local timestamp in `"YYYY-MM-DD HH:MM"` format.
    pub at: String,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub fired: bool,
}

/// Preset metadata field suggestions shown when the user chooses to add/edit metadata.
/// None of these are stored or shown on a note unless explicitly added by the user.
pub const PRESET_META_KEYS: &[&str] = &[
    "Author",
    "Lead By",
    "Place Taken",
    "Duration",
    "Deadline",
    "Reference",
    "Tag",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoteMeta {
    pub key: String,
    pub value: String,
}

/// A scheduled task or milestone rendered on the interactive Gantt chart / timeline.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GanttTask {
    pub id: String,
    pub title: String,
    /// Start date in `"YYYY-MM-DD"` format.
    pub start: String,
    /// Inclusive end date in `"YYYY-MM-DD"` format.
    pub end: String,
    /// Completion percentage (`0..=100`).
    #[serde(default)]
    pub progress: u8,
    /// Optional assignee / PIC / owner.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub owner: String,
    /// Bar accent color hex (e.g. `"#38BDF8"`).
    #[serde(default = "default_section_color")]
    pub color: String,
    /// Renders as a milestone diamond marker on the timeline when `true`.
    #[serde(default)]
    pub milestone: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Page {
    pub id: String,
    pub title: String,
    pub body: String,
    #[serde(default)]
    pub locked: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub salt: Option<String>,
    #[serde(default = "now_stamp")]
    pub created: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated: Option<String>,
    #[serde(default)]
    pub is_html: bool,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub archived: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reminder: Option<PageReminder>,
    /// Optional user-defined dynamic metadata pairs (Author, Lead By, Place Taken, Duration,
    /// Deadline, Reference, Tag, or any custom field). Empty unless explicitly added.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub meta: Vec<NoteMeta>,
    /// Optional project schedule / timeline tasks rendered in the interactive Gantt chart.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gantt_tasks: Vec<GanttTask>,
    /// Decrypted plaintext kept only in memory while unlocked for the session.
    #[serde(skip)]
    pub plain: Option<String>,
}

impl Page {
    /// Removes metadata entries with blank key or blank value so untouched placeholder rows
    /// never linger on a note once the user closes the metadata editor.
    /// Returns `true` if any entry was removed or trimmed.
    pub fn prune_empty_meta(&mut self) -> bool {
        let before = self.meta.clone();
        self.meta.retain_mut(|m| {
            let k = m.key.trim().to_string();
            let v = m.value.trim().to_string();
            m.key = k;
            m.value = v;
            !m.key.is_empty() && !m.value.is_empty()
        });
        self.meta != before
    }

    /// Count of populated metadata entries (both key and value non-empty).
    pub fn populated_meta_count(&self) -> usize {
        self.meta
            .iter()
            .filter(|m| !m.key.trim().is_empty() && !m.value.trim().is_empty())
            .count()
    }
}

pub fn now_stamp() -> String {
    Local::now().format("%Y-%m-%d %H:%M").to_string()
}

pub fn new_id() -> String {
    Uuid::new_v4().simple().to_string()
}

pub fn new_page(title: impl Into<String>, body: impl Into<String>) -> Page {
    Page {
        id: new_id(),
        title: title.into(),
        body: body.into(),
        locked: false,
        salt: None,
        created: now_stamp(),
        updated: None,
        is_html: false,
        pinned: false,
        archived: false,
        color: None,
        reminder: None,
        meta: Vec::new(),
        gantt_tasks: Vec::new(),
        plain: None,
    }
}

#[allow(dead_code)]
pub fn new_section(name: impl Into<String>, color: impl Into<String>, pages: Vec<Page>) -> Section {
    Section {
        id: new_id(),
        name: name.into(),
        color: color.into(),
        icon: None,
        parent_id: None,
        is_divider: false,
        pages,
    }
}

pub fn default_data_file() -> PathBuf {
    let base = dirs::data_local_dir().unwrap_or_else(|| PathBuf::from("."));
    base.join("catatan-notebook").join("notebooks.json")
}

pub fn sample_data() -> NotebookStore {
    let quick_sec_id = new_id();
    let mut welcome_page = new_page(
        "Selamat Datang di My Only Notes",
        "# My Only Notes — Catatan Modern untuk Ubuntu 🚀\n\n\
         Kelola semua ide, dokumen, dan catatan penting Anda dalam struktur **Buku › Bagian › Sub-Bagian › Halaman** ala OneNote.\n\n\
         ## Fitur Utama\n\
         • 📅 **Dukungan Emoji Penuh & HTML** — tampilkan emoji berwarna asli dan catatan HTML kaya format.\n\
         • ✅ **Ceklis Interaktif** — klik kotak ceklis untuk langsung mencoret tugas yang selesai.\n\
         • 📂 **Impor & Sortir Otomatis (Offline)** — kelompokkan berkas `.txt`, `.md`, `.html`, atau folder secara lokal.\n\
         • 🔒 **Enkripsi Kata Sandi (AES-256)** — kunci halaman sensitif agar hanya bisa dibuka dengan kata sandi Anda.\n\n\
         ## Mulai Cepat\n\
         - [ ] Buat buku catatan, bagian, atau sub-bagian baru dari bilah samping kiri\n\
         - [ ] Coba klik kotak ceklis ini agar langsung tercoret\n\
         - [x] Nikmati tampilan modern berbasis Rust yang ringan & cepat",
    );
    welcome_page.pinned = true;
    welcome_page.color = Some("#38BDF8".into());

    let mut todo_page = new_page(
        "Daftar Belanja & Tugas",
        "# Rencana Akhir Pekan\n\n\
         - [ ] Biji kopi arabika 250g\n\
         - [ ] Roti gandum & telur organik\n\
         - [x] Cadangkan folder catatan penting\n\
         - [ ] Rapikan catatan proyek bulan ini",
    );
    todo_page.color = Some("#34D399".into());

    let store = NotebookStore {
        dark_mode: true,
        show_coolby: true,
        coolby_float_on_close: false,
        coolby_size: default_coolby_size(),
        lang: Lang::Id,
        trash: Vec::new(),
        books: vec![
            Book {
                id: new_id(),
                name: "Buku Pribadi".into(),
                color: "#2DD4BF".into(),
                sections: vec![
                    Section {
                        id: quick_sec_id.clone(),
                        name: "Catatan Cepat".into(),
                        color: "#38BDF8".into(),
                        icon: Some("bolt".into()),
                        parent_id: None,
                        is_divider: false,
                        pages: vec![
                            welcome_page,
                            todo_page,
                            new_page(
                                "Ringkasan Rapat",
                                "# Catatan Diskusi Produk\n\n\
                                 • Fokus pada kecepatan buka aplikasi dan pencarian instan.\n\
                                 • Pastikan catatan terenkripsi tidak pernah tersimpan sebagai teks biasa di disk.\n\
                                 • Sediakan pratinjau rapi untuk daftar dan ceklis.",
                            ),
                        ],
                    },
                    Section {
                        id: new_id(),
                        name: "Catatan Harian".into(),
                        color: "#2DD4BF".into(),
                        icon: Some("calendar".into()),
                        parent_id: Some(quick_sec_id),
                        is_divider: false,
                        pages: vec![new_page(
                            "Jurnal Hari Ini",
                            "# Jurnal Singkat\n\nSub-bagian ini tersusun rapi di bawah **Catatan Cepat** seperti sub-bab.",
                        )],
                    },
                    Section {
                        id: new_id(),
                        name: "Ide & Riset".into(),
                        color: "#34D399".into(),
                        icon: Some("layers".into()),
                        parent_id: None,
                        is_divider: false,
                        pages: vec![new_page(
                            "Pustaka Referensi",
                            "# Kumpulan Ide\n\nTulis riset, kutipan, atau tautan penting di sini.",
                        )],
                    },
                    Section {
                        id: new_id(),
                        name: "Keamanan & Arsip".into(),
                        color: "#FBBF24".into(),
                        icon: None,
                        parent_id: None,
                        is_divider: true,
                        pages: Vec::new(),
                    },
                    Section {
                        id: new_id(),
                        name: "Brankas Pribadi".into(),
                        color: "#FB7185".into(),
                        icon: Some("bookmark".into()),
                        parent_id: None,
                        is_divider: false,
                        pages: vec![new_page(
                            "Catatan Sensitif",
                            "Klik tombol Kunci di bilah atas untuk melindungi halaman ini dengan kata sandi AES-256-GCM.",
                        )],
                    },
                ],
            },
            Book {
                id: new_id(),
                name: "Kerja & Proyek".into(),
                color: "#FBBF24".into(),
                sections: vec![Section {
                    id: new_id(),
                    name: "Sprint Mingguan".into(),
                    color: "#FB923C".into(),
                    icon: Some("bolt".into()),
                    parent_id: None,
                    is_divider: false,
                    pages: vec![new_page(
                        "Target Minggu Ini",
                        "# Target Utama\n\n- [ ] Tinjau progres desain antarmuka\n- [ ] Siapkan presentasi hari Jumat\n- [x] Dokumentasikan alur kerja tim",
                    )],
                }],
            },
        ],
    };
    store
}

impl NotebookStore {
    pub fn load(path: &Path) -> Self {
        let mut store = match fs::read_to_string(path) {
            Ok(raw) => serde_json::from_str(&raw).unwrap_or_else(|_| sample_data()),
            Err(_) => sample_data(),
        };
        store.purge_expired_trash();
        store
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("Gagal membuat folder data: {e}"))?;
        }
        let tmp = path.with_extension("json.tmp");
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| format!("Gagal menyusun data JSON: {e}"))?;
        fs::write(&tmp, json).map_err(|e| format!("Gagal menulis berkas sementara: {e}"))?;
        fs::rename(&tmp, path).map_err(|e| format!("Gagal menyimpan berkas: {e}"))?;
        Ok(())
    }

    /// Moves a page from `from_sec_id` to `(to_book_id, to_sec_id)`.
    /// Returns `Some((target_book_name, target_sec_name))` on success.
    pub fn move_page_to_section(
        &mut self,
        from_sec_id: &str,
        page_id: &str,
        to_book_id: &str,
        to_sec_id: &str,
    ) -> Option<(String, String)> {
        if from_sec_id == to_sec_id {
            return None;
        }
        // Verify destination exists and is not a divider first
        let target_exists = self
            .books
            .iter()
            .find(|b| b.id == to_book_id)
            .and_then(|b| b.sections.iter().find(|s| s.id == to_sec_id && !s.is_divider))
            .is_some();
        if !target_exists {
            return None;
        }

        // Remove page from source section
        let mut extracted: Option<Page> = None;
        'outer: for book in &mut self.books {
            for sec in &mut book.sections {
                if sec.id == from_sec_id {
                    if let Some(pos) = sec.pages.iter().position(|p| p.id == page_id) {
                        extracted = Some(sec.pages.remove(pos));
                        break 'outer;
                    }
                }
            }
        }
        let page = extracted?;

        // Insert into target section
        for book in &mut self.books {
            if book.id == to_book_id {
                let bname = book.name.clone();
                if let Some(sec) = book.sections.iter_mut().find(|s| s.id == to_sec_id) {
                    let sname = sec.name.clone();
                    sec.pages.insert(0, page);
                    return Some((bname, sname));
                }
            }
        }
        None
    }

    /// Moves a page into the first section of `to_book_id` (creating a default section if empty).
    /// Returns `Some((to_sec_id, book_name, sec_name))` on success.
    pub fn move_page_to_book(
        &mut self,
        from_sec_id: &str,
        page_id: &str,
        to_book_id: &str,
    ) -> Option<(String, String, String)> {
        let to_sec_id = {
            let book = self.books.iter_mut().find(|b| b.id == to_book_id)?;
            if let Some(first_real) = book.sections.iter().find(|s| !s.is_divider) {
                first_real.id.clone()
            } else {
                let sid = new_id();
                book.sections.push(Section {
                    id: sid.clone(),
                    name: "Bagian Umum".into(),
                    color: "#38BDF8".into(),
                    icon: None,
                    parent_id: None,
                    is_divider: false,
                    pages: Vec::new(),
                });
                sid
            }
        };
        let (bname, sname) = self.move_page_to_section(from_sec_id, page_id, to_book_id, &to_sec_id)?;
        Some((to_sec_id, bname, sname))
    }

    /// Moves an entire section from `from_book_id` into `to_book_id`.
    /// Returns `Some((target_book_name, section_name))` on success.
    pub fn move_section_to_book(
        &mut self,
        from_book_id: &str,
        section_id: &str,
        to_book_id: &str,
    ) -> Option<(String, String)> {
        if from_book_id == to_book_id {
            return None;
        }
        if !self.books.iter().any(|b| b.id == to_book_id) {
            return None;
        }
        let mut extracted: Option<Section> = None;
        let mut children: Vec<Section> = Vec::new();
        for book in &mut self.books {
            if book.id == from_book_id {
                if let Some(pos) = book.sections.iter().position(|s| s.id == section_id) {
                    extracted = Some(book.sections.remove(pos));
                    let mut i = 0;
                    while i < book.sections.len() {
                        if book.sections[i].parent_id.as_deref() == Some(section_id) {
                            children.push(book.sections.remove(i));
                        } else {
                            i += 1;
                        }
                    }
                    break;
                }
            }
        }
        let mut sec = extracted?;
        sec.parent_id = None;
        let sname = sec.name.clone();
        if let Some(target_book) = self.books.iter_mut().find(|b| b.id == to_book_id) {
            let bname = target_book.name.clone();
            target_book.sections.push(sec);
            target_book.sections.extend(children);
            return Some((bname, sname));
        }
        None
    }

    /// Removes items that have sat in the Trash longer than `TRASH_RETENTION_DAYS`.
    pub fn purge_expired_trash(&mut self) {
        self.trash.retain(|item| item.days_left() > 0);
    }

    fn ensure_book(&mut self, book_id: &str, book_name: &str) -> usize {
        if let Some(idx) = self.books.iter().position(|b| b.id == book_id) {
            return idx;
        }
        self.books.push(Book {
            id: book_id.to_string(),
            name: book_name.to_string(),
            color: default_book_color(),
            sections: Vec::new(),
        });
        self.books.len() - 1
    }

    fn ensure_section(&mut self, book_idx: usize, section_id: &str, section_name: &str) -> usize {
        if let Some(idx) = self.books[book_idx]
            .sections
            .iter()
            .position(|s| s.id == section_id)
        {
            return idx;
        }
        self.books[book_idx].sections.push(Section {
            id: section_id.to_string(),
            name: section_name.to_string(),
            color: default_section_color(),
            icon: None,
            parent_id: None,
            is_divider: false,
            pages: Vec::new(),
        });
        self.books[book_idx].sections.len() - 1
    }

    /// Moves `book_id` into the Trash. Returns `true` on success.
    pub fn trash_book(&mut self, book_id: &str) -> bool {
        if let Some(pos) = self.books.iter().position(|b| b.id == book_id) {
            let book = self.books.remove(pos);
            self.trash.push(TrashItem::Book {
                id: new_id(),
                book,
                trashed_at: now_stamp(),
            });
            true
        } else {
            false
        }
    }

    /// Moves `section_id` (and only its own pages, not any promoted sub-sections) into the Trash.
    pub fn trash_section(&mut self, book_id: &str, section_id: &str) -> bool {
        let Some(book) = self.books.iter_mut().find(|b| b.id == book_id) else {
            return false;
        };
        let Some(pos) = book.sections.iter().position(|s| s.id == section_id) else {
            return false;
        };
        let section = book.sections.remove(pos);
        let book_name = book.name.clone();
        self.trash.push(TrashItem::Section {
            id: new_id(),
            book_id: book_id.to_string(),
            book_name,
            section,
            trashed_at: now_stamp(),
        });
        true
    }

    /// Moves `page_id` out of `section_id` and into the Trash.
    pub fn trash_page(&mut self, section_id: &str, page_id: &str) -> bool {
        for book in &mut self.books {
            if let Some(sec) = book.sections.iter_mut().find(|s| s.id == section_id) {
                if let Some(ppos) = sec.pages.iter().position(|p| p.id == page_id) {
                    let page = sec.pages.remove(ppos);
                    let book_id = book.id.clone();
                    let book_name = book.name.clone();
                    let section_name = sec.name.clone();
                    self.trash.push(TrashItem::Page {
                        id: new_id(),
                        book_id,
                        book_name,
                        section_id: section_id.to_string(),
                        section_name,
                        page,
                        trashed_at: now_stamp(),
                    });
                    return true;
                }
            }
        }
        false
    }

    /// Restores a trashed item by its Trash entry id, recreating its parent Book/Section
    /// if those were also deleted in the meantime. Returns `(book_id, section_id, page_id)` hints
    /// for re-selecting the restored item, when applicable.
    pub fn restore_trash_item(
        &mut self,
        trash_id: &str,
    ) -> Option<(Option<String>, Option<String>, Option<String>)> {
        let pos = self.trash.iter().position(|i| i.id() == trash_id)?;
        let item = self.trash.remove(pos);
        match item {
            TrashItem::Book { book, .. } => {
                let bid = book.id.clone();
                self.books.push(book);
                Some((Some(bid), None, None))
            }
            TrashItem::Section {
                book_id,
                book_name,
                section,
                ..
            } => {
                let book_idx = self.ensure_book(&book_id, &book_name);
                let sid = section.id.clone();
                self.books[book_idx].sections.push(section);
                Some((Some(book_id), Some(sid), None))
            }
            TrashItem::Page {
                book_id,
                book_name,
                section_id,
                section_name,
                page,
                ..
            } => {
                let book_idx = self.ensure_book(&book_id, &book_name);
                let sec_idx = self.ensure_section(book_idx, &section_id, &section_name);
                let pid = page.id.clone();
                self.books[book_idx].sections[sec_idx].pages.push(page);
                Some((Some(book_id), Some(section_id), Some(pid)))
            }
        }
    }

    /// Permanently removes a Trash entry by its Trash entry id.
    pub fn purge_trash_item(&mut self, trash_id: &str) -> bool {
        let before = self.trash.len();
        self.trash.retain(|i| i.id() != trash_id);
        self.trash.len() != before
    }

    /// Duplicates `page_id` inside `section_id`, placing the copy right after the original.
    /// Returns the new duplicate page's ID on success.
    pub fn duplicate_page(&mut self, section_id: &str, page_id: &str) -> Option<String> {
        for book in &mut self.books {
            for sec in &mut book.sections {
                if sec.id == section_id {
                    if let Some(pos) = sec.pages.iter().position(|p| p.id == page_id) {
                        let orig = &sec.pages[pos];
                        let mut copy = orig.clone();
                        copy.id = new_id();
                        copy.title = format!("{} (Salinan)", orig.title.trim());
                        copy.created = now_stamp();
                        copy.updated = None;
                        if let Some(rem) = copy.reminder.as_mut() {
                            rem.fired = false;
                        }
                        let new_pid = copy.id.clone();
                        sec.pages.insert(pos + 1, copy);
                        return Some(new_pid);
                    }
                }
            }
        }
        None
    }

    /// Swaps `page_id` with its previous (`up`) or next sibling of the same pinned status
    /// inside `section_id`, for manual drag-free reordering. Returns `true` if it moved.
    pub fn move_page(&mut self, section_id: &str, page_id: &str, up: bool) -> bool {
        for book in &mut self.books {
            if let Some(sec) = book.sections.iter_mut().find(|s| s.id == section_id) {
                let Some(cur) = sec.pages.iter().position(|p| p.id == page_id) else {
                    return false;
                };
                let pinned = sec.pages[cur].pinned;
                let siblings: Vec<usize> = sec
                    .pages
                    .iter()
                    .enumerate()
                    .filter(|(_, p)| p.pinned == pinned)
                    .map(|(i, _)| i)
                    .collect();
                let Some(pos) = siblings.iter().position(|&i| i == cur) else {
                    return false;
                };
                let target = if up {
                    pos.checked_sub(1).map(|p| siblings[p])
                } else {
                    siblings.get(pos + 1).copied()
                };
                if let Some(other) = target {
                    sec.pages.swap(cur, other);
                    return true;
                }
                return false;
            }
        }
        false
    }

    /// Swaps `section_id` with its previous (`up`) or next sibling sharing the same parent
    /// (top-level or the same Sub-Section parent) inside `book_id`.
    pub fn move_section(&mut self, book_id: &str, section_id: &str, up: bool) -> bool {
        let Some(book) = self.books.iter_mut().find(|b| b.id == book_id) else {
            return false;
        };
        let Some(cur) = book.sections.iter().position(|s| s.id == section_id) else {
            return false;
        };
        let parent = book.sections[cur].parent_id.clone();
        let siblings: Vec<usize> = book
            .sections
            .iter()
            .enumerate()
            .filter(|(_, s)| s.parent_id == parent)
            .map(|(i, _)| i)
            .collect();
        let Some(pos) = siblings.iter().position(|&i| i == cur) else {
            return false;
        };
        let target = if up {
            pos.checked_sub(1).map(|p| siblings[p])
        } else {
            siblings.get(pos + 1).copied()
        };
        if let Some(other) = target {
            book.sections.swap(cur, other);
            true
        } else {
            false
        }
    }

    /// Swaps `book_id` with its previous (`up`) or next sibling in the Books list.
    pub fn move_book(&mut self, book_id: &str, up: bool) -> bool {
        let Some(cur) = self.books.iter().position(|b| b.id == book_id) else {
            return false;
        };
        let target = if up {
            cur.checked_sub(1)
        } else if cur + 1 < self.books.len() {
            Some(cur + 1)
        } else {
            None
        };
        if let Some(other) = target {
            self.books.swap(cur, other);
            true
        } else {
            false
        }
    }
}

pub fn strip_html_scripts_and_styles(input: &str) -> String {
    let s = strip_tag_block(input, "script");
    let s = strip_tag_block(&s, "style");
    strip_tag_block(&s, "head")
}

pub fn html_to_text(input: &str) -> String {
    // Strip <script>, <style>, and <head> blocks
    let cleaned = strip_html_scripts_and_styles(input);

    let mut out = String::with_capacity(cleaned.len());
    let mut chars = cleaned.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '<' {
            let mut tag = String::new();
            for tc in chars.by_ref() {
                if tc == '>' {
                    break;
                }
                tag.push(tc);
            }
            let lower = tag.trim().to_ascii_lowercase();
            let name = lower.split_whitespace().next().unwrap_or("");
            match name {
                "br" | "br/" | "/p" | "/div" | "/li" | "/h1" | "/h2" | "/h3" | "/h4" | "/h5"
                | "/h6" | "/tr" => out.push('\n'),
                "li" => out.push_str("• "),
                _ => {}
            }
        } else {
            out.push(c);
        }
    }

    decode_html_entities(&out)
        .lines()
        .map(|l| l.trim_end())
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string()
}

fn strip_tag_block(input: &str, tag: &str) -> String {
    let lower = input.to_ascii_lowercase();
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let mut out = String::with_capacity(input.len());
    let mut idx = 0;
    while idx < input.len() {
        if let Some(pos) = lower[idx..].find(&open) {
            out.push_str(&input[idx..idx + pos]);
            let after_open = idx + pos + open.len();
            if let Some(end_rel) = lower[after_open..].find(&close) {
                idx = after_open + end_rel + close.len();
            } else {
                break;
            }
        } else {
            out.push_str(&input[idx..]);
            break;
        }
    }
    out
}

fn extract_html_title(input: &str) -> Option<String> {
    let lower = input.to_ascii_lowercase();
    let start = lower.find("<title")?;
    let gt = lower[start..].find('>')? + start + 1;
    let end = lower[gt..].find("</title>")? + gt;
    let title = decode_html_entities(input[gt..end].trim());
    if title.is_empty() {
        None
    } else {
        Some(title)
    }
}

pub fn decode_html_entities(s: &str) -> String {
    s.replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
}

pub fn read_note_file(path: &Path) -> Result<Page, String> {
    let bytes = fs::read(path).map_err(|e| format!("Gagal membaca {}: {e}", path.display()))?;
    let raw = String::from_utf8_lossy(&bytes).into_owned();
    let mut title = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Catatan Impor")
        .to_string();

    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    let is_html = ext == "html" || ext == "htm";
    let body = if is_html {
        if let Some(t) = extract_html_title(&raw) {
            title = t;
        }
        strip_html_scripts_and_styles(&raw).trim().to_string()
    } else {
        raw
    };

    let mut page = new_page(title, body);
    page.is_html = is_html;
    Ok(page)
}

pub fn collect_note_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    collect_recursive(dir, &mut out);
    out.sort();
    out
}

fn collect_recursive(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut items: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    items.sort();
    for path in items {
        if path.is_dir() {
            collect_recursive(&path, out);
        } else if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
            let lower = ext.to_ascii_lowercase();
            if NOTE_EXTS.contains(&lower.as_str()) {
                out.push(path);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_import_extracts_title_and_strips_scripts() {
        let html = "<html><head><title>Catatan &amp; Ide</title><style>body{color:red}</style></head>\
                    <body><h1>Halo</h1><script>alert(1)</script><ul><li>Satu</li><li>Dua</li></ul></body></html>";
        assert_eq!(extract_html_title(html).as_deref(), Some("Catatan & Ide"));
        let txt = html_to_text(html);
        assert!(txt.contains("Halo"));
        assert!(txt.contains("• Satu"));
        assert!(!txt.contains("alert"));
        assert!(!txt.contains("color:red"));
    }

    #[test]
    fn preserves_legacy_json_without_new_fields() {
        let old_json = r##"{
            "books": [{
                "id": "b1",
                "name": "Buku Lama",
                "color": "#8B5CF6",
                "sections": [{
                    "id": "s1",
                    "name": "Impor Lama",
                    "color": "#38BDF8",
                    "pages": [{
                        "id": "p1",
                        "title": "Catatan Eksisting",
                        "body": "Isi catatan yang sudah diimpor sebelumnya",
                        "locked": false,
                        "created": "2026-12-14 23:45"
                    }]
                }]
            }]
        }"##;
        let loaded: NotebookStore = serde_json::from_str(old_json).expect("legacy json loads");
        assert!(loaded.dark_mode);
        assert_eq!(loaded.books.len(), 1);
        assert_eq!(loaded.books[0].sections[0].pages[0].title, "Catatan Eksisting");
        assert!(!loaded.books[0].sections[0].pages[0].is_html);
    }

    #[test]
    fn move_page_and_section_between_books() {
        let mut store = sample_data();
        let b1_id = store.books[0].id.clone();
        let b2_id = store.books[1].id.clone();
        let s1_id = store.books[0].sections[0].id.clone();
        let s2_id = store.books[0].sections[1].id.clone();
        let p1_id = store.books[0].sections[0].pages[0].id.clone();

        // Move page to another section in same book
        let moved = store.move_page_to_section(&s1_id, &p1_id, &b1_id, &s2_id);
        assert!(moved.is_some());
        assert!(store.books[0].sections[1].pages.iter().any(|p| p.id == p1_id));
        assert!(!store.books[0].sections[0].pages.iter().any(|p| p.id == p1_id));

        // Move page to another book
        let moved_b = store.move_page_to_book(&s2_id, &p1_id, &b2_id);
        assert!(moved_b.is_some());
        assert!(store.books[1].sections[0].pages.iter().any(|p| p.id == p1_id));

        // Move entire section to another book
        let moved_s = store.move_section_to_book(&b1_id, &s2_id, &b2_id);
        assert!(moved_s.is_some());
        assert!(store.books[1].sections.iter().any(|s| s.id == s2_id));

        // Duplicate page
        let orig_sec = store.books[1].sections[0].id.clone();
        let orig_pid = store.books[1].sections[0].pages[0].id.clone();
        let dup_pid = store.duplicate_page(&orig_sec, &orig_pid).expect("duplicate");
        assert_ne!(dup_pid, orig_pid);
        assert!(store.books[1].sections[0].pages.iter().any(|p| p.id == dup_pid && p.title.contains("(Salinan)")));
    }

    #[test]
    fn subsections_dividers_pins_colors_and_lang_roundtrip() {
        let mut store = sample_data();
        assert_eq!(store.lang, Lang::Id);
        store.lang = store.lang.toggle();
        assert_eq!(store.lang, Lang::En);
        assert!(store.books[0].sections.iter().any(|s| s.parent_id.is_some()));
        assert!(store.books[0].sections.iter().any(|s| s.is_divider));
        assert!(store.books[0].sections[0].pages[0].pinned);
        assert_eq!(
            store.books[0].sections[0].pages[0].color.as_deref(),
            Some("#38BDF8")
        );

        let json = serde_json::to_string(&store).expect("serialize");
        let parsed: NotebookStore = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(parsed.lang, Lang::En);
        assert!(parsed.books[0].sections.iter().any(|s| s.parent_id.is_some()));
        assert!(parsed.books[0].sections.iter().any(|s| s.is_divider));
        assert!(parsed.books[0].sections[0].pages[0].pinned);
    }

    #[test]
    fn manual_reorder_swaps_adjacent_siblings_only() {
        let mut store = sample_data();

        // Books: swap the first two notebooks.
        let b0 = store.books[0].id.clone();
        let b1 = store.books[1].id.clone();
        assert!(store.move_book(&b1, true));
        assert_eq!(store.books[0].id, b1);
        assert_eq!(store.books[1].id, b0);
        // Moving the now-first book further up is a no-op.
        assert!(!store.move_book(&b1, true));

        // Sections: top-level sections reorder independently of sub-sections.
        let bid = store.books[1].id.clone(); // "Buku Pribadi" after the swap above
        let top_level: Vec<String> = store.books[1]
            .sections
            .iter()
            .filter(|s| s.parent_id.is_none())
            .map(|s| s.id.clone())
            .collect();
        let first_top = top_level[0].clone();
        let second_top = top_level[1].clone();
        assert!(store.move_section(&bid, &second_top, true));
        let new_first = store.books[1]
            .sections
            .iter()
            .find(|s| s.parent_id.is_none())
            .unwrap()
            .id
            .clone();
        assert_eq!(new_first, second_top);
        assert_ne!(new_first, first_top);

        // Pages: moving the only pinned page up/down among unpinned siblings is a no-op
        // once it's already first among its own pinned group.
        let sid = store.books[1]
            .sections
            .iter()
            .find(|s| s.id == first_top || s.id == second_top)
            .map(|s| s.id.clone())
            .unwrap();
        if let Some(sec) = store.books[1].sections.iter_mut().find(|s| s.id == sid) {
            if sec.pages.len() >= 2 {
                let p0 = sec.pages[0].id.clone();
                let p1 = sec.pages[1].id.clone();
                assert!(store.move_page(&sid, &p1, true));
                let sec2 = store.books[1].sections.iter().find(|s| s.id == sid).unwrap();
                assert_eq!(sec2.pages[0].id, p1);
                assert_eq!(sec2.pages[1].id, p0);
            }
        }
    }

    #[test]
    fn trash_page_then_restore_round_trips() {
        let mut store = sample_data();
        let sid = store.books[0].sections[0].id.clone();
        let pid = store.books[0].sections[0].pages[0].id.clone();
        let pages_before = store.books[0].sections[0].pages.len();

        assert!(store.trash_page(&sid, &pid));
        assert_eq!(store.books[0].sections[0].pages.len(), pages_before - 1);
        assert_eq!(store.trash.len(), 1);

        let trash_id = store.trash[0].id().to_string();
        let (bid, rsid, rpid) = store.restore_trash_item(&trash_id).expect("restore");
        assert_eq!(rpid, Some(pid.clone()));
        assert_eq!(rsid, Some(sid.clone()));
        assert!(bid.is_some());
        assert!(store.trash.is_empty());
        assert!(store.books[0].sections[0].pages.iter().any(|p| p.id == pid));
    }

    #[test]
    fn trash_section_recreates_missing_book_on_restore() {
        let mut store = sample_data();
        let bid = store.books[0].id.clone();
        let sid = store.books[0].sections[0].id.clone();

        assert!(store.trash_section(&bid, &sid));
        assert!(!store.books[0].sections.iter().any(|s| s.id == sid));

        // Simulate the original book also being deleted before the section is restored.
        store.books.retain(|b| b.id != bid);

        let trash_id = store.trash[0].id().to_string();
        let (rbid, rsid, _) = store.restore_trash_item(&trash_id).expect("restore");
        assert_eq!(rbid, Some(bid.clone()));
        assert_eq!(rsid, Some(sid.clone()));
        assert!(store.books.iter().any(|b| b.id == bid));
        assert!(store.books.iter().any(|b| b.sections.iter().any(|s| s.id == sid)));
    }

    #[test]
    fn purge_expired_trash_removes_old_items_only() {
        let mut store = sample_data();
        let sid = store.books[0].sections[0].id.clone();
        let pid = store.books[0].sections[0].pages[0].id.clone();
        store.trash_page(&sid, &pid);

        // Freshly trashed items must survive a purge.
        store.purge_expired_trash();
        assert_eq!(store.trash.len(), 1);

        // Back-date the trashed_at stamp past the retention window, then purge again.
        if let TrashItem::Page { trashed_at, .. } = &mut store.trash[0] {
            *trashed_at = (Local::now() - chrono::Duration::days(TRASH_RETENTION_DAYS + 1))
                .format("%Y-%m-%d %H:%M")
                .to_string();
        }
        store.purge_expired_trash();
        assert!(store.trash.is_empty());
    }

    #[test]
    fn note_meta_defaults_empty_and_prunes_blank_entries() {
        let mut page = new_page("Rapat Tim", "Catatan rapat");
        assert!(page.meta.is_empty());
        assert_eq!(page.populated_meta_count(), 0);

        // Empty meta should be omitted from serialized JSON.
        let json_empty = serde_json::to_string(&page).unwrap();
        assert!(!json_empty.contains("\"meta\""));
        let decoded_empty: Page = serde_json::from_str(&json_empty).unwrap();
        assert!(decoded_empty.meta.is_empty());

        // Add populated + blank entries and verify pruning removes only blanks.
        page.meta.push(NoteMeta {
            key: " Author ".into(),
            value: " Abdul ".into(),
        });
        page.meta.push(NoteMeta {
            key: "Deadline".into(),
            value: "   ".into(),
        });
        page.meta.push(NoteMeta {
            key: "Custom Field".into(),
            value: "Jakarta".into(),
        });
        assert!(page.prune_empty_meta());
        assert_eq!(page.meta.len(), 2);
        assert_eq!(page.meta[0].key, "Author");
        assert_eq!(page.meta[0].value, "Abdul");
        assert_eq!(page.meta[1].key, "Custom Field");
        assert_eq!(page.meta[1].value, "Jakarta");

        let json_filled = serde_json::to_string(&page).unwrap();
        let roundtrip: Page = serde_json::from_str(&json_filled).unwrap();
        assert_eq!(roundtrip.meta, page.meta);
    }
}
