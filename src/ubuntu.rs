use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const ICON_SVG: &[u8] = include_bytes!("../assets/catatan.svg");
pub const ICON_64: &[u8] = include_bytes!("../assets/icon-64.png");
pub const ICON_128: &[u8] = include_bytes!("../assets/icon-128.png");
pub const ICON_256: &[u8] = include_bytes!("../assets/icon-256.png");
pub const ICON_512: &[u8] = include_bytes!("../assets/icon-512.png");

/// Loads the embedded 256x256 PNG icon as egui `IconData` for the window/dock icon.
pub fn load_window_icon() -> Option<egui::IconData> {
    let img = image::load_from_memory(ICON_256).ok()?.into_rgba8();
    let (width, height) = img.dimensions();
    Some(egui::IconData {
        rgba: img.into_raw(),
        width,
        height,
    })
}

/// Loads the embedded 64x64 PNG icon as an egui `ColorImage` for rendering in the header bar.
pub fn load_header_icon_image() -> Option<egui::ColorImage> {
    let img = image::load_from_memory(ICON_64).ok()?.into_rgba8();
    let (w, h) = img.dimensions();
    Some(egui::ColorImage::from_rgba_unmultiplied(
        [w as usize, h as usize],
        img.as_raw(),
    ))
}

/// Finds a native sans-serif system font for crisp native typography across Linux, Windows, and macOS.
pub fn find_system_font() -> Option<Vec<u8>> {
    #[cfg(target_os = "linux")]
    let candidates = [
        "/usr/share/fonts/truetype/ubuntu/Ubuntu-R.ttf",
        "/usr/share/fonts/truetype/ubuntu/UbuntuSans-Regular.ttf",
        "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
    ];
    #[cfg(target_os = "windows")]
    let candidates = [
        r"C:\Windows\Fonts\segoeui.ttf",
        r"C:\Windows\Fonts\arial.ttf",
        r"C:\Windows\Fonts\calibri.ttf",
    ];
    #[cfg(target_os = "macos")]
    let candidates = [
        "/System/Library/Fonts/SFNS.ttf",
        "/System/Library/Fonts/Helvetica.ttc",
        "/System/Library/Fonts/Supplemental/Arial.ttf",
    ];
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    let candidates: [&str; 0] = [];
    for path in candidates {
        if let Ok(bytes) = fs::read(path) {
            return Some(bytes);
        }
    }
    None
}

/// Finds a native static bold sans-serif system font so Markdown bold (`**...**`), headings,
/// and table headers render with true crisp bold weight across Linux, Windows, and macOS.
/// Note: on Ubuntu 24.04+, `Ubuntu-B.ttf` is a symlink to a variable font whose default weight
/// renders regular in `ab_glyph`, so static bold faces (`LiberationSans-Bold`, `DejaVuSans-Bold`)
/// are preferred first on Linux.
pub fn find_system_bold_font() -> Option<Vec<u8>> {
    #[cfg(target_os = "linux")]
    let candidates = [
        "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
        "/usr/share/fonts/truetype/noto/NotoSans-Bold.ttf",
        "/usr/share/fonts/truetype/ubuntu/Ubuntu-B.ttf",
    ];
    #[cfg(target_os = "windows")]
    let candidates = [
        r"C:\Windows\Fonts\segoeuib.ttf",
        r"C:\Windows\Fonts\arialbd.ttf",
        r"C:\Windows\Fonts\calibrib.ttf",
    ];
    #[cfg(target_os = "macos")]
    let candidates = [
        "/System/Library/Fonts/Supplemental/Arial Bold.ttf",
        "/System/Library/Fonts/Helvetica.ttc",
    ];
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    let candidates: [&str; 0] = [];
    for path in candidates {
        if let Ok(bytes) = fs::read(path) {
            return Some(bytes);
        }
    }
    None
}

/// Finds system symbol/emoji vector fallback fonts so emojis & Unicode symbols
/// render cleanly inside both TextEdit and rich text views.
pub fn find_symbol_fallback_fonts() -> Vec<(String, Vec<u8>)> {
    #[cfg(target_os = "linux")]
    let candidates = [
        ("noto_symbols2", "/usr/share/fonts/truetype/noto/NotoSansSymbols2-Regular.ttf"),
        ("noto_symbols", "/usr/share/fonts/truetype/noto/NotoSansSymbols-Regular.ttf"),
        ("dejavu_sans", "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"),
    ];
    #[cfg(target_os = "windows")]
    let candidates = [
        ("segoe_symbol", r"C:\Windows\Fonts\seguisym.ttf"),
        ("segoe_emoji", r"C:\Windows\Fonts\seguiemj.ttf"),
    ];
    #[cfg(target_os = "macos")]
    let candidates = [
        ("apple_symbols", "/System/Library/Fonts/Apple Symbols.ttf"),
        ("arial_unicode", "/System/Library/Fonts/Supplemental/Arial Unicode.ttf"),
    ];
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    let candidates: [(&str, &str); 0] = [];
    let mut out = Vec::new();
    for (name, path) in candidates {
        if let Ok(bytes) = fs::read(path) {
            out.push((name.to_string(), bytes));
        }
    }
    out
}

pub fn is_desktop_installed() -> bool {
    #[cfg(target_os = "linux")]
    {
        dirs::data_local_dir()
            .map(|d| d.join("applications").join("catatan.desktop").exists())
            .unwrap_or(false)
    }
    #[cfg(not(target_os = "linux"))]
    {
        true
    }
}

