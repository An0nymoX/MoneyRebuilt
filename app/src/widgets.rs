//! Small reusable widgets: cards, stat tiles, donut chart, progress bars.

use std::f32::consts::TAU;

use eframe::egui::{self, Align2, Color32, CornerRadius, FontId, Frame, Margin, Pos2, Response, RichText, Sense, Stroke, Ui, Vec2, epaint::Mesh};
use mny_model::Amount;

use crate::fmt::Fmt;
use crate::theme::{Palette, pal};

pub fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> egui::InnerResponse<R> {
    let p = pal(ui);
    Frame::new().fill(p.card).stroke(Stroke::new(1.0, p.border)).corner_radius(CornerRadius::same(12)).inner_margin(Margin::same(16)).show(ui, add)
}

pub fn section_title(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(15.0).strong().color(pal(ui).text));
    ui.add_space(4.0);
}

pub fn weak(ui: &Ui, text: impl Into<String>) -> RichText {
    RichText::new(text.into()).color(pal(ui).weak)
}

/// Amount coloured by sign.
pub fn money_rich(p: &Palette, fmt: &Fmt, a: Amount, symbol: &str) -> RichText {
    let color = if a.cents() < 0 { p.negative } else { p.text };
    RichText::new(fmt.money(a, symbol)).color(color)
}

pub fn signed_color(p: &Palette, a: Amount) -> Color32 {
    if a.cents() < 0 {
        p.negative
    } else if a.cents() > 0 {
        p.positive
    } else {
        p.weak
    }
}

/// A tile with a caption, a large figure and an optional footnote.
pub fn stat_tile(ui: &mut Ui, caption: &str, value: RichText, foot: Option<RichText>) -> Response {
    card(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.label(weak(ui, caption).size(12.5));
        ui.add_space(2.0);
        ui.label(value.size(24.0).strong());
        if let Some(f) = foot {
            ui.label(f.size(12.0));
        }
    })
    .response
}

/// Small rounded badge.
pub fn pill(ui: &mut Ui, text: &str, fill: Color32, color: Color32) -> Response {
    let galley = ui.painter().layout_no_wrap(text.to_string(), FontId::proportional(11.5), color);
    let size = galley.size() + egui::vec2(14.0, 4.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(255), fill);
    ui.painter().galley(rect.center() - galley.size() / 2.0, galley, color);
    resp
}

/// Horizontal progress bar; `frac` may exceed 1 (over budget).
pub fn progress(ui: &mut Ui, frac: f32, color: Color32, width: f32) -> Response {
    let p = pal(ui);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, 8.0), Sense::hover());
    let r = CornerRadius::same(4);
    ui.painter().rect_filled(rect, r, p.border);
    let w = rect.width() * frac.clamp(0.0, 1.0);
    if w > 0.5 {
        let fill = egui::Rect::from_min_size(rect.min, egui::vec2(w, rect.height()));
        ui.painter().rect_filled(fill, r, color);
    }
    resp
}

pub struct Slice {
    pub label: String,
    pub value: f64,
    pub color: Color32,
}

