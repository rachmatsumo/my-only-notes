use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use crate::model::{self, NotebookStore, Page, NOTE_EXTS, SWATCH_COLORS};

const MAX_SCAN_FILES: usize = 120;
const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024; // 2 MB safety cap per note file

const SKIP_DIRS: &[&str] = &[
    ".git",
    ".hg",
    ".svn",
    ".cache",
    ".local",
    ".config",
    ".cargo",
    ".rustup",
    ".npm",
    ".venv",
    "venv",
    "node_modules",
    "target",
    "build",
    "dist",
    "__pycache__",
    "snap",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SuggestionKind {
    /// Goes into a Book and Section that already exist.
    ExistingSection,
    /// Suggests creating a new Section inside an existing Book.
    SuggestedNewSection,
    /// Suggests creating both a new Book and a new Section.
    SuggestedNewBook,
}

#[derive(Debug, Clone)]
pub struct SortedNoteItem {
    pub source_path: PathBuf,
    pub page: Page,
    pub included: bool,
    pub target_book: String,
    pub target_section: String,
    pub suggested_color: String,
    pub kind: SuggestionKind,
    pub reason: String,
    pub sensitive: bool,
}

#[derive(Debug, Clone)]
pub struct SortPlan {
    pub items: Vec<SortedNoteItem>,
    pub source_summary: String,
}

impl SortPlan {
    pub fn recompute_kinds(&mut self, store: &NotebookStore) {
        for item in &mut self.items {
            item.kind = classify_target_kind(store, &item.target_book, &item.target_section);
        }
    }

    pub fn summary_counts(&self) -> (usize, usize, usize, usize) {
        let mut selected = 0usize;
        let mut new_books: HashSet<String> = HashSet::new();
        let mut new_sections: HashSet<(String, String)> = HashSet::new();
        let mut sensitive_count = 0usize;

        for it in &self.items {
            if !it.included {
                continue;
            }
            selected += 1;
            if it.sensitive {
                sensitive_count += 1;
            }
            match it.kind {
                SuggestionKind::SuggestedNewBook => {
                    new_books.insert(it.target_book.to_ascii_lowercase());
                    new_sections.insert((
                        it.target_book.to_ascii_lowercase(),
                        it.target_section.to_ascii_lowercase(),
                    ));
                }
                SuggestionKind::SuggestedNewSection => {
                    new_sections.insert((
                        it.target_book.to_ascii_lowercase(),
                        it.target_section.to_ascii_lowercase(),
                    ));
                }
                SuggestionKind::ExistingSection => {}
            }
        }
        (selected, new_books.len(), new_sections.len(), sensitive_count)
    }
}

struct TopicRule {
    book: &'static str,
    section: &'static str,
    color: &'static str,
    label: &'static str,
    sensitive: bool,
    keywords: &'static [&'static str],
}

