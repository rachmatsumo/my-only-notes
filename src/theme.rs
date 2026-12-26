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
            // Neutral graphite palette with a cobalt-blue accent (no navy/purple tint).
            Self {
                dark: true,
                bg_canvas: Color32::from_rgb(22, 23, 24),
                bg_sidebar: Color32::from_rgb(26, 27, 28),
                bg_list: Color32::from_rgb(24, 25, 26),
                bg_header: Color32::from_rgb(21, 22, 23),
                bg_card: Color32::from_rgb(32, 33, 35),
                bg_card_hover: Color32::from_rgb(41, 42, 45),
                bg_card_active: Color32::from_rgb(27, 42, 56),
                bg_input: Color32::from_rgb(29, 30, 32),
                bg_modal: Color32::from_rgb(28, 29, 31),
                border: Color32::from_rgb(47, 48, 51),
                border_strong: Color32::from_rgb(66, 67, 71),
                text_primary: Color32::from_rgb(240, 241, 243),
                text_secondary: Color32::from_rgb(168, 170, 176),
                text_muted: Color32::from_rgb(120, 122, 129),
                accent: Color32::from_rgb(76, 166, 255),
                accent_soft: Color32::from_rgb(28, 45, 68),
                emerald: Color32::from_rgb(52, 226, 165),
                emerald_soft: Color32::from_rgb(20, 54, 40),
                amber: Color32::from_rgb(251, 191, 36),
                danger: Color32::from_rgb(252, 129, 129),
                danger_soft: Color32::from_rgb(68, 28, 34),
            }
        } else {
            Self {
                dark: false,
                bg_canvas: Color32::from_rgb(255, 255, 255),
                bg_sidebar: Color32::from_rgb(244, 245, 247),
                bg_list: Color32::from_rgb(248, 249, 251),
                bg_header: Color32::from_rgb(250, 250, 251),
                bg_card: Color32::from_rgb(255, 255, 255),
                bg_card_hover: Color32::from_rgb(237, 240, 244),
                bg_card_active: Color32::from_rgb(222, 236, 253),
                bg_input: Color32::from_rgb(242, 243, 245),
                bg_modal: Color32::from_rgb(255, 255, 255),
                border: Color32::from_rgb(224, 227, 231),
                border_strong: Color32::from_rgb(201, 205, 212),
                text_primary: Color32::from_rgb(24, 26, 29),
                text_secondary: Color32::from_rgb(92, 97, 107),
                text_muted: Color32::from_rgb(140, 145, 155),
                accent: Color32::from_rgb(29, 102, 216),
                accent_soft: Color32::from_rgb(225, 238, 255),
                emerald: Color32::from_rgb(5, 150, 105),
                emerald_soft: Color32::from_rgb(218, 247, 232),
                amber: Color32::from_rgb(217, 119, 6),
                danger: Color32::from_rgb(220, 38, 38),
                danger_soft: Color32::from_rgb(254, 228, 228),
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
    visuals.selection.bg_fill = if dark {
        Color32::from_rgb(38, 82, 134)
    } else {
        Color32::from_rgb(186, 216, 255)
    };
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
    // Dedicated non-overlapping scrollbars with clean breathing room from content everywhere
    style.spacing.scroll.floating = false;
    style.spacing.scroll.bar_width = 7.0;
    style.spacing.scroll.bar_inner_margin = 8.0;
    style.spacing.scroll.bar_outer_margin = 3.0;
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
    Color32::from_rgb(56, 152, 246)
}
