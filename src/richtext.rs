use eframe::egui::{self, Color32, CornerRadius, FontId, Frame, Key, Margin, RichText, Sense, Stroke, TextEdit, Vec2};

use crate::emoji::{self, EmojiCache, TextSpanStyle};
use crate::media::{self, MediaCache};
use crate::model;
use crate::theme::Palette;

/// Heuristic to detect whether a note body is a full HTML document (rather than Markdown
/// with occasional inline `<u>`/`<mark>` tags).
pub fn looks_like_html(body: &str) -> bool {
    let lower = body.to_ascii_lowercase();
    let markers = [
        "<html", "<body", "<div", "<p>", "<p ", "<h1", "<h2", "<h3", "<ul", "<ol", "<li",
        "<table", "<tr", "<td", "<strong", "<b>", "<em", "<i>", "<br", "<blockquote", "<pre",
        "<a ", "<span", "<input", "<img",
    ];
    markers.iter().any(|m| lower.contains(m))
}

#[derive(Debug, Clone)]
pub struct ChecklistRow {
    pub line_idx: usize,
    pub checked: bool,
    pub text: String,
}

/// Extracts all Markdown/Unicode checklist lines from a note body.
pub fn extract_checklists(body: &str) -> Vec<ChecklistRow> {
    let mut rows = Vec::new();
    for (idx, line) in body.lines().enumerate() {
        if let Some((checked, text)) = parse_checklist_line(line) {
            rows.push(ChecklistRow {
                line_idx: idx,
                checked,
                text: text.to_string(),
            });
        }
    }
    rows
}

pub fn parse_checklist_line(line: &str) -> Option<(bool, &str)> {
    let t = line.trim_start();
    if let Some(rest) = t
        .strip_prefix("- [ ] ")
        .or_else(|| t.strip_prefix("* [ ] "))
        .or_else(|| t.strip_prefix("☐ "))
    {
        return Some((false, rest));
    }
    if let Some(rest) = t
        .strip_prefix("- [x] ")
        .or_else(|| t.strip_prefix("- [X] "))
        .or_else(|| t.strip_prefix("* [x] "))
        .or_else(|| t.strip_prefix("* [X] "))
        .or_else(|| t.strip_prefix("☑ "))
    {
        return Some((true, rest));
    }
    None
}

pub fn toggle_checklist_line(body: &mut String, line_idx: usize) -> bool {
    let mut lines: Vec<String> = body.lines().map(|l| l.to_string()).collect();
    let Some(line) = lines.get_mut(line_idx) else {
        return false;
    };
    let indent_len = line.len() - line.trim_start().len();
    let indent = line[..indent_len].to_string();
    if let Some((checked, rest)) = parse_checklist_line(line) {
        let rest_owned = rest.to_string();
        if checked {
            *line = format!("{indent}- [ ] {rest_owned}");
        } else {
            *line = format!("{indent}- [x] {rest_owned}");
        }
        *body = lines.join("\n");
        return true;
    }
    false
}

pub fn remove_checklist_line(body: &mut String, line_idx: usize) -> bool {
    let mut lines: Vec<String> = body.lines().map(|l| l.to_string()).collect();
    if line_idx < lines.len() {
        lines.remove(line_idx);
        *body = lines.join("\n");
        return true;
    }
    false
}

pub fn remove_all_checklists(body: &mut String) -> bool {
    let orig_len = body.lines().count();
    let kept: Vec<&str> = body
        .lines()
        .filter(|l| parse_checklist_line(l).is_none())
        .collect();
    if kept.len() != orig_len {
        *body = kept.join("\n").trim_end().to_string();
        return true;
    }
    false
}

pub fn append_checklist_item(body: &mut String, item_text: &str) {
    let clean = item_text.trim();
    if clean.is_empty() {
        return;
    }
    if !body.is_empty() && !body.ends_with('\n') {
        body.push('\n');
    }
    body.push_str("- [ ] ");
    body.push_str(clean);
}