const TOPIC_RULES: &[TopicRule] = &[
    TopicRule {
        book: "Buku Pribadi",
        section: "Brankas Pribadi",
        color: "#FB7185",
        label: "Keamanan & Akun",
        sensitive: true,
        keywords: &[
            "password",
            "kata sandi",
            "sandi",
            "pin ",
            "token",
            "secret",
            "api_key",
            "apikey",
            "private key",
            "recovery",
            "backup code",
            "rekening",
            "ktp",
            "npwp",
            "paspor",
            "passport",
            "rahasia",
            "credential",
            "ssh key",
        ],
    },
    TopicRule {
        book: "Kerja & Proyek",
        section: "Rapat & Diskusi",
        color: "#FB923C",
        label: "Rapat & Kerja",
        sensitive: false,
        keywords: &[
            "rapat",
            "meeting",
            "notulen",
            "agenda",
            "klien",
            "client",
            "presentasi",
            "kantor",
            "laporan",
            "report",
            "proposal",
            "diskusi",
        ],
    },
    TopicRule {
        book: "Kerja & Proyek",
        section: "Sprint Mingguan",
        color: "#FBBF24",
        label: "Proyek & Target",
        sensitive: false,
        keywords: &[
            "sprint",
            "proyek",
            "project",
            "deadline",
            "milestone",
            "roadmap",
            "target",
            "backlog",
            "release",
            "rilis",
            "fitur",
            "tim",
            "team",
        ],
    },
    TopicRule {
        book: "Buku Pribadi",
        section: "Keuangan & Belanja",
        color: "#34D399",
        label: "Keuangan & Belanja",
        sensitive: false,
        keywords: &[
            "belanja",
            "anggaran",
            "budget",
            "gaji",
            "tagihan",
            "invoice",
            "transaksi",
            "pengeluaran",
            "pemasukan",
            "tabungan",
            "investasi",
            "rupiah",
            "harga",
            "keuangan",
            "finance",
            "pajak",
            "cicilan",
            "bayar",
        ],
    },
    TopicRule {
        book: "Belajar & Kuliah",
        section: "Materi & Ringkasan",
        color: "#818CF8",
        label: "Kuliah & Belajar",
        sensitive: false,
        keywords: &[
            "kuliah",
            "kampus",
            "matkul",
            "ujian",
            "uts",
            "uas",
            "dosen",
            "skripsi",
            "tesis",
            "belajar",
            "kursus",
            "course",
            "materi",
            "bab ",
            "ringkasan",
            "teori",
            "rumus",
            "definisi",
            "paper",
        ],
    },
    TopicRule {
        book: "Teknis & Linux",
        section: "Catatan Ubuntu & Kode",
        color: "#2DD4BF",
        label: "Teknis & Linux",
        sensitive: false,
        keywords: &[
            "ubuntu",
            "linux",
            "bash",
            "terminal",
            "sudo",
            "apt ",
            "docker",
            "git ",
            "python",
            "rust",
            "cargo",
            "server",
            "ssh",
            "database",
            "sql",
            "nginx",
            "systemd",
            "script",
            "deploy",
            "error",
            "bug",
            "config",
        ],
    },
    TopicRule {
        book: "Buku Pribadi",
        section: "Ide & Riset",
        color: "#34D399",
        label: "Ide & Riset",
        sensitive: false,
        keywords: &[
            "ide ",
            "idea",
            "brainstorm",
            "konsep",
            "desain",
            "design",
            "riset",
            "research",
            "referensi",
            "inspirasi",
            "artikel",
            "konten",
            "draft",
        ],
    },
    TopicRule {
        book: "Gaya Hidup",
        section: "Kesehatan & Resep",
        color: "#38BDF8",
        label: "Kesehatan & Resep",
        sensitive: false,
        keywords: &[
            "resep",
            "masak",
            "bahan",
            "bumbu",
            "makanan",
            "olahraga",
            "workout",
            "gym",
            "diet",
            "kalori",
            "dokter",
            "obat",
            "kesehatan",
        ],
    },
    TopicRule {
        book: "Buku Pribadi",
        section: "Jurnal & Refleksi",
        color: "#8B5CF6",
        label: "Jurnal Pribadi",
        sensitive: false,
        keywords: &[
            "jurnal",
            "diary",
            "hari ini",
            "refleksi",
            "syukur",
            "liburan",
            "travel",
            "wisata",
            "keluarga",
            "resolusi",
            "kebiasaan",
            "habit",
        ],
    },
];

const SENSITIVE_HINTS: &[&str] = &[
    "password",
    "kata sandi",
    "passwd",
    "secret",
    "private key",
    "api_key",
    "apikey",
    "token=",
    "bearer ",
    "pin:",
    "pin ",
    "rekening",
    "no. ktp",
    "nik:",
    "paspor",
    "recovery code",
];

fn is_note_file(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    let lower = ext.to_ascii_lowercase();
    NOTE_EXTS.contains(&lower.as_str()) || lower == "note" || lower == "notes"
}

/// Safely collects local note files from a user-selected directory (offline only).
pub fn scan_directory_safe(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    walk_safe(dir, 0, 5, &mut out);
    out.sort();
    out
}

