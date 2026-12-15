use crate::design::{
    self, Palette, ACTION_HEIGHT, BUTTON_HEIGHT, CONTROL, MOTION_FAST, RADIUS_MD, RADIUS_SM,
    SMALL_BUTTON_HEIGHT, SPACE_2, SPACE_6,
};
use eframe::egui::{
    self, Color32, CornerRadius, FontId, Margin, Pos2, Rect, Response, RichText, Sense, Stroke,
    StrokeKind, Vec2,
};

fn palette(ui: &egui::Ui) -> Palette {
    design::current_palette(ui)
}

fn blend(a: Color32, b: Color32, t: f32) -> Color32 {
    a.lerp_to_gamma(b, t.clamp(0.0, 1.0))
}

fn alpha(color: Color32, t: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), (color.a() as f32 * t.clamp(0.0, 1.0)) as u8)
}

fn ease(t: f32) -> f32 {
    egui::emath::easing::cubic_out(t.clamp(0.0, 1.0))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Search,
    Import,
    Settings,
    Close,
    ArrowDown,
}

pub fn paint_icon(painter: &egui::Painter, rect: Rect, icon: Icon, color: Color32, size: f32) {
    let s = size;
    let center = rect.center();
    let stroke = Stroke::new((s / 12.0).max(1.0), color);
    let r = s * 0.5;
    match icon {
        Icon::Search => {
            let c = center + egui::vec2(-s * 0.08, -s * 0.08);
            painter.circle_stroke(c, r * 0.62, stroke);
            let a = c + egui::vec2(r * 0.45, r * 0.45);
            let b = center + egui::vec2(r * 0.95, r * 0.95);
            painter.line_segment([a, b], stroke);
        }
        Icon::Import => {
            painter.line_segment([center + egui::vec2(0.0, -r * 0.8), center + egui::vec2(0.0, r * 0.7)], stroke);
            painter.line_segment([center + egui::vec2(-r * 0.5, -r * 0.25), center + egui::vec2(0.0, -r * 0.8)], stroke);
            painter.line_segment([center + egui::vec2(r * 0.5, -r * 0.25), center + egui::vec2(0.0, -r * 0.8)], stroke);
        }
        Icon::Settings => {
            painter.circle_stroke(center, r * 0.42, stroke);
            for i in 0..8 {
                let a = i as f32 * std::f32::consts::TAU / 8.0;
                let dir = egui::vec2(a.cos(), a.sin());
                painter.line_segment([center + dir * (r * 0.68), center + dir * (r * 0.95)], stroke);
            }
        }
        Icon::Close => {
            painter.line_segment([center + egui::vec2(-r * 0.55, -r * 0.55), center + egui::vec2(r * 0.55, r * 0.55)], stroke);
            painter.line_segment([center + egui::vec2(r * 0.55, -r * 0.55), center + egui::vec2(-r * 0.55, r * 0.55)], stroke);
        }
        Icon::ArrowDown => {
            painter.line_segment([center + egui::vec2(0.0, -r * 0.8), center + egui::vec2(0.0, r * 0.75)], stroke);
            painter.line_segment([center + egui::vec2(-r * 0.5, r * 0.2), center + egui::vec2(0.0, r * 0.75)], stroke);
            painter.line_segment([center + egui::vec2(r * 0.5, r * 0.2), center + egui::vec2(0.0, r * 0.75)], stroke);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionKind { Default, Primary, Danger, Pausing }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ButtonKind {
    Toolbar,
    Action(ActionKind),
    KeyToggle,
    Workspace,
    Theme,
    Nav,
}

struct ButtonSpec<'a> {
    text: &'a str,
    icon: Option<Icon>,
    kind: ButtonKind,
    width: Option<f32>,
    height: f32,
    copied: bool,
    selected: bool,
}

fn dispatch_button(ui: &mut egui::Ui, spec: ButtonSpec<'_>) -> Response {
    let p = palette(ui);
    let enabled = ui.is_enabled();
    let font_size = match spec.kind {
        ButtonKind::Action(_) | ButtonKind::Workspace => 11.0,
        ButtonKind::Theme | ButtonKind::Nav => 12.0,
        _ => 12.0,
    };
    let font = FontId::proportional(font_size);
    let measured = ui.painter().layout_no_wrap(spec.text.to_owned(), font.clone(), p.text);
    let pad_x = match spec.kind {
        ButtonKind::Workspace => 8.0,
        ButtonKind::Action(_) => 12.0,
        _ => 12.0,
    };
    let icon_size = if spec.icon.is_some() { 14.0 } else { 0.0 };
    let gap = if spec.icon.is_some() { 4.0 } else { 0.0 };
    let content_w = measured.size().x + icon_size + gap;
    let float_w = (content_w + pad_x * 2.0).max(spec.width.unwrap_or(0.0));
    let height = spec.height;
    let (rect, response) = ui.allocate_exact_size(Vec2::new(float_w, height), Sense::click());

    let hover_target = response.hovered() && enabled;
    let press_target = response.is_pointer_button_down_on() && enabled;
    let focus_target = response.has_focus();
    let hover = ui.ctx().animate_bool_with_time_and_easing(
        response.id.with("hover"), hover_target, MOTION_FAST, ease,
    );
    let press = ui.ctx().animate_bool_with_time_and_easing(
        response.id.with("press"), press_target, 0.08, ease,
    );
    let focus = ui.ctx().animate_bool_with_time_and_easing(
        response.id.with("focus"), focus_target, MOTION_FAST, ease,
    );

    let (fill, fill_hover, stroke, stroke_hover, fg, fg_hover) = match spec.kind {
        ButtonKind::Toolbar => (
            Color32::TRANSPARENT, p.hover, p.border, p.border_strong, p.text, p.text,
        ),
        ButtonKind::KeyToggle => (
            Color32::TRANSPARENT, p.hover, p.border, p.border_strong, p.text_secondary, p.text,
        ),
        ButtonKind::Theme => {
            if spec.selected {
                (p.text, p.text, p.text, p.text, p.base, p.base)
            } else {
                (Color32::TRANSPARENT, p.hover, p.border, p.border_strong, p.text, p.text)
            }
        }
        ButtonKind::Nav => {
            if spec.selected {
                (p.accent_muted, p.accent_muted, p.accent, p.accent_hover, p.accent, p.accent_hover)
            } else {
                (Color32::TRANSPARENT, p.hover, p.border, p.border_strong, p.text_secondary, p.text)
            }
        }
        ButtonKind::Workspace => {
            if spec.copied {
                (p.success_muted, p.success_muted, p.success, p.success, p.success, p.success)
            } else {
                (Color32::TRANSPARENT, p.hover, p.border, p.accent, p.text_tertiary, p.accent)
            }
        }
        ButtonKind::Action(ActionKind::Default) => (
            Color32::TRANSPARENT, p.hover, p.border, p.border_strong, p.text_secondary, p.text,
        ),
        ButtonKind::Action(ActionKind::Primary) => (
            Color32::TRANSPARENT, p.accent_muted, p.accent, p.accent_hover, p.accent, p.accent_hover,
        ),
        ButtonKind::Action(ActionKind::Danger) => (
            Color32::TRANSPARENT, p.danger_muted, p.danger, p.danger, p.danger, p.danger,
        ),
        ButtonKind::Action(ActionKind::Pausing) => (
            Color32::TRANSPARENT, Color32::TRANSPARENT, p.warning, p.warning, p.warning, p.warning,
        ),
    };

    let paint_rect = rect.shrink(press * 1.2);
    let radius = match spec.kind {
        ButtonKind::Workspace => CornerRadius::same(RADIUS_SM),
        ButtonKind::Action(_) => CornerRadius::same(RADIUS_MD),
        ButtonKind::Theme => CornerRadius::same(RADIUS_MD),
        _ => CornerRadius::same(RADIUS_MD),
    };
    let base_fill = if spec.selected && matches!(spec.kind, ButtonKind::Theme | ButtonKind::Nav) {
        fill
    } else if fill.a() == 0 {
        alpha(fill_hover, hover)
    } else {
        blend(fill, fill_hover, hover)
    };
    let fill_color = if enabled {
        if press_target || press > 0.0 {
            match spec.kind {
                ButtonKind::Theme | ButtonKind::Workspace | ButtonKind::Nav => base_fill,
                ButtonKind::Toolbar => blend(base_fill, p.active, press),
                _ => blend(base_fill, p.hover, press),
            }
        } else {
            base_fill
        }
    } else {
        Color32::TRANSPARENT
    };
    let mut border_color = blend(stroke, stroke_hover, hover);
    if focus > 0.0 {
        border_color = blend(border_color, p.accent, focus * 0.7);
    }
    if !enabled {
        border_color = alpha(p.border, 0.8);
    }
    let text_color = if !enabled {
        match spec.kind {
            ButtonKind::Action(ActionKind::Pausing) => alpha(p.warning, 0.5),
            _ => p.text_disabled,
        }
    } else if spec.selected && matches!(spec.kind, ButtonKind::Theme | ButtonKind::Nav) {
        fg
    } else if spec.kind == ButtonKind::Workspace && spec.copied {
        p.success
    } else {
        blend(fg, fg_hover, hover)
    };
    ui.painter().rect(
        paint_rect,
        radius,
        fill_color,
        Stroke::new(1.0, border_color),
        StrokeKind::Inside,
    );
    if focus > 0.0 {
        ui.painter().rect_stroke(
            rect.expand(1.5),
            radius,
            Stroke::new(1.0, alpha(p.accent, 0.55 * focus)),
            StrokeKind::Outside,
        );
    }
    let content_rect = paint_rect;
    let total_w = content_w;
    let start_x = content_rect.center().x - total_w / 2.0;
    if let Some(icon_kind) = spec.icon {
        let icon_rect = Rect::from_center_size(
            Pos2::new(start_x + icon_size / 2.0, content_rect.center().y),
            Vec2::splat(icon_size),
        );
        paint_icon(ui.painter(), icon_rect, icon_kind, text_color, icon_size);
    }
    ui.painter().text(
        Pos2::new(start_x + icon_size + gap, content_rect.center().y),
        egui::Align2::LEFT_CENTER,
        spec.text,
        font,
        text_color,
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, spec.text));
    response
}

pub fn button(ui: &mut egui::Ui, text: &str) -> Response {
    dispatch_button(ui, ButtonSpec { text, icon: None, kind: ButtonKind::Toolbar, width: None, height: BUTTON_HEIGHT, copied: false, selected: false })
}

pub fn button_icon(ui: &mut egui::Ui, kind: Icon, text: &str) -> Response {
    dispatch_button(ui, ButtonSpec { text, icon: Some(kind), kind: ButtonKind::Toolbar, width: None, height: BUTTON_HEIGHT, copied: false, selected: false })
}

pub fn secondary(ui: &mut egui::Ui, text: &str) -> Response {
    dispatch_button(ui, ButtonSpec { text, icon: None, kind: ButtonKind::KeyToggle, width: None, height: CONTROL, copied: false, selected: false })
}

pub fn primary(ui: &mut egui::Ui, text: &str) -> Response {
    dispatch_button(ui, ButtonSpec { text, icon: None, kind: ButtonKind::Action(ActionKind::Primary), width: None, height: CONTROL, copied: false, selected: false })
}

pub fn action_button(ui: &mut egui::Ui, text: &str, kind: ActionKind) -> Response {
    dispatch_button(ui, ButtonSpec { text, icon: None, kind: ButtonKind::Action(kind), width: None, height: ACTION_HEIGHT, copied: false, selected: false })
}

pub fn ws_button(ui: &mut egui::Ui, text: &str, copied: bool) -> Response {
    dispatch_button(ui, ButtonSpec { text, icon: None, kind: ButtonKind::Workspace, width: None, height: SMALL_BUTTON_HEIGHT, copied, selected: false })
}

pub fn ws_icon_button(ui: &mut egui::Ui, kind: Icon) -> Response {
    dispatch_button(ui, ButtonSpec { text: "", icon: Some(kind), kind: ButtonKind::Workspace, width: Some(24.0), height: SMALL_BUTTON_HEIGHT, copied: false, selected: false })
}

pub fn theme_button(ui: &mut egui::Ui, text: &str, width: f32, selected: bool) -> Response {
    dispatch_button(ui, ButtonSpec { text, icon: None, kind: ButtonKind::Theme, width: Some(width), height: 32.0, copied: false, selected })
}

/// Full-width navigation entry used at the bottom of the sidebar.
pub fn nav_button(ui: &mut egui::Ui, kind: Icon, text: &str, selected: bool) -> Response {
    let width = ui.available_width();
    dispatch_button(ui, ButtonSpec { text, icon: Some(kind), kind: ButtonKind::Nav, width: Some(width), height: 34.0, copied: false, selected })
}

pub fn status(ui: &mut egui::Ui, label: &str, color: Color32) -> Response {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        let (dot_rect, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
        ui.painter().circle_filled(dot_rect.center(), 3.0, color);
        ui.label(RichText::new(label).size(11.0).color(color))
    })
    .inner
}

