//! Portable, integrity-checked Backup & Restore for My Only Notes (cross-platform: Linux,
//! Windows, macOS).
//!
//! Security guarantee:
//! - Every locked note is stored strictly as AES-256-GCM ciphertext + PBKDF2 salt.
//! - Decrypted in-memory plaintexts (`Page::plain`) are explicitly cleared and never written.
//! - Backup files include a SHA-256 integrity digest so corrupted files are caught before restore.
//! - Restore creates an automatic pre-restore safety snapshot before replacing existing data.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use base64::{engine::general_purpose::STANDARD as B64, Engine};
use chrono::Local;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::model::{Book, NotebookStore, Page, TrashItem};

pub const BACKUP_MAGIC: &str = "my-only-notes-backup";
pub const BACKUP_FORMAT_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestoreMode {
    /// Merge backup books/sections/pages into the current store without deleting existing notes.
    Merge,
    /// Replace the entire store with the backup (automatically creates a safety snapshot first).
    Replace,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupBundle {
    pub magic: String,
    pub version: u32,
    pub created_at: String,
    pub app_version: String,
    pub store: NotebookStore,
    /// Embedded media files from the local media directory (`filename -> base64 bytes`).
    #[serde(default)]
    pub media: BTreeMap<String, String>,
    /// SHA-256 hex digest covering `store` and `media`.
    pub checksum_sha256: String,
}

#[derive(Debug, Clone)]
pub struct BackupSummary {
    pub path: PathBuf,
    pub book_count: usize,
    pub page_count: usize,
    pub locked_count: usize,
    pub media_count: usize,
}

#[derive(Debug, Clone)]
pub struct RestoreSummary {
    pub mode: RestoreMode,
    pub book_count: usize,
    pub page_count: usize,
    pub locked_count: usize,
    pub media_restored: usize,
    pub safety_snapshot: Option<PathBuf>,
}

/// Counts `(books, pages, locked_pages)` across a store (including active & archived pages).
pub fn count_store_items(store: &NotebookStore) -> (usize, usize, usize) {
    let mut pages = 0usize;
    let mut locked = 0usize;
    for b in &store.books {
        for s in &b.sections {
            for p in &s.pages {
                pages += 1;
                if p.locked {
                    locked += 1;
                }
            }
        }
    }
    (store.books.len(), pages, locked)
}

/// Strips every in-memory decrypted plaintext and validates that every locked page still carries
/// its encryption salt and ciphertext body so no secret ever leaks into a backup file.
fn sanitize_store_for_backup(store: &NotebookStore) -> Result<NotebookStore, String> {
    let mut clean = store.clone();
    for b in &mut clean.books {
        for s in &mut b.sections {
            for p in &mut s.pages {
                sanitize_page_for_backup(p)?;
            }
        }
    }
    for item in &mut clean.trash {
        match item {
            TrashItem::Page { page, .. } => sanitize_page_for_backup(page)?,
            TrashItem::Section { section, .. } => {
                for p in &mut section.pages {
                    sanitize_page_for_backup(p)?;
                }
            }
            TrashItem::Book { book, .. } => {
                for s in &mut book.sections {
                    for p in &mut s.pages {
                        sanitize_page_for_backup(p)?;
                    }
                }
            }
        }
    }
    Ok(clean)
}

fn sanitize_page_for_backup(page: &mut Page) -> Result<(), String> {
    page.plain = None;
    if page.locked {
        let valid_salt = page
            .salt
            .as_deref()
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false);
        if !valid_salt || page.body.trim().is_empty() {
            return Err(format!(
                "Catatan terkunci '{}' tidak memiliki data enkripsi yang valid.",
                page.title
            ));
        }
    }
    Ok(())
}

/// Computes a deterministic SHA-256 hex digest over the serialized `store` and `media` map.
fn compute_checksum(
    store: &NotebookStore,
    media: &BTreeMap<String, String>,
) -> Result<String, String> {
    let store_json = serde_json::to_vec(store)
        .map_err(|e| format!("Gagal memverifikasi data catatan: {e}"))?;
    let mut hasher = Sha256::new();
    hasher.update(&store_json);
    for (name, b64) in media {
        hasher.update(name.as_bytes());
        hasher.update(b":");
        hasher.update(b64.as_bytes());
        hasher.update(b"\n");
    }
    let digest = hasher.finalize();
    Ok(digest.iter().map(|b| format!("{b:02x}")).collect())
}

