//! High-DPI 3D Soft-Gradient SDF Renderer for Coolby.
//! Faithfully reproduces the smooth ceramic shading, obsidian glass visor,
//! radial emerald eye bloom, amber antenna & ear pods, tapered floating pod torso,
//! curved LED seams, hollow mint chest core ring, chibi arms, hover sunglasses,
//! and pulsing neon mint hover ring from `rachmatsumo/coolby`.

use eframe::egui::{
    self, Align2, Color32, ColorImage, FontId, Pos2, Rect, TextureHandle, TextureOptions, Vec2,
};

use crate::coolby::CoolbyMood;

const W: usize = 220;
const H: usize = 286;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SpritePose {
    Normal,
    Blink,
    CoolHover,
    Happy,
    Alert,
}

pub struct CoolbySprites {
    normal: TextureHandle,
    blink: TextureHandle,
    cool_hover: TextureHandle,
    happy: TextureHandle,
    alert: TextureHandle,
}

impl CoolbySprites {
    pub fn load(ctx: &egui::Context) -> Self {
        let mk = |name: &str, pose: SpritePose| {
            let img = bake_coolby_sprite(pose);
            ctx.load_texture(name, img, TextureOptions::LINEAR)
        };
        Self {
            normal: mk("coolby_3d_normal", SpritePose::Normal),
            blink: mk("coolby_3d_blink", SpritePose::Blink),
            cool_hover: mk("coolby_3d_cool", SpritePose::CoolHover),
            happy: mk("coolby_3d_happy", SpritePose::Happy),
            alert: mk("coolby_3d_alert", SpritePose::Alert),
        }
    }

