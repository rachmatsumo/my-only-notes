use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use eframe::egui::{self, ColorImage, CornerRadius, Frame, Margin, RichText, Stroke, TextureHandle, TextureOptions, Vec2};

use crate::model;
use crate::theme::Palette;

/// Returns the system-level media folder (`~/.local/share/catatan-notebook/media`),
/// kept completely outside the source code directory so git/GitHub uploads never leak images.
pub fn media_dir() -> PathBuf {
    let base = dirs::data_local_dir().unwrap_or_else(|| PathBuf::from("."));
    base.join("catatan-notebook").join("media")
}

/// Copies a local image file into the system media directory and returns `(alt_name, relative_ref)`
/// such as `("diagram", "media/<uuid>.png")`.
pub fn import_image_file(src: &Path) -> Result<(String, String), String> {
    let dir = media_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("Gagal membuat folder media: {e}"))?;

    let ext = src
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .filter(|e| matches!(e.as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp"))
        .unwrap_or_else(|| "png".to_string());

    let alt = src
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Gambar")
        .replace(['[', ']', '(', ')'], " ");

    let filename = format!("{}.{ext}", model::new_id());
    let dest = dir.join(&filename);
    fs::copy(src, &dest).map_err(|e| format!("Gagal menyalin gambar ke folder sistem: {e}"))?;

    Ok((alt.trim().to_string(), format!("media/{filename}")))
}

/// Attempts to read an image from the Ubuntu/Linux clipboard (Wayland or X11) via `arboard`,
/// saves it as a PNG into the system media folder (`~/.local/share/catatan-notebook/media`),
/// and returns `Ok(Some((alt, "media/<uuid>.png")))` if the clipboard held an image.
pub fn try_paste_clipboard_image() -> Result<Option<(String, String)>, String> {
    let Ok(mut cb) = arboard::Clipboard::new() else {
        return Ok(None);
    };
    let Ok(img_data) = cb.get_image() else {
        return Ok(None);
    };
    let dir = media_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("Gagal membuat folder media: {e}"))?;

    let filename = format!("{}.png", model::new_id());
    let dest = dir.join(&filename);
    image::save_buffer_with_format(
        &dest,
        &img_data.bytes,
        img_data.width as u32,
        img_data.height as u32,
        image::ColorType::Rgba8,
        image::ImageFormat::Png,
    )
    .map_err(|e| format!("Gagal menyimpan gambar dari clipboard: {e}"))?;

    Ok(Some(("Gambar Tempel".to_string(), format!("media/{filename}"))))
}

/// Resolves a Markdown/HTML image reference (`media/abc.png` or an absolute local path)
/// strictly to a local file on disk. Never fetches remote URLs (100% offline/no-leak).
pub fn resolve_local_image_path(src: &str) -> Option<PathBuf> {
    let trimmed = src.trim();
    if trimmed.is_empty()
        || trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
        || trimmed.starts_with("data:")
    {
        return None;
    }
    if let Some(rel) = trimmed.strip_prefix("media/") {
        // Prevent path traversal out of media_dir
        let fname = Path::new(rel).file_name()?;
        let p = media_dir().join(fname);
        if p.is_file() {
            return Some(p);
        }
        return None;
    }
    let p = PathBuf::from(trimmed);
    if p.is_absolute() && p.is_file() {
        Some(p)
    } else {
        None
    }
}

#[derive(Debug, Clone)]
pub struct ImageLineRef {
    pub line_idx: usize,
    pub alt: String,
    pub src: String,
}

/// Parses a single Markdown image line `![alt](src)`.
pub fn parse_markdown_image_line(line: &str) -> Option<(String, String)> {
    let t = line.trim();
    let rest = t.strip_prefix("![")?;
    let mid = rest.find("](")?;
    let alt = rest[..mid].to_string();
    let after = &rest[mid + 2..];
    let end = after.rfind(')')?;
    let src = after[..end].trim().to_string();
    if src.is_empty() {
        None
    } else {
        Some((alt, src))
    }
}

pub fn extract_image_lines(body: &str) -> Vec<ImageLineRef> {
    let mut out = Vec::new();
    for (idx, line) in body.lines().enumerate() {
        if let Some((alt, src)) = parse_markdown_image_line(line) {
            out.push(ImageLineRef {
                line_idx: idx,
                alt,
                src,
            });
        }
    }
    out
}

pub fn remove_image_line(body: &mut String, line_idx: usize) -> bool {
    let mut lines: Vec<String> = body.lines().map(|l| l.to_string()).collect();
    if line_idx < lines.len() {
        lines.remove(line_idx);
        *body = lines.join("\n");
        return true;
    }
    false
}

/// Lazy texture cache for local embedded images in notes.
#[derive(Default)]
pub struct MediaCache {
    textures: HashMap<String, Option<(TextureHandle, [usize; 2])>>,
}