/// Reads all regular files inside `media_dir` into a portable base64 map.
fn collect_media_map(media_dir: &Path) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let Ok(entries) = fs::read_dir(media_dir) else {
        return out;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(fname) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if let Ok(bytes) = fs::read(&path) {
            out.insert(fname.to_string(), B64.encode(bytes));
        }
    }
    out
}

/// Creates a portable, integrity-checked `.monbackup` file containing all notebooks, metadata,
/// trash, and attached media images. Locked notes remain strictly AES-256-GCM encrypted.
pub fn write_backup_file(
    store: &NotebookStore,
    media_dir: &Path,
    out_path: &Path,
) -> Result<BackupSummary, String> {
    let clean_store = sanitize_store_for_backup(store)?;
    let media = collect_media_map(media_dir);
    let checksum_sha256 = compute_checksum(&clean_store, &media)?;
    let (book_count, page_count, locked_count) = count_store_items(&clean_store);
    let media_count = media.len();

    let bundle = BackupBundle {
        magic: BACKUP_MAGIC.to_string(),
        version: BACKUP_FORMAT_VERSION,
        created_at: Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        store: clean_store,
        media,
        checksum_sha256,
    };

    if let Some(parent) = out_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Gagal membuat folder tujuan cadangan: {e}"))?;
        }
    }
    let json = serde_json::to_string_pretty(&bundle)
        .map_err(|e| format!("Gagal menyerialisasi file cadangan: {e}"))?;
    fs::write(out_path, json).map_err(|e| format!("Gagal menulis file cadangan: {e}"))?;

    Ok(BackupSummary {
        path: out_path.to_path_buf(),
        book_count,
        page_count,
        locked_count,
        media_count,
    })
}

/// Reads and verifies a `.monbackup` file (or falls back gracefully to a raw `notebooks.json`).
pub fn read_backup_file(path: &Path) -> Result<(NotebookStore, BTreeMap<String, String>), String> {
    let raw = fs::read_to_string(path).map_err(|e| format!("Gagal membaca file cadangan: {e}"))?;

    if let Ok(mut bundle) = serde_json::from_str::<BackupBundle>(&raw) {
        if bundle.magic != BACKUP_MAGIC {
            return Err("Format file cadangan tidak dikenali.".into());
        }
        if bundle.version > BACKUP_FORMAT_VERSION {
            return Err(format!(
                "Versi file cadangan ({}) lebih baru dari aplikasi ini.",
                bundle.version
            ));
        }
        let expected = compute_checksum(&bundle.store, &bundle.media)?;
        if expected != bundle.checksum_sha256 {
            return Err(
                "Checksum file cadangan tidak cocok (file mungkin rusak atau telah diubah)."
                    .into(),
            );
        }
        // Always ensure restored encrypted notes start locked with no plaintext in memory.
        bundle.store = sanitize_store_for_backup(&bundle.store)?;
        return Ok((bundle.store, bundle.media));
    }

    // Graceful fallback: allow restoring a raw `notebooks.json` export.
    if let Ok(raw_store) = serde_json::from_str::<NotebookStore>(&raw) {
        let clean = sanitize_store_for_backup(&raw_store)?;
        return Ok((clean, BTreeMap::new()));
    }

    Err("File yang dipilih bukan cadangan My Only Notes (.monbackup / notebooks.json) yang valid.".into())
}

/// Writes embedded backup media files safely into `media_dir` (blocking any path traversal).
fn restore_media_map(media: &BTreeMap<String, String>, media_dir: &Path) -> Result<usize, String> {
    if media.is_empty() {
        return Ok(0);
    }
    fs::create_dir_all(media_dir)
        .map_err(|e| format!("Gagal membuat folder media saat pemulihan: {e}"))?;

    let mut restored = 0usize;
    for (raw_name, b64) in media {
        // Reject path traversal attempts (`..`, `/`, `\`) strictly.
        if raw_name.contains('/') || raw_name.contains('\\') || raw_name.contains("..") {
            continue;
        }
        let Some(fname) = Path::new(raw_name).file_name() else {
            continue;
        };
        let Ok(bytes) = B64.decode(b64.trim()) else {
            continue;
        };
        let dest = media_dir.join(fname);
        if fs::write(&dest, bytes).is_ok() {
            restored += 1;
        }
    }
    Ok(restored)
}

