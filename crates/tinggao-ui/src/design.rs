use eframe::egui::{self, Color32, CornerRadius, Stroke, Visuals};
use std::sync::Mutex;

// Layout tokens mirrored from the legacy Tauri/Vue stylesheet.
pub const SIDEBAR: f32 = 280.0;
pub const TOOLBAR: f32 = 48.0;
pub const STATUSBAR: f32 = 26.0;
pub const CONTROL: f32 = 36.0;
pub const BUTTON_HEIGHT: f32 = 30.0;
pub const ACTION_HEIGHT: f32 = 26.0;
pub const SMALL_BUTTON_HEIGHT: f32 = 24.0;
pub const GAP: f32 = 8.0;
pub const PAD: f32 = 16.0;

pub const SPACE_1: f32 = 4.0;
pub const SPACE_2: f32 = 8.0;
pub const SPACE_4: f32 = 16.0;
pub const SPACE_6: f32 = 24.0;

pub const RADIUS_SM: u8 = 6;
pub const RADIUS_MD: u8 = 8;
pub const RADIUS_LG: u8 = 12;

pub const MOTION_FAST: f32 = 0.12;
pub const MOTION_NORMAL: f32 = 0.20;
pub const MOTION_SLOW: f32 = 0.25;

/// 原生 egui 默认每格滚轮仅移动 40 逻辑像素；旧 Vue/WebView2 一行约 40px、
/// 系统默认每格 3 行，即约 120px。统一调到旧版手感。
pub const WHEEL_LINE_SCROLL_SPEED: f32 = 120.0;

/// 左侧文件栏保留旧版（egui 原生）每格 40px 的滚动速度，不受全局调整影响。
pub const FILE_LIST_WHEEL_MULTIPLIER: f32 = 40.0 / WHEEL_LINE_SCROLL_SPEED;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Theme { System, Light, Dark }
impl Theme {
    pub fn parse(value: &str) -> Self { match value { "light" => Self::Light, "dark" => Self::Dark, _ => Self::System } }
    pub fn value(self) -> &'static str { match self { Self::Light => "light", Self::Dark => "dark", Self::System => "system" } }
}

/// Match the client background to the native Windows window colour so the
/// OS title bar and egui surface remain visually continuous.
#[cfg(windows)]
fn windows_window_color(light: bool) -> Color32 {
    // Windows 11 draws the native caption/window chrome at #F3F3F3 in light
    // mode and #202020 in dark mode. Legacy GetSysColor(COLOR_WINDOW) returns
    // pure white and does not reflect the immersive dark chrome colour.
    if light {
        Color32::from_rgb(0xf3, 0xf3, 0xf3)
    } else {
        Color32::from_rgb(0x20, 0x20, 0x20)
    }
}

#[cfg(not(windows))]
fn windows_window_color(light: bool) -> Color32 {
    if light { Color32::from_rgb(0xf3, 0xf3, 0xf3) } else { Color32::from_rgb(0x20, 0x20, 0x20) }
}

pub fn system_window_color(dark: bool) -> Color32 {
    windows_window_color(!dark)
}

#[derive(Clone, Copy)]
pub struct Palette {
    pub base: Color32,
    pub surface: Color32,
    pub elevated: Color32,
    pub overlay: Color32,
    pub hover: Color32,
    pub active: Color32,
    pub text: Color32,
    pub text_secondary: Color32,
    pub text_tertiary: Color32,
    pub text_disabled: Color32,
    pub border: Color32,
    pub border_subtle: Color32,
    pub border_strong: Color32,
    pub accent: Color32,
    pub accent_hover: Color32,
    pub accent_muted: Color32,
    pub success: Color32,
    pub success_muted: Color32,
    pub warning: Color32,
    pub danger: Color32,
    pub danger_muted: Color32,
    // Compatibility aliases used by existing module code.
    pub canvas: Color32,
}

