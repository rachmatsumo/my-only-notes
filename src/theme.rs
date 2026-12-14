use egui::{Color32, CornerRadius, Shadow, Stroke, Visuals};

#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub dark: bool,
    pub bg_canvas: Color32,
    pub bg_sidebar: Color32,
    pub bg_list: Color32,
    pub bg_header: Color32,
    pub bg_card: Color32,
    pub bg_card_hover: Color32,
    pub bg_card_active: Color32,
    pub bg_input: Color32,
    pub bg_modal: Color32,
    pub border: Color32,
    pub border_strong: Color32,
    pub text_primary: Color32,
    pub text_secondary: Color32,
    pub text_muted: Color32,
    pub accent: Color32,
    pub accent_soft: Color32,
    pub emerald: Color32,
    pub emerald_soft: Color32,
    pub amber: Color32,
    pub danger: Color32,
    pub danger_soft: Color32,
}

impl Palette {
    pub fn for_mode(dark: bool) -> Self {
        if dark {
            // Deep obsidian midnight purple-slate palette inspired by modern dark note studios
            Self {
                dark: true,
                bg_canvas: Color32::from_rgb(17, 17, 26),
                bg_sidebar: Color32::from_rgb(20, 20, 31),
                bg_list: Color32::from_rgb(19, 19, 29),
                bg_header: Color32::from_rgb(18, 18, 28),
                bg_card: Color32::from_rgb(26, 26, 40),
                bg_card_hover: Color32::from_rgb(35, 34, 52),
                bg_card_active: Color32::from_rgb(45, 36, 74),
                bg_input: Color32::from_rgb(24, 24, 37),
                bg_modal: Color32::from_rgb(23, 23, 35),
                border: Color32::from_rgb(40, 40, 59),
                border_strong: Color32::from_rgb(59, 57, 84),
                text_primary: Color32::from_rgb(243, 243, 250),
                text_secondary: Color32::from_rgb(164, 165, 190),
                text_muted: Color32::from_rgb(110, 112, 140),
                accent: Color32::from_rgb(139, 92, 246),
                accent_soft: Color32::from_rgba_unmultiplied(139, 92, 246, 42),
                emerald: Color32::from_rgb(45, 224, 160),
                emerald_soft: Color32::from_rgba_unmultiplied(16, 185, 129, 36),
                amber: Color32::from_rgb(251, 191, 36),
                danger: Color32::from_rgb(248, 113, 113),
                danger_soft: Color32::from_rgba_unmultiplied(239, 68, 68, 34),
            }
        } else {
            Self {
                dark: false,
                bg_canvas: Color32::from_rgb(255, 255, 255),
                bg_sidebar: Color32::from_rgb(243, 244, 249),
                bg_list: Color32::from_rgb(248, 249, 252),
                bg_header: Color32::from_rgb(250, 250, 253),
                bg_card: Color32::from_rgb(255, 255, 255),
                bg_card_hover: Color32::from_rgb(236, 239, 247),
                bg_card_active: Color32::from_rgb(237, 233, 254),
                bg_input: Color32::from_rgb(241, 243, 249),
                bg_modal: Color32::from_rgb(255, 255, 255),
                border: Color32::from_rgb(225, 229, 239),
                border_strong: Color32::from_rgb(203, 210, 225),
                text_primary: Color32::from_rgb(23, 25, 35),
                text_secondary: Color32::from_rgb(91, 98, 117),
                text_muted: Color32::from_rgb(138, 145, 165),
                accent: Color32::from_rgb(124, 58, 237),
                accent_soft: Color32::from_rgba_unmultiplied(124, 58, 237, 26),
                emerald: Color32::from_rgb(5, 150, 105),
                emerald_soft: Color32::from_rgba_unmultiplied(16, 185, 129, 28),
                amber: Color32::from_rgb(217, 119, 6),
                danger: Color32::from_rgb(220, 38, 38),
                danger_soft: Color32::from_rgba_unmultiplied(220, 38, 38, 24),
            }
        }
    }
}

pub fn apply_theme(ctx: &egui::Context, dark: bool) -> Palette {
    let p = Palette::for_mode(dark);
    let mut visuals = if dark {
        Visuals::dark()
    } else {
        Visuals::light()
    };

    visuals.panel_fill = p.bg_canvas;
    visuals.window_fill = p.bg_modal;
    visuals.window_stroke = Stroke::new(1.0_f32, p.border_strong);
    visuals.window_corner_radius = CornerRadius::same(14);
    visuals.window_shadow = Shadow {
        offset: [0, 10],
        blur: 28,
        spread: 0,
        color: Color32::from_black_alpha(if dark { 140 } else { 45 }),
    };
    visuals.popup_shadow = Shadow {
        offset: [0, 6],
        blur: 18,
        spread: 0,
        color: Color32::from_black_alpha(if dark { 120 } else { 35 }),
    };
    visuals.extreme_bg_color = p.bg_input;
    visuals.faint_bg_color = p.bg_card;
    visuals.override_text_color = Some(p.text_primary);
    visuals.selection.bg_fill = p.accent_soft;
    visuals.selection.stroke = Stroke::new(1.5_f32, p.accent);

    visuals.widgets.noninteractive.bg_fill = p.bg_sidebar;
    visuals.widgets.noninteractive.weak_bg_fill = p.bg_sidebar;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, p.border);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, p.text_primary);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(8);

    visuals.widgets.inactive.bg_fill = p.bg_card;
    visuals.widgets.inactive.weak_bg_fill = p.bg_card;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, p.border);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, p.text_primary);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(8);

    visuals.widgets.hovered.bg_fill = p.bg_card_hover;
    visuals.widgets.hovered.weak_bg_fill = p.bg_card_hover;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, p.border_strong);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, p.text_primary);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(8);

    visuals.widgets.active.bg_fill = p.accent_soft;
    visuals.widgets.active.weak_bg_fill = p.accent_soft;
    visuals.widgets.active.bg_stroke = Stroke::new(1.2_f32, p.accent);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, p.text_primary);
    visuals.widgets.active.corner_radius = CornerRadius::same(8);

    visuals.widgets.open.bg_fill = p.bg_card_hover;
    visuals.widgets.open.weak_bg_fill = p.bg_card_hover;
    visuals.widgets.open.bg_stroke = Stroke::new(1.0_f32, p.accent);
    visuals.widgets.open.corner_radius = CornerRadius::same(8);

    ctx.set_visuals(visuals);

    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = egui::vec2(8.0, 6.0);
    style.spacing.button_padding = egui::vec2(12.0, 6.0);
    style.spacing.scroll.bar_width = 6.0;
    style.spacing.scroll.floating = true;
    ctx.set_style(style);

    p
}

pub fn parse_hex(hex: &str) -> Color32 {
    let h = hex.trim().trim_start_matches('#');
    if h.len() == 6 {
        if let (Ok(r), Ok(g), Ok(b)) = (
            u8::from_str_radix(&h[0..2], 16),
            u8::from_str_radix(&h[2..4], 16),
            u8::from_str_radix(&h[4..6], 16),
        ) {
            return Color32::from_rgb(r, g, b);
        }
    }
    Color32::from_rgb(139, 92, 246)
}