impl MediaCache {
    pub fn get_or_load(
        &mut self,
        ctx: &egui::Context,
        src: &str,
    ) -> Option<(&TextureHandle, [usize; 2])> {
        if !self.textures.contains_key(src) {
            let loaded = resolve_local_image_path(src).and_then(|path| {
                let bytes = fs::read(&path).ok()?;
                let img = image::load_from_memory(&bytes).ok()?.into_rgba8();
                let (w, h) = img.dimensions();
                let ci = ColorImage::from_rgba_unmultiplied([w as usize, h as usize], img.as_raw());
                let tex = ctx.load_texture(
                    format!("note_media_{src}"),
                    ci,
                    TextureOptions::LINEAR,
                );
                Some((tex, [w as usize, h as usize]))
            });
            self.textures.insert(src.to_string(), loaded);
        }
        self.textures
            .get(src)
            .and_then(|o| o.as_ref())
            .map(|(t, sz)| (t, *sz))
    }
}

/// Renders an embedded image nicely scaled inside Rich/HTML view.
pub fn render_embedded_image(
    ui: &mut egui::Ui,
    pal: &Palette,
    cache: &mut MediaCache,
    alt: &str,
    src: &str,
) {
    let ctx = ui.ctx().clone();
    ui.add_space(6.0);
    if let Some((tex, [w, h])) = cache.get_or_load(&ctx, src) {
        let max_w = (ui.available_width() - 16.0).clamp(180.0, 680.0);
        let max_h = 420.0_f32;
        let wf = w.max(1) as f32;
        let hf = h.max(1) as f32;
        let scale = (max_w / wf).min(max_h / hf).min(1.0);
        let size = Vec2::new(wf * scale, hf * scale);

        Frame::new()
            .fill(pal.bg_card)
            .stroke(Stroke::new(1.0_f32, pal.border))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::same(6))
            .show(ui, |ui| {
                ui.vertical(|ui| {
                    ui.add(
                        egui::Image::new((tex.id(), size))
                            .corner_radius(CornerRadius::same(6)),
                    );
                    if !alt.trim().is_empty() {
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(alt)
                                .size(11.5)
                                .italics()
                                .color(pal.text_muted),
                        );
                    }
                });
            });
    } else {
        Frame::new()
            .fill(pal.bg_input)
            .stroke(Stroke::new(1.0_f32, pal.border))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::symmetric(12, 8))
            .show(ui, |ui| {
                ui.label(
                    RichText::new(format!("Gambar lokal tidak ditemukan: {alt} ({src})"))
                        .size(12.0)
                        .color(pal.text_muted),
                );
            });
    }
    ui.add_space(6.0);
}

/// Renders a sleek thumbnail strip of inserted images inside Edit mode so users see
/// their pictures immediately while editing and can remove any image with one click.
pub fn render_edit_image_gallery(
    ui: &mut egui::Ui,
    pal: &Palette,
    cache: &mut MediaCache,
    body: &mut String,
) -> bool {
    let imgs = extract_image_lines(body);
    if imgs.is_empty() {
        return false;
    }
    let mut delete_idx: Option<usize> = None;
    let ctx = ui.ctx().clone();

    Frame::new()
        .fill(pal.bg_card)
        .stroke(Stroke::new(1.0_f32, pal.border))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::symmetric(14, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new(format!("Gambar Terlampir ({})", imgs.len()))
                    .size(12.5)
                    .strong()
                    .color(pal.text_primary),
            );
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                for item in &imgs {
                    Frame::new()
                        .fill(pal.bg_input)
                        .stroke(Stroke::new(1.0_f32, pal.border))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::same(6))
                        .show(ui, |ui| {
                            ui.vertical(|ui| {
                                if let Some((tex, [w, h])) = cache.get_or_load(&ctx, &item.src) {
                                    let max_w = 150.0_f32;
                                    let max_h = 100.0_f32;
                                    let scale = (max_w / w.max(1) as f32)
                                        .min(max_h / h.max(1) as f32)
                                        .min(1.0);
                                    ui.add(
                                        egui::Image::new((
                                            tex.id(),
                                            Vec2::new(w as f32 * scale, h as f32 * scale),
                                        ))
                                        .corner_radius(CornerRadius::same(5)),
                                    );
                                }
                                ui.horizontal(|ui| {
                                    let short: String = item.alt.chars().take(16).collect();
                                    ui.label(
                                        RichText::new(if short.is_empty() {
                                            "Gambar".to_string()
                                        } else {
                                            short
                                        })
                                        .size(11.0)
                                        .color(pal.text_secondary),
                                    );
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new("×").size(13.0).color(pal.danger),
                                            )
                                            .frame(false),
                                        )
                                        .on_hover_text("Hapus gambar dari halaman ini")
                                        .clicked()
                                    {
                                        delete_idx = Some(item.line_idx);
                                    }
                                });
                            });
                        });
                }
            });
        });

    if let Some(idx) = delete_idx {
        return remove_image_line(body, idx);
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_markdown_images_and_blocks_remote_urls() {
        let (alt, src) = parse_markdown_image_line("![Bagan Alur](media/abc123.png)").unwrap();
        assert_eq!(alt, "Bagan Alur");
        assert_eq!(src, "media/abc123.png");
        assert!(resolve_local_image_path("https://example.com/x.png").is_none());
        assert!(media_dir().to_string_lossy().contains("catatan-notebook"));
    }
}