/// Renders a sleek interactive checklist card (used inside Edit mode so users can click
/// checkboxes to immediately cross them out, add new items, or close/remove the checklist).
/// Returns `(body_changed, close_card)`.
pub fn render_inline_checklist_card(
    ui: &mut egui::Ui,
    pal: &Palette,
    emoji_cache: &mut EmojiCache,
    body: &mut String,
    new_item_buf: &mut String,
    focus_new_item: &mut bool,
) -> (bool, bool) {
    let items = extract_checklists(body);
    let total = items.len();
    let done = items.iter().filter(|i| i.checked).count();
    let mut changed = false;
    let mut close_card = false;
    let mut clear_all = false;
    let mut toggle_idx: Option<usize> = None;
    let mut delete_idx: Option<usize> = None;

    Frame::new()
        .fill(pal.bg_card)
        .stroke(Stroke::new(1.0_f32, pal.border))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::symmetric(16, 14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                // Crisp vector checkbox header icon
                let (hdr_ic, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                let hp = ui.painter();
                hp.rect_stroke(
                    hdr_ic.shrink(1.0),
                    CornerRadius::same(4),
                    Stroke::new(1.4_f32, pal.text_secondary),
                    egui::StrokeKind::Inside,
                );
                hp.line_segment(
                    [
                        egui::Pos2::new(hdr_ic.left() + 4.0, hdr_ic.center().y),
                        egui::Pos2::new(hdr_ic.left() + 7.0, hdr_ic.bottom() - 4.0),
                    ],
                    Stroke::new(1.5_f32, pal.text_secondary),
                );
                hp.line_segment(
                    [
                        egui::Pos2::new(hdr_ic.left() + 7.0, hdr_ic.bottom() - 4.0),
                        egui::Pos2::new(hdr_ic.right() - 3.5, hdr_ic.top() + 4.0),
                    ],
                    Stroke::new(1.5_f32, pal.text_secondary),
                );
                ui.add_space(2.0);
                ui.label(
                    RichText::new("Daftar Ceklis Interaktif")
                        .size(13.5)
                        .strong()
                        .color(pal.text_primary),
                );

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if total == 0 {
                        let close_btn = egui::Button::new(
                            RichText::new("×")
                                .size(14.0)
                                .color(pal.text_muted),
                        )
                        .frame(false);
                        if ui
                            .add(close_btn)
                            .on_hover_text("Tutup kotak ceklis")
                            .clicked()
                        {
                            close_card = true;
                        }
                    } else {
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("Hapus")
                                        .size(11.0)
                                        .color(pal.text_muted),
                                )
                                .frame(false),
                            )
                            .on_hover_text("Hapus semua item ceklis dari halaman ini")
                            .clicked()
                        {
                            clear_all = true;
                            close_card = true;
                        }

                        // Sleek horizontal purple progress bar (matching modern reference!)
                        let (bar_rect, _) =
                            ui.allocate_exact_size(Vec2::new(84.0, 6.0), Sense::hover());
                        ui.painter()
                            .rect_filled(bar_rect, CornerRadius::same(3), pal.border);
                        let ratio = (done as f32 / total as f32).clamp(0.0, 1.0);
                        if ratio > 0.0 {
                            let fill_w = (bar_rect.width() * ratio).max(6.0);
                            let fill_r = egui::Rect::from_min_size(
                                bar_rect.min,
                                Vec2::new(fill_w, bar_rect.height()),
                            );
                            let bar_col = if done == total {
                                pal.emerald
                            } else {
                                pal.accent
                            };
                            ui.painter()
                                .rect_filled(fill_r, CornerRadius::same(3), bar_col);
                        }
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(format!("{done} / {total} selesai"))
                                .size(11.5)
                                .color(pal.text_muted),
                        );
                    }
                });
            });

            if !items.is_empty() {
                ui.add_space(8.0);
                for row in &items {
                    ui.horizontal(|ui| {
                        let clicked = draw_interactive_checkbox_row(
                            ui,
                            pal,
                            emoji_cache,
                            row.checked,
                            &row.text,
                            13.8,
                        );
                        if clicked {
                            toggle_idx = Some(row.line_idx);
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("×").size(14.0).color(pal.text_muted),
                                    )
                                    .frame(false),
                                )
                                .on_hover_text("Hapus item ceklis")
                                .clicked()
                            {
                                delete_idx = Some(row.line_idx);
                            }
                        });
                    });
                    ui.add_space(2.0);
                }
            }

            ui.add_space(10.0);
            ui.horizontal(|ui| {
                let input_w = (ui.available_width() - 96.0).max(160.0);
                let mut enter = false;
                Frame::new()
                    .fill(pal.bg_input)
                    .stroke(Stroke::new(1.0_f32, pal.border))
                    .corner_radius(CornerRadius::same(9))
                    .inner_margin(Margin::symmetric(12, 8))
                    .show(ui, |ui| {
                        let te = ui.add(
                            TextEdit::singleline(new_item_buf)
                                .hint_text(
                                    RichText::new("Tambah item ceklis baru lalu tekan Enter...")
                                        .size(12.5)
                                        .color(pal.text_muted),
                                )
                                .frame(false)
                                .desired_width((input_w - 24.0).max(120.0)),
                        );
                        if *focus_new_item {
                            te.request_focus();
                            *focus_new_item = false;
                        }
                        enter = te.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    });

                let add_btn = egui::Button::new(
                    RichText::new("+ Tambah")
                        .size(12.5)
                        .strong()
                        .color(Color32::WHITE),
                )
                .fill(pal.accent)
                .stroke(Stroke::NONE)
                .corner_radius(CornerRadius::same(9))
                .min_size(Vec2::new(86.0, 34.0));
                if (ui.add(add_btn).clicked() || enter) && !new_item_buf.trim().is_empty() {
                    append_checklist_item(body, new_item_buf);
                    new_item_buf.clear();
                    *focus_new_item = true;
                    changed = true;
                }
            });
        });

    if clear_all {
        if remove_all_checklists(body) {
            changed = true;
        }
    } else if let Some(idx) = toggle_idx {
        if toggle_checklist_line(body, idx) {
            changed = true;
        }
    } else if let Some(idx) = delete_idx {
        if remove_checklist_line(body, idx) {
            changed = true;
            if extract_checklists(body).is_empty() {
                close_card = true;
            }
        }
    }
    (changed, close_card)
}

/// Draws a single clickable checkbox + emoji-capable strikethrough label row.
/// Clicking either the box OR the text toggles checked immediately!
fn draw_interactive_checkbox_row(
    ui: &mut egui::Ui,
    pal: &Palette,
    emoji_cache: &mut EmojiCache,
    checked: bool,
    text: &str,
    font_size: f32,
) -> bool {
    let mut toggled = false;
    let (box_rect, box_resp) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::click());
    if box_resp.clicked() {
        toggled = true;
    }

    let bg = if checked {
        pal.accent
    } else if box_resp.hovered() {
        pal.accent_soft
    } else {
        Color32::TRANSPARENT
    };
    let stroke = if checked {
        Stroke::new(1.2_f32, pal.accent)
    } else if box_resp.hovered() {
        Stroke::new(1.4_f32, pal.accent)
    } else {
        Stroke::new(1.3_f32, pal.border_strong)
    };
    ui.painter()
        .rect_filled(box_rect, CornerRadius::same(5), bg);
    ui.painter().rect_stroke(
        box_rect,
        CornerRadius::same(5),
        stroke,
        egui::StrokeKind::Inside,
    );
    if checked {
        // Crisp white vector checkmark
        let p1 = egui::Pos2::new(box_rect.left() + 4.0, box_rect.center().y + 0.5);
        let p2 = egui::Pos2::new(box_rect.left() + 7.5, box_rect.bottom() - 4.5);
        let p3 = egui::Pos2::new(box_rect.right() - 4.0, box_rect.top() + 4.5);
        ui.painter()
            .line_segment([p1, p2], Stroke::new(2.0_f32, Color32::WHITE));
        ui.painter()
            .line_segment([p2, p3], Stroke::new(2.0_f32, Color32::WHITE));
    }

    let text_color = if checked {
        pal.text_muted
    } else {
        pal.text_primary
    };
    let mut style = TextSpanStyle::normal(font_size, text_color);
    style.strikethrough = checked;

    let label_resp = ui
        .horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            render_markdown_inline(ui, pal, emoji_cache, text, style);
        })
        .response
        .interact(Sense::click());
    if label_resp.clicked() {
        toggled = true;
    }

    toggled
}