/// Installs the binary, icons (SVG + PNG sizes), and `.desktop` launcher into
/// `~/.local/bin`, `~/.local/share/icons/hicolor`, and `~/.local/share/applications` (Linux only).
#[cfg(not(target_os = "linux"))]
pub fn install_desktop_integration() -> Result<String, String> {
    Ok("Integrasi menu desktop hanya diperlukan di Linux/Ubuntu.".into())
}

#[cfg(target_os = "linux")]
pub fn install_desktop_integration() -> Result<String, String> {
    let home = dirs::home_dir().ok_or("Direktori home tidak ditemukan")?;
    let bin_dir = home.join(".local").join("bin");
    let data_dir = dirs::data_local_dir().unwrap_or_else(|| home.join(".local").join("share"));
    let app_dir = data_dir.join("applications");
    let icon_base = data_dir.join("icons").join("hicolor");

    fs::create_dir_all(&bin_dir).map_err(|e| format!("Gagal membuat ~/.local/bin: {e}"))?;
    fs::create_dir_all(&app_dir).map_err(|e| format!("Gagal membuat folder applications: {e}"))?;

    let target_bin = bin_dir.join("catatan");
    let current_exe = std::env::current_exe().map_err(|e| format!("Gagal menemukan biner: {e}"))?;
    if current_exe != target_bin {
        fs::copy(&current_exe, &target_bin)
            .map_err(|e| format!("Gagal menyalin aplikasi ke ~/.local/bin/catatan: {e}"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&target_bin, fs::Permissions::from_mode(0o755));
        }
    }

    let icon_targets: &[(&str, &[u8])] = &[
        ("scalable/apps/catatan.svg", ICON_SVG),
        ("64x64/apps/catatan.png", ICON_64),
        ("128x128/apps/catatan.png", ICON_128),
        ("256x256/apps/catatan.png", ICON_256),
        ("512x512/apps/catatan.png", ICON_512),
    ];
    for (rel, data) in icon_targets {
        let dest = icon_base.join(rel);
        if let Some(p) = dest.parent() {
            fs::create_dir_all(p).map_err(|e| format!("Gagal membuat folder ikon: {e}"))?;
        }
        fs::write(&dest, data).map_err(|e| format!("Gagal menulis ikon {}: {e}", dest.display()))?;
    }

    let desktop_entry = format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Version=1.0\n\
         Name=My Only Notes\n\
         GenericName=Buku Catatan\n\
         GenericName[en]=Notebook\n\
         Comment=Aplikasi catatan ala OneNote dengan enkripsi kata sandi\n\
         Comment[en]=OneNote-style notebook app with password encryption\n\
         Exec={}\n\
         Icon=catatan\n\
         Terminal=false\n\
         Categories=Office;Utility;TextEditor;\n\
         Keywords=notes;onenote;catatan;notebook;encrypted;my only notes;\n\
         StartupWMClass=catatan\n\
         StartupNotify=true\n",
        target_bin.display()
    );
    let desktop_path = app_dir.join("catatan.desktop");
    fs::write(&desktop_path, desktop_entry)
        .map_err(|e| format!("Gagal menulis berkas desktop: {e}"))?;

    let _ = Command::new("update-desktop-database").arg(&app_dir).output();
    let _ = Command::new("gtk-update-icon-cache")
        .args(["-f", "-t"])
        .arg(&icon_base)
        .output();

    Ok("My Only Notes terpasang di menu aplikasi Ubuntu lengkap dengan ikon!".into())
}

/// Opens native file chooser to select one or more note files.
#[cfg(target_os = "linux")]
pub fn pick_import_files() -> Vec<PathBuf> {
    if let Ok(out) = Command::new("zenity")
        .args([
            "--file-selection",
            "--multiple",
            "--separator=\n",
            "--title=Impor Berkas Catatan",
            "--file-filter=Catatan (*.txt *.md *.markdown *.html *.htm *.org *.rst *.note) | *.txt *.md *.markdown *.html *.htm *.org *.rst *.note",
            "--file-filter=Semua Berkas | *",
        ])
        .output()
    {
        if out.status.success() {
            return String::from_utf8_lossy(&out.stdout)
                .lines()
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
                .collect();
        }
        return Vec::new();
    }

    if let Ok(out) = Command::new("kdialog")
        .args(["--getopenfilename", "--multiple", "--separate-output", "."])
        .output()
    {
        if out.status.success() {
            return String::from_utf8_lossy(&out.stdout)
                .lines()
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
                .collect();
        }
    }
    Vec::new()
}

#[cfg(not(target_os = "linux"))]
pub fn pick_import_files() -> Vec<PathBuf> {
    rfd::FileDialog::new()
        .set_title("Impor Berkas Catatan")
        .add_filter(
            "Catatan",
            &["txt", "md", "markdown", "html", "htm", "org", "rst", "note"],
        )
        .pick_files()
        .unwrap_or_default()
}

/// Opens native folder chooser to import a folder as a new section.
#[cfg(target_os = "linux")]
pub fn pick_import_folder() -> Option<PathBuf> {
    if let Ok(out) = Command::new("zenity")
        .args([
            "--file-selection",
            "--directory",
            "--title=Pilih Folder Catatan untuk Diimpor",
        ])
        .output()
    {
        if out.status.success() {
            let p = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !p.is_empty() {
                return Some(PathBuf::from(p));
            }
        }
        return None;
    }

    if let Ok(out) = Command::new("kdialog")
        .args(["--getexistingdirectory", "."])
        .output()
    {
        if out.status.success() {
            let p = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !p.is_empty() {
                return Some(PathBuf::from(p));
            }
        }
    }
    None
}

