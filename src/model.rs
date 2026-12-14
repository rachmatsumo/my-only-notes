use chrono::Local;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use uuid::Uuid;

use crate::i18n::Lang;

pub const NOTE_EXTS: &[&str] = &[
    "txt", "md", "markdown", "html", "htm", "org", "rst", "log", "csv",
];

pub const SWATCH_COLORS: &[(&str, &str)] = &[
    ("Ungu", "#8B5CF6"),
    ("Biru", "#38BDF8"),
    ("Hijau", "#34D399"),
    ("Kuning", "#FBBF24"),
    ("Merah Muda", "#FB7185"),
    ("Oranye", "#FB923C"),
    ("Teal", "#2DD4BF"),
    ("Indigo", "#818CF8"),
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
    #[serde(default)]
    pub lang: Lang,
}

fn default_dark_mode() -> bool {
    true
}

fn default_show_coolby() -> bool {
    true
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
    "#8B5CF6".to_string()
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
    /// Decrypted plaintext kept only in memory while unlocked for the session.
    #[serde(skip)]
    pub plain: Option<String>,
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
    welcome_page.color = Some("#8B5CF6".into());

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
        lang: Lang::Id,
        books: vec![
            Book {
                id: new_id(),
                name: "Buku Pribadi".into(),
                color: "#8B5CF6".into(),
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
        match fs::read_to_string(path) {
            Ok(raw) => serde_json::from_str(&raw).unwrap_or_else(|_| sample_data()),
            Err(_) => sample_data(),
        }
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
            Some("#8B5CF6")
        );

        let json = serde_json::to_string(&store).expect("serialize");
        let parsed: NotebookStore = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(parsed.lang, Lang::En);
        assert!(parsed.books[0].sections.iter().any(|s| s.parent_id.is_some()));
        assert!(parsed.books[0].sections.iter().any(|s| s.is_divider));
        assert!(parsed.books[0].sections[0].pages[0].pinned);
    }
}
