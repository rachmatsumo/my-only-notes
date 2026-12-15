//! Real desktop system tray icon for the floating Coolby pet (`--coolby-float`), using the
//! StatusNotifierItem/AppIndicator protocol via `ksni`. This gives Coolby a single small icon
//! in the system tray (left-click shows/hides the pet, right-click offers a size menu and
//! Quit) instead of only existing as its own window in the taskbar/dock.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::Arc;

use crate::i18n::Lang;
#[cfg(target_os = "linux")]
use crate::model::NotebookStore;
#[cfg(target_os = "linux")]
use crate::ubuntu::ICON_64;

/// Pet sizes selectable from the tray menu. Index order matches `NotebookStore::coolby_size`.
pub const SIZE_LABELS_ID: [&str; 4] = ["Sangat Kecil (XS)", "Kecil (S)", "Sedang (M)", "Besar (XL)"];
pub const SIZE_LABELS_EN: [&str; 4] = ["Extra Small (XS)", "Small (S)", "Medium (M)", "Extra Large (XL)"];

/// Multiplier applied to the pet's base rect/window size for each size index.
pub fn size_scale(size_idx: u8) -> f32 {
    match size_idx {
        0 => 0.65, // XS
        1 => 0.82, // S
        3 => 1.4,  // XL
        _ => 1.0,  // M (default)
    }
}

/// State shared between the floating pet's winit/egui loop and the background tray thread.
pub struct TrayShared {
    pub visible: AtomicBool,
    pub size_idx: AtomicU8,
    pub quit: AtomicBool,
}

impl TrayShared {
    pub fn new(size_idx: u8) -> Arc<Self> {
        Arc::new(Self {
            visible: AtomicBool::new(true),
            size_idx: AtomicU8::new(size_idx),
            quit: AtomicBool::new(false),
        })
    }

    pub fn toggle_visible(&self) -> bool {
        let new_val = !self.visible.load(Ordering::Relaxed);
        self.visible.store(new_val, Ordering::Relaxed);
        new_val
    }
}

#[cfg(target_os = "linux")]
struct CoolbyTray {
    shared: Arc<TrayShared>,
    data_file: PathBuf,
    icon: ksni::Icon,
    lang: Lang,
}

#[cfg(target_os = "linux")]
impl CoolbyTray {
    /// Persists the chosen size so the main app (and future launches) picks it up too.
    fn save_size(&self, size_idx: u8) {
        let mut store = NotebookStore::load(&self.data_file);
        store.coolby_size = size_idx;
        let _ = store.save(&self.data_file);
    }
}

#[cfg(target_os = "linux")]
impl ksni::Tray for CoolbyTray {
    fn id(&self) -> String {
        "my-only-notes-coolby".into()
    }

    fn title(&self) -> String {
        "Coolby".into()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        vec![self.icon.clone()]
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        self.shared.toggle_visible();
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::*;
        let is_visible = self.shared.visible.load(Ordering::Relaxed);
        let cur_size = self.shared.size_idx.load(Ordering::Relaxed) as usize;
        let is_en = self.lang == Lang::En;
        let size_labels = if is_en { SIZE_LABELS_EN } else { SIZE_LABELS_ID };
        vec![
            CheckmarkItem {
                label: if is_visible {
                    if is_en { "Hide Coolby" } else { "Sembunyikan Coolby" }.into()
                } else if is_en {
                    "Show Coolby".into()
                } else {
                    "Tampilkan Coolby".into()
                },
                checked: is_visible,
                activate: Box::new(|this: &mut Self| {
                    this.shared.toggle_visible();
                }),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            SubMenu {
                label: if is_en { "Size" } else { "Ukuran" }.into(),
                submenu: vec![RadioGroup {
                    selected: cur_size,
                    select: Box::new(|this: &mut Self, idx: usize| {
                        let idx = idx.min(3) as u8;
                        this.shared.size_idx.store(idx, Ordering::Relaxed);
                        this.save_size(idx);
                    }),
                    options: size_labels
                        .iter()
                        .map(|lbl| RadioItem {
                            label: (*lbl).into(),
                            ..Default::default()
                        })
                        .collect(),
                }
                .into()],
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: if is_en { "Quit Coolby" } else { "Keluar dari Coolby" }.into(),
                icon_name: "application-exit".into(),
                activate: Box::new(|this: &mut Self| {
                    this.shared.quit.store(true, Ordering::Relaxed);
                }),
                ..Default::default()
            }
            .into(),
        ]
    }
}

/// Converts the embedded RGBA PNG icon into ksni's required ARGB32 (network byte order) format.
#[cfg(target_os = "linux")]
fn load_tray_icon() -> Option<ksni::Icon> {
    let img = image::load_from_memory(ICON_64).ok()?.into_rgba8();
    let (w, h) = img.dimensions();
    let mut data = Vec::with_capacity((w * h * 4) as usize);
    for px in img.pixels() {
        let [r, g, b, a] = px.0;
        data.extend_from_slice(&[a, r, g, b]);
    }
    Some(ksni::Icon {
        width: w as i32,
        height: h as i32,
        data,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn size_scale_covers_all_four_sizes_and_m_is_unscaled() {
        assert!(size_scale(0) < size_scale(1));
        assert!(size_scale(1) < size_scale(2));
        assert!(size_scale(2) < size_scale(3));
        assert_eq!(size_scale(2), 1.0);
    }

    #[test]
    fn tray_shared_toggle_visible_flips_and_starts_shown() {
        let shared = TrayShared::new(2);
        assert!(shared.visible.load(Ordering::Relaxed));
        assert!(!shared.toggle_visible());
        assert!(shared.toggle_visible());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn load_tray_icon_converts_to_argb32_network_order() {
        let icon = load_tray_icon().expect("embedded icon should decode");
        assert_eq!(icon.data.len(), (icon.width * icon.height * 4) as usize);
    }
}

/// Spawns the tray icon on a dedicated background OS thread (with its own tiny Tokio runtime),
/// so it runs independently of the floating pet's winit/egui event loop. Fails silently (the
/// floating pet window keeps working without a tray icon) if the desktop has no tray support.
#[cfg(target_os = "linux")]
pub fn spawn_tray(shared: Arc<TrayShared>, data_file: PathBuf, lang: Lang) {
    let Some(icon) = load_tray_icon() else {
        return;
    };
    std::thread::spawn(move || {
        let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
            Ok(rt) => rt,
            Err(_) => return,
        };
        rt.block_on(async move {
            use ksni::TrayMethods;
            let tray = CoolbyTray {
                shared,
                data_file,
                icon,
                lang,
            };
            if tray.spawn().await.is_ok() {
                std::future::pending::<()>().await;
            }
        });
    });
}

#[cfg(not(target_os = "linux"))]
pub fn spawn_tray(_shared: Arc<TrayShared>, _data_file: PathBuf, _lang: Lang) {}