impl Palette {
    pub fn dark() -> Self {
        let base = system_window_color(true);
        Self {
            base,
            surface: base,
            elevated: Color32::from_rgb(0x27, 0x27, 0x27),
            overlay: Color32::from_rgb(0x2d, 0x2d, 0x2d),
            hover: Color32::from_rgb(0x33, 0x33, 0x33),
            active: Color32::from_rgb(0x3d, 0x3d, 0x3d),
            text: Color32::from_rgb(0xf1, 0xf1, 0xf0),
            text_secondary: Color32::from_rgb(0xb7, 0xb7, 0xb5),
            text_tertiary: Color32::from_rgb(0x8d, 0x8d, 0x8b),
            text_disabled: Color32::from_rgb(0x6c, 0x6c, 0x6a),
            border: Color32::from_rgb(0x3c, 0x3c, 0x3a),
            border_subtle: Color32::from_rgb(0x32, 0x32, 0x31),
            border_strong: Color32::from_rgb(0x54, 0x54, 0x50),
            accent: Color32::from_rgb(0x6e, 0x9e, 0xff),
            accent_hover: Color32::from_rgb(0x85, 0xae, 0xff),
            accent_muted: Color32::from_rgba_unmultiplied(110, 158, 255, 40),
            success: Color32::from_rgb(0x5c, 0xb8, 0x5c),
            success_muted: Color32::from_rgba_unmultiplied(92, 184, 92, 31),
            warning: Color32::from_rgb(0xd4, 0xa8, 0x4b),
            danger: Color32::from_rgb(0xd4, 0x5b, 0x5b),
            danger_muted: Color32::from_rgba_unmultiplied(212, 91, 91, 31),
            canvas: base,
        }
    }

    pub fn light() -> Self {
        let base = system_window_color(false);
        Self {
            base,
            surface: base,
            elevated: Color32::WHITE,
            overlay: Color32::from_rgb(0xe9, 0xe9, 0xe8),
            hover: Color32::from_rgb(0xe4, 0xe4, 0xe3),
            active: Color32::from_rgb(0xd8, 0xd8, 0xd7),
            text: Color32::from_rgb(0x1a, 0x1a, 0x19),
            text_secondary: Color32::from_rgb(0x55, 0x55, 0x54),
            text_tertiary: Color32::from_rgb(0x75, 0x75, 0x74),
            text_disabled: Color32::from_rgb(0xa0, 0xa0, 0x9e),
            border: Color32::from_rgb(0xc4, 0xc4, 0xc2),
            border_subtle: Color32::from_rgb(0xdc, 0xdc, 0xdb),
            border_strong: Color32::from_rgb(0x9d, 0x9d, 0x9b),
            accent: Color32::from_rgb(0x25, 0x63, 0xeb),
            accent_hover: Color32::from_rgb(0x1d, 0x4e, 0xd8),
            accent_muted: Color32::from_rgba_unmultiplied(37, 99, 235, 28),
            success: Color32::from_rgb(0x16, 0x9c, 0x47),
            success_muted: Color32::from_rgba_unmultiplied(22, 163, 74, 20),
            warning: Color32::from_rgb(0xca, 0x8a, 0x04),
            danger: Color32::from_rgb(0xdc, 0x26, 0x26),
            danger_muted: Color32::from_rgba_unmultiplied(220, 38, 38, 20),
            canvas: base,
        }
    }

    pub fn themed(dark: bool) -> Self {
        if dark { Self::dark() } else { Self::light() }
    }
}

pub fn current_palette(ui: &egui::Ui) -> Palette {
    Palette::themed(ui.visuals().dark_mode)
}

pub fn sidebar_width(_width: f32) -> f32 {
    SIDEBAR
}

static INSTALLED: Mutex<Option<([u8; 4], [u8; 4])>> = Mutex::new(None);