pub fn field(ui: &mut egui::Ui, label: &str, add: impl FnOnce(&mut egui::Ui)) {
    let p = palette(ui);
    ui.vertical(|ui| {
        ui.label(RichText::new(label).size(11.0).strong().color(p.text_secondary));
        ui.add_space(SPACE_2);
        add(ui);
        ui.add_space(SPACE_6);
    });
}

pub fn field_hint(ui: &mut egui::Ui, text: &str) {
    let p = palette(ui);
    ui.add_space(SPACE_2);
    ui.add(egui::Label::new(RichText::new(text).size(11.0).color(p.text_tertiary)).wrap());
}

pub fn section_divider(ui: &mut egui::Ui, text: &str) {
    let p = palette(ui);
    ui.add_space(SPACE_2);
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 20.0), Sense::hover());
    let galley = ui.painter().layout_no_wrap(text.to_owned(), FontId::proportional(11.0), p.text_secondary);
    let center = rect.center();
    let half_gap = galley.size().x / 2.0 + 12.0;
    let stroke = Stroke::new(1.0, p.border);
    ui.painter().line_segment([Pos2::new(rect.left(), center.y), Pos2::new(center.x - half_gap, center.y)], stroke);
    ui.painter().line_segment([Pos2::new(center.x + half_gap, center.y), Pos2::new(rect.right(), center.y)], stroke);
    ui.painter().galley(
        Pos2::new(center.x - galley.size().x / 2.0, center.y - galley.size().y / 2.0),
        galley,
        p.text_secondary,
    );
    ui.add_space(SPACE_6);
}