#[cfg(not(target_os = "linux"))]
pub fn pick_import_folder() -> Option<PathBuf> {
    rfd::FileDialog::new()
        .set_title("Pilih Folder Catatan untuk Diimpor")
        .pick_folder()
}

/// Opens native file chooser to pick an image to insert into a note.
#[cfg(target_os = "linux")]
pub fn pick_image_file() -> Option<PathBuf> {
    if let Ok(out) = Command::new("zenity")
        .args([
            "--file-selection",
            "--title=Pilih Gambar untuk Disisipkan",
            "--file-filter=Gambar (*.png *.jpg *.jpeg *.webp *.gif) | *.png *.jpg *.jpeg *.webp *.gif",
            "--file-filter=Semua Berkas | *",
        ])
        .output()
    {
        if out.status.success() {
            let p = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !p.is_empty() {
                return Some(PathBuf::from(p));
            }
        }
        return None;
    }

    if let Ok(out) = Command::new("kdialog")
        .args(["--getopenfilename", ".", "*.png *.jpg *.jpeg *.webp *.gif"])
        .output()
    {
        if out.status.success() {
            let p = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !p.is_empty() {
                return Some(PathBuf::from(p));
            }
        }
    }
    None
}

#[cfg(not(target_os = "linux"))]
pub fn pick_image_file() -> Option<PathBuf> {
    rfd::FileDialog::new()
        .set_title("Pilih Gambar untuk Disisipkan")
        .add_filter("Gambar", &["png", "jpg", "jpeg", "webp", "gif"])
        .pick_file()
}

/// Opens native save-file dialog to export the active page as
/// `target_ext` (one of `pdf`, `docx`, `html`, `md`, `txt`). The suggested filename and the
/// first/active filter both match `target_ext`, so just hitting Save keeps the format the
/// person picked in the Export submenu instead of silently falling back to `.md`.
#[cfg(target_os = "linux")]
pub fn pick_export_file(default_name: &str, target_ext: &str) -> Option<PathBuf> {
    let safe = sanitize_filename(default_name);
    let suggested = dirs::document_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_else(|| PathBuf::from("."))
        .join(format!("{safe}.{target_ext}"));

    let all_filters = [
        ("PDF (*.pdf) | *.pdf", "pdf"),
        ("Word (*.docx) | *.docx", "docx"),
        ("HTML (*.html) | *.html", "html"),
        ("Markdown (*.md) | *.md", "md"),
        ("Teks Biasa (*.txt) | *.txt", "txt"),
    ];
    // Put the matching filter first so it's the dialog's active/default one.
    let mut filter_args: Vec<String> = all_filters
        .iter()
        .filter(|(_, ext)| *ext == target_ext)
        .chain(all_filters.iter().filter(|(_, ext)| *ext != target_ext))
        .map(|(f, _)| format!("--file-filter={f}"))
        .collect();

    let mut zenity_args = vec![
        "--file-selection".to_string(),
        "--save".to_string(),
        "--confirm-overwrite".to_string(),
        "--title=Ekspor Halaman".to_string(),
        format!("--filename={}", suggested.display()),
    ];
    zenity_args.append(&mut filter_args);

    if let Ok(out) = Command::new("zenity").args(&zenity_args).output() {
        if out.status.success() {
            let p = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !p.is_empty() {
                return Some(PathBuf::from(p));
            }
        }
        return None;
    }

    if let Ok(out) = Command::new("kdialog")
        .args(["--getsavefilename", &suggested.to_string_lossy()])
        .output()
    {
        if out.status.success() {
            let p = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !p.is_empty() {
                return Some(PathBuf::from(p));
            }
        }
    }
    None
}

#[cfg(not(target_os = "linux"))]
pub fn pick_export_file(default_name: &str, target_ext: &str) -> Option<PathBuf> {
    let safe = sanitize_filename(default_name);
    let mut dialog = rfd::FileDialog::new()
        .set_title("Ekspor Halaman")
        .set_file_name(format!("{safe}.{target_ext}"));
    if let Some(dir) = dirs::document_dir().or_else(dirs::home_dir) {
        dialog = dialog.set_directory(dir);
    }
    let all_filters = [
        ("PDF", "pdf"),
        ("Word", "docx"),
        ("HTML", "html"),
        ("Markdown", "md"),
        ("Teks Biasa", "txt"),
    ];
    for (label, ext) in all_filters
        .iter()
        .filter(|(_, ext)| *ext == target_ext)
        .chain(all_filters.iter().filter(|(_, ext)| *ext != target_ext))
    {
        dialog = dialog.add_filter(*label, &[*ext]);
    }
    dialog.save_file()
}

/// Opens native save-file dialog for creating a `.monbackup` backup file (Linux).
#[cfg(target_os = "linux")]
pub fn pick_backup_save_file(default_name: &str) -> Option<PathBuf> {
    let safe = sanitize_filename(default_name);
    let suggested = dirs::document_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_else(|| PathBuf::from("."))
        .join(format!("{safe}.monbackup"));

    if let Ok(out) = Command::new("zenity")
        .args([
            "--file-selection",
            "--save",
            "--confirm-overwrite",
            "--title=Simpan Cadangan My Only Notes",
            &format!("--filename={}", suggested.display()),
            "--file-filter=Cadangan My Only Notes (*.monbackup) | *.monbackup",
            "--file-filter=Semua Berkas | *",
        ])
        .output()
    {
        if out.status.success() {
            let p = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !p.is_empty() {
                return Some(PathBuf::from(p));
            }
        }
        return None;
    }

    if let Ok(out) = Command::new("kdialog")
        .args(["--getsavefilename", &suggested.to_string_lossy()])
        .output()
    {
        if out.status.success() {
            let p = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !p.is_empty() {
                return Some(PathBuf::from(p));
            }
        }
    }
    None
}