/// Renders either rich HTML or rich Markdown + full-color emojis + embedded local images + interactive checklists.
/// Returns `true` if the user toggled a checkbox or added a checklist item.
pub fn render_rich_document(
    ui: &mut egui::Ui,
    pal: &Palette,
    emoji_cache: &mut EmojiCache,
    media_cache: &mut MediaCache,
    body: &mut String,
    is_html: bool,
    new_item_buf: &mut String,
) -> bool {
    if body.trim().is_empty() {
        ui.label(
            RichText::new("Belum ada isi catatan. Beralih ke Edit untuk mulai menulis.")
                .italics()
                .color(pal.text_muted),
        );
        return false;
    }

    if is_html || looks_like_html(body) {
        render_html_document(ui, pal, emoji_cache, media_cache, body)
    } else {
        render_markdown_document(ui, pal, emoji_cache, media_cache, body, new_item_buf)
    }
}

// ============================================================================
// RICH MARKDOWN + INTERACTIVE CHECKLIST + FULL-COLOR EMOJI + IMAGE RENDERER
// ============================================================================

fn render_markdown_document(
    ui: &mut egui::Ui,
    pal: &Palette,
    emoji_cache: &mut EmojiCache,
    media_cache: &mut MediaCache,
    body: &mut String,
    new_item_buf: &mut String,
) -> bool {
    let mut changed = false;
    let mut toggle_idx: Option<usize> = None;
    let lines: Vec<String> = body.lines().map(|l| l.to_string()).collect();

    let mut in_code_block = false;
    let mut code_buf = String::new();
    let mut has_checklist = false;
    let mut table_rows: Vec<Vec<(bool, String)>> = Vec::new();

    let flush_md_table = |ui: &mut egui::Ui,
                          pal: &Palette,
                          emoji_cache: &mut EmojiCache,
                          rows: &mut Vec<Vec<(bool, String)>>| {
        if rows.is_empty() {
            return;
        }
        let taken = std::mem::take(rows);
        ui.add_space(6.0);
        Frame::new()
            .fill(pal.bg_card)
            .stroke(Stroke::new(1.0_f32, pal.border_strong))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::same(8))
            .show(ui, |ui| {
                egui::Grid::new(ui.make_persistent_id(("md_tbl", taken.len())))
                    .striped(true)
                    .spacing(Vec2::new(14.0, 7.0))
                    .show(ui, |ui| {
                        for row in &taken {
                            for (is_header, cell) in row {
                                let mut st = TextSpanStyle::normal(
                                    13.5,
                                    if *is_header {
                                        pal.accent
                                    } else {
                                        pal.text_primary
                                    },
                                );
                                st.bold = *is_header;
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing.x = 2.0;
                                    render_markdown_inline(ui, pal, emoji_cache, cell, st);
                                });
                            }
                            ui.end_row();
                        }
                    });
            });
        ui.add_space(6.0);
    };

    for (idx, line) in lines.iter().enumerate() {
        let trimmed = line.trim_start();
        // Markdown pipe table detection (`| a | b |`)
        if !in_code_block && trimmed.starts_with('|') && trimmed.ends_with('|') && trimmed.len() >= 3
        {
            let inner = &trimmed[1..trimmed.len() - 1];
            let is_sep = inner
                .split('|')
                .all(|c| c.trim().chars().all(|ch| ch == '-' || ch == ':' || ch == ' '));
            if !is_sep {
                let is_header = table_rows.is_empty();
                let cells: Vec<(bool, String)> = inner
                    .split('|')
                    .map(|c| (is_header, c.trim().to_string()))
                    .collect();
                table_rows.push(cells);
            }
            continue;
        } else if !table_rows.is_empty() {
            flush_md_table(ui, pal, emoji_cache, &mut table_rows);
        }

        if trimmed.starts_with("```") {
            if in_code_block {
                render_code_block(ui, pal, &code_buf);
                code_buf.clear();
                in_code_block = false;
            } else {
                in_code_block = true;
            }
            continue;
        }
        if in_code_block {
            if !code_buf.is_empty() {
                code_buf.push('\n');
            }
            code_buf.push_str(line);
            continue;
        }

        if let Some(rest) = trimmed.strip_prefix("### ") {
            ui.add_space(6.0);
            let mut st = TextSpanStyle::normal(15.5, pal.text_primary);
            st.bold = true;
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                render_markdown_inline(ui, pal, emoji_cache, rest, st);
            });
            ui.add_space(2.0);
        } else if let Some(rest) = trimmed.strip_prefix("## ") {
            ui.add_space(8.0);
            let mut st = TextSpanStyle::normal(17.5, pal.accent);
            st.bold = true;
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                render_markdown_inline(ui, pal, emoji_cache, rest, st);
            });
            ui.add_space(3.0);
        } else if let Some(rest) = trimmed.strip_prefix("# ") {
            ui.add_space(8.0);
            let mut st = TextSpanStyle::normal(21.5, pal.text_primary);
            st.bold = true;
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                render_markdown_inline(ui, pal, emoji_cache, rest, st);
            });
            ui.add_space(4.0);
        } else if let Some((alt, src)) = media::parse_markdown_image_line(trimmed) {
            media::render_embedded_image(ui, pal, media_cache, &alt, &src);
        } else if trimmed == "---" || trimmed == "***" {
            ui.add(egui::Separator::default().spacing(14.0));
        } else if let Some(rest) = trimmed.strip_prefix("> ") {
            render_blockquote(ui, pal, emoji_cache, rest);
        } else if let Some((checked, rest)) = parse_checklist_line(line) {
            has_checklist = true;
            ui.horizontal(|ui| {
                if draw_interactive_checkbox_row(ui, pal, emoji_cache, checked, rest, 14.5) {
                    toggle_idx = Some(idx);
                }
            });
            ui.add_space(2.0);
        } else if let Some(rest) = trimmed
            .strip_prefix("• ")
            .or_else(|| trimmed.strip_prefix("- "))
            .or_else(|| trimmed.strip_prefix("* "))
        {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                ui.add_space(6.0);
                ui.label(RichText::new("•  ").size(14.5).color(pal.accent));
                render_markdown_inline(
                    ui,
                    pal,
                    emoji_cache,
                    rest,
                    TextSpanStyle::normal(14.5, pal.text_primary),
                );
            });
            ui.add_space(2.0);
        } else if let Some((num_lbl, rest)) = parse_numbered_list_line(trimmed) {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                ui.add_space(6.0);
                ui.label(
                    RichText::new(format!("{num_lbl}  "))
                        .font(egui::FontId::new(
                            14.5,
                            egui::FontFamily::Name("Bold".into()),
                        ))
                        .color(pal.accent),
                );
                render_markdown_inline(
                    ui,
                    pal,
                    emoji_cache,
                    rest,
                    TextSpanStyle::normal(14.5, pal.text_primary),
                );
            });
            ui.add_space(2.0);
        } else if trimmed.is_empty() {
            ui.add_space(7.0);
        } else {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                render_markdown_inline(
                    ui,
                    pal,
                    emoji_cache,
                    line,
                    TextSpanStyle::normal(14.5, pal.text_primary),
                );
            });
            ui.add_space(2.0);
        }
    }

    if !table_rows.is_empty() {
        flush_md_table(ui, pal, emoji_cache, &mut table_rows);
    }
    if in_code_block && !code_buf.is_empty() {
        render_code_block(ui, pal, &code_buf);
    }

    if let Some(idx) = toggle_idx {
        if toggle_checklist_line(body, idx) {
            changed = true;
        }
    }

    // Quick inline add-checklist bar right in Preview/Rich view if the note uses checklists
    if has_checklist {
        ui.add_space(12.0);
        Frame::new()
            .fill(pal.bg_input)
            .stroke(Stroke::new(1.0_f32, pal.border))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::symmetric(10, 6))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let te = ui.add(
                        TextEdit::singleline(new_item_buf)
                            .hint_text(
                                RichText::new("+ Tambah item ceklis baru...")
                                    .color(pal.text_muted),
                            )
                            .frame(false)
                            .desired_width((ui.available_width() - 90.0).max(160.0)),
                    );
                    let enter = te.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    if (ui
                        .add(
                            egui::Button::new(
                                RichText::new("+ Tambah")
                                    .size(12.0)
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(pal.accent)
                            .corner_radius(CornerRadius::same(6)),
                        )
                        .clicked()
                        || enter)
                        && !new_item_buf.trim().is_empty()
                    {
                        append_checklist_item(body, new_item_buf);
                        new_item_buf.clear();
                        changed = true;
                    }
                });
            });
    }

    changed
}

