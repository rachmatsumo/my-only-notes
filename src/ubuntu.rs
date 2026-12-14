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

/// Finds a native Ubuntu / Linux sans-serif system font for crisp native typography.
pub fn find_system_font() -> Option<Vec<u8>> {
    let candidates = [
        "/usr/share/fonts/truetype/ubuntu/Ubuntu-R.ttf",
        "/usr/share/fonts/truetype/ubuntu/UbuntuSans-Regular.ttf",
        "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
    ];
    for path in candidates {
        if let Ok(bytes) = fs::read(path) {
            return Some(bytes);
        }
    }
    None
}

/// Finds Ubuntu system symbol/emoji vector fallback fonts so emojis & Unicode symbols
/// render cleanly inside both TextEdit and rich text views.
pub fn find_symbol_fallback_fonts() -> Vec<(String, Vec<u8>)> {
    let candidates = [
        ("noto_symbols2", "/usr/share/fonts/truetype/noto/NotoSansSymbols2-Regular.ttf"),
        ("noto_symbols", "/usr/share/fonts/truetype/noto/NotoSansSymbols-Regular.ttf"),
        ("dejavu_sans", "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"),
    ];
    let mut out = Vec::new();
    for (name, path) in candidates {
        if let Ok(bytes) = fs::read(path) {
            out.push((name.to_string(), bytes));
        }
    }
    out
}

pub fn is_desktop_installed() -> bool {
    dirs::data_local_dir()
        .map(|d| d.join("applications").join("catatan.desktop").exists())
        .unwrap_or(false)
}

/// Installs the binary, icons (SVG + PNG sizes), and `.desktop` launcher into
/// `~/.local/bin`, `~/.local/share/icons/hicolor`, and `~/.local/share/applications`.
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

/// Opens Ubuntu's native file chooser (`zenity` / `kdialog`) to select one or more note files.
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

/// Opens Ubuntu's native folder chooser (`zenity` / `kdialog`) to import a folder as a new section.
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

/// Opens Ubuntu's native file chooser (`zenity` / `kdialog`) to pick an image to insert into a note.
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

/// Opens Ubuntu's native save-file dialog (`zenity` / `kdialog`) to export the active page.
pub fn pick_export_file(default_name: &str) -> Option<PathBuf> {
    let safe = sanitize_filename(default_name);
    let suggested = dirs::document_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_else(|| PathBuf::from("."))
        .join(format!("{safe}.md"));

    if let Ok(out) = Command::new("zenity")
        .args([
            "--file-selection",
            "--save",
            "--confirm-overwrite",
            "--title=Ekspor Halaman",
            &format!("--filename={}", suggested.display()),
            "--file-filter=HTML (*.html) | *.html",
            "--file-filter=Markdown (*.md) | *.md",
            "--file-filter=Teks Biasa (*.txt) | *.txt",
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

/// Sends a native Ubuntu desktop notification via `notify-send` when a reminder fires.
pub fn send_desktop_notification(title: &str, body: &str) {
    let _ = Command::new("notify-send")
        .args(["-a", "My Only Notes", "-i", "catatan", title, body])
        .spawn();
}