/// Opens native save-file dialog for creating a `.monbackup` backup file (Windows/macOS).
#[cfg(not(target_os = "linux"))]
pub fn pick_backup_save_file(default_name: &str) -> Option<PathBuf> {
    let safe = sanitize_filename(default_name);
    let mut dialog = rfd::FileDialog::new()
        .set_title("Simpan Cadangan My Only Notes")
        .set_file_name(format!("{safe}.monbackup"))
        .add_filter("Cadangan My Only Notes", &["monbackup", "json"]);
    if let Some(dir) = dirs::document_dir().or_else(dirs::home_dir) {
        dialog = dialog.set_directory(dir);
    }
    dialog.save_file()
}

/// Opens native file chooser to pick a `.monbackup` (or raw `notebooks.json`) file to restore (Linux).
#[cfg(target_os = "linux")]
pub fn pick_backup_open_file() -> Option<PathBuf> {
    if let Ok(out) = Command::new("zenity")
        .args([
            "--file-selection",
            "--title=Pilih File Cadangan untuk Dipulihkan",
            "--file-filter=Cadangan My Only Notes (*.monbackup *.json) | *.monbackup *.json",
            "--file-filter=Semua Berkas | *",
        ])
        .output()
    {
        if out.status.success() {
            let p = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !p.is_empty() {
                return Some(PathBuf::from(p));
            }
        }
        return None;
    }

    if let Ok(out) = Command::new("kdialog")
        .args(["--getopenfilename", ".", "*.monbackup *.json"])
        .output()
    {
        if out.status.success() {
            let p = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !p.is_empty() {
                return Some(PathBuf::from(p));
            }
        }
    }
    None
}

/// Opens native file chooser to pick a `.monbackup` (or raw `notebooks.json`) file to restore (Windows/macOS).
#[cfg(not(target_os = "linux"))]
pub fn pick_backup_open_file() -> Option<PathBuf> {
    let mut dialog = rfd::FileDialog::new()
        .set_title("Pilih File Cadangan untuk Dipulihkan")
        .add_filter("Cadangan My Only Notes", &["monbackup", "json"]);
    if let Some(dir) = dirs::document_dir().or_else(dirs::home_dir) {
        dialog = dialog.set_directory(dir);
    }
    dialog.pick_file()
}

/// Opens native file chooser to pick an audio recording for Speech-to-Text transcription (Linux).
#[cfg(target_os = "linux")]
pub fn pick_audio_file() -> Option<PathBuf> {
    if let Ok(out) = Command::new("zenity")
        .args([
            "--file-selection",
            "--title=Pilih Berkas Audio untuk Transkripsi",
            "--file-filter=Audio (*.wav *.mp3 *.m4a *.ogg *.flac *.webm) | *.wav *.mp3 *.m4a *.ogg *.flac *.webm",
            "--file-filter=Semua Berkas | *",
        ])
        .output()
    {
        if out.status.success() {
            let p = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !p.is_empty() {
                return Some(PathBuf::from(p));
            }
        }
        return None;
    }
    if let Ok(out) = Command::new("kdialog")
        .args(["--getopenfilename", ".", "*.wav *.mp3 *.m4a *.ogg *.flac"])
        .output()
    {
        if out.status.success() {
            let p = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !p.is_empty() {
                return Some(PathBuf::from(p));
            }
        }
    }
    None
}

/// Opens native file chooser to pick an audio recording for Speech-to-Text transcription (Windows/macOS).
#[cfg(not(target_os = "linux"))]
pub fn pick_audio_file() -> Option<PathBuf> {
    rfd::FileDialog::new()
        .set_title("Pilih Berkas Audio untuk Transkripsi")
        .add_filter("Audio", &["wav", "mp3", "m4a", "ogg", "flac", "webm"])
        .pick_file()
}

/// Opens native file chooser to pick one or more local music files for the playlist (Linux).
#[cfg(target_os = "linux")]
pub fn pick_music_files() -> Vec<PathBuf> {
    if let Ok(out) = Command::new("zenity")
        .args([
            "--file-selection",
            "--multiple",
            "--separator=\n",
            "--title=Tambah Lagu ke Playlist",
            "--file-filter=Musik (*.mp3 *.wav *.flac *.ogg *.m4a *.aac *.opus) | *.mp3 *.wav *.flac *.ogg *.m4a *.aac *.opus",
            "--file-filter=Semua Berkas | *",
        ])
        .output()
    {
        if out.status.success() {
            return String::from_utf8_lossy(&out.stdout)
                .lines()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
                .collect();
        }
        return Vec::new();
    }
    if let Ok(out) = Command::new("kdialog")
        .args(["--getopenfilename", "--multiple", "--separate-output", "."])
        .output()
    {
        if out.status.success() {
            return String::from_utf8_lossy(&out.stdout)
                .lines()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
                .collect();
        }
    }
    Vec::new()
}