fn parse_numbered_list_line(trimmed: &str) -> Option<(&str, &str)> {
    let digits = trimmed.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digits > 0 && digits <= 4 {
        let after = &trimmed[digits..];
        if let Some(rest) = after.strip_prefix(". ") {
            return Some((&trimmed[..digits + 1], rest));
        }
    }
    None
}

fn render_markdown_inline(
    ui: &mut egui::Ui,
    pal: &Palette,
    emoji_cache: &mut EmojiCache,
    text: &str,
    base: TextSpanStyle,
) {
    let mut rest = text;
    while !rest.is_empty() {
        // Find earliest inline marker: **, ~~, `, <u>, <mark>, [link](url), or *
        let next_bold = rest.find("**");
        let next_strike = rest.find("~~");
        let next_code = rest.find('`');
        let next_italic = find_single_asterisk(rest);
        let next_u = rest.find("<u>");
        let next_mark = rest.find("<mark>");
        let next_link = find_md_link(rest);

        let earliest = [
            next_bold.map(|p| (p, 0)),
            next_strike.map(|p| (p, 1)),
            next_code.map(|p| (p, 2)),
            next_italic.map(|p| (p, 3)),
            next_u.map(|p| (p, 4)),
            next_mark.map(|p| (p, 5)),
            next_link.map(|p| (p, 6)),
        ]
        .into_iter()
        .flatten()
        .min_by_key(|&(p, _)| p);

        let Some((pos, kind)) = earliest else {
            emoji::render_inline_span(ui, emoji_cache, rest, base);
            break;
        };

        if pos > 0 {
            emoji::render_inline_span(ui, emoji_cache, &rest[..pos], base);
            rest = &rest[pos..];
        }

        match kind {
            0 => {
                if let Some(end) = rest[2..].find("**") {
                    let mut st = base;
                    st.bold = true;
                    emoji::render_inline_span(ui, emoji_cache, &rest[2..2 + end], st);
                    rest = &rest[2 + end + 2..];
                } else {
                    emoji::render_inline_span(ui, emoji_cache, "**", base);
                    rest = &rest[2..];
                }
            }
            1 => {
                if let Some(end) = rest[2..].find("~~") {
                    let mut st = base;
                    st.strikethrough = true;
                    st.color = pal.text_muted;
                    emoji::render_inline_span(ui, emoji_cache, &rest[2..2 + end], st);
                    rest = &rest[2 + end + 2..];
                } else {
                    emoji::render_inline_span(ui, emoji_cache, "~~", base);
                    rest = &rest[2..];
                }
            }
            2 => {
                if let Some(end) = rest[1..].find('`') {
                    let mut st = base;
                    st.monospace = true;
                    st.color = pal.accent;
                    st.highlight_bg = Some(pal.bg_input);
                    emoji::render_inline_span(ui, emoji_cache, &rest[1..1 + end], st);
                    rest = &rest[1 + end + 1..];
                } else {
                    emoji::render_inline_span(ui, emoji_cache, "`", base);
                    rest = &rest[1..];
                }
            }
            4 => {
                if let Some(end) = rest[3..].find("</u>") {
                    let mut st = base;
                    st.underline = true;
                    emoji::render_inline_span(ui, emoji_cache, &rest[3..3 + end], st);
                    rest = &rest[3 + end + 4..];
                } else {
                    emoji::render_inline_span(ui, emoji_cache, "<u>", base);
                    rest = &rest[3..];
                }
            }
            5 => {
                if let Some(end) = rest[6..].find("</mark>") {
                    let mut st = base;
                    st.highlight_bg = Some(pal.accent_soft);
                    st.bold = true;
                    emoji::render_inline_span(ui, emoji_cache, &rest[6..6 + end], st);
                    rest = &rest[6 + end + 7..];
                } else {
                    emoji::render_inline_span(ui, emoji_cache, "<mark>", base);
                    rest = &rest[6..];
                }
            }
            6 => {
                if let Some(mid) = rest[1..].find("](") {
                    let label = &rest[1..1 + mid];
                    let after = &rest[1 + mid + 2..];
                    if let Some(end) = after.find(')') {
                        let mut st = base;
                        st.color = pal.accent;
                        st.underline = true;
                        emoji::render_inline_span(ui, emoji_cache, label, st);
                        rest = &after[end + 1..];
                        continue;
                    }
                }
                emoji::render_inline_span(ui, emoji_cache, "[", base);
                rest = &rest[1..];
            }
            _ => {
                if let Some(end) = rest[1..].find('*') {
                    if end > 0 {
                        let mut st = base;
                        st.italic = true;
                        emoji::render_inline_span(ui, emoji_cache, &rest[1..1 + end], st);
                        rest = &rest[1 + end + 1..];
                    } else {
                        emoji::render_inline_span(ui, emoji_cache, "*", base);
                        rest = &rest[1..];
                    }
                } else {
                    emoji::render_inline_span(ui, emoji_cache, "*", base);
                    rest = &rest[1..];
                }
            }
        }
    }
}