/// Merges `incoming` books/sections/pages into `current` without overwriting existing IDs.
/// Locked notes in both stores remain encrypted.
pub fn merge_stores(current: &mut NotebookStore, incoming: NotebookStore) -> (usize, usize, usize) {
    let mut added_books = 0usize;
    let mut added_pages = 0usize;
    let mut added_locked = 0usize;

    let mut existing_page_ids: HashSet<String> = current
        .books
        .iter()
        .flat_map(|b| b.sections.iter())
        .flat_map(|s| s.pages.iter())
        .map(|p| p.id.clone())
        .collect();

    for inc_book in incoming.books {
        if let Some(cur_book) = current.books.iter_mut().find(|b| b.id == inc_book.id) {
            for inc_sec in inc_book.sections {
                if let Some(cur_sec) = cur_book.sections.iter_mut().find(|s| s.id == inc_sec.id) {
                    for mut p in inc_sec.pages {
                        p.plain = None;
                        if existing_page_ids.insert(p.id.clone()) {
                            if p.locked {
                                added_locked += 1;
                            }
                            cur_sec.pages.push(p);
                            added_pages += 1;
                        }
                    }
                } else {
                    let mut new_sec = inc_sec;
                    new_sec.pages.retain_mut(|p| {
                        p.plain = None;
                        if existing_page_ids.insert(p.id.clone()) {
                            if p.locked {
                                added_locked += 1;
                            }
                            added_pages += 1;
                            true
                        } else {
                            false
                        }
                    });
                    cur_book.sections.push(new_sec);
                }
            }
        } else {
            let mut new_book: Book = inc_book;
            for sec in &mut new_book.sections {
                sec.pages.retain_mut(|p| {
                    p.plain = None;
                    if existing_page_ids.insert(p.id.clone()) {
                        if p.locked {
                            added_locked += 1;
                        }
                        added_pages += 1;
                        true
                    } else {
                        false
                    }
                });
            }
            current.books.push(new_book);
            added_books += 1;
        }
    }

    (added_books, added_pages, added_locked)
}