/// Opens native file chooser to pick one or more local music files for the playlist (Windows/macOS).
#[cfg(not(target_os = "linux"))]
pub fn pick_music_files() -> Vec<PathBuf> {
    rfd::FileDialog::new()
        .set_title("Tambah Lagu ke Playlist")
        .add_filter("Musik", &["mp3", "wav", "flac", "ogg", "m4a", "aac", "opus"])
        .pick_files()
        .unwrap_or_default()
}

/// Opens native file chooser to pick one or more files/images to attach to Claude Terminal (Linux).
#[cfg(target_os = "linux")]
pub fn pick_attachment_files() -> Vec<PathBuf> {
    if let Ok(out) = Command::new("zenity")
        .args([
            "--file-selection",
            "--multiple",
            "--separator=\n",
            "--title=Lampirkan Berkas / Gambar ke Claude Terminal",
            "--file-filter=Semua Berkas | *",
            "--file-filter=Gambar (*.png *.jpg *.jpeg *.webp *.gif) | *.png *.jpg *.jpeg *.webp *.gif",
            "--file-filter=Dokumen & Kode (*.pdf *.txt *.md *.csv *.json *.rs *.py *.js *.ts *.html) | *.pdf *.txt *.md *.csv *.json *.rs *.py *.js *.ts *.html",
        ])
        .output()
    {
        if out.status.success() {
            return String::from_utf8_lossy(&out.stdout)
                .lines()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
                .collect();
        }
        return Vec::new();
    }
    if let Ok(out) = Command::new("kdialog")
        .args(["--getopenfilename", "--multiple", "--separate-output", "."])
        .output()
    {
        if out.status.success() {
            return String::from_utf8_lossy(&out.stdout)
                .lines()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
                .collect();
        }
    }
    Vec::new()
}

/// Opens native file chooser to pick one or more files/images to attach to Claude Terminal (Windows/macOS).
#[cfg(not(target_os = "linux"))]
pub fn pick_attachment_files() -> Vec<PathBuf> {
    rfd::FileDialog::new()
        .set_title("Lampirkan Berkas / Gambar ke Claude Terminal")
        .pick_files()
        .unwrap_or_default()
}

/// Captures a screen/area screenshot into a temporary PNG file for Claude Terminal Vision.
pub fn capture_screen_to_png() -> Result<PathBuf, String> {
    let ts = chrono::Local::now().format("%Y%m%d_%H%M%S");
    let out = std::env::temp_dir().join(format!("claude_screen_{ts}.png"));

    #[cfg(target_os = "linux")]
    {
        // 1. Native XDG Desktop Portal Screenshot (works out-of-the-box on Ubuntu GNOME Wayland/X11,
        //    KDE Plasma, etc. with zero extra packages!)
        let portal_script = r#"
import sys, os, shutil, urllib.parse
try:
    from gi.repository import Gio, GLib
except Exception:
    sys.exit(2)

out_path = sys.argv[1]
bus = Gio.bus_get_sync(Gio.BusType.SESSION, None)
loop = GLib.MainLoop()
result = {"uri": None, "code": 1}

token = f"myonlynotes_{os.getpid()}"
sender = bus.get_unique_name().lstrip(":").replace(".", "_")
req_path = f"/org/freedesktop/portal/desktop/request/{sender}/{token}"

def on_response(conn, sender_name, obj_path, iface, sig, params):
    code, vardict = params.unpack()
    result["code"] = code
    if code == 0 and "uri" in vardict:
        result["uri"] = vardict["uri"]
    loop.quit()

sub_id = bus.signal_subscribe(
    "org.freedesktop.portal.Desktop",
    "org.freedesktop.portal.Request",
    "Response",
    req_path,
    None,
    Gio.DBusSignalFlags.NO_MATCH_RULE,
    on_response,
)

opts = {
    "handle_token": GLib.Variant("s", token),
    "modal": GLib.Variant("b", True),
    "interactive": GLib.Variant("b", True),
}
try:
    bus.call_sync(
        "org.freedesktop.portal.Desktop",
        "/org/freedesktop/portal/desktop",
        "org.freedesktop.portal.Screenshot",
        "Screenshot",
        GLib.Variant("(sa{sv})", ("", opts)),
        None,
        Gio.DBusCallFlags.NONE,
        -1,
        None,
    )
    GLib.timeout_add_seconds(60, loop.quit)
    loop.run()
finally:
    bus.signal_unsubscribe(sub_id)

if result["code"] == 0 and result["uri"]:
    src = urllib.parse.unquote(urllib.parse.urlparse(result["uri"]).path)
    if os.path.isfile(src):
        shutil.copy2(src, out_path)
        sys.exit(0)
sys.exit(3 if result["code"] == 1 else 1)
"#;
        if let Ok(status) = Command::new("python3")
            .args(["-c", portal_script, &out.to_string_lossy()])
            .status()
        {
            if status.success() && out.exists() {
                return Ok(out);
            }
            // Exit code 3 means user explicitly cancelled the portal dialog
            if status.code() == Some(3) {
                return Err("Tangkapan layar dibatalkan.".into());
            }
        }

        // 2. Fallback to CLI screenshot tools for minimal WMs / non-portal sessions
        let attempts: &[(&str, Vec<String>)] = &[
            ("gnome-screenshot", vec!["-a".into(), "-f".into(), out.to_string_lossy().into()]),
            ("gnome-screenshot", vec!["-f".into(), out.to_string_lossy().into()]),
            ("grim", vec![out.to_string_lossy().into()]),
            ("scrot", vec!["-s".into(), out.to_string_lossy().into()]),
            ("import", vec!["-window".into(), "root".into(), out.to_string_lossy().into()]),
        ];
        for (bin, args) in attempts {
            if let Ok(status) = Command::new(bin).args(args).status() {
                if status.success() && out.exists() {
                    return Ok(out);
                }
                if *bin == "gnome-screenshot" && args.first().map(|s| s == "-a").unwrap_or(false) {
                    return Err("Tangkapan layar dibatalkan.".into());
                }
            }
        }
        Err("Alat tangkap layar tidak ditemukan (pasang gnome-screenshot, grim, atau scrot).".into())
    }

    #[cfg(target_os = "macos")]
    {
        let status = Command::new("screencapture")
            .args(["-i", &out.to_string_lossy()])
            .status()
            .map_err(|e| format!("Gagal menjalankan screencapture: {e}"))?;
        if status.success() && out.exists() {
            Ok(out)
        } else {
            Err("Tangkapan layar dibatalkan.".into())
        }
    }

    #[cfg(target_os = "windows")]
    {
        let ps = format!(
            "Add-Type -AssemblyName System.Windows.Forms,System.Drawing; \
             $b = [System.Windows.Forms.SystemInformation]::VirtualScreen; \
             $bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height; \
             $g = [System.Drawing.Graphics]::FromImage($bmp); \
             $g.CopyFromScreen($b.Location, [System.Drawing.Point]::Empty, $b.Size); \
             $bmp.Save('{}', [System.Drawing.Imaging.ImageFormat]::Png);",
            out.to_string_lossy().replace('\'', "''")
        );
        let status = Command::new("powershell")
            .args(["-NoProfile", "-Command", &ps])
            .status()
            .map_err(|e| format!("Gagal menangkap layar: {e}"))?;
        if status.success() && out.exists() {
            Ok(out)
        } else {
            Err("Tangkapan layar gagal.".into())
        }
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        let _ = out;
        Err("Tangkapan layar tidak didukung di OS ini.".into())
    }
}

