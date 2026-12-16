//! Colors, fonts and small drawing helpers matched to Equilotl's theme.go.

use eframe::egui::{self, Color32, FontData, FontDefinitions, FontFamily, FontId};
use std::sync::Arc;

pub const BG0: Color32 = Color32::from_rgb(0x12, 0x12, 0x12);
pub const BG1: Color32 = Color32::from_rgb(0x0a, 0x0a, 0x0a);
pub const BG_CARD: Color32 = Color32::from_rgb(0x17, 0x17, 0x17);
pub const BG3: Color32 = Color32::from_rgb(0x26, 0x26, 0x26);
pub const BG5: Color32 = Color32::from_rgb(0x40, 0x40, 0x40);

pub const FG0: Color32 = Color32::from_rgb(0xe5, 0xe5, 0xe5);
pub const FG1: Color32 = Color32::WHITE;
pub const GREY0: Color32 = Color32::from_rgb(0x73, 0x73, 0x73);
pub const GREY1: Color32 = Color32::from_rgb(0xa1, 0xa1, 0xa1);
pub const GREY2: Color32 = Color32::from_rgb(0xd4, 0xd4, 0xd4);

pub const RED: Color32 = Color32::from_rgb(0xff, 0x65, 0x68);
pub const YELLOW: Color32 = Color32::from_rgb(0xff, 0xf0, 0x85);
pub const GREEN: Color32 = Color32::from_rgb(0x7b, 0xf1, 0xa8);
pub const BLUE: Color32 = Color32::from_rgb(0x90, 0xc5, 0xff);

/// ThemeFg0Muted2 (e5e5e5 at alpha 0x20) blended over `bg`.
pub fn border_on(bg: Color32) -> Color32 {
    blend(FG0, bg, 0x20 as f32 / 255.0)
}

pub fn blend(c: Color32, bg: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let mix = |a: u8, b: u8| (a as f32 * t + b as f32 * (1.0 - t)) as u8;
    Color32::from_rgb(mix(c.r(), bg.r()), mix(c.g(), bg.g()), mix(c.b(), bg.b()))
}

pub fn accent_hover(c: Color32) -> Color32 {
    blend(c, BG1, 0.82)
}
pub fn accent_active(c: Color32) -> Color32 {
    blend(c, BG0, 0.70)
}
/// Dark text on light accents, white text on dark ones (Equilotl's luminance rule).
pub fn text_on(accent: Color32) -> Color32 {
    let l = 0.2126 * accent.r() as f32 + 0.7152 * accent.g() as f32 + 0.0722 * accent.b() as f32;
    if l < 140.0 { FG1 } else { BG0 }
}

pub fn with_alpha(c: Color32, a: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (a.clamp(0.0, 1.0) * c.a() as f32) as u8)
}

// Equilotl's pixel sizes, scaled down a little so the window fits 1080p laptops.
const FONT_SCALE: f32 = 0.82;

pub fn regular(px: f32) -> FontId {
    FontId::new(px * FONT_SCALE, FontFamily::Proportional)
}
pub fn semi(px: f32) -> FontId {
    FontId::new(px * FONT_SCALE, FontFamily::Name("semi".into()))
}
pub fn mono(px: f32) -> FontId {
    FontId::new(px, FontFamily::Monospace)
}

pub fn install(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert("inter".into(), Arc::new(FontData::from_static(include_bytes!("../assets/Inter-Regular.ttf"))));
    fonts.font_data.insert("inter-semi".into(), Arc::new(FontData::from_static(include_bytes!("../assets/Inter-SemiBold.ttf"))));
    fonts.families.get_mut(&FontFamily::Proportional).unwrap().insert(0, "inter".into());
    let mut semi_family = vec!["inter-semi".to_string()];
    semi_family.extend(fonts.families[&FontFamily::Proportional].iter().skip(1).cloned());
    fonts.families.insert(FontFamily::Name("semi".into()), semi_family);
    ctx.set_fonts(fonts);

    ctx.all_styles_mut(|style| {
        let v = &mut style.visuals;
        *v = egui::Visuals::dark();
        v.panel_fill = BG1;
        v.window_fill = BG0;
        v.extreme_bg_color = BG_CARD;
        v.override_text_color = Some(FG0);
        v.selection.bg_fill = Color32::from_rgba_unmultiplied(0x21, 0x6b, 0xff, 0x4d);
        v.widgets.noninteractive.bg_stroke.color = border_on(BG1);
        v.window_stroke.color = border_on(BG0);
        style.spacing.scroll.bar_width = 8.0;
        style.spacing.scroll.floating = true;
        style.interaction.selectable_labels = false;
    });
}
