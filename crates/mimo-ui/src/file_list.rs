use crate::{components, design};
use eframe::egui::{self, RichText};
use mimo_core::{TaskStatus, TaskSummary};

#[derive(Default)]
pub struct FileList {
    search: String,
}

pub enum Action {
    Import,
    Select(String),
    Remove(String),
}

pub fn label(status: TaskStatus) -> &'static str {
    match status {
        TaskStatus::Waiting => "待转写",
        TaskStatus::Queued => "排队中",
        TaskStatus::Processing => "准备中",
        TaskStatus::Transcribing => "转写中",
        TaskStatus::Pausing => "暂停中",
        TaskStatus::Paused => "已暂停",
        TaskStatus::Polishing => "规整中",
        TaskStatus::Cancelling => "取消中",
        TaskStatus::Completed => "已完成",
        TaskStatus::Failed => "失败",
        TaskStatus::Cancelled => "已取消",
    }
}

pub fn active(status: TaskStatus) -> bool {
    matches!(status, TaskStatus::Queued | TaskStatus::Processing | TaskStatus::Transcribing | TaskStatus::Pausing | TaskStatus::Polishing | TaskStatus::Cancelling)
}

pub fn duration(ms: u64) -> String {
    let seconds = ms / 1000;
    if seconds >= 3600 {
        format!("{}:{:02}:{:02}", seconds / 3600, (seconds / 60) % 60, seconds % 60)
    } else {
        format!("{}:{:02}", seconds / 60, seconds % 60)
    }
}

impl FileList {
    pub fn show(&mut self, ui: &mut egui::Ui, files: &[TaskSummary], selected: &str) -> Vec<Action> {
        let mut actions = Vec::new();
        ui.horizontal(|ui| {
            ui.strong("文件");
            components::muted(ui, &files.len().to_string());
        });
        ui.add(egui::TextEdit::singleline(&mut self.search).hint_text("搜索文件").desired_width(f32::INFINITY));
        let query = self.search.trim().to_lowercase();
        let visible: Vec<_> = files.iter().filter(|f| matches_query(f, &query)).collect();
        let height = (ui.available_height() - 68.0).max(36.0);
        let palette = design::palette(ui.ctx(), design::Theme::System);
        egui::ScrollArea::vertical().id_salt("file-list").max_height(height).auto_shrink([false, false])
            .show_rows(ui, 68.0, visible.len(), |ui, range| {
                for index in range {
                    let file = visible[index];
                    let id = file.id.as_str();
                    let name = file.name.as_deref().or(file.filename.as_deref()).unwrap_or("未命名");
                    let status = file.status.unwrap_or(TaskStatus::Waiting);
                    ui.push_id(id, |ui| {
                        let mut row = egui::Button::selectable(id == selected, "").min_size(egui::vec2(ui.available_width(), 66.0));
                        if id == selected { row = row.fill(palette.panel_alt); }
                        let response = ui.add(row);
                        let content = response.rect.shrink2(egui::vec2(10.0, 7.0));
                        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(content).layout(egui::Layout::top_down(egui::Align::Min)));
                        child.spacing_mut().item_spacing.y = 3.0;
                        child.add(egui::Label::new(RichText::new(name).strong()).truncate());
                        child.horizontal(|ui| {
                            let color = match status {
                                TaskStatus::Completed => palette.success,
                                TaskStatus::Failed => palette.danger,
                                TaskStatus::Paused | TaskStatus::Pausing => palette.warning,
                                status if active(status) => palette.accent,
                                _ => palette.muted,
                            };
                            ui.label(RichText::new(label(status)).small().color(color));
                            if status == TaskStatus::Transcribing {
                                ui.label(RichText::new(format!("{}%", file.progress.unwrap_or(0))).small().color(palette.muted));
                            } else if file.duration_ms > 0 {
                                ui.label(RichText::new(duration(file.duration_ms)).small().color(palette.muted));
                            }
                        });
                        if active(status) {
                            let progress = file.progress.unwrap_or(0).clamp(0, 100) as f32 / 100.0;
                            child.add(egui::ProgressBar::new(progress).desired_height(2.0).animate(false));
                        }
                        response.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListBoxOption, true, id == selected, format!("{} {}", name, label(status))));
                        if response.clicked() { actions.push(Action::Select(id.into())); }
                        response.context_menu(|ui| {
                            if ui.button("查看文件").clicked() { actions.push(Action::Select(id.into())); ui.close(); }
                            if ui.button("移除记录").clicked() { actions.push(Action::Remove(id.into())); ui.close(); }
                        });
                        response.on_hover_ui(|ui| {
                            ui.label(name);
                            if let Some(error) = file.error.as_deref().filter(|s| !s.is_empty()) { ui.label(error); }
                        });
                    });
                }
            });
        if visible.is_empty() && !query.is_empty() { components::muted(ui, "没有匹配的文件"); }
        if components::drop_zone(ui).clicked() { actions.push(Action::Import); }
        actions
    }
}

fn matches_query(file: &TaskSummary, query: &str) -> bool {
    query.is_empty() || file.name.as_deref().or(file.filename.as_deref()).unwrap_or_default().to_lowercase().contains(query)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mimo_core::TaskSource;

    fn summary(name: &str) -> TaskSummary {
        TaskSummary {
            id: "one".into(), name: Some(name.into()), filename: Some(name.into()), source: TaskSource::Manual,
            status: Some(TaskStatus::Completed), progress: Some(100), polish_stage: None, error: None,
            model: String::new(), duration_ms: 0, paths: Vec::new(),
        }
    }

    #[test]
    fn search_and_duration_are_predictable() {
        let file = summary("会议 Test.wav");
        assert!(matches_query(&file, "test"));
        assert!(matches_query(&file, "会议"));
        assert!(!matches_query(&file, "other"));
        assert_eq!(duration(3_661_000), "1:01:01");
        assert_eq!(duration(12_650), "0:12");
    }

    #[test]
    fn all_transition_states_have_labels() {
        for status in [TaskStatus::Waiting, TaskStatus::Queued, TaskStatus::Processing, TaskStatus::Transcribing, TaskStatus::Pausing, TaskStatus::Paused, TaskStatus::Polishing, TaskStatus::Cancelling, TaskStatus::Completed, TaskStatus::Failed, TaskStatus::Cancelled] {
            assert_ne!(label(status), "状态未知");
        }
        assert!(!active(TaskStatus::Paused));
        assert!(active(TaskStatus::Queued));
    }
}
