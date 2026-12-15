use eframe::egui::{self, Color32, RichText, Sense, Stroke};
use crate::design::{self, Palette, CONTROL};

fn palette(ui: &egui::Ui) -> Palette {
    design::palette(ui.ctx(), if ui.visuals().dark_mode { design::Theme::Dark } else { design::Theme::Light })
}

pub fn primary(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let p = palette(ui);
    ui.add(egui::Button::new(RichText::new(text).color(Color32::WHITE)).fill(p.accent).min_size(egui::vec2(0.0, CONTROL)))
}

pub fn secondary(ui: &mut egui::Ui, text: &str) -> egui::Response {
    ui.add(egui::Button::new(text).min_size(egui::vec2(0.0, CONTROL)))
}

pub fn danger(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let p = palette(ui);
    ui.add(egui::Button::new(RichText::new(text).color(Color32::WHITE)).fill(p.danger).min_size(egui::vec2(0.0, CONTROL)))
}

pub fn icon_button(ui: &mut egui::Ui, icon: &str, tooltip: &str) -> egui::Response {
    ui.add_sized([CONTROL, CONTROL], egui::Button::new(icon)).on_hover_text(tooltip)
}

pub fn heading(ui: &mut egui::Ui, text: &str) {
    ui.add_space(4.0);
    ui.label(RichText::new(text).strong().size(14.0));
    ui.add_space(2.0);
}

pub fn field(ui: &mut egui::Ui, label: &str, add: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal(|ui| {
        ui.allocate_ui_with_layout(egui::vec2(132.0, CONTROL), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.label(label);
        });
        add(ui);
    });
}

pub fn status(ui: &mut egui::Ui, label: &str, color: Color32) {
    ui.horizontal(|ui| {
        ui.painter().circle_filled(ui.cursor().left_center(), 3.0, color);
        ui.add_space(8.0);
        ui.label(label);
    });
}

pub fn empty(ui: &mut egui::Ui, title: &str, action: impl FnOnce(&mut egui::Ui)) {
    let available = ui.available_size();
    ui.allocate_ui_with_layout(available, egui::Layout::centered_and_justified(egui::Direction::TopDown), |ui| {
        ui.vertical_centered(|ui| {
            ui.label(RichText::new(title).size(18.0).strong());
            ui.add_space(12.0);
            action(ui);
        });
    });
}

pub fn drop_zone(ui: &mut egui::Ui) -> egui::Response {
    let size = egui::vec2(ui.available_width(), 56.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let p = palette(ui);
    ui.painter().rect_stroke(rect, 4.0, Stroke::new(1.0, p.border), egui::StrokeKind::Inside);
    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, "拖入音频或视频", egui::FontId::proportional(13.0), p.muted);
    response
}

pub fn muted(ui: &mut egui::Ui, text: &str) {
    let p = palette(ui);
    ui.label(RichText::new(text).color(p.muted));
}

pub fn is_narrow(ui: &egui::Ui) -> bool {
    ui.available_width() < 760.0
}