fn find_md_link(s: &str) -> Option<usize> {
    let mut from = 0;
    while let Some(rel) = s[from..].find('[') {
        let pos = from + rel;
        if let Some(mid) = s[pos + 1..].find("](") {
            let after = &s[pos + 1 + mid + 2..];
            if after.contains(')') {
                return Some(pos);
            }
        }
        from = pos + 1;
    }
    None
}

fn find_single_asterisk(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'*' {
            if i + 1 < bytes.len() && bytes[i + 1] == b'*' {
                i += 2;
                continue;
            }
            return Some(i);
        }
        i += 1;
    }
    None
}

fn render_code_block(ui: &mut egui::Ui, pal: &Palette, code: &str) {
    ui.add_space(4.0);
    Frame::new()
        .fill(pal.bg_input)
        .stroke(Stroke::new(1.0_f32, pal.border))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(14, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new(code)
                    .font(FontId::monospace(13.0))
                    .color(pal.text_primary),
            );
        });
    ui.add_space(6.0);
}

fn render_blockquote(
    ui: &mut egui::Ui,
    pal: &Palette,
    emoji_cache: &mut EmojiCache,
    text: &str,
) {
    ui.add_space(4.0);
    Frame::new()
        .fill(pal.bg_card)
        .stroke(Stroke::new(1.0_f32, pal.accent.linear_multiply(0.5)))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(14, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let mut st = TextSpanStyle::normal(14.0, pal.text_secondary);
            st.italic = true;
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                render_markdown_inline(ui, pal, emoji_cache, text, st);
            });
        });
    ui.add_space(4.0);
}

// ============================================================================
// SAFE OFFLINE RICH HTML RENDERER (headings, bold, italic, underline, strike,
// links, code, blockquotes, lists, tables, checkboxes, full-color emojis!)
// ============================================================================

#[derive(Clone)]
struct HtmlRun {
    text: String,
    bold: bool,
    italic: bool,
    underline: bool,
    strike: bool,
    code: bool,
    highlight: bool,
    link: Option<String>,
}

enum HtmlBlock {
    Heading { level: u8, runs: Vec<HtmlRun> },
    Paragraph { runs: Vec<HtmlRun> },
    ListItem { ordered_idx: Option<usize>, runs: Vec<HtmlRun> },
    Checkbox { cb_index: usize, checked: bool, runs: Vec<HtmlRun> },
    Blockquote { runs: Vec<HtmlRun> },
    CodeBlock { code: String },
    Table { rows: Vec<Vec<(bool, String)>> },
    Image { alt: String, src: String },
    Rule,
}

fn render_html_document(
    ui: &mut egui::Ui,
    pal: &Palette,
    emoji_cache: &mut EmojiCache,
    media_cache: &mut MediaCache,
    body: &mut String,
) -> bool {
    let blocks = parse_html_blocks(body);
    let mut toggle_cb: Option<usize> = None;

    for block in blocks {
        match block {
            HtmlBlock::Heading { level, runs } => {
                let sz = match level {
                    1 => 22.0,
                    2 => 18.0,
                    3 => 16.0,
                    _ => 14.5,
                };
                let col = if level == 2 {
                    pal.accent
                } else {
                    pal.text_primary
                };
                ui.add_space(8.0);
                render_html_runs(ui, pal, emoji_cache, &runs, sz, col, true);
                ui.add_space(4.0);
            }
            HtmlBlock::Paragraph { runs } => {
                render_html_runs(ui, pal, emoji_cache, &runs, 14.5, pal.text_primary, false);
                ui.add_space(6.0);
            }
            HtmlBlock::ListItem { ordered_idx, runs } => {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    ui.add_space(8.0);
                    let bullet = match ordered_idx {
                        Some(n) => format!("{n}. "),
                        None => "•  ".to_string(),
                    };
                    ui.label(RichText::new(bullet).size(14.5).color(pal.accent));
                    render_html_runs_inline(ui, pal, emoji_cache, &runs, 14.5, pal.text_primary, false);
                });
                ui.add_space(3.0);
            }
            HtmlBlock::Checkbox {
                cb_index,
                checked,
                runs,
            } => {
                let label_text: String = runs.iter().map(|r| r.text.as_str()).collect();
                ui.horizontal(|ui| {
                    if draw_interactive_checkbox_row(
                        ui,
                        pal,
                        emoji_cache,
                        checked,
                        label_text.trim(),
                        14.5,
                    ) {
                        toggle_cb = Some(cb_index);
                    }
                });
                ui.add_space(3.0);
            }
            HtmlBlock::Blockquote { runs } => {
                ui.add_space(4.0);
                Frame::new()
                    .fill(pal.bg_card)
                    .stroke(Stroke::new(1.0_f32, pal.accent.linear_multiply(0.5)))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::symmetric(14, 8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        render_html_runs(ui, pal, emoji_cache, &runs, 14.0, pal.text_secondary, false);
                    });
                ui.add_space(6.0);
            }
            HtmlBlock::CodeBlock { code } => {
                render_code_block(ui, pal, &code);
            }
            HtmlBlock::Table { rows } => {
                ui.add_space(6.0);
                Frame::new()
                    .fill(pal.bg_card)
                    .stroke(Stroke::new(1.0_f32, pal.border_strong))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::same(8))
                    .show(ui, |ui| {
                        egui::Grid::new(ui.make_persistent_id(rows.len()))
                            .striped(true)
                            .spacing(Vec2::new(14.0, 8.0))
                            .show(ui, |ui| {
                                for row in &rows {
                                    for (is_header, cell) in row {
                                        let mut st = TextSpanStyle::normal(
                                            13.5,
                                            if *is_header {
                                                pal.accent
                                            } else {
                                                pal.text_primary
                                            },
                                        );
                                        st.bold = *is_header;
                                        ui.horizontal_wrapped(|ui| {
                                            ui.spacing_mut().item_spacing.x = 2.0;
                                            emoji::render_inline_span(ui, emoji_cache, cell, st);
                                        });
                                    }
                                    ui.end_row();
                                }
                            });
                    });
                ui.add_space(8.0);
            }
            HtmlBlock::Image { alt, src } => {
                media::render_embedded_image(ui, pal, media_cache, &alt, &src);
            }
            HtmlBlock::Rule => {
                ui.add(egui::Separator::default().spacing(14.0));
            }
        }
    }

    if let Some(cb_idx) = toggle_cb {
        return toggle_html_checkbox(body, cb_idx);
    }
    false
}