/// Scans standard local Ubuntu user note folders (~/Documents, ~/Notes, ~/Catatan, ~/Desktop).
/// Strictly local, skips hidden/build/system folders and large binary files.
pub fn scan_ubuntu_common_folders() -> (Vec<PathBuf>, String) {
    let Some(home) = dirs::home_dir() else {
        return (Vec::new(), "Folder home tidak ditemukan".into());
    };
    let candidates = [
        home.join("Notes"),
        home.join("Catatan"),
        home.join("Documents"),
        home.join("Dokumen"),
        home.join("Desktop"),
    ];
    let mut found = Vec::new();
    let mut scanned_names = Vec::new();
    let mut seen_canonical = HashSet::new();

    for dir in candidates {
        if !dir.is_dir() {
            continue;
        }
        let canon = fs::canonicalize(&dir).unwrap_or_else(|_| dir.clone());
        if !seen_canonical.insert(canon) {
            continue;
        }
        if let Some(name) = dir.file_name().and_then(|s| s.to_str()) {
            scanned_names.push(name.to_string());
        }
        walk_safe(&dir, 0, 3, &mut found);
        if found.len() >= MAX_SCAN_FILES {
            break;
        }
    }
    found.sort();
    found.dedup();
    let summary = if scanned_names.is_empty() {
        "Tidak ada folder catatan umum ditemukan".to_string()
    } else {
        format!("Dipindai lokal dari: {}", scanned_names.join(", "))
    };
    (found, summary)
}

