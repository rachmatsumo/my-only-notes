use std::collections::HashMap;
use std::fs;
use std::sync::OnceLock;

use eframe::egui::{self, Color32, ColorImage, FontId, RichText, TextureHandle, TextureOptions, Vec2};

static NOTO_COLOR_EMOJI_BYTES: OnceLock<Option<Vec<u8>>> = OnceLock::new();

pub const QUICK_EMOJIS: &[(&str, &[(char, &str)])] = &[
    (
        "Ekspresi & Wajah",
        &[
            ('😀', "senyum smile happy"),
            ('😊', "senyum hangat blush"),
            ('😄', "tertawa laugh"),
            ('😉', "kedip wink"),
            ('😍', "suka love heart eyes"),
            ('🤔', "berpikir think"),
            ('😮', "kaget wow"),
            ('😅', "keringat sweat"),
            ('😎', "keren cool"),
            ('🥳', "pesta party"),
            ('😴', "tidur sleep"),
            ('😢', "sedih sad"),
            ('😤', "fokus semangat"),
            ('🤯', "mindblown ide"),
            ('🙏', "terima kasih pray"),
            ('🤝', "sepakat deal handshake"),
        ],
    ),
    (
        "Tangan & Orang",
        &[
            ('👍', "bagus ok jempol thumbs"),
            ('👎', "kurang thumbs down"),
            ('👏', "tepuk tangan clap"),
            ('🙌', "hore celebrate"),
            ('👌', "oke mantap"),
            ('✌', "peace damai"),
            ('💪', "kuat semangat strong"),
            ('👉', "tunjuk kanan point"),
            ('👇', "tunjuk bawah"),
            ('👆', "tunjuk atas"),
            ('👤', "orang user person"),
            ('👥', "tim peserta group people"),
            ('👨', "pria man"),
            ('👩', "wanita woman"),
            ('🧑', "individu"),
            ('🗣', "bicara presentasi"),
        ],
    ),
    (
        "Waktu & Kantor",
        &[
            ('📅', "tanggal kalender date calendar"),
            ('📆', "jadwal schedule"),
            ('🕒', "jam waktu clock time"),
            ('⏰', "alarm pengingat reminder"),
            ('⏳', "tunggu proses timer"),
            ('📍', "lokasi tempat pin location"),
            ('📌', "semat penting pin"),
            ('📎', "lampiran attach clip"),
            ('📝', "catatan tulis memo note"),
            ('📋', "daftar clipboard"),
            ('📄', "dokumen berkas doc"),
            ('📁', "folder direktori"),
            ('📂', "buka folder"),
            ('📊', "grafik laporan chart"),
            ('📈', "naik tumbuh growth"),
            ('💼', "kerja bisnis work"),
        ],
    ),
    (
        "Status & Tanda",
        &[
            ('✅', "selesai ceklis done check"),
            ('❌', "batal salah cross"),
            ('⚠', "peringatan warning"),
            ('❗', "penting urgent"),
            ('❓', "tanya question"),
            ('⭐', "bintang favorit star"),
            ('🌟', "bersinar spesial"),
            ('🔥', "panas penting fire hot"),
            ('⚡', "cepat kilat fast"),
            ('💯', "sempurna 100"),
            ('🎯', "target tujuan goal"),
            ('🏆', "juara menang trophy"),
            ('🔒', "kunci aman lock"),
            ('🔓', "buka kunci unlock"),
            ('🔑', "kata sandi key password"),
            ('🔔', "notifikasi bell reminder"),
        ],
    ),
    (
        "Ide & Teknologi",
        &[
            ('💡', "ide gagasan idea bulb"),
            ('🚀', "luncurkan cepat rocket"),
            ('💻', "laptop komputer code"),
            ('🖥', "monitor desktop"),
            ('📱', "hp ponsel phone"),
            ('⚙', "pengaturan setting gear"),
            ('🔧', "perbaikan alat tool"),
            ('🛠', "bangun build tools"),
            ('🔍', "cari search"),
            ('📡', "sinyal jaringan network"),
            ('☁', "awan cloud"),
            ('💾', "simpan save"),
            ('📷', "kamera foto photo"),
            ('🖼', "gambar image picture"),
            ('🎨', "desain warna design"),
            ('📚', "buku belajar books"),
        ],
    ),
    (
        "Keuangan & Bisnis",
        &[
            ('💰', "uang dana money"),
            ('💵', "tunai cash"),
            ('💳', "kartu bayar card"),
            ('🧾', "struk tagihan receipt"),
            ('🏦', "bank rekening"),
            ('🛒', "belanja cart shop"),
            ('📦', "paket kirim package"),
            ('✉', "surat email mail"),
            ('📞', "telepon call"),
            ('🏢', "kantor gedung office"),
            ('✈', "pesawat terbang flight airport"),
            ('🚗', "mobil perjalanan car"),
            ('🏠', "rumah home"),
            ('🌍', "dunia global earth"),
            ('🎉', "selamat perayaan tada"),
            ('❤', "hati cinta heart"),
        ],
    ),
    (
        "Makanan & Alam",
        &[
            ('☕', "kopi coffee"),
            ('🍵', "teh tea"),
            ('🍽', "makan food"),
            ('🍕', "pizza"),
            ('🍔', "burger"),
            ('🍎', "apel buah"),
            ('🌞', "matahari pagi sun"),
            ('🌙', "bulan malam moon"),
            ('🌧', "hujan rain"),
            ('🌈', "pelangi rainbow"),
            ('🌱', "tumbuh tanaman plant"),
            ('🌿', "daun alam leaf"),
            ('🌸', "bunga flower"),
            ('🏖', "pantai liburan beach"),
            ('⛰', "gunung mountain"),
            ('🎵', "musik lagu music"),
        ],
    ),
];