fn render_html_runs(
    ui: &mut egui::Ui,
    pal: &Palette,
    emoji_cache: &mut EmojiCache,
    runs: &[HtmlRun],
    size: f32,
    base_color: Color32,
    force_bold: bool,
) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        render_html_runs_inline(ui, pal, emoji_cache, runs, size, base_color, force_bold);
    });
}

fn render_html_runs_inline(
    ui: &mut egui::Ui,
    pal: &Palette,
    emoji_cache: &mut EmojiCache,
    runs: &[HtmlRun],
    size: f32,
    base_color: Color32,
    force_bold: bool,
) {
    for run in runs {
        let mut st = TextSpanStyle {
            size,
            color: if run.link.is_some() {
                pal.accent
            } else if run.strike {
                pal.text_muted
            } else {
                base_color
            },
            bold: force_bold || run.bold,
            italic: run.italic,
            underline: run.underline || run.link.is_some(),
            strikethrough: run.strike,
            monospace: run.code,
            highlight_bg: if run.highlight {
                Some(pal.accent_soft)
            } else if run.code {
                Some(pal.bg_input)
            } else {
                None
            },
        };
        if run.code {
            st.color = pal.accent;
        }
        emoji::render_inline_span(ui, emoji_cache, &run.text, st);
    }
}