    pub fn get(&self, pose: SpritePose) -> &TextureHandle {
        match pose {
            SpritePose::Normal => &self.normal,
            SpritePose::Blink => &self.blink,
            SpritePose::CoolHover => &self.cool_hover,
            SpritePose::Happy => &self.happy,
            SpritePose::Alert => &self.alert,
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn draw_coolby_sprite(
    painter: &egui::Painter,
    sprites: &CoolbySprites,
    rect: Rect,
    t: f32,
    mood: CoolbyMood,
    blinking: bool,
    cool_hover: f32,
    has_reminder: bool,
) {
    let pose = if cool_hover > 0.35 && mood == CoolbyMood::Normal && !blinking {
        SpritePose::CoolHover
    } else if blinking {
        SpritePose::Blink
    } else {
        match mood {
            CoolbyMood::Normal => SpritePose::Normal,
            CoolbyMood::Happy => SpritePose::Happy,
            CoolbyMood::Alert => SpritePose::Alert,
        }
    };

    let bob_speed = if mood == CoolbyMood::Alert { 6.2 } else { 2.6 };
    let bob_amp = if mood == CoolbyMood::Alert { 4.0 } else { 2.8 };
    let bob = (t * bob_speed).sin() * bob_amp;

    let sc = (rect.width() / 200.0).min(rect.height() / 260.0);
    let draw_w = 200.0 * sc;
    let draw_h = 260.0 * sc;
    let ox = rect.left() + (rect.width() - draw_w) * 0.5;
    let oy = rect.top() + (rect.height() - draw_h) * 0.5 + bob * sc;
    let img_rect = Rect::from_min_size(Pos2::new(ox, oy), Vec2::new(draw_w, draw_h));

    let tex = sprites.get(pose);
    painter.image(
        tex.id(),
        img_rect,
        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
        Color32::WHITE,
    );

    if has_reminder {
        let badge_c = Pos2::new(ox + 162.0 * sc, oy + 58.0 * sc);
        painter.circle_filled(badge_c, 9.5 * sc, Color32::from_rgb(250, 153, 31));
        painter.text(
            badge_c,
            Align2::CENTER_CENTER,
            "!",
            FontId::proportional((12.5 * sc).max(9.0)),
            Color32::BLACK,
        );
    }
}

// ============================================================================
// Pure-Rust Anti-Aliased 3D SDF Soft-Gradient Pixel Baker (200x260 logical)
// ============================================================================

#[derive(Clone, Copy)]
struct Rgba(f32, f32, f32, f32);

impl Rgba {
    fn over(self, dst: Rgba) -> Rgba {
        let a = self.3.clamp(0.0, 1.0);
        let da = dst.3.clamp(0.0, 1.0);
        let out_a = a + da * (1.0 - a);
        if out_a <= 1e-5 {
            return Rgba(0.0, 0.0, 0.0, 0.0);
        }
        Rgba(
            (self.0 * a + dst.0 * da * (1.0 - a)) / out_a,
            (self.1 * a + dst.1 * da * (1.0 - a)) / out_a,
            (self.2 * a + dst.2 * da * (1.0 - a)) / out_a,
            out_a,
        )
    }

    fn add_glow(self, r: f32, g: f32, b: f32, intensity: f32) -> Rgba {
        let k = intensity.clamp(0.0, 1.0);
        if k <= 1e-4 {
            return self;
        }
        // Soft screen/additive light bloom over transparent or opaque pixels
        let out_a = (self.3 + k * (1.0 - self.3)).clamp(0.0, 1.0);
        if out_a <= 1e-5 {
            return self;
        }
        let premul_r = self.0 * self.3 + r * k;
        let premul_g = self.1 * self.3 + g * k;
        let premul_b = self.2 * self.3 + b * k;
        Rgba(
            (premul_r / out_a).clamp(0.0, 1.0),
            (premul_g / out_a).clamp(0.0, 1.0),
            (premul_b / out_a).clamp(0.0, 1.0),
            out_a,
        )
    }
}

#[inline]
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t.clamp(0.0, 1.0)
}

#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn cov(sdf: f32) -> f32 {
    smoothstep(0.85, -0.85, sdf)
}

#[inline]
fn sd_rounded_box(px: f32, py: f32, cx: f32, cy: f32, hx: f32, hy: f32, r: f32) -> f32 {
    let qx = (px - cx).abs() - hx + r;
    let qy = (py - cy).abs() - hy + r;
    let ox = qx.max(0.0);
    let oy = qy.max(0.0);
    (ox * ox + oy * oy).sqrt() + qx.max(qy).min(0.0) - r
}

#[inline]
fn sd_circle(px: f32, py: f32, cx: f32, cy: f32, r: f32) -> f32 {
    ((px - cx).powi(2) + (py - cy).powi(2)).sqrt() - r
}

#[inline]
fn sd_ellipse_approx(px: f32, py: f32, cx: f32, cy: f32, rx: f32, ry: f32) -> f32 {
    let dx = (px - cx) / rx;
    let dy = (py - cy) / ry;
    let k0 = (dx * dx + dy * dy).sqrt();
    if k0 < 1e-5 {
        return -rx.min(ry);
    }
    let k1 = ((dx / rx).powi(2) + (dy / ry).powi(2)).sqrt();
    k0 * (k0 - 1.0) / k1.max(1e-5)
}

#[inline]
fn sd_segment(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let pax = px - ax;
    let pay = py - ay;
    let bax = bx - ax;
    let bay = by - ay;
    let h = ((pax * bax + pay * bay) / (bax * bax + bay * bay).max(1e-6)).clamp(0.0, 1.0);
    ((pax - bax * h).powi(2) + (pay - bay * h).powi(2)).sqrt()
}

/// 3D white ceramic shell shading matching `coolby_preview.png`:
/// luminous bright white top-left highlight -> crisp pearl middle -> cool silver-blue lower curve.
#[inline]
fn ceramic_shade(x: f32, y: f32, cx: f32, cy: f32, rx: f32, ry: f32, sdf: f32) -> (f32, f32, f32) {
    let nx = ((x - cx) / rx).clamp(-1.0, 1.0);
    let ny = ((y - cy) / ry).clamp(-1.0, 1.0);
    // Light direction from upper-left
    let light = (0.62 - 0.34 * ny - 0.18 * nx + 0.16 * (1.0 - (nx * nx + ny * ny).min(1.0))).clamp(0.0, 1.0);
    // Rim darkening near outer silhouette
    let rim_fade = smoothstep(-5.5, 0.0, sdf);
    let mut r = lerp(0.68, 1.0, light);
    let mut g = lerp(0.75, 1.0, light);
    let mut b = lerp(0.84, 1.0, light);
    // Subtle underside cool ambient shadow
    let bot_shade = smoothstep(0.35, 1.0, ny);
    r = lerp(r, 0.56, bot_shade * 0.42);
    g = lerp(g, 0.65, bot_shade * 0.38);
    b = lerp(b, 0.77, bot_shade * 0.32);
    // Crisp dark-slate rim edge
    r = lerp(r, 0.44, rim_fade * 0.48);
    g = lerp(g, 0.51, rim_fade * 0.48);
    b = lerp(b, 0.62, rim_fade * 0.44);
    (r, g, b)
}

#[inline]
fn amber_shade(x: f32, y: f32, cx: f32, cy: f32, r: f32) -> (f32, f32, f32) {
    let dx = (x - (cx - r * 0.28)) / (r * 1.35);
    let dy = (y - (cy - r * 0.32)) / (r * 1.35);
    let d = (dx * dx + dy * dy).sqrt().clamp(0.0, 1.0);
    let hi = (1.0 - d).powf(1.8);
    let cr = lerp(0.84, 1.0, hi);
    let cg = lerp(0.38, 0.90, hi);
    let cb = lerp(0.05, 0.44, hi);
    (cr, cg, cb)
}

fn bake_coolby_sprite(pose: SpritePose) -> ColorImage {
    let mut pixels = vec![Color32::TRANSPARENT; W * H];
    let mint = (0.16_f32, 0.96_f32, 0.62_f32);
    let mint_hi = (0.72_f32, 1.0_f32, 0.88_f32);

    for py in 0..H {
        let y = (py as f32 + 0.5) * (260.0 / H as f32);
        for px in 0..W {
            let x = (px as f32 + 0.5) * (200.0 / W as f32);
            let mut col = Rgba(0.0, 0.0, 0.0, 0.0);

            // 1. Soft floor shadow (y=248)
            let d_shad = sd_ellipse_approx(x, y, 100.0, 248.0, 34.0, 6.5);
            let a_shad = (-((d_shad.max(0.0) / 9.0).powi(2))).exp() * 0.24 * smoothstep(14.0, -4.0, d_shad);
            col = Rgba(0.02, 0.05, 0.10, a_shad).over(col);

            // 2. Pulsing Neon Mint Hover Ring (cx=100, cy=234, rx=22, ry=6.0)
            let d_ring = sd_ellipse_approx(x, y, 100.0, 234.0, 22.0, 6.0).abs();
            let ring_glow = (-((d_ring / 6.5).powi(2))).exp() * 0.45;
            col = col.add_glow(mint.0, mint.1, mint.2, ring_glow);
            let ring_core = cov(d_ring - 1.7);
            if ring_core > 0.0 {
                col = Rgba(mint_hi.0, mint_hi.1, mint_hi.2, ring_core * 0.95).over(col);
            }

            // 3. Soft radial amber halo behind antenna orb (100, 44)
            let d_orb = sd_circle(x, y, 100.0, 44.0, 9.2);
            let orb_glow = (-((d_orb.max(0.0) / 14.0).powi(2))).exp() * 0.34;
            col = col.add_glow(1.0, 0.65, 0.14, orb_glow);

            // 4. Dark metallic antenna mount + stem
            let d_mount = sd_ellipse_approx(x, y, 100.0, 72.0, 12.0, 4.2);
            let a_mount = cov(d_mount);
            if a_mount > 0.0 {
                col = Rgba(0.20, 0.25, 0.34, a_mount).over(col);
            }
            let d_stem = sd_segment(x, y, 100.0, 71.0, 100.0, 50.0) - 2.2;
            let a_stem = cov(d_stem);
            if a_stem > 0.0 {
                col = Rgba(0.32, 0.38, 0.48, a_stem).over(col);
            }
            let a_orb = cov(d_orb);
            if a_orb > 0.0 {
                let (ar, ag, ab) = amber_shade(x, y, 100.0, 44.0, 9.2);
                col = Rgba(ar, ag, ab, a_orb).over(col);
            }

            // 5. Dark shoulder joints behind arms/torso
            for sx in [64.0_f32, 136.0_f32] {
                let d_sh = sd_circle(x, y, sx, 173.0, 8.2);
                let a_sh = cov(d_sh);
                if a_sh > 0.0 {
                    col = Rgba(0.16, 0.20, 0.28, a_sh).over(col);
                }
            }

            // 6. Tapered 3D Ceramic Floating Pod Torso (y=154..216)
            // Taper width smoothly from 34.0 at top to 25.5 at bottom
            let t_y = ((y - 154.0) / 62.0).clamp(0.0, 1.0);
            let half_w = lerp(33.5, 24.5, t_y * t_y);
            let d_torso = sd_rounded_box(x, y, 100.0, 184.5, half_w, 31.0, 22.0);
            let a_torso = cov(d_torso);
            if a_torso > 0.0 {
                let (mut tr, mut tg, mut tb) = ceramic_shade(x, y, 100.0, 184.0, 34.0, 32.0, d_torso);

                // Curved glowing mint LED side seams along lower-left and lower-right torso
                let seam_y = smoothstep(184.0, 194.0, y) * smoothstep(214.0, 206.0, y);
                let seam_dist = (d_torso + 4.8).abs();
                let seam_glow = (-((seam_dist / 3.0).powi(2))).exp() * seam_y * smoothstep(10.0, 18.0, (x - 100.0).abs());
                tr = lerp(tr, mint.0, (seam_glow * 0.85).clamp(0.0, 1.0));
                tg = lerp(tg, mint.1, (seam_glow * 0.95).clamp(0.0, 1.0));
                tb = lerp(tb, mint.2, (seam_glow * 0.85).clamp(0.0, 1.0));

                // Bottom amber thruster plate (86..114, y=211..218)
                let d_thr = sd_rounded_box(x, y, 100.0, 214.5, 13.0, 3.6, 3.0);
                let a_thr = cov(d_thr);
                if a_thr > 0.0 {
                    let (ar, ag, ab) = amber_shade(x, y, 100.0, 214.0, 12.0);
                    tr = lerp(tr, ar, a_thr);
                    tg = lerp(tg, ag, a_thr);
                    tb = lerp(tb, ab, a_thr);
                }

                // Chest Core Ring (dark circular housing + glowing hollow mint 'O' ring!)
                let d_core_outer = sd_circle(x, y, 100.0, 184.0, 12.6);
                let a_core_outer = cov(d_core_outer);
                if a_core_outer > 0.0 {
                    tr = lerp(tr, 0.11, a_core_outer);
                    tg = lerp(tg, 0.16, a_core_outer);
                    tb = lerp(tb, 0.23, a_core_outer);
                }
                let d_o = (sd_circle(x, y, 100.0, 184.0, 7.6)).abs();
                let o_bloom = (-((d_o / 4.2).powi(2))).exp() * 0.55;
                tr = (tr + mint.0 * o_bloom).clamp(0.0, 1.0);
                tg = (tg + mint.1 * o_bloom).clamp(0.0, 1.0);
                tb = (tb + mint.2 * o_bloom).clamp(0.0, 1.0);
                let a_o = cov(d_o - 2.1);
                if a_o > 0.0 {
                    tr = lerp(tr, mint_hi.0, a_o);
                    tg = lerp(tg, mint_hi.1, a_o);
                    tb = lerp(tb, mint_hi.2, a_o);
                }

                col = Rgba(tr, tg, tb, a_torso).over(col);
            }

            // 7. 3D Chibi Teardrop Arms + Glowing Mint LED Wrist Bands
            for (ax, side) in [(57.0_f32, -1.0_f32), (143.0_f32, 1.0_f32)] {
                let arm_shift = (y - 170.0) * 0.08 * side;
                let d_arm = sd_rounded_box(x, y, ax + arm_shift, 185.0, 8.8, 17.5, 8.2);
                let a_arm = cov(d_arm);
                if a_arm > 0.0 {
                    let (mut ar, mut ag, mut ab) = ceramic_shade(x, y, ax, 184.0, 9.5, 18.0, d_arm);
                    // Glowing mint wrist stripe around y=195
                    let d_wrist = (y - 194.5).abs();
                    let w_glow = (-((d_wrist / 2.2).powi(2))).exp() * 0.85;
                    ar = lerp(ar, mint.0, w_glow);
                    ag = lerp(ag, mint.1, w_glow);
                    ab = lerp(ab, mint.2, w_glow);
                    col = Rgba(ar, ag, ab, a_arm).over(col);
                }
            }

            // 8. Dark Neck Collar (100, 154)
            let d_neck = sd_rounded_box(x, y, 100.0, 154.0, 16.0, 5.5, 4.0);
            let a_neck = cov(d_neck);
            if a_neck > 0.0 {
                col = Rgba(0.14, 0.18, 0.25, a_neck).over(col);
            }

            // 9. 3D Glossy Amber Ear Pods tucked on left & right of head
            for ex in [40.5_f32, 159.5_f32] {
                let d_ear = sd_rounded_box(x, y, ex, 113.0, 7.2, 14.2, 6.2);
                let a_ear = cov(d_ear);
                if a_ear > 0.0 {
                    let (er, eg, eb) = amber_shade(x, y, ex, 111.0, 13.0);
                    col = Rgba(er, eg, eb, a_ear).over(col);
                }
            }

            // 10. Wide 3D Ceramic White Squircle Head (44..156, 71..153, r=31)
            let d_head = sd_rounded_box(x, y, 100.0, 112.0, 56.0, 41.0, 31.0);
            let a_head = cov(d_head);
            if a_head > 0.0 {
                let (mut hr, mut hg, mut hb) = ceramic_shade(x, y, 100.0, 112.0, 56.0, 41.0, d_head);
                // Glossy white top-left highlight oval on forehead
                let d_hi = sd_ellipse_approx(x, y, 82.0, 79.0, 18.0, 3.8);
                let hi_a = (-((d_hi.max(0.0) / 4.5).powi(2))).exp() * 0.55;
                hr = lerp(hr, 1.0, hi_a);
                hg = lerp(hg, 1.0, hi_a);
                hb = lerp(hb, 1.0, hi_a);
                col = Rgba(hr, hg, hb, a_head).over(col);
            }

            // 11. Wide Deep Obsidian Glass Visor (54..146, 82..142, r=21)
            let d_visor = sd_rounded_box(x, y, 100.0, 112.5, 45.5, 29.0, 21.0);
            let a_visor = cov(d_visor);
            if a_visor > 0.0 {
                let vt = ((y - 83.5) / 58.0).clamp(0.0, 1.0);
                let mut vr = lerp(0.10, 0.025, vt);
                let mut vg = lerp(0.15, 0.045, vt);
                let mut vb = lerp(0.23, 0.085, vt);

                // Subtle diagonal glass reflection band across upper-left visor
                let diag = (x - 74.0) * 0.72 + (y - 88.0) * 0.68;
                let sheen = smoothstep(26.0, -4.0, diag) * smoothstep(-28.0, -6.0, diag) * 0.09;
                vr += sheen;
                vg += sheen * 1.1;
                vb += sheen * 1.3;

                // Subtle silver inner rim of glass visor
                let vrim = smoothstep(-2.4, -0.3, d_visor) * 0.32;
                vr = lerp(vr, 0.55, vrim);
                vg = lerp(vg, 0.66, vrim);
                vb = lerp(vb, 0.78, vrim);

                // Top-center glowing mint visor status pill (89..111, y=88.5)
                let d_bar = sd_rounded_box(x, y, 100.0, 88.5, 10.5, 1.5, 1.4);
                let bar_glow = (-((d_bar.max(0.0) / 3.8).powi(2))).exp() * 0.45;
                vr = (vr + mint.0 * bar_glow).clamp(0.0, 1.0);
                vg = (vg + mint.1 * bar_glow).clamp(0.0, 1.0);
                vb = (vb + mint.2 * bar_glow).clamp(0.0, 1.0);
                let a_bar = cov(d_bar);
                vr = lerp(vr, mint_hi.0, a_bar);
                vg = lerp(vg, mint_hi.1, a_bar);
                vb = lerp(vb, mint_hi.2, a_bar);

                // 12. Expressive Luminous Mint Eyes with Soft Radial Emerald Bloom!
                let eye_dim = if pose == SpritePose::CoolHover { 0.42 } else { 1.0 };
                for ecx in [79.5_f32, 120.5_f32] {
                    let ecy = 114.5_f32;
                    match pose {
                        SpritePose::Blink => {
                            let d_e = sd_rounded_box(x, y, ecx, ecy + 2.0, 9.0, 1.8, 1.6);
                            let g = (-((d_e.max(0.0) / 6.0).powi(2))).exp() * 0.50;
                            vr = (vr + mint.0 * g).clamp(0.0, 1.0);
                            vg = (vg + mint.1 * g).clamp(0.0, 1.0);
                            vb = (vb + mint.2 * g).clamp(0.0, 1.0);
                            let a = cov(d_e);
                            vr = lerp(vr, mint_hi.0, a);
                            vg = lerp(vg, mint_hi.1, a);
                            vb = lerp(vb, mint_hi.2, a);
                        }
                        SpritePose::Happy => {
                            // Thick smooth upward smile-arc (`^`) matching coolby_preview.png!
                            let r_arc = 10.0;
                            let acy = ecy + 4.5;
                            let d_circ = (sd_circle(x, y, ecx, acy, r_arc)).abs();
                            let d_arc = if y <= acy + 1.0 {
                                d_circ
                            } else {
                                let lx = (x - (ecx - r_arc)).hypot(y - acy);
                                let rx = (x - (ecx + r_arc)).hypot(y - acy);
                                lx.min(rx)
                            };
                            let g = (-((d_arc / 6.5).powi(2))).exp() * 0.58;
                            vr = (vr + mint.0 * g).clamp(0.0, 1.0);
                            vg = (vg + mint.1 * g).clamp(0.0, 1.0);
                            vb = (vb + mint.2 * g).clamp(0.0, 1.0);
                            let a = cov(d_arc - 2.3);
                            vr = lerp(vr, mint_hi.0, a);
                            vg = lerp(vg, mint_hi.1, a);
                            vb = lerp(vb, mint_hi.2, a);
                        }
                        SpritePose::Alert => {
                            // Radiant 4-point mint star sparkles (EXCITED in coolby_preview.png!)
                            let dx = (x - ecx).abs();
                            let dy = (y - ecy).abs();
                            let d_star = (dx.powf(0.55) + dy.powf(0.55)).powf(1.0 / 0.55) - 13.5;
                            let g = (-((d_star.max(0.0) / 8.0).powi(2))).exp() * 0.65;
                            vr = (vr + mint.0 * g).clamp(0.0, 1.0);
                            vg = (vg + mint.1 * g).clamp(0.0, 1.0);
                            vb = (vb + mint.2 * g).clamp(0.0, 1.0);
                            let a = cov(d_star * 0.7);
                            vr = lerp(vr, mint_hi.0, a);
                            vg = lerp(vg, mint_hi.1, a);
                            vb = lerp(vb, mint_hi.2, a);
                        }
                        SpritePose::Normal | SpritePose::CoolHover => {
                            // Signature luminous mint capsule eyes + soft radial emerald bloom!
                            let d_e = sd_rounded_box(x, y, ecx, ecy, 8.4, 12.2, 8.0);
                            let g = (-((d_e.max(0.0) / 10.5).powi(2))).exp() * 0.56 * eye_dim;
                            vr = (vr + mint.0 * g).clamp(0.0, 1.0);
                            vg = (vg + mint.1 * g).clamp(0.0, 1.0);
                            vb = (vb + mint.2 * g).clamp(0.0, 1.0);
                            let a = cov(d_e) * eye_dim;
                            if a > 0.0 {
                                // Subtle luminous bright center gradient inside each capsule eye
                                let inner = (-(((x - ecx) / 7.0).powi(2) + ((y - (ecy - 3.0)) / 9.0).powi(2))).exp();
                                let er = lerp(mint.0, mint_hi.0, inner * 0.8);
                                let eg = lerp(mint.1, mint_hi.1, inner * 0.8);
                                let eb = lerp(mint.2, mint_hi.2, inner * 0.8);
                                vr = lerp(vr, er, a);
                                vg = lerp(vg, eg, a);
                                vb = lerp(vb, eb, a);
                            }
                        }
                    }
                }

                // 13. Cool Hover Sunglasses (sleek black lenses + crisp white-silver frames!)
                if pose == SpritePose::CoolHover {
                    for lcx in [79.0_f32, 121.0_f32] {
                        let d_lens = sd_rounded_box(x, y, lcx, 113.0, 16.5, 11.2, 5.2);
                        let a_lens = cov(d_lens);
                        if a_lens > 0.0 {
                            vr = lerp(vr, 0.04, a_lens * 0.72);
                            vg = lerp(vg, 0.07, a_lens * 0.72);
                            vb = lerp(vb, 0.11, a_lens * 0.72);
                            // Crisp diagonal lens gloss
                            let ldiag = ((x - (lcx - 4.0)) - (y - 113.0) * 0.7).abs();
                            let lshine = smoothstep(3.5, 0.0, ldiag) * 0.22 * a_lens;
                            vr = (vr + lshine).clamp(0.0, 1.0);
                            vg = (vg + lshine).clamp(0.0, 1.0);
                            vb = (vb + lshine).clamp(0.0, 1.0);
                        }
                        let a_frame = cov((d_lens).abs() - 1.15);
                        if a_frame > 0.0 {
                            vr = lerp(vr, 0.90, a_frame);
                            vg = lerp(vg, 0.94, a_frame);
                            vb = lerp(vb, 0.98, a_frame);
                        }
                    }
                    // Center bridge
                    let d_br = sd_segment(x, y, 95.5, 111.0, 104.5, 111.0) - 1.3;
                    let a_br = cov(d_br);
                    if a_br > 0.0 {
                        vr = lerp(vr, 0.90, a_br);
                        vg = lerp(vg, 0.94, a_br);
                        vb = lerp(vb, 0.98, a_br);
                    }
                }

                col = Rgba(vr, vg, vb, a_visor).over(col);
            }

            pixels[py * W + px] = Color32::from_rgba_unmultiplied(
                (col.0 * 255.0).round().clamp(0.0, 255.0) as u8,
                (col.1 * 255.0).round().clamp(0.0, 255.0) as u8,
                (col.2 * 255.0).round().clamp(0.0, 255.0) as u8,
                (col.3 * 255.0).round().clamp(0.0, 255.0) as u8,
            );
        }
    }

    ColorImage {
        size: [W, H],
        pixels,
    }
}