fn walk_safe(dir: &Path, depth: usize, max_depth: usize, out: &mut Vec<PathBuf>) {
    if depth > max_depth || out.len() >= MAX_SCAN_FILES {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();

    for path in paths {
        if out.len() >= MAX_SCAN_FILES {
            break;
        }
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        // Skip symlinks to avoid cycles or escaping intended local directories
        if fs::symlink_metadata(&path)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(true)
        {
            continue;
        }
        if path.is_dir() {
            if SKIP_DIRS.iter().any(|skip| skip.eq_ignore_ascii_case(name)) {
                continue;
            }
            walk_safe(&path, depth + 1, max_depth, out);
        } else if is_note_file(&path) {
            if let Ok(meta) = fs::metadata(&path) {
                if meta.len() > 0 && meta.len() <= MAX_FILE_BYTES {
                    out.push(path);
                }
            }
        }
    }
}

/// Builds a 100% local, offline `SortPlan` analyzing each file's folder name, title,
/// and content against existing Books/Sections and built-in local topic rules.
pub fn analyze_and_plan(
    paths: &[PathBuf],
    store: &NotebookStore,
    fallback_book: Option<&str>,
    fallback_section: Option<&str>,
    source_summary: String,
) -> SortPlan {
    let default_book = fallback_book
        .map(|s| s.to_string())
        .or_else(|| store.books.first().map(|b| b.name.clone()))
        .unwrap_or_else(|| "Buku Pribadi".to_string());
    let default_section = fallback_section
        .map(|s| s.to_string())
        .unwrap_or_else(|| "Catatan Cepat".to_string());

    // Pre-count parent folder frequencies so recurring folders become meaningful section suggestions
    let mut folder_counts: HashMap<String, usize> = HashMap::new();
    for p in paths {
        if let Some(folder) = meaningful_parent_folder(p) {
            *folder_counts.entry(folder.to_ascii_lowercase()).or_insert(0) += 1;
        }
    }

    let mut items = Vec::new();
    for (idx, path) in paths.iter().enumerate() {
        let Ok(page) = model::read_note_file(path) else {
            continue;
        };
        let parent_folder = meaningful_parent_folder(path);
        let item = classify_single_note(
            path,
            page,
            parent_folder.as_deref(),
            &folder_counts,
            store,
            &default_book,
            &default_section,
            idx,
        );
        items.push(item);
    }

    SortPlan {
        items,
        source_summary,
    }
}

#[allow(clippy::too_many_arguments)]
fn classify_single_note(
    path: &Path,
    page: Page,
    parent_folder: Option<&str>,
    folder_counts: &HashMap<String, usize>,
    store: &NotebookStore,
    default_book: &str,
    default_section: &str,
    idx: usize,
) -> SortedNoteItem {
    let title_l = page.title.to_ascii_lowercase();
    let body_l = page.body.to_ascii_lowercase();
    let folder_l = parent_folder.unwrap_or("").to_ascii_lowercase();
    let combined = format!(" {folder_l} {title_l} {body_l} ");

    let sensitive = SENSITIVE_HINTS.iter().any(|kw| combined.contains(kw));

    // 1. Check strong direct match against user's EXISTING Books & Sections
    let mut best_existing: Option<(i32, String, String, String)> = None;
    for book in &store.books {
        let book_tokens = significant_tokens(&book.name);
        for sec in &book.sections {
            let mut score = 0i32;
            let sec_l = sec.name.to_ascii_lowercase();
            let sec_tokens = significant_tokens(&sec.name);

            if !folder_l.is_empty() && (folder_l == sec_l || sec_l.contains(&folder_l)) {
                score += 8;
            }
            for tok in &sec_tokens {
                if title_l.contains(tok.as_str()) {
                    score += 5;
                }
                if folder_l.contains(tok.as_str()) {
                    score += 4;
                }
                if body_l.contains(tok.as_str()) {
                    score += 2;
                }
            }
            for tok in &book_tokens {
                if folder_l.contains(tok.as_str()) {
                    score += 3;
                }
                if title_l.contains(tok.as_str()) {
                    score += 2;
                }
            }

            if score >= 5
                && best_existing
                    .as_ref()
                    .map(|(s, _, _, _)| score > *s)
                    .unwrap_or(true)
            {
                best_existing = Some((score, book.name.clone(), sec.name.clone(), sec.color.clone()));
            }
        }
    }

    // 2. Score against local topic rules (supports suggesting new Books or new Sections!)
    let mut best_topic: Option<(i32, &TopicRule)> = None;
    for rule in TOPIC_RULES {
        let mut score = 0i32;
        for kw in rule.keywords {
            if title_l.contains(kw) {
                score += 4;
            }
            if folder_l.contains(kw) {
                score += 4;
            }
            if combined.contains(kw) {
                score += 2;
            }
        }
        if score >= 3
            && best_topic
                .as_ref()
                .map(|(s, _)| score > *s)
                .unwrap_or(true)
        {
            best_topic = Some((score, rule));
        }
    }

    // Pick winner between direct existing-section match and topic rule
    let mut sensitive = sensitive;
    let (target_book, target_section, suggested_color, reason) = match (best_existing, best_topic) {
        (Some((es, eb, esec, ecol)), Some((ts, _rule))) if es >= ts + 2 => (
            eb,
            esec.clone(),
            ecol,
            format!("Cocok dengan bagian '{esec}'"),
        ),
        (_, Some((_, rule))) => {
            if rule.sensitive {
                sensitive = true;
            }
            let kind_preview = classify_target_kind(store, rule.book, rule.section);
            let reason = match kind_preview {
                SuggestionKind::ExistingSection => format!("Topik: {} (bagian tersedia)", rule.label),
                SuggestionKind::SuggestedNewSection => {
                    format!("Saran bagian baru (topik: {})", rule.label)
                }
                SuggestionKind::SuggestedNewBook => {
                    format!("Saran buku baru (topik: {})", rule.label)
                }
            };
            (
                rule.book.to_string(),
                rule.section.to_string(),
                rule.color.to_string(),
                reason,
            )
        }
        (Some((_, eb, esec, ecol)), None) => (
            eb,
            esec.clone(),
            ecol,
            format!("Cocok dengan bagian '{esec}'"),
        ),
        (None, None) => {
            // 3. Use meaningful parent subfolder name as a smart new section suggestion
            if let Some(folder) = parent_folder {
                let count = folder_counts
                    .get(&folder.to_ascii_lowercase())
                    .copied()
                    .unwrap_or(1);
                let clean = title_case(folder);
                let col = SWATCH_COLORS[idx % SWATCH_COLORS.len()].1.to_string();
                let reason = if count >= 2 {
                    format!("Dikelompokkan dari folder '{clean}' ({count} berkas)")
                } else {
                    format!("Saran bagian dari folder '{clean}'")
                };
                (default_book.to_string(), clean, col, reason)
            } else {
                (
                    default_book.to_string(),
                    default_section.to_string(),
                    SWATCH_COLORS[idx % SWATCH_COLORS.len()].1.to_string(),
                    "Masuk ke bagian aktif".to_string(),
                )
            }
        }
    };

    let kind = classify_target_kind(store, &target_book, &target_section);
    SortedNoteItem {
        source_path: path.to_path_buf(),
        page,
        included: true,
        target_book,
        target_section,
        suggested_color,
        kind,
        reason,
        sensitive,
    }
}

pub fn classify_target_kind(
    store: &NotebookStore,
    book_name: &str,
    section_name: &str,
) -> SuggestionKind {
    if let Some(book) = store
        .books
        .iter()
        .find(|b| b.name.eq_ignore_ascii_case(book_name.trim()))
    {
        if book
            .sections
            .iter()
            .any(|s| s.name.eq_ignore_ascii_case(section_name.trim()))
        {
            SuggestionKind::ExistingSection
        } else {
            SuggestionKind::SuggestedNewSection
        }
    } else {
        SuggestionKind::SuggestedNewBook
    }
}

fn significant_tokens(name: &str) -> Vec<String> {
    const STOP: &[&str] = &["dan", "yang", "buku", "bagian", "catatan", "notes", "the", "and"];
    name.split(|c: char| !c.is_alphanumeric())
        .map(|s| s.to_ascii_lowercase())
        .filter(|s| s.len() >= 3 && !STOP.contains(&s.as_str()))
        .collect()
}

fn meaningful_parent_folder(path: &Path) -> Option<String> {
    let name = path.parent()?.file_name()?.to_str()?.trim();
    if name.is_empty() {
        return None;
    }
    const GENERIC: &[&str] = &[
        "home",
        "documents",
        "dokumen",
        "desktop",
        "downloads",
        "unduhan",
        "notes",
        "catatan",
        "tmp",
    ];
    if GENERIC.iter().any(|g| g.eq_ignore_ascii_case(name)) {
        return None;
    }
    Some(name.to_string())
}

fn title_case(s: &str) -> String {
    s.split(['-', '_', ' '])
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut chars = w.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Applies the user-approved `SortPlan` into `store`, creating suggested Books & Sections
/// as needed and avoiding exact title+body duplicates inside the same section.
/// Returns `(imported_count, new_books_created, new_sections_created, first_location)`.
pub fn apply_sort_plan(
    store: &mut NotebookStore,
    plan: &SortPlan,
) -> (usize, usize, usize, Option<(String, String, String)>) {
    let mut imported = 0usize;
    let mut new_books = 0usize;
    let mut new_sections = 0usize;
    let mut first_loc: Option<(String, String, String)> = None;

    for item in &plan.items {
        if !item.included {
            continue;
        }
        let book_name = if item.target_book.trim().is_empty() {
            "Buku Impor".to_string()
        } else {
            item.target_book.trim().to_string()
        };
        let sec_name = if item.target_section.trim().is_empty() {
            "Catatan Impor".to_string()
        } else {
            item.target_section.trim().to_string()
        };

        // Find or create Book
        let book_idx = if let Some(pos) = store
            .books
            .iter()
            .position(|b| b.name.eq_ignore_ascii_case(&book_name))
        {
            pos
        } else {
            let color = item.suggested_color.clone();
            store.books.push(crate::model::Book {
                id: model::new_id(),
                name: book_name,
                color,
                sections: Vec::new(),
            });
            new_books += 1;
            store.books.len() - 1
        };

        // Find or create Section inside Book
        let sec_idx = if let Some(pos) = store.books[book_idx]
            .sections
            .iter()
            .position(|s| s.name.eq_ignore_ascii_case(&sec_name))
        {
            pos
        } else {
            let sec_count = store.books[book_idx].sections.len();
            let color = if !item.suggested_color.is_empty() {
                item.suggested_color.clone()
            } else {
                SWATCH_COLORS[sec_count % SWATCH_COLORS.len()].1.to_string()
            };
            store.books[book_idx].sections.push(crate::model::Section {
                id: model::new_id(),
                name: sec_name,
                color,
                icon: None,
                parent_id: None,
                is_divider: false,
                pages: Vec::new(),
            });
            new_sections += 1;
            store.books[book_idx].sections.len() - 1
        };

        // Skip exact duplicate in the same section
        let already_exists = store.books[book_idx].sections[sec_idx]
            .pages
            .iter()
            .any(|p| p.title == item.page.title && p.body == item.page.body);
        if already_exists {
            continue;
        }

        let bid = store.books[book_idx].id.clone();
        let sid = store.books[book_idx].sections[sec_idx].id.clone();
        let pid = item.page.id.clone();
        store.books[book_idx].sections[sec_idx]
            .pages
            .insert(0, item.page.clone());
        if first_loc.is_none() {
            first_loc = Some((bid, sid, pid));
        }
        imported += 1;
    }

    (imported, new_books, new_sections, first_loc)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::env;

    #[test]
    fn offline_auto_sorter_suggests_books_sections_and_flags_sensitive() {
        let dir = env::temp_dir().join(format!("catatan_sort_test_{}", model::new_id()));
        fs::create_dir_all(&dir).unwrap();

        let f_linux = dir.join("setup_ubuntu_docker.md");
        fs::write(&f_linux, "# Panduan Ubuntu\nsudo apt install docker dan bash script").unwrap();

        let f_kuliah = dir.join("ringkasan_skripsi.txt");
        fs::write(&f_kuliah, "Bab 1 Teori kuliah dan materi ujian kampus").unwrap();

        let f_finance = dir.join("anggaran_bulan_ini.txt");
        fs::write(&f_finance, "Daftar belanja, tagihan listrik, dan tabungan gaji").unwrap();

        let f_secret = dir.join("akun_server.txt");
        fs::write(&f_secret, "Data rahasia password server dan recovery code").unwrap();

        let mut store = model::sample_data();
        let paths = scan_directory_safe(&dir);
        assert_eq!(paths.len(), 4);

        let plan = analyze_and_plan(
            &paths,
            &store,
            Some("Buku Pribadi"),
            Some("Catatan Cepat"),
            "Tes Lokal".into(),
        );
        assert_eq!(plan.items.len(), 4);

        let linux_item = plan
            .items
            .iter()
            .find(|i| i.page.title.contains("ubuntu"))
            .unwrap();
        assert_eq!(linux_item.target_book, "Teknis & Linux");
        assert_eq!(linux_item.kind, SuggestionKind::SuggestedNewBook);

        let kuliah_item = plan
            .items
            .iter()
            .find(|i| i.page.title.contains("skripsi"))
            .unwrap();
        assert_eq!(kuliah_item.target_book, "Belajar & Kuliah");
        assert_eq!(kuliah_item.kind, SuggestionKind::SuggestedNewBook);

        let fin_item = plan
            .items
            .iter()
            .find(|i| i.page.title.contains("anggaran"))
            .unwrap();
        assert_eq!(fin_item.target_book, "Buku Pribadi");
        assert_eq!(fin_item.target_section, "Keuangan & Belanja");
        assert_eq!(fin_item.kind, SuggestionKind::SuggestedNewSection);

        let sec_item = plan
            .items
            .iter()
            .find(|i| i.page.title.contains("akun_server"))
            .unwrap();
        assert!(sec_item.sensitive);
        assert_eq!(sec_item.target_section, "Brankas Pribadi");
        assert_eq!(sec_item.kind, SuggestionKind::ExistingSection);

        let (imported, new_books, new_sections, first_loc) = apply_sort_plan(&mut store, &plan);
        assert_eq!(imported, 4);
        assert_eq!(new_books, 2);
        assert_eq!(new_sections, 3);
        assert!(first_loc.is_some());

        let _ = fs::remove_dir_all(&dir);
    }
}
