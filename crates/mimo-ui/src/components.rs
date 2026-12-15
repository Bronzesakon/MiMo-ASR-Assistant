use eframe::egui::{self, Color32, CornerRadius, Margin, RichText, Sense, Stroke};
use crate::design::{self, Palette, CONTROL};
use mimo_core::TaskStatus;

fn palette(ui: &egui::Ui) -> Palette {
    design::current_palette(ui)
}

pub fn primary(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let p = palette(ui);
    ui.scope(|ui| {
        let widgets = &mut ui.visuals_mut().widgets;
        widgets.inactive.fg_stroke = Stroke::new(1.0, Color32::WHITE);
        widgets.inactive.bg_stroke = Stroke::new(1.0, p.accent_hover);
        widgets.inactive.weak_bg_fill = p.accent;
        widgets.hovered.fg_stroke = Stroke::new(1.0, Color32::WHITE);
        widgets.hovered.bg_stroke = Stroke::new(1.0, p.accent_hover);
        widgets.hovered.weak_bg_fill = p.accent_hover;
        widgets.active.fg_stroke = Stroke::new(1.0, Color32::WHITE);
        widgets.active.bg_stroke = Stroke::new(1.0, p.accent_hover);
        widgets.active.weak_bg_fill = p.accent_hover;
        ui.add(egui::Button::new(RichText::new(text).color(Color32::WHITE)).min_size(egui::vec2(0.0, CONTROL)))
    })
    .inner
}

pub fn secondary(ui: &mut egui::Ui, text: &str) -> egui::Response {
    ui.add(egui::Button::new(text).min_size(egui::vec2(0.0, CONTROL)))
}

pub fn danger(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let p = palette(ui);
    ui.scope(|ui| {
        let widgets = &mut ui.visuals_mut().widgets;
        widgets.inactive.fg_stroke = Stroke::new(1.0, Color32::WHITE);
        widgets.inactive.bg_stroke = Stroke::new(1.0, p.danger);
        widgets.inactive.weak_bg_fill = p.danger;
        widgets.hovered.fg_stroke = Stroke::new(1.0, Color32::WHITE);
        widgets.hovered.bg_stroke = Stroke::new(1.0, p.danger);
        widgets.hovered.weak_bg_fill = p.danger;
        widgets.active.fg_stroke = Stroke::new(1.0, Color32::WHITE);
        widgets.active.bg_stroke = Stroke::new(1.0, p.danger);
        widgets.active.weak_bg_fill = p.danger;
        ui.add(egui::Button::new(RichText::new(text).color(Color32::WHITE)).min_size(egui::vec2(0.0, CONTROL)))
    })
    .inner
}

pub fn tab(ui: &mut egui::Ui, selected: bool, text: &str) -> egui::Response {
    let p = palette(ui);
    ui.scope(|ui| {
        let visuals = ui.visuals_mut();
        visuals.selection.bg_fill = p.accent_soft;
        visuals.selection.stroke = Stroke::new(1.0, p.text);
        ui.selectable_label(selected, RichText::new(text).size(13.5))
    })
    .inner
}

pub fn heading(ui: &mut egui::Ui, text: &str) {
    ui.add_space(8.0);
    ui.label(RichText::new(text).strong().size(13.5));
    ui.add_space(2.0);
}

pub fn field(ui: &mut egui::Ui, label: &str, add: impl FnOnce(&mut egui::Ui)) {
    let p = palette(ui);
    ui.horizontal(|ui| {
        ui.allocate_ui_with_layout(egui::vec2(132.0, CONTROL), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.label(RichText::new(label).color(p.muted));
        });
        add(ui);
    });
}

pub fn status(ui: &mut egui::Ui, label: &str, color: Color32) {
    let background = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 26);
    egui::Frame::new()
        .fill(background)
        .corner_radius(CornerRadius::same(255))
        .inner_margin(Margin::symmetric(8, 3))
        .show(ui, |ui| {
            ui.label(RichText::new(label).size(11.5).color(color));
        });
}

pub fn task_status_color(palette: &Palette, status: TaskStatus) -> Color32 {
    match status {
        TaskStatus::Completed => palette.success,
        TaskStatus::Failed => palette.danger,
        TaskStatus::Paused | TaskStatus::Pausing => palette.warning,
        TaskStatus::Queued | TaskStatus::Processing | TaskStatus::Transcribing | TaskStatus::Polishing | TaskStatus::Cancelling => palette.accent_text,
        TaskStatus::Waiting | TaskStatus::Cancelled => palette.muted,
    }
}

pub fn empty(ui: &mut egui::Ui, title: &str, description: &str, action: impl FnOnce(&mut egui::Ui)) {
    let p = palette(ui);
    let available = ui.available_size();
    ui.allocate_ui_with_layout(available, egui::Layout::centered_and_justified(egui::Direction::TopDown), |ui| {
        ui.vertical_centered(|ui| {
            ui.label(RichText::new(title).size(20.0).strong());
            ui.add_space(6.0);
            ui.label(RichText::new(description).size(13.0).color(p.muted));
            ui.add_space(14.0);
            action(ui);
        });
    });
}

pub fn drop_zone(ui: &mut egui::Ui) -> egui::Response {
    let p = palette(ui);
    let size = egui::vec2(ui.available_width(), 64.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let active = response.hovered() || response.has_focus();
    let fill = if active { p.hover } else { p.panel_alt };
    let border = if active { p.accent_text } else { p.border };
    ui.painter().rect(rect, CornerRadius::same(8), fill, Stroke::new(1.0, border), egui::StrokeKind::Inside);
    ui.painter().text(
        rect.center() + egui::vec2(0.0, -8.0),
        egui::Align2::CENTER_CENTER,
        "拖入音频或视频",
        egui::FontId::proportional(13.0),
        if active { p.text } else { p.muted },
    );
    ui.painter().text(
        rect.center() + egui::vec2(0.0, 10.0),
        egui::Align2::CENTER_CENTER,
        "或点击导入",
        egui::FontId::proportional(11.5),
        p.muted,
    );
    response
}

pub fn muted(ui: &mut egui::Ui, text: &str) {
    let p = palette(ui);
    ui.label(RichText::new(text).color(p.muted));
}

pub fn is_narrow(ui: &egui::Ui) -> bool {
    ui.available_width() < 760.0
}
