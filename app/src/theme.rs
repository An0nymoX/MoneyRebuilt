//! Visual theme: palettes, spacing and typography.

use eframe::egui::{self, Color32, CornerRadius, FontFamily, FontId, Margin, Shadow, Stroke, TextStyle, Visuals};

/// Semantic colours used by the views.
#[derive(Clone, Copy)]
pub struct Palette {
    pub bg: Color32,
    pub panel: Color32,
    pub card: Color32,
    pub card_hover: Color32,
    pub border: Color32,
    pub text: Color32,
    pub weak: Color32,
    pub accent: Color32,
    pub accent_soft: Color32,
    pub positive: Color32,
    pub negative: Color32,
    pub warning: Color32,
    /// Categorical series colours for charts.
    pub series: [Color32; 10],
}

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

pub const DARK: Palette = Palette {
    bg: rgb(0x0E1217),
    panel: rgb(0x131921),
    card: rgb(0x1A222C),
    card_hover: rgb(0x212B37),
    border: rgb(0x2A3542),
    text: rgb(0xE6EDF3),
    weak: rgb(0x8B98A5),
    accent: rgb(0x3FB6A8),
    accent_soft: rgb(0x1D3B3A),
    positive: rgb(0x4CC38A),
    negative: rgb(0xF0717A),
    warning: rgb(0xE5B454),
    series: [
        rgb(0x3FB6A8),
        rgb(0x6C8EF5),
        rgb(0xE5B454),
        rgb(0xF0717A),
        rgb(0xB57EDC),
        rgb(0x58C4DD),
        rgb(0xF29E5C),
        rgb(0x8BC86A),
        rgb(0xE07BB5),
        rgb(0x9AA5B1),
    ],
};

pub const LIGHT: Palette = Palette {
    bg: rgb(0xF3F5F8),
    panel: rgb(0xFAFBFC),
    card: rgb(0xFFFFFF),
    card_hover: rgb(0xF2F6F9),
    border: rgb(0xDDE3EA),
    text: rgb(0x1E2732),
    weak: rgb(0x66737F),
    accent: rgb(0x1F8A7D),
    accent_soft: rgb(0xDCF1EE),
    positive: rgb(0x1E9E5A),
    negative: rgb(0xD2434F),
    warning: rgb(0xB7811B),
    series: [
        rgb(0x1F8A7D),
        rgb(0x4767D9),
        rgb(0xC9921F),
        rgb(0xD2434F),
        rgb(0x8D55B8),
        rgb(0x2D9CC0),
        rgb(0xD9752E),
        rgb(0x5E9E3E),
        rgb(0xC1508F),
        rgb(0x7B8794),
    ],
};

pub fn palette(dark: bool) -> &'static Palette {
    if dark { &DARK } else { &LIGHT }
}

/// Palette matching the current UI theme.
pub fn pal(ui: &egui::Ui) -> &'static Palette {
    palette(ui.visuals().dark_mode)
}

pub fn apply(ctx: &egui::Context, dark: bool) {
    let p = palette(dark);
    let mut v = if dark { Visuals::dark() } else { Visuals::light() };
    v.panel_fill = p.panel;
    v.window_fill = p.card;
    v.window_stroke = Stroke::new(1.0, p.border);
    v.window_corner_radius = CornerRadius::same(12);
    v.menu_corner_radius = CornerRadius::same(8);
    v.window_shadow = Shadow { offset: [0, 8], blur: 28, spread: 0, color: Color32::from_black_alpha(if dark { 110 } else { 40 }) };
    v.popup_shadow = Shadow { offset: [0, 4], blur: 14, spread: 0, color: Color32::from_black_alpha(if dark { 90 } else { 30 }) };
    v.extreme_bg_color = if dark { rgb(0x0B0F14) } else { rgb(0xFFFFFF) };
    v.faint_bg_color = if dark { rgb(0x161D26) } else { rgb(0xF5F7FA) };
    v.hyperlink_color = p.accent;
    v.selection.bg_fill = p.accent_soft;
    v.selection.stroke = Stroke::new(1.0, p.accent);
    v.override_text_color = None;

    let r = CornerRadius::same(7);
    for w in [&mut v.widgets.noninteractive, &mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.corner_radius = r;
    }
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, p.border);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, p.text);
    v.widgets.inactive.weak_bg_fill = p.card;
    v.widgets.inactive.bg_fill = p.card;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0, p.border);
    v.widgets.inactive.fg_stroke = Stroke::new(1.0, p.text);
    v.widgets.hovered.weak_bg_fill = p.card_hover;
    v.widgets.hovered.bg_fill = p.card_hover;
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, p.accent);
    v.widgets.hovered.expansion = 0.0;
    v.widgets.active.weak_bg_fill = p.accent_soft;
    v.widgets.active.bg_fill = p.accent_soft;
    v.widgets.active.bg_stroke = Stroke::new(1.0, p.accent);
    v.widgets.active.expansion = 0.0;
    ctx.set_visuals(v);

    ctx.global_style_mut(|s| {
        s.spacing.item_spacing = egui::vec2(8.0, 6.0);
        s.spacing.button_padding = egui::vec2(10.0, 5.0);
        s.spacing.interact_size.y = 26.0;
        s.spacing.window_margin = Margin::same(16);
        s.spacing.menu_margin = Margin::same(8);
        s.text_styles = [
            (TextStyle::Heading, FontId::new(22.0, FontFamily::Proportional)),
            (TextStyle::Body, FontId::new(14.0, FontFamily::Proportional)),
            (TextStyle::Button, FontId::new(14.0, FontFamily::Proportional)),
            (TextStyle::Small, FontId::new(11.5, FontFamily::Proportional)),
            (TextStyle::Monospace, FontId::new(13.0, FontFamily::Monospace)),
        ]
        .into();
    });
}