fn parse_html_blocks(input: &str) -> Vec<HtmlBlock> {
    let cleaned = model::strip_html_scripts_and_styles(input);
    let mut blocks = Vec::new();
    let mut cur_runs: Vec<HtmlRun> = Vec::new();

    let mut bold = false;
    let mut italic = false;
    let mut underline = false;
    let mut strike = false;
    let mut code = false;
    let mut highlight = false;
    let mut link: Option<String> = None;

    let mut in_pre = false;
    let mut pre_buf = String::new();
    let mut heading_level: Option<u8> = None;
    let mut in_blockquote = false;
    let mut in_li = false;
    let mut ol_counter: Option<usize> = None;
    let mut pending_cb: Option<(usize, bool)> = None;
    let mut cb_counter = 0usize;

    let mut in_table = false;
    let mut table_rows: Vec<Vec<(bool, String)>> = Vec::new();
    let mut cur_row: Vec<(bool, String)> = Vec::new();
    let mut in_cell: Option<bool> = None;
    let mut cell_buf = String::new();

    let flush_runs = |runs: &mut Vec<HtmlRun>,
                      blocks: &mut Vec<HtmlBlock>,
                      heading_level: Option<u8>,
                      in_blockquote: bool,
                      in_li: bool,
                      ol_counter: &mut Option<usize>,
                      pending_cb: &mut Option<(usize, bool)>| {
        let has_text = runs.iter().any(|r| !r.text.trim().is_empty());
        if !has_text && pending_cb.is_none() {
            runs.clear();
            return;
        }
        let taken = std::mem::take(runs);
        if let Some((cb_index, checked)) = pending_cb.take() {
            blocks.push(HtmlBlock::Checkbox {
                cb_index,
                checked,
                runs: taken,
            });
        } else if let Some(lvl) = heading_level {
            blocks.push(HtmlBlock::Heading {
                level: lvl,
                runs: taken,
            });
        } else if in_blockquote {
            blocks.push(HtmlBlock::Blockquote { runs: taken });
        } else if in_li {
            let ord = ol_counter.map(|n| {
                *ol_counter = Some(n + 1);
                n
            });
            blocks.push(HtmlBlock::ListItem {
                ordered_idx: ord,
                runs: taken,
            });
        } else {
            blocks.push(HtmlBlock::Paragraph { runs: taken });
        }
    };

    let mut chars = cleaned.chars().peekable();
    let mut text_buf = String::new();

    let push_text = |text_buf: &mut String,
                     cur_runs: &mut Vec<HtmlRun>,
                     in_pre: bool,
                     pre_buf: &mut String,
                     in_cell: Option<bool>,
                     cell_buf: &mut String,
                     bold: bool,
                     italic: bool,
                     underline: bool,
                     strike: bool,
                     code: bool,
                     highlight: bool,
                     link: &Option<String>| {
        if text_buf.is_empty() {
            return;
        }
        let decoded = model::decode_html_entities(text_buf);
        text_buf.clear();
        if in_pre {
            pre_buf.push_str(&decoded);
            return;
        }
        if in_cell.is_some() {
            cell_buf.push_str(&decoded);
            return;
        }
        let collapsed: String = decoded.split_whitespace().collect::<Vec<_>>().join(" ");
        if collapsed.is_empty() {
            return;
        }
        let prefix = if !cur_runs.is_empty() { " " } else { "" };
        cur_runs.push(HtmlRun {
            text: format!("{prefix}{collapsed}"),
            bold,
            italic,
            underline,
            strike,
            code,
            highlight,
            link: link.clone(),
        });
    };

    while let Some(c) = chars.next() {
        if c == '<' {
            push_text(
                &mut text_buf,
                &mut cur_runs,
                in_pre,
                &mut pre_buf,
                in_cell,
                &mut cell_buf,
                bold,
                italic,
                underline,
                strike,
                code,
                highlight,
                &link,
            );
            let mut raw_tag = String::new();
            for tc in chars.by_ref() {
                if tc == '>' {
                    break;
                }
                raw_tag.push(tc);
            }
            let tag_trim = raw_tag.trim();
            let lower = tag_trim.to_ascii_lowercase();
            let is_close = lower.starts_with('/');
            let name = lower
                .trim_start_matches('/')
                .split(|ch: char| ch.is_whitespace() || ch == '/')
                .next()
                .unwrap_or("");

            match (is_close, name) {
                (false, "b" | "strong") => bold = true,
                (true, "b" | "strong") => bold = false,
                (false, "i" | "em") => italic = true,
                (true, "i" | "em") => italic = false,
                (false, "u") => underline = true,
                (true, "u") => underline = false,
                (false, "s" | "del" | "strike") => strike = true,
                (true, "s" | "del" | "strike") => strike = false,
                (false, "code") => code = true,
                (true, "code") => code = false,
                (false, "mark") => highlight = true,
                (true, "mark") => highlight = false,
                (false, "a") => {
                    link = extract_attr(tag_trim, "href").or_else(|| Some(String::new()));
                }
                (true, "a") => link = None,
                (false, "br") => {
                    if in_pre {
                        pre_buf.push('\n');
                    } else {
                        flush_runs(
                            &mut cur_runs,
                            &mut blocks,
                            heading_level,
                            in_blockquote,
                            in_li,
                            &mut ol_counter,
                            &mut pending_cb,
                        );
                    }
                }
                (false, "img") => {
                    if let Some(src) = extract_attr(tag_trim, "src") {
                        flush_runs(
                            &mut cur_runs,
                            &mut blocks,
                            heading_level,
                            in_blockquote,
                            in_li,
                            &mut ol_counter,
                            &mut pending_cb,
                        );
                        let alt = extract_attr(tag_trim, "alt").unwrap_or_default();
                        blocks.push(HtmlBlock::Image { alt, src });
                    }
                }
                (false, "hr") => {
                    flush_runs(
                        &mut cur_runs,
                        &mut blocks,
                        heading_level,
                        in_blockquote,
                        in_li,
                        &mut ol_counter,
                        &mut pending_cb,
                    );
                    blocks.push(HtmlBlock::Rule);
                }
                (false, "h1" | "h2" | "h3" | "h4" | "h5" | "h6") => {
                    flush_runs(
                        &mut cur_runs,
                        &mut blocks,
                        heading_level,
                        in_blockquote,
                        in_li,
                        &mut ol_counter,
                        &mut pending_cb,
                    );
                    heading_level = name[1..].parse::<u8>().ok();
                }
                (true, "h1" | "h2" | "h3" | "h4" | "h5" | "h6") => {
                    flush_runs(
                        &mut cur_runs,
                        &mut blocks,
                        heading_level,
                        in_blockquote,
                        in_li,
                        &mut ol_counter,
                        &mut pending_cb,
                    );
                    heading_level = None;
                }
                (false, "blockquote") => {
                    flush_runs(
                        &mut cur_runs,
                        &mut blocks,
                        heading_level,
                        in_blockquote,
                        in_li,
                        &mut ol_counter,
                        &mut pending_cb,
                    );
                    in_blockquote = true;
                }
                (true, "blockquote") => {
                    flush_runs(
                        &mut cur_runs,
                        &mut blocks,
                        heading_level,
                        in_blockquote,
                        in_li,
                        &mut ol_counter,
                        &mut pending_cb,
                    );
                    in_blockquote = false;
                }
                (false, "pre") => {
                    flush_runs(
                        &mut cur_runs,
                        &mut blocks,
                        heading_level,
                        in_blockquote,
                        in_li,
                        &mut ol_counter,
                        &mut pending_cb,
                    );
                    in_pre = true;
                    pre_buf.clear();
                }
                (true, "pre") => {
                    in_pre = false;
                    blocks.push(HtmlBlock::CodeBlock {
                        code: pre_buf.trim_end().to_string(),
                    });
                    pre_buf.clear();
                }
                (false, "ol") => ol_counter = Some(1),
                (true, "ol") => ol_counter = None,
                (false, "ul") => ol_counter = None,
                (false, "li") => {
                    flush_runs(
                        &mut cur_runs,
                        &mut blocks,
                        heading_level,
                        in_blockquote,
                        in_li,
                        &mut ol_counter,
                        &mut pending_cb,
                    );
                    in_li = true;
                }
                (true, "li") => {
                    flush_runs(
                        &mut cur_runs,
                        &mut blocks,
                        heading_level,
                        in_blockquote,
                        in_li,
                        &mut ol_counter,
                        &mut pending_cb,
                    );
                    in_li = false;
                }
                (false, "input") => {
                    if lower.contains("checkbox") {
                        let checked = lower.contains("checked");
                        pending_cb = Some((cb_counter, checked));
                        cb_counter += 1;
                    }
                }
                (false, "p" | "div") | (true, "p" | "div") => {
                    if !in_table {
                        flush_runs(
                            &mut cur_runs,
                            &mut blocks,
                            heading_level,
                            in_blockquote,
                            in_li,
                            &mut ol_counter,
                            &mut pending_cb,
                        );
                    }
                }
                (false, "table") => {
                    flush_runs(
                        &mut cur_runs,
                        &mut blocks,
                        heading_level,
                        in_blockquote,
                        in_li,
                        &mut ol_counter,
                        &mut pending_cb,
                    );
                    in_table = true;
                    table_rows.clear();
                }
                (true, "table") => {
                    if !cur_row.is_empty() {
                        table_rows.push(std::mem::take(&mut cur_row));
                    }
                    if !table_rows.is_empty() {
                        blocks.push(HtmlBlock::Table {
                            rows: std::mem::take(&mut table_rows),
                        });
                    }
                    in_table = false;
                }
                (false, "tr") => cur_row.clear(),
                (true, "tr") => {
                    if !cur_row.is_empty() {
                        table_rows.push(std::mem::take(&mut cur_row));
                    }
                }
                (false, "th") => {
                    in_cell = Some(true);
                    cell_buf.clear();
                }
                (false, "td") => {
                    in_cell = Some(false);
                    cell_buf.clear();
                }
                (true, "th" | "td") => {
                    if let Some(is_h) = in_cell.take() {
                        cur_row.push((is_h, cell_buf.trim().to_string()));
                        cell_buf.clear();
                    }
                }
                _ => {}
            }
        } else {
            text_buf.push(c);
        }
    }

    push_text(
        &mut text_buf,
        &mut cur_runs,
        in_pre,
        &mut pre_buf,
        in_cell,
        &mut cell_buf,
        bold,
        italic,
        underline,
        strike,
        code,
        highlight,
        &link,
    );
    flush_runs(
        &mut cur_runs,
        &mut blocks,
        heading_level,
        in_blockquote,
        in_li,
        &mut ol_counter,
        &mut pending_cb,
    );

    blocks
}