pub fn text_input(ui: &mut egui::Ui, value: &mut String, hint: &str) -> Response {
    ui.add(
        egui::TextEdit::singleline(value)
            .hint_text(RichText::new(hint).color(palette(ui).text_disabled))
            .desired_width(f32::INFINITY),
    )
}

pub fn password_input(ui: &mut egui::Ui, value: &mut String, hint: &str) -> Response {
    ui.add(
        egui::TextEdit::singleline(value)
            .password(true)
            .hint_text(RichText::new(hint).color(palette(ui).text_disabled))
            .desired_width(f32::INFINITY),
    )
}

pub fn multiline_input(ui: &mut egui::Ui, value: &mut String, hint: &str, rows: usize) -> Response {
    ui.add(
        egui::TextEdit::multiline(value)
            .hint_text(RichText::new(hint).color(palette(ui).text_disabled))
            .desired_width(f32::INFINITY)
            .desired_rows(rows),
    )
}

pub fn search_input(ui: &mut egui::Ui, value: &mut String) -> Response {
    let p = palette(ui);
    let response = ui.add(
        egui::TextEdit::singleline(value)
            .hint_text(RichText::new("搜索").color(p.text_disabled))
            .margin(Margin { left: 30, right: 8, top: 6, bottom: 6 })
            .desired_width(f32::INFINITY),
    );
    let rect = response.rect;
    paint_icon(
        ui.painter(),
        Rect::from_center_size(Pos2::new(rect.left() + 16.0, rect.center().y), Vec2::splat(13.0)),
        Icon::Search,
        p.text_disabled,
        13.0,
    );
    response
}

pub fn muted(ui: &mut egui::Ui, text: &str) {
    let p = palette(ui);
    ui.label(RichText::new(text).size(12.0).color(p.text_tertiary));
}