fn noto_emoji_bytes() -> Option<&'static [u8]> {
    NOTO_COLOR_EMOJI_BYTES
        .get_or_init(|| {
            let candidates = [
                "/usr/share/fonts/truetype/noto/NotoColorEmoji.ttf",
                "/usr/share/fonts/noto-emoji/NotoColorEmoji.ttf",
                "/usr/share/fonts/google-noto-emoji/NotoColorEmoji.ttf",
                "/System/Library/Fonts/Apple Color Emoji.ttc",
            ];
            for path in candidates {
                if let Ok(bytes) = fs::read(path) {
                    return Some(bytes);
                }
            }
            None
        })
        .as_deref()
}

pub fn is_emoji_modifier_or_vs(c: char) -> bool {
    matches!(
        c as u32,
        0xFE0E | 0xFE0F | 0x200D | 0x1F3FB..=0x1F3FF
    )
}

pub fn is_emoji_candidate(c: char) -> bool {
    let u = c as u32;
    matches!(
        u,
        0x231A..=0x23FF
            | 0x2600..=0x27BF
            | 0x2B00..=0x2BFF
            | 0x1F000..=0x1FAFF
    )
}

/// Extracts raw PNG bytes for a single Unicode emoji from Ubuntu's local NotoColorEmoji.ttf.
pub fn extract_color_emoji_png(ch: char) -> Option<Vec<u8>> {
    let bytes = noto_emoji_bytes()?;
    let face = ttf_parser::Face::parse(bytes, 0).ok()?;
    let gid = face.glyph_index(ch)?;
    let raster = face.glyph_raster_image(gid, 128)?;
    if raster.format == ttf_parser::RasterImageFormat::PNG {
        Some(raster.data.to_vec())
    } else {
        None
    }
}

/// Lazy per-character cache of full-color emoji textures rendered from NotoColorEmoji.ttf.
#[derive(Default)]
pub struct EmojiCache {
    textures: HashMap<char, Option<TextureHandle>>,
}