fn sanitize_filename(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == ' ' || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = s.trim();
    if trimmed.is_empty() {
        "catatan".to_string()
    } else {
        trimmed.to_string()
    }
}

pub fn export_text(path: &Path, content: &str) -> Result<(), String> {
    fs::write(path, content).map_err(|e| format!("Gagal mengekspor: {e}"))
}

/// Converts a standalone HTML document to PDF or Word (`target_ext`: "pdf" or "docx") by
/// shelling out to LibreOffice's headless converter (`soffice`/`libreoffice`), since that's
/// the one widely-available, offline, no-extra-dependency way to produce real PDF/DOCX files
/// on Ubuntu. Requires LibreOffice to be installed.
pub fn export_via_libreoffice(html: &str, out_path: &Path, target_ext: &str) -> Result<(), String> {
    let binary = ["soffice", "libreoffice"]
        .into_iter()
        .find(|bin| Command::new(bin).arg("--version").output().is_ok())
        .ok_or_else(|| {
            "LibreOffice tidak ditemukan. Instal dengan: sudo apt install libreoffice".to_string()
        })?;

    let work_dir = std::env::temp_dir().join(format!("catatan-export-{}", std::process::id()));
    fs::create_dir_all(&work_dir).map_err(|e| format!("Gagal membuat folder sementara: {e}"))?;

    let stem = out_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("catatan");
    let input_path = work_dir.join(format!("{stem}.html"));
    fs::write(&input_path, html).map_err(|e| format!("Gagal menulis berkas sementara: {e}"))?;

    // HTML is auto-detected as a "Writer/Web" document, which has no direct HTML->DOCX export
    // filter; naming the Word filter explicitly makes LibreOffice route through Writer instead.
    let convert_to = if target_ext == "docx" {
        "docx:MS Word 2007 XML".to_string()
    } else {
        target_ext.to_string()
    };

    let output = Command::new(binary)
        .args(["--headless", "--convert-to", &convert_to, "--outdir"])
        .arg(&work_dir)
        .arg(&input_path)
        .output()
        .map_err(|e| format!("Gagal menjalankan LibreOffice: {e}"))?;
    if !output.status.success() {
        let _ = fs::remove_dir_all(&work_dir);
        return Err(format!(
            "Konversi LibreOffice gagal: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }

    let converted = work_dir.join(format!("{stem}.{target_ext}"));
    let result = fs::rename(&converted, out_path).or_else(|_| {
        fs::copy(&converted, out_path)
            .map(|_| ())
            .map_err(|e| format!("Gagal menyalin hasil konversi: {e}"))
    });
    let _ = fs::remove_dir_all(&work_dir);
    result
}

/// Sends a native desktop notification when a reminder fires.
pub fn send_desktop_notification(title: &str, body: &str) {
    #[cfg(target_os = "linux")]
    {
        let _ = Command::new("notify-send")
            .args(["-a", "My Only Notes", "-i", "catatan", title, body])
            .spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let esc = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
        let script = format!(
            "display notification \"{}\" with title \"{}\"",
            esc(body),
            esc(title)
        );
        let _ = Command::new("osascript").args(["-e", &script]).spawn();
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = (title, body);
    }
}

/// Plays a short non-blocking system alert sound when an alarm or countdown timer fires.
pub fn play_alarm_sound() {
    #[cfg(target_os = "linux")]
    {
        let _ = Command::new("sh")
            .args([
                "-c",
                "(paplay /usr/share/sounds/freedesktop/stereo/alarm-clock-elapsed.oga \
                  || paplay /usr/share/sounds/freedesktop/stereo/complete.oga \
                  || canberra-gtk-play -i alarm-clock-elapsed \
                  || printf '\\a') >/dev/null 2>&1 &",
            ])
            .spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = Command::new("afplay")
            .arg("/System/Library/Sounds/Glass.aiff")
            .spawn();
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        let _ = Command::new("powershell")
            .args([
                "-NoProfile",
                "-Command",
                "[console]::beep(880,250); Start-Sleep -Milliseconds 120; [console]::beep(1046,350)",
            ])
            .creation_flags(0x08000000)
            .spawn();
    }
}

/// Builds the XDG autostart `.desktop` entry contents for Linux/Ubuntu.
pub fn autostart_desktop_content(exec_path: &str) -> String {
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Version=1.0\n\
         Name=My Only Notes\n\
         Comment=Aplikasi catatan ala OneNote dengan enkripsi kata sandi\n\
         Exec={exec_path}\n\
         Icon=catatan\n\
         Terminal=false\n\
         Categories=Office;Utility;TextEditor;\n\
         StartupWMClass=catatan\n\
         X-GNOME-Autostart-enabled=true\n"
    )
}

/// Builds the macOS LaunchAgent `.plist` contents for launching at login.
#[allow(dead_code)]
pub fn autostart_plist_content(exec_path: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n\
         <dict>\n\
           <key>Label</key>\n\
           <string>com.abdulrachmat.myonlynotes</string>\n\
           <key>ProgramArguments</key>\n\
           <array>\n\
             <string>{exec_path}</string>\n\
           </array>\n\
           <key>RunAtLoad</key>\n\
           <true/>\n\
         </dict>\n\
         </plist>\n"
    )
}

#[cfg(target_os = "linux")]
fn linux_autostart_file() -> Option<PathBuf> {
    let cfg = dirs::config_dir().or_else(|| dirs::home_dir().map(|h| h.join(".config")))?;
    Some(cfg.join("autostart").join("catatan.desktop"))
}

#[cfg(target_os = "macos")]
fn macos_autostart_file() -> Option<PathBuf> {
    Some(
        dirs::home_dir()?
            .join("Library")
            .join("LaunchAgents")
            .join("com.abdulrachmat.myonlynotes.plist"),
    )
}

/// Returns whether My Only Notes is currently configured to launch automatically at OS login.
pub fn is_autostart_enabled() -> bool {
    #[cfg(target_os = "linux")]
    {
        let Some(path) = linux_autostart_file() else {
            return false;
        };
        if let Ok(content) = fs::read_to_string(&path) {
            let hidden = content
                .lines()
                .any(|l| l.trim().eq_ignore_ascii_case("Hidden=true"));
            let disabled = content
                .lines()
                .any(|l| l.trim().eq_ignore_ascii_case("X-GNOME-Autostart-enabled=false"));
            return !hidden && !disabled;
        }
        false
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        let out = Command::new("reg")
            .args([
                "query",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                "/v",
                "MyOnlyNotes",
            ])
            .creation_flags(0x08000000)
            .output();
        out.map(|o| o.status.success()).unwrap_or(false)
    }
    #[cfg(target_os = "macos")]
    {
        macos_autostart_file()
            .map(|p| p.exists())
            .unwrap_or(false)
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    {
        false
    }
}

/// Enables or disables automatic launch at OS startup across Linux (XDG autostart),
/// Windows (HKCU Run registry key), and macOS (LaunchAgents plist).
pub fn set_autostart_enabled(enabled: bool) -> Result<String, String> {
    #[cfg(target_os = "linux")]
    {
        let path = linux_autostart_file()
            .ok_or_else(|| "Folder ~/.config/autostart tidak ditemukan".to_string())?;
        if enabled {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)
                    .map_err(|e| format!("Gagal membuat folder autostart: {e}"))?;
            }
            let installed_bin = dirs::home_dir()
                .map(|h| h.join(".local").join("bin").join("catatan"))
                .filter(|p| p.is_file());
            let exec_path = if let Some(bin) = installed_bin {
                bin
            } else {
                std::env::current_exe()
                    .map_err(|e| format!("Gagal menentukan lokasi biner aplikasi: {e}"))?
            };
            let exec_str = exec_path.to_string_lossy();
            let quoted = if exec_str.contains(' ') {
                format!("\"{exec_str}\"")
            } else {
                exec_str.to_string()
            };
            fs::write(&path, autostart_desktop_content(&quoted))
                .map_err(|e| format!("Gagal menulis berkas autostart: {e}"))?;
            Ok("Buka otomatis saat startup Ubuntu aktif.".into())
        } else {
            if path.exists() {
                fs::remove_file(&path)
                    .map_err(|e| format!("Gagal menghapus berkas autostart: {e}"))?;
            }
            Ok("Buka otomatis saat startup dinonaktifkan.".into())
        }
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        if enabled {
            let exe = std::env::current_exe()
                .map_err(|e| format!("Gagal menentukan lokasi aplikasi: {e}"))?;
            let val = format!("\"{}\"", exe.display());
            let out = Command::new("reg")
                .args([
                    "add",
                    r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                    "/v",
                    "MyOnlyNotes",
                    "/t",
                    "REG_SZ",
                    "/d",
                    &val,
                    "/f",
                ])
                .creation_flags(0x08000000)
                .output()
                .map_err(|e| format!("Gagal mengatur startup Windows: {e}"))?;
            if out.status.success() {
                Ok("Buka otomatis saat startup Windows aktif.".into())
            } else {
                Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
            }
        } else {
            let _ = Command::new("reg")
                .args([
                    "delete",
                    r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                    "/v",
                    "MyOnlyNotes",
                    "/f",
                ])
                .creation_flags(0x08000000)
                .output();
            Ok("Buka otomatis saat startup dinonaktifkan.".into())
        }
    }
    #[cfg(target_os = "macos")]
    {
        let path = macos_autostart_file()
            .ok_or_else(|| "Folder LaunchAgents tidak ditemukan".to_string())?;
        if enabled {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)
                    .map_err(|e| format!("Gagal membuat folder LaunchAgents: {e}"))?;
            }
            let exe = std::env::current_exe()
                .map_err(|e| format!("Gagal menentukan lokasi aplikasi: {e}"))?;
            fs::write(&path, autostart_plist_content(&exe.to_string_lossy()))
                .map_err(|e| format!("Gagal menulis berkas LaunchAgent: {e}"))?;
            Ok("Buka otomatis saat login macOS aktif.".into())
        } else {
            if path.exists() {
                fs::remove_file(&path)
                    .map_err(|e| format!("Gagal menghapus LaunchAgent: {e}"))?;
            }
            Ok("Buka otomatis saat startup dinonaktifkan.".into())
        }
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    {
        let _ = enabled;
        Err("Pengaturan startup tidak didukung di sistem operasi ini.".into())
    }
}