/// Donut chart. Returns the index of the hovered slice.
/// Draws a donut chart; returns the slice under the pointer and, when
/// `clickable`, the slice clicked.
pub fn donut(ui: &mut Ui, slices: &[Slice], diameter: f32, center_text: &str, center_sub: &str, clickable: bool) -> (Option<usize>, Option<usize>) {
    let p = pal(ui);
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(diameter), if clickable { Sense::click() } else { Sense::hover() });
    let total: f64 = slices.iter().map(|s| s.value.max(0.0)).sum();
    let c = rect.center();
    let r_out = diameter / 2.0 - 2.0;
    let r_in = r_out * 0.62;

    let hover_idx = resp.hover_pos().and_then(|pos| {
        let d = pos - c;
        let dist = d.length();
        if dist < r_in || dist > r_out + 4.0 || total <= 0.0 {
            return None;
        }
        // Angle measured clockwise from 12 o'clock.
        let mut ang = d.x.atan2(-d.y);
        if ang < 0.0 {
            ang += TAU;
        }
        let mut acc = 0.0f32;
        for (i, s) in slices.iter().enumerate() {
            let sweep = (s.value.max(0.0) / total) as f32 * TAU;
            if ang >= acc && ang < acc + sweep {
                return Some(i);
            }
            acc += sweep;
        }
        None
    });

    if total <= 0.0 {
        ui.painter().circle_stroke(c, (r_out + r_in) / 2.0, Stroke::new(r_out - r_in, p.border));
    } else {
        let mut start = 0.0f32;
        for (i, s) in slices.iter().enumerate() {
            let sweep = (s.value.max(0.0) / total) as f32 * TAU;
            if sweep <= 0.0 {
                continue;
            }
            let grow = if hover_idx == Some(i) { 4.0 } else { 0.0 };
            arc_band(ui, c, r_in, r_out + grow, start, start + sweep, s.color);
            start += sweep;
        }
    }
    let painter = ui.painter();
    painter.text(c - egui::vec2(0.0, 8.0), Align2::CENTER_CENTER, center_text, FontId::proportional(17.0), p.text);
    painter.text(c + egui::vec2(0.0, 12.0), Align2::CENTER_CENTER, center_sub, FontId::proportional(11.5), p.weak);
    if clickable && hover_idx.is_some() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    (hover_idx, hover_idx.filter(|_| resp.clicked()))
}

fn arc_band(ui: &Ui, c: Pos2, r0: f32, r1: f32, a0: f32, a1: f32, color: Color32) {
    let steps = (((a1 - a0) / TAU) * 128.0).ceil().max(2.0) as u32;
    let gap = 0.012f32.min((a1 - a0) * 0.2);
    let (a0, a1) = (a0 + gap / 2.0, a1 - gap / 2.0);
    let mut mesh = Mesh::default();
    for k in 0..=steps {
        let a = a0 + (a1 - a0) * k as f32 / steps as f32;
        let dir = egui::vec2(a.sin(), -a.cos());
        mesh.colored_vertex(c + dir * r0, color);
        mesh.colored_vertex(c + dir * r1, color);
        if k > 0 {
            let i = 2 * k;
            mesh.add_triangle(i - 2, i - 1, i);
            mesh.add_triangle(i - 1, i + 1, i);
        }
    }
    ui.painter().add(egui::Shape::mesh(mesh));
}

/// Clickable list row of exactly the available width: a label (clipped)
/// and an optional right-aligned value. Never widens its parent.
pub fn list_item(ui: &mut Ui, label: &str, value: &str, value_color: Color32, selected: bool) -> Response {
    let p = pal(ui);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 26.0), Sense::click());
    let fill = if selected {
        p.accent_soft
    } else if resp.hovered() {
        p.card_hover
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(rect, CornerRadius::same(6), fill);
    let font = FontId::proportional(12.5);
    let val = ui.painter().layout_no_wrap(value.to_string(), font.clone(), value_color);
    let name = ui.painter().layout_no_wrap(label.to_string(), font, if selected { p.accent } else { p.text });
    let name_right = rect.right() - val.size().x - 18.0;
    let clip = egui::Rect::from_min_max(rect.min, egui::pos2(name_right, rect.max.y));
    ui.painter().with_clip_rect(clip).galley(egui::pos2(rect.left() + 10.0, rect.center().y - name.size().y / 2.0), name.clone(), p.text);
    let truncated = rect.left() + 10.0 + name.size().x > name_right;
    ui.painter().galley(egui::pos2(rect.right() - 8.0 - val.size().x, rect.center().y - val.size().y / 2.0), val, p.text);
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, label));
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if truncated { resp.on_hover_text(label) } else { resp }
}

/// Legend row: colour swatch, label, right-aligned value.
pub fn legend_row(ui: &mut Ui, color: Color32, label: &str, value: RichText, highlight: bool) {
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), Sense::hover());
        ui.painter().rect_filled(r, CornerRadius::same(3), color);
        let mut text = RichText::new(label);
        if highlight {
            text = text.strong();
        }
        // Reserve room for the value, elide the label if needed.
        let label_w = (ui.available_width() - 52.0).max(40.0);
        ui.allocate_ui_with_layout(egui::vec2(label_w, 18.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.add(egui::Label::new(text).truncate()).on_hover_text(label);
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(value);
        });
    });
}