fn extract_attr(tag: &str, attr: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let needle = format!("{attr}=");
    let pos = lower.find(&needle)? + needle.len();
    let rest = tag[pos..].trim_start();
    if let Some(stripped) = rest.strip_prefix('"') {
        let end = stripped.find('"')?;
        Some(stripped[..end].to_string())
    } else if let Some(stripped) = rest.strip_prefix('\'') {
        let end = stripped.find('\'')?;
        Some(stripped[..end].to_string())
    } else {
        Some(rest.split_whitespace().next()?.to_string())
    }
}

fn toggle_html_checkbox(html: &mut String, target_idx: usize) -> bool {
    let lower = html.to_ascii_lowercase();
    let mut search_from = 0usize;
    let mut found_count = 0usize;

    while let Some(rel) = lower[search_from..].find("<input") {
        let start = search_from + rel;
        let Some(end_rel) = lower[start..].find('>') else {
            break;
        };
        let end = start + end_rel + 1;
        let slice_lower = &lower[start..end];
        if slice_lower.contains("checkbox") {
            if found_count == target_idx {
                let original = html[start..end].to_string();
                let updated = if slice_lower.contains("checked") {
                    original
                        .replace(" checked=\"checked\"", "")
                        .replace(" checked='checked'", "")
                        .replace(" checked", "")
                        .replace(" CHECKED", "")
                } else if original.ends_with("/>") {
                    format!("{} checked />", &original[..original.len() - 2])
                } else {
                    format!("{} checked>", &original[..original.len() - 1])
                };
                html.replace_range(start..end, &updated);
                return true;
            }
            found_count += 1;
        }
        search_from = end;
    }
    false
}

/// Converts any note (Markdown or HTML) into a clean, self-contained HTML document for export.
pub fn to_standalone_html(title: &str, body: &str, is_html: bool) -> String {
    let inner = if is_html || looks_like_html(body) {
        model::strip_html_scripts_and_styles(body)
    } else {
        let mut out = String::new();
        for line in body.lines() {
            let t = line.trim_start();
            if let Some(r) = t.strip_prefix("# ") {
                out.push_str(&format!("<h1>{}</h1>\n", escape_html(r)));
            } else if let Some(r) = t.strip_prefix("## ") {
                out.push_str(&format!("<h2>{}</h2>\n", escape_html(r)));
            } else if let Some(r) = t.strip_prefix("### ") {
                out.push_str(&format!("<h3>{}</h3>\n", escape_html(r)));
            } else if let Some((checked, r)) = parse_checklist_line(line) {
                let ck = if checked { " checked" } else { "" };
                let cls = if checked { " class=\"done\"" } else { "" };
                out.push_str(&format!(
                    "<p{cls}><input type=\"checkbox\"{ck}> {}</p>\n",
                    escape_html(r)
                ));
            } else if t == "---" {
                out.push_str("<hr>\n");
            } else if t.is_empty() {
                out.push_str("<br>\n");
            } else {
                out.push_str(&format!("<p>{}</p>\n", escape_html(line)));
            }
        }
        out
    };

    format!(
        "<!DOCTYPE html>\n<html lang=\"id\">\n<head>\n<meta charset=\"utf-8\">\n<title>{}</title>\n\
         <style>body{{font-family:Ubuntu,system-ui,sans-serif;max-width:780px;margin:40px auto;padding:0 20px;line-height:1.6;color:#1f2330;}}\
         .done{{text-decoration:line-through;color:#889;}}table{{border-collapse:collapse;width:100%;}}\
         th,td{{border:1px solid #d5dae6;padding:8px 12px;text-align:left;}}th{{background:#f4f3ff;color:#6d28d9;}}\
         blockquote{{border-left:4px solid #8b5cf6;margin:12px 0;padding:8px 16px;background:#f8f7ff;}}</style>\n\
         </head>\n<body>\n<h1>{}</h1>\n{}\n</body>\n</html>\n",
        escape_html(title),
        escape_html(title),
        inner
    )
}

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checklist_toggle_and_append_works() {
        let mut body = "# Tugas\n- [ ] Beli kopi\n- [x] Kirim laporan".to_string();
        let rows = extract_checklists(&body);
        assert_eq!(rows.len(), 2);
        assert!(!rows[0].checked);
        assert!(rows[1].checked);

        assert!(toggle_checklist_line(&mut body, 1));
        assert!(body.contains("- [x] Beli kopi"));

        append_checklist_item(&mut body, "Baca buku");
        assert!(body.ends_with("- [ ] Baca buku"));

        assert!(remove_all_checklists(&mut body));
        assert!(extract_checklists(&body).is_empty());
        assert!(body.contains("# Tugas"));
    }

    #[test]
    fn html_blocks_and_checkbox_toggle_work() {
        let mut html = "<h1>Laporan</h1><p>Halo <b>Dunia</b> 📅</p>\
                        <ul><li><input type=\"checkbox\"> Tugas A</li></ul>\
                        <table><tr><th>Item</th><th>Status</th></tr><tr><td>UI</td><td>OK</td></tr></table>"
            .to_string();
        assert!(looks_like_html(&html));
        let blocks = parse_html_blocks(&html);
        assert!(blocks.len() >= 4);
        assert!(toggle_html_checkbox(&mut html, 0));
        assert!(html.contains("checked"));
    }
}