/// Restores a verified backup into `current_store`, saving a pre-restore safety snapshot on disk
/// whenever `data_file` exists.
pub fn apply_restore(
    current_store: &mut NotebookStore,
    data_file: &Path,
    media_dir: &Path,
    backup_path: &Path,
    mode: RestoreMode,
) -> Result<RestoreSummary, String> {
    let (incoming_store, media_map) = read_backup_file(backup_path)?;

    // Save automatic safety snapshot before mutating user's live data.
    let safety_snapshot = if data_file.is_file() {
        let stamp = Local::now().format("%Y%m%d-%H%M%S").to_string();
        let snap_path = data_file
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join(format!("notebooks.pre-restore-{stamp}.json"));
        let _ = fs::copy(data_file, &snap_path);
        Some(snap_path)
    } else {
        None
    };

    let media_restored = restore_media_map(&media_map, media_dir)?;

    let (book_count, page_count, locked_count) = match mode {
        RestoreMode::Replace => {
            let counts = count_store_items(&incoming_store);
            *current_store = incoming_store;
            counts
        }
        RestoreMode::Merge => merge_stores(current_store, incoming_store),
    };

    Ok(RestoreSummary {
        mode,
        book_count,
        page_count,
        locked_count,
        media_restored,
        safety_snapshot,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto;
    use crate::model;

    fn temp_dir(label: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!(
            "catatan-backup-test-{label}-{}",
            model::new_id()
        ));
        let _ = fs::create_dir_all(&p);
        p
    }

    #[test]
    fn backup_keeps_locked_notes_encrypted_and_never_writes_plaintext() {
        let dir = temp_dir("locked");
        let media_dir = dir.join("media");
        fs::create_dir_all(&media_dir).unwrap();
        fs::write(media_dir.join("sample.png"), b"\x89PNG\r\n\x1a\nFAKEIMG").unwrap();

        let mut store = model::sample_data();
        let secret_text = "RAHASIA_SUPER_PENTING_998877";
        let pw = "kata-sandi-kuat";
        let (salt, cipher) = crypto::encrypt_text(secret_text, pw).unwrap();
        let mut locked_page = model::new_page("Brankas Rahasia", cipher);
        locked_page.locked = true;
        locked_page.salt = Some(salt);
        // Simulate note currently unlocked in memory when user clicks Backup!
        locked_page.plain = Some(secret_text.to_string());
        let locked_id = locked_page.id.clone();
        store.books[0].sections[0].pages.push(locked_page);

        let backup_file = dir.join("my-backup.monbackup");
        let summary = write_backup_file(&store, &media_dir, &backup_file).expect("backup");
        assert!(summary.locked_count >= 1);
        assert_eq!(summary.media_count, 1);

        // Plaintext MUST NOT appear anywhere inside the backup file on disk!
        let raw_backup = fs::read_to_string(&backup_file).unwrap();
        assert!(!raw_backup.contains(secret_text));

        // Restore into a fresh empty store + fresh media dir and verify password still unlocks it.
        let restore_dir = temp_dir("restore");
        let restore_media = restore_dir.join("media");
        let restore_data = restore_dir.join("notebooks.json");
        let mut target = model::sample_data();
        target.books.clear();

        let res = apply_restore(
            &mut target,
            &restore_data,
            &restore_media,
            &backup_file,
            RestoreMode::Replace,
        )
        .expect("restore");
        assert_eq!(res.media_restored, 1);
        assert!(restore_media.join("sample.png").is_file());

        let restored_locked = target.books[0].sections[0]
            .pages
            .iter()
            .find(|p| p.id == locked_id)
            .expect("locked page restored");
        assert!(restored_locked.locked);
        assert!(restored_locked.plain.is_none());
        let decrypted = crypto::decrypt_text(
            restored_locked.salt.as_deref().unwrap(),
            &restored_locked.body,
            pw,
        )
        .expect("decrypt with original password");
        assert_eq!(decrypted, secret_text);
        assert!(crypto::decrypt_text(
            restored_locked.salt.as_deref().unwrap(),
            &restored_locked.body,
            "salah"
        )
        .is_err());

        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&restore_dir);
    }

    #[test]
    fn tampered_backup_is_rejected_by_sha256_checksum() {
        let dir = temp_dir("tamper");
        let media_dir = dir.join("media");
        let store = model::sample_data();
        let backup_file = dir.join("ok.monbackup");
        write_backup_file(&store, &media_dir, &backup_file).unwrap();

        let tampered = fs::read_to_string(&backup_file)
            .unwrap()
            .replace("Buku Pribadi", "Buku Diubah");
        fs::write(&backup_file, tampered).unwrap();

        let err = read_backup_file(&backup_file).unwrap_err();
        assert!(err.to_lowercase().contains("checksum"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn merge_restore_adds_new_notes_without_deleting_existing_ones() {
        let dir = temp_dir("merge");
        let media_dir = dir.join("media");

        let mut existing = model::sample_data();
        let existing_books_before = existing.books.len();

        let mut incoming_store = model::sample_data();
        let unique_page = model::new_page("Dari Backup Lama", "Isi penting dari backup");
        let unique_id = unique_page.id.clone();
        incoming_store.books[0].sections[0].pages.push(unique_page);

        let backup_file = dir.join("merge.monbackup");
        write_backup_file(&incoming_store, &media_dir, &backup_file).unwrap();

        let res = apply_restore(
            &mut existing,
            &dir.join("notebooks.json"),
            &media_dir,
            &backup_file,
            RestoreMode::Merge,
        )
        .expect("merge restore");
        assert!(res.page_count >= 1);
        assert!(existing.books.len() > existing_books_before);
        assert!(existing
            .books
            .iter()
            .flat_map(|b| b.sections.iter())
            .flat_map(|s| s.pages.iter())
            .any(|p| p.id == unique_id));

        let _ = fs::remove_dir_all(&dir);
    }
}