fn style(ctx: &egui::Context, theme: egui::Theme, p: Palette) {
    ctx.style_mut_of(theme, |style| {
        let mut visuals = if theme == egui::Theme::Dark { Visuals::dark() } else { Visuals::light() };
        visuals.override_text_color = Some(p.text);
        visuals.weak_text_color = Some(p.text_secondary);
        visuals.widgets.noninteractive.bg_fill = p.surface;
        visuals.widgets.noninteractive.weak_bg_fill = p.surface;
        visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, p.text);
        visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, p.border);
        visuals.widgets.noninteractive.corner_radius = CornerRadius::same(RADIUS_MD);
        visuals.widgets.inactive.bg_fill = p.elevated;
        visuals.widgets.inactive.weak_bg_fill = p.elevated;
        visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, p.text);
        visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, p.border);
        visuals.widgets.inactive.corner_radius = CornerRadius::same(RADIUS_MD);
        visuals.widgets.hovered.bg_fill = p.hover;
        visuals.widgets.hovered.weak_bg_fill = p.hover;
        visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, p.text);
        visuals.widgets.hovered.bg_stroke = Stroke::new(1.5, p.border_strong);
        visuals.widgets.hovered.corner_radius = CornerRadius::same(RADIUS_MD);
        visuals.widgets.active.bg_fill = p.active;
        visuals.widgets.active.weak_bg_fill = p.active;
        visuals.widgets.active.fg_stroke = Stroke::new(1.0, p.text);
        visuals.widgets.active.bg_stroke = Stroke::new(1.5, p.accent);
        visuals.widgets.active.corner_radius = CornerRadius::same(RADIUS_MD);
        visuals.widgets.open.bg_fill = p.surface;
        visuals.widgets.open.weak_bg_fill = p.elevated;
        visuals.widgets.open.fg_stroke = Stroke::new(1.0, p.text);
        visuals.widgets.open.bg_stroke = Stroke::new(1.5, p.accent);
        visuals.widgets.open.corner_radius = CornerRadius::same(RADIUS_MD);
        visuals.selection.bg_fill = p.accent_muted;
        visuals.selection.stroke = Stroke::new(1.0, p.accent);
        visuals.hyperlink_color = p.accent;
        visuals.faint_bg_color = p.elevated;
        visuals.extreme_bg_color = p.elevated;
        visuals.text_edit_bg_color = Some(p.elevated);
        visuals.warn_fg_color = p.warning;
        visuals.error_fg_color = p.danger;
        visuals.window_fill = p.surface;
        visuals.window_stroke = Stroke::new(1.0, p.border);
        visuals.panel_fill = p.canvas;
        visuals.window_corner_radius = CornerRadius::same(RADIUS_LG);
        visuals.menu_corner_radius = CornerRadius::same(RADIUS_MD);
        visuals.widgets.inactive.expansion = 0.0;
        visuals.widgets.hovered.expansion = 0.0;
        visuals.widgets.active.expansion = 0.0;
        style.visuals = visuals;
        style.animation_time = MOTION_NORMAL;
        style.spacing.item_spacing = egui::vec2(GAP, GAP);
        style.spacing.button_padding = egui::vec2(12.0, 7.0);
        style.spacing.interact_size.y = CONTROL;
        style.spacing.text_edit_width = 360.0;
        style.spacing.window_margin = egui::Margin::same(PAD as i8);
        style.text_styles.insert(egui::TextStyle::Body, egui::FontId::proportional(13.0));
        style.text_styles.insert(egui::TextStyle::Button, egui::FontId::proportional(12.0));
        style.text_styles.insert(egui::TextStyle::Small, egui::FontId::proportional(11.0));
        style.text_styles.insert(egui::TextStyle::Heading, egui::FontId::proportional(20.0));
    });
}

fn sig(color: Color32) -> [u8; 4] {
    [color.r(), color.g(), color.b(), color.a()]
}

pub fn install(ctx: &egui::Context) {
    style(ctx, egui::Theme::Dark, Palette::dark());
    style(ctx, egui::Theme::Light, Palette::light());
    ctx.options_mut(|options| {
        options.input_options.line_scroll_speed = WHEEL_LINE_SCROLL_SPEED;
    });
    let signature = (sig(system_window_color(true)), sig(system_window_color(false)));
    *INSTALLED.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(signature);
}

fn refresh_system_colors(ctx: &egui::Context) {
    let signature = (sig(system_window_color(true)), sig(system_window_color(false)));
    let mut slot = INSTALLED.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if slot.map(|value| value != signature).unwrap_or(true) {
        style(ctx, egui::Theme::Dark, Palette::dark());
        style(ctx, egui::Theme::Light, Palette::light());
        *slot = Some(signature);
    }
}

pub fn apply(ctx: &egui::Context, theme: Theme) {
    ctx.set_theme(match theme { Theme::System => egui::ThemePreference::System, Theme::Light => egui::ThemePreference::Light, Theme::Dark => egui::ThemePreference::Dark });
    refresh_system_colors(ctx);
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
            assert!(contrast(p.text, p.surface) >= 7.0);
            assert!(contrast(p.text, p.base) >= 7.0);
            assert!(contrast(p.text_secondary, p.surface) >= 4.5);
            assert!(contrast(p.accent, p.surface) >= 4.5);
            assert!(contrast(p.accent, p.elevated) >= 4.5);
            assert!(contrast(p.danger, p.surface) >= 3.0);
            assert!(contrast(p.success, p.surface) >= 3.0);
        }
    }
    #[test]
    fn fixed_sidebar_keeps_workspace_usable() {
        for w in [960.0, 1200.0, 1920.0, 3840.0] { assert_eq!(sidebar_width(w), 280.0); assert!(w - sidebar_width(w) >= 680.0); }
    }
    #[test]
    fn wheel_scroll_matches_legacy_webview_speed() {
        let ctx = egui::Context::default();
        install(&ctx);
        let speed = ctx.options(|options| options.input_options.line_scroll_speed);
        assert_eq!(speed, WHEEL_LINE_SCROLL_SPEED);
        let file_list_speed = speed * FILE_LIST_WHEEL_MULTIPLIER;
        assert!((file_list_speed - 40.0).abs() < 0.01, "左侧文件栏應保持原来的 40px/格");
        assert!(speed >= 100.0, "每格滚轮至少应达到 WebView2 约 100~120px 的步长");
    }
}