/// Launches an external command, desktop application, or URL cross-platform (non-blocking).
pub fn launch_external_target(command_or_url: &str) -> Result<(), String> {
    let target = command_or_url.trim();
    if target.is_empty() {
        return Err("Perintah atau tautan kosong.".into());
    }
    let is_url = target.starts_with("http://")
        || target.starts_with("https://")
        || target.starts_with("file://")
        || target.starts_with("mailto:");

    #[cfg(target_os = "linux")]
    {
        if is_url {
            Command::new("xdg-open")
                .arg(target)
                .spawn()
                .map(|_| ())
                .map_err(|e| format!("Gagal membuka tautan: {e}"))
        } else {
            // Try direct spawn first if simple; otherwise run via sh -c so flags/paths work
            Command::new("sh")
                .args(["-c", &format!("{target} >/dev/null 2>&1 &")])
                .spawn()
                .map(|_| ())
                .map_err(|e| format!("Gagal menjalankan '{target}': {e}"))
        }
    }
    #[cfg(target_os = "macos")]
    {
        if is_url {
            Command::new("open")
                .arg(target)
                .spawn()
                .map(|_| ())
                .map_err(|e| format!("Gagal membuka tautan: {e}"))
        } else {
            Command::new("sh")
                .args(["-c", &format!("{target} >/dev/null 2>&1 &")])
                .spawn()
                .map(|_| ())
                .map_err(|e| format!("Gagal menjalankan '{target}': {e}"))
        }
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        let _ = is_url;
        Command::new("cmd")
            .args(["/C", "start", "", target])
            .creation_flags(0x08000000)
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("Gagal menjalankan '{target}': {e}"))
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    {
        let _ = is_url;
        Err("Peluncur aplikasi tidak didukung di OS ini.".into())
    }
}

