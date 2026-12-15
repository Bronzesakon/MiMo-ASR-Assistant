use eframe::egui::{self, Color32, CornerRadius, Stroke, Visuals};

pub const SIDEBAR: f32 = 280.0;
pub const SIDEBAR_NARROW: f32 = 240.0;
pub const TOOLBAR: f32 = 48.0;
pub const STATUSBAR: f32 = 26.0;
pub const CONTROL: f32 = 30.0;
pub const SETTINGS_WIDTH: f32 = 570.0;
pub const GAP: f32 = 8.0;
pub const PAD: f32 = 16.0;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Theme { System, Light, Dark }
impl Theme {
    pub fn parse(value: &str) -> Self { match value { "light" => Self::Light, "dark" => Self::Dark, _ => Self::System } }
    pub fn value(self) -> &'static str { match self { Self::Light => "light", Self::Dark => "dark", Self::System => "system" } }
}

pub struct Palette {
    pub canvas: Color32, pub panel: Color32, pub panel_alt: Color32,
    pub text: Color32, pub muted: Color32, pub border: Color32,
    pub accent: Color32, pub accent_hover: Color32, pub danger: Color32,
    pub success: Color32, pub warning: Color32,
}
impl Palette {
    pub fn dark() -> Self {
        Self {
            canvas: Color32::from_rgb(20, 23, 28), panel: Color32::from_rgb(27, 31, 38), panel_alt: Color32::from_rgb(35, 40, 48),
            text: Color32::from_rgb(232, 235, 240), muted: Color32::from_rgb(168, 176, 188), border: Color32::from_rgb(57, 64, 75),
            accent: Color32::from_rgb(43, 105, 196), accent_hover: Color32::from_rgb(73, 132, 221), danger: Color32::from_rgb(179, 59, 59),
            success: Color32::from_rgb(116, 206, 149), warning: Color32::from_rgb(232, 174, 76),
        }
    }
    pub fn light() -> Self {
        Self {
            canvas: Color32::from_rgb(246, 247, 249), panel: Color32::WHITE, panel_alt: Color32::from_rgb(234, 238, 244),
            text: Color32::from_rgb(28, 33, 40), muted: Color32::from_rgb(91, 100, 113), border: Color32::from_rgb(199, 206, 216),
            accent: Color32::from_rgb(37, 105, 208), accent_hover: Color32::from_rgb(24, 83, 174), danger: Color32::from_rgb(173, 47, 47),
            success: Color32::from_rgb(29, 116, 67), warning: Color32::from_rgb(141, 89, 9),
        }
    }
}

pub fn palette(ctx: &egui::Context, theme: Theme) -> Palette {
    let dark = match theme { Theme::Dark => true, Theme::Light => false, Theme::System => ctx.theme() == egui::Theme::Dark };
    if dark { Palette::dark() } else { Palette::light() }
}

pub fn sidebar_width(width: f32) -> f32 {
    if width < 1100.0 { SIDEBAR_NARROW } else { SIDEBAR }
}

// Set both theme styles once; the native system-theme event switches between them.
pub fn install(ctx: &egui::Context) {
    for (theme, p) in [(egui::Theme::Dark, Palette::dark()), (egui::Theme::Light, Palette::light())] {
        ctx.style_mut_of(theme, |style| {
            let mut visuals = if theme == egui::Theme::Dark { Visuals::dark() } else { Visuals::light() };
            visuals.override_text_color = Some(p.text);
            visuals.widgets.noninteractive.bg_fill = p.panel;
            visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, p.text);
            visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, p.border);
            visuals.widgets.inactive.bg_fill = p.panel_alt;
            visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, p.text);
            visuals.widgets.hovered.bg_fill = p.panel_alt;
            visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, p.text);
            visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, p.accent_hover);
            visuals.widgets.active.bg_fill = p.accent;
            visuals.widgets.active.fg_stroke = Stroke::new(1.0, Color32::WHITE);
            visuals.selection.bg_fill = p.accent;
            visuals.selection.stroke = Stroke::new(1.0, Color32::WHITE);
            visuals.error_fg_color = if theme == egui::Theme::Dark { Color32::from_rgb(255, 145, 145) } else { p.danger };
            visuals.window_fill = p.panel;
            visuals.panel_fill = p.canvas;
            visuals.window_corner_radius = CornerRadius::same(6);
            visuals.menu_corner_radius = CornerRadius::same(6);
            style.visuals = visuals;
            style.spacing.item_spacing = egui::vec2(GAP, GAP);
            style.spacing.button_padding = egui::vec2(12.0, 5.0);
            style.spacing.interact_size.y = CONTROL;
            style.spacing.window_margin = egui::Margin::same(PAD as i8);
            style.text_styles.insert(egui::TextStyle::Body, egui::FontId::proportional(14.0));
            style.text_styles.insert(egui::TextStyle::Button, egui::FontId::proportional(14.0));
            style.text_styles.insert(egui::TextStyle::Small, egui::FontId::proportional(12.0));
            style.text_styles.insert(egui::TextStyle::Heading, egui::FontId::proportional(20.0));
        });
    }
}

pub fn apply(ctx: &egui::Context, theme: Theme) {
    ctx.set_theme(match theme { Theme::System => egui::ThemePreference::System, Theme::Light => egui::ThemePreference::Light, Theme::Dark => egui::ThemePreference::Dark });
}

#[cfg(test)]
mod tests {
    use super::*;
    fn luminance(c: Color32) -> f32 {
        let linear = |n: u8| { let n = n as f32 / 255.0; if n <= 0.04045 { n / 12.92 } else { ((n + 0.055) / 1.055).powf(2.4) } };
        0.2126 * linear(c.r()) + 0.7152 * linear(c.g()) + 0.0722 * linear(c.b())
    }
    fn contrast(a: Color32, b: Color32) -> f32 { let (a,b)=(luminance(a),luminance(b)); (a.max(b)+0.05)/(a.min(b)+0.05) }
    #[test]
    fn accessible_text_in_both_themes() {
        for p in [Palette::dark(), Palette::light()] {
            assert!(contrast(p.text, p.panel) >= 4.5);
            assert!(contrast(p.muted, p.canvas) >= 4.5);
            assert!(contrast(p.muted, p.panel_alt) >= 4.5);
            assert!(contrast(Color32::WHITE, p.accent) >= 4.5);
            assert!(contrast(Color32::WHITE, p.danger) >= 4.5);
        }
    }
    #[test]
    fn compact_sidebar_keeps_workspace_usable() {
        assert_eq!(sidebar_width(960.0),240.0);
        assert_eq!(sidebar_width(1200.0),280.0);
        for w in [960.0,1200.0,1920.0,3840.0] { assert!(w-sidebar_width(w)>=700.0); }
    }
}