impl EmojiCache {
    pub fn get_or_load(&mut self, ctx: &egui::Context, ch: char) -> Option<&TextureHandle> {
        if !self.textures.contains_key(&ch) {
            let tex = extract_color_emoji_png(ch).and_then(|png| {
                let img = image::load_from_memory(&png).ok()?.into_rgba8();
                let (w, h) = img.dimensions();
                let ci = ColorImage::from_rgba_unmultiplied([w as usize, h as usize], img.as_raw());
                Some(ctx.load_texture(
                    format!("emoji_{:x}", ch as u32),
                    ci,
                    TextureOptions::LINEAR,
                ))
            });
            self.textures.insert(ch, tex);
        }
        self.textures.get(&ch).and_then(|o| o.as_ref())
    }
}

/// Strips variation selectors like U+FE0F that cause tofu boxes in plain bitmap/egui TextEdit.
pub fn strip_tofu_variation_selectors(s: &str) -> String {
    s.chars().filter(|&c| c != '\u{FE0F}' && c != '\u{FE0E}').collect()
}

#[derive(Clone, Copy)]
pub struct TextSpanStyle {
    pub size: f32,
    pub color: Color32,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikethrough: bool,
    pub monospace: bool,
    pub highlight_bg: Option<Color32>,
}

impl TextSpanStyle {
    pub fn normal(size: f32, color: Color32) -> Self {
        Self {
            size,
            color,
            bold: false,
            italic: false,
            underline: false,
            strikethrough: false,
            monospace: false,
            highlight_bg: None,
        }
    }
}

/// Renders a single styled text span inline, replacing emoji characters with crisp full-color
/// PNG textures loaded locally from NotoColorEmoji.ttf (and skipping invisible variation selectors).
pub fn render_inline_span(
    ui: &mut egui::Ui,
    emoji_cache: &mut EmojiCache,
    text: &str,
    style: TextSpanStyle,
) {
    let mut buf = String::new();
    let flush = |ui: &mut egui::Ui, s: &mut String| {
        if s.is_empty() {
            return;
        }
        let mut rt = RichText::new(s.as_str()).color(style.color);
        if style.monospace {
            rt = rt.font(FontId::monospace((style.size - 1.0).max(11.0)));
        } else if style.bold {
            rt = rt.font(FontId::new(
                style.size,
                egui::FontFamily::Name("Bold".into()),
            ));
        } else {
            rt = rt.size(style.size);
        }
        if style.bold {
            rt = rt.strong();
        }
        if style.italic {
            rt = rt.italics();
        }
        if style.underline {
            rt = rt.underline();
        }
        if style.strikethrough {
            rt = rt.strikethrough();
        }
        if let Some(bg) = style.highlight_bg {
            rt = rt.background_color(bg);
        }
        ui.label(rt);
        s.clear();
    };

    for ch in text.chars() {
        if is_emoji_modifier_or_vs(ch) {
            continue;
        }
        if is_emoji_candidate(ch) {
            let ctx = ui.ctx().clone();
            if let Some(tex) = emoji_cache.get_or_load(&ctx, ch) {
                flush(ui, &mut buf);
                let sz = (style.size * 1.15).clamp(14.0, 32.0);
                ui.add(egui::Image::new((tex.id(), Vec2::splat(sz))));
                continue;
            }
        }
        buf.push(ch);
    }
    flush(ui, &mut buf);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_full_color_noto_emojis_offline() {
        // On Ubuntu with NotoColorEmoji.ttf installed, these common emojis extract real PNG bytes
        if noto_emoji_bytes().is_some() {
            for ch in ['📅', '🕒', '📍', '👤', '👥', '✅', '🔥', '🚀'] {
                let png = extract_color_emoji_png(ch);
                assert!(png.is_some(), "Expected PNG bytes for emoji {ch}");
                assert!(png.unwrap().starts_with(b"\x89PNG"));
            }
        }
    }
}