/// Opens a folder or file in the native OS file manager / default handler.
pub fn open_path_in_os(path: &Path) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        Command::new("xdg-open")
            .arg(path)
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("Gagal membuka '{}': {e}", path.display()))
    }
    #[cfg(target_os = "macos")]
    {
        Command::new("open")
            .arg(path)
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("Gagal membuka '{}': {e}", path.display()))
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        Command::new("cmd")
            .args(["/C", "start", "", &path.to_string_lossy()])
            .creation_flags(0x08000000)
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("Gagal membuka '{}': {e}", path.display()))
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    {
        let _ = path;
        Err("Tidak didukung di OS ini.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn autostart_descriptors_contain_exec_path() {
        let desktop = autostart_desktop_content("/usr/local/bin/catatan");
        assert!(desktop.contains("Exec=/usr/local/bin/catatan"));
        assert!(desktop.contains("X-GNOME-Autostart-enabled=true"));

        let plist = autostart_plist_content("/Applications/MyOnlyNotes.app/Contents/MacOS/catatan");
        assert!(plist.contains("<string>/Applications/MyOnlyNotes.app/Contents/MacOS/catatan</string>"));
        assert!(plist.contains("<key>RunAtLoad</key>"));
    }

    fn libreoffice_available() -> bool {
        ["soffice", "libreoffice"]
            .into_iter()
            .any(|bin| Command::new(bin).arg("--version").output().is_ok())
    }

    #[test]
    fn exports_html_to_pdf_and_docx_when_libreoffice_is_present() {
        if !libreoffice_available() {
            eprintln!("skipping: LibreOffice not installed in this environment");
            return;
        }
        let html = "<html><head><title>T</title></head><body><h1>Hi</h1><p>Body.</p></body></html>";
        let dir = std::env::temp_dir().join(format!("catatan-export-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();

        let pdf_path = dir.join("note.pdf");
        export_via_libreoffice(html, &pdf_path, "pdf").expect("pdf export should succeed");
        assert!(pdf_path.exists());

        let docx_path = dir.join("note.docx");
        export_via_libreoffice(html, &docx_path, "docx").expect("docx export should succeed");
        assert!(docx_path.exists());

        let _ = fs::remove_dir_all(&dir);
    }
}
