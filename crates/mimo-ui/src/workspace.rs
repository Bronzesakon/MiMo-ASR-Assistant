use crate::{components, design, markdown::MarkdownView};
use eframe::egui::{self, RichText};
use mimo_core::{TaskDetail, TaskStatus};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskAction { Pause, Resume, Retry, Cancel }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Import,
    Task(TaskAction),
    Polish,
    CancelPolish,
    Export(&'static str, &'static str),
    Remove,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Tab {
    #[default]
    Original,
    Polished,
    Timeline,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Confirmation {
    Retry,
    Remove,
}

struct TextPane {
    markdown: MarkdownView,
    formatted: bool,
    follow: bool,
    bottom: bool,
}

impl Default for TextPane {
    fn default() -> Self {
        Self { markdown: MarkdownView::default(), formatted: true, follow: true, bottom: false }
    }
}

impl TextPane {
    fn show(&mut self, ui: &mut egui::Ui, file: &str, field: &'static str, title: &str, text: &str) {
        let p = design::current_palette(ui);
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(title).strong().size(13.5));
            if components::tab(ui, self.formatted, "Markdown").clicked() {
                self.formatted = true;
            }
            if components::tab(ui, !self.formatted, "纯文本").clicked() {
                self.formatted = false;
            }
            if !self.follow && ui.small_button("回到底部").clicked() {
                self.follow = true;
                self.bottom = true;
            }
        });
        self.markdown.update(text);
        let mut scroll = egui::ScrollArea::vertical()
            .id_salt(("workspace-text", file, field))
            .auto_shrink([false, false])
            .stick_to_bottom(self.follow);
        if std::mem::take(&mut self.bottom) {
            scroll = scroll.vertical_scroll_offset(f32::MAX);
        }
        let result = scroll.show_viewport(ui, |ui, viewport| {
            if text.is_empty() {
                ui.add_space(24.0);
                ui.vertical_centered(|ui| {
                    ui.label(RichText::new(if field == "text" { "转写结果将在这里显示" } else { "规整结果将在这里显示" }).size(13.0).color(p.muted));
                });
            } else {
                self.markdown.show_viewport(ui, viewport, self.formatted, text);
            }
        });
        self.follow = near_bottom(result.content_size.y, result.inner_rect.height(), result.state.clamped_offset().y);
    }
}

fn near_bottom(content: f32, visible: f32, offset: f32) -> bool {
    content - visible - offset <= 28.0
}

#[derive(Default)]
pub struct Workspace {
    file: String,
    original: TextPane,
    polished: TextPane,
    tab: Tab,
    single: bool,
    confirmation: Option<Confirmation>,
}

#[derive(Debug, PartialEq, Eq)]
struct Controls {
    primary: Option<(&'static str, Action)>,
    cancel: Option<Action>,
    retry: bool,
    polish: bool,
}

fn controls(status: TaskStatus, has_text: bool, pending: bool) -> Controls {
    if pending {
        return Controls { primary: None, cancel: None, retry: false, polish: false };
    }
    let idle = matches!(status, TaskStatus::Waiting | TaskStatus::Completed | TaskStatus::Failed | TaskStatus::Cancelled);
    let primary = match status {
        TaskStatus::Transcribing => Some(("暂停", Action::Task(TaskAction::Pause))),
        TaskStatus::Paused => Some(("恢复转写", Action::Task(TaskAction::Resume))),
        _ if idle && !has_text => Some((if status == TaskStatus::Waiting { "开始转写" } else { "重试转写" }, Action::Task(TaskAction::Retry))),
        _ => None,
    };
    let cancel = match status {
        TaskStatus::Polishing => Some(Action::CancelPolish),
        TaskStatus::Queued | TaskStatus::Processing | TaskStatus::Transcribing | TaskStatus::Pausing | TaskStatus::Paused => Some(Action::Task(TaskAction::Cancel)),
        _ => None,
    };
    Controls { primary, cancel, retry: idle && has_text, polish: idle && has_text }
}

fn status_label(status: TaskStatus) -> &'static str {
    match status {
        TaskStatus::Waiting => "待转写", TaskStatus::Queued => "排队中", TaskStatus::Processing => "处理中",
        TaskStatus::Transcribing => "转写中", TaskStatus::Pausing => "暂停中", TaskStatus::Paused => "已暂停",
        TaskStatus::Polishing => "规整中", TaskStatus::Completed => "已完成", TaskStatus::Failed => "失败",
        TaskStatus::Cancelled => "已取消", TaskStatus::Cancelling => "取消中",
    }
}

fn time(ms: u64) -> String {
    format!("{:02}:{:02}:{:02}.{:03}", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000)
}

fn range(start: Option<u64>, end: Option<u64>) -> String {
    match (start, end) {
        (Some(start), Some(end)) => format!("{} - {}", time(start), time(end)),
        (Some(start), None) => format!("{} - 未提供", time(start)),
        _ => "未提供时间".into(),
    }
}

impl Workspace {
    pub fn show(&mut self, ui: &mut egui::Ui, record: Option<&TaskDetail>, pending: bool) -> Vec<Action> {
        let mut actions = Vec::new();
        let Some(record) = record.filter(|record| !record.summary.id.is_empty()) else {
            self.confirmation = None;
            components::empty(ui, "选择一份录音", "从文件列表选择记录，查看原文、规整稿与时间轴，或导入新的音视频文件。", |ui| {
                if components::primary(ui, "导入文件").clicked() {
                    actions.push(Action::Import);
                }
            });
            return actions;
        };
        let file = record.summary.id.as_str();
        if self.file != file {
            self.file.clear();
            self.file.push_str(file);
            self.original = TextPane::default();
            self.polished = TextPane::default();
            self.tab = Tab::Original;
            self.confirmation = None;
        }
        ui.set_min_width(0.0);
        ui.set_max_width(ui.available_width());
        let text = record.text.as_deref().unwrap_or_default();
        let polished = record.polished_text.as_deref().unwrap_or_default();
        let status = record.summary.status.unwrap_or(TaskStatus::Waiting);
        let state = controls(status, !text.is_empty(), pending);
        let p = design::current_palette(ui);
        ui.add_space(2.0);
        ui.add(egui::Label::new(RichText::new(record.summary.name.as_deref().unwrap_or("未命名文件")).size(21.0).strong()).truncate());
        ui.horizontal_wrapped(|ui| {
            components::status(ui, status_label(status), components::task_status_color(&p, status));
            if record.summary.duration_ms > 0 {
                ui.label(RichText::new(time(record.summary.duration_ms)).size(12.0).color(p.muted));
            } else {
                ui.label(RichText::new("时长未提供").size(12.0).color(p.muted));
            }
            let model = record.summary.model.as_str();
            if !model.is_empty() { ui.add(egui::Label::new(RichText::new(model).size(12.0).color(p.muted)).wrap()); }
            if pending { ui.spinner(); }
        });
        ui.add_space(2.0);
        ui.horizontal_wrapped(|ui| {
            if let Some((label, action)) = state.primary {
                if components::primary(ui, label).clicked() { actions.push(action); }
            }
            if state.polish && components::secondary(ui, if polished.is_empty() { "规整文稿" } else { "重新规整" }).clicked() {
                actions.push(Action::Polish);
            }
            if let Some(action) = state.cancel {
                if components::secondary(ui, if action == Action::CancelPolish { "取消规整" } else { "取消任务" }).clicked() { actions.push(action); }
            }
            if !text.is_empty() && components::secondary(ui, "复制原文").clicked() { ui.ctx().copy_text(text.to_owned()); }
            if !polished.is_empty() && components::secondary(ui, "复制规整稿").clicked() { ui.ctx().copy_text(polished.to_owned()); }
            ui.menu_button("导出", |ui| {
                for (field, label, available) in [("text", "原文", !text.is_empty()), ("polished_text", "规整稿", !polished.is_empty())] {
                    for (format, suffix) in [("txt", "TXT"), ("md", "Markdown")] {
                        if ui.add_enabled(available, egui::Button::new(format!("{label} · {suffix}"))).clicked() {
                            actions.push(Action::Export(format, field));
                            ui.close();
                        }
                    }
                }
                ui.separator();
                if ui.button("完整记录 · JSON").clicked() { actions.push(Action::Export("json", "")); ui.close(); }
            });
            ui.menu_button("更多", |ui| {
                if ui.add_enabled(state.retry, egui::Button::new("重新转写…")).clicked() {
                    self.confirmation = Some(Confirmation::Retry);
                    ui.close();
                }
                if ui.add_enabled(!pending, egui::Button::new("移除记录…")).clicked() {
                    self.confirmation = Some(Confirmation::Remove);
                    ui.close();
                }
            });
        });
        if matches!(status, TaskStatus::Processing | TaskStatus::Transcribing | TaskStatus::Pausing) {
            if let Some(progress) = record.summary.progress {
                ui.add_space(2.0);
                ui.add(egui::ProgressBar::new((progress as f32 / 100.0).clamp(0.0, 1.0)).desired_height(4.0).fill(p.accent).show_percentage());
            }
        }
        if let Some(error) = record.summary.error.as_deref().filter(|error| !error.is_empty()) {
            ui.add_space(2.0);
            let background = egui::Color32::from_rgba_unmultiplied(p.danger.r(), p.danger.g(), p.danger.b(), 26);
            egui::Frame::new().fill(background).corner_radius(egui::CornerRadius::same(8)).inner_margin(egui::Margin::symmetric(10, 7)).show(ui, |ui| {
                ui.add(egui::Label::new(RichText::new(error).color(ui.visuals().error_fg_color)).wrap());
            });
        }
        ui.add_space(4.0);
        ui.separator();
        let has_polished = !polished.is_empty() || status == TaskStatus::Polishing;
        let narrow = components::is_narrow(ui);
        ui.horizontal_wrapped(|ui| {
            if components::tab(ui, self.tab == Tab::Original, "原文").clicked() { self.tab = Tab::Original; }
            let polished_clicked = ui.add_enabled_ui(has_polished, |ui| components::tab(ui, self.tab == Tab::Polished, "规整稿")).inner.clicked();
            if polished_clicked { self.tab = Tab::Polished; }
            if components::tab(ui, self.tab == Tab::Timeline, "时间轴").clicked() { self.tab = Tab::Timeline; }
            if has_polished && !narrow {
                ui.add_space(4.0);
                if components::tab(ui, !self.single, "对照").clicked() { self.single = false; }
                if components::tab(ui, self.single, "单栏").clicked() { self.single = true; }
            }
        });
        if self.tab == Tab::Polished && !has_polished { self.tab = Tab::Original; }
        if self.tab == Tab::Timeline {
            timeline(ui, file, record);
        } else if has_polished && !narrow && !self.single {
            ui.columns(2, |cols| {
                self.original.show(&mut cols[0], file, "text", "转写原文", text);
                self.polished.show(&mut cols[1], file, "polished_text", "规整文稿", polished);
            });
        } else if self.tab == Tab::Polished {
            self.polished.show(ui, file, "polished_text", "规整文稿", polished);
        } else {
            self.original.show(ui, file, "text", "转写原文", text);
        }
        if let Some(confirmation) = self.confirmation {
            let allowed = !pending && (confirmation == Confirmation::Remove || state.retry);
            let response = egui::Modal::new(egui::Id::unique(("workspace-confirm", file))).show(ui.ctx(), |ui| {
                ui.set_max_width(400.0);
                ui.heading(if confirmation == Confirmation::Retry { "重新转写这份录音？" } else { "移除这条记录？" });
                ui.add_space(4.0);
                ui.add(egui::Label::new(if confirmation == Confirmation::Retry {
                    "现有转写原文、规整稿和时间轴将被覆盖。建议先导出需要保留的结果。"
                } else {
                    "记录将从列表移除，进行中的任务会取消。磁盘上的源音视频文件不会删除。"
                }).wrap());
                ui.add_space(8.0);
                let mut result = None;
                ui.horizontal(|ui| {
                    if components::secondary(ui, "保留").clicked() { result = Some(false); }
                    if confirmation == Confirmation::Retry {
                        if ui.add_enabled_ui(allowed, |ui| components::primary(ui, "覆盖并重新转写")).inner.clicked() { result = Some(true); }
                    } else if ui.add_enabled_ui(allowed, |ui| components::danger(ui, "移除记录")).inner.clicked() {
                        result = Some(true);
                    }
                });
                result
            });
            if response.inner == Some(true) {
                actions.push(if confirmation == Confirmation::Retry { Action::Task(TaskAction::Retry) } else { Action::Remove });
                self.confirmation = None;
            } else if response.inner == Some(false) || response.should_close() || !allowed {
                self.confirmation = None;
            }
        }
        actions
    }
}

fn timeline(ui: &mut egui::Ui, file: &str, record: &TaskDetail) {
    egui::ScrollArea::vertical().id_salt(("workspace-timeline", file)).auto_shrink([false, false]).show(ui, |ui| {
        let usage = &record.usage;
        ui.horizontal_wrapped(|ui| {
            for (label, value) in [
                ("计费秒数", usage.duration.map(|value| value.to_string())),
                ("输入 tokens", usage.input_tokens.map(|value| value.to_string())),
                ("输出 tokens", usage.output_tokens.map(|value| value.to_string())),
                ("总 tokens", usage.total_tokens.map(|value| value.to_string())),
            ] {
                if let Some(value) = value { ui.weak(format!("{label} {value}")); }
            }
        });
        if record.chunks.is_empty() { ui.weak("此记录尚未提供句词时间轴"); return; }
        ui.weak("说话人编号仅在各自分片内有效。句词显示服务返回的毫秒时间，不补算缺失时间。");
        for (position, chunk) in record.chunks.iter().enumerate() {
            let title = format!("分片 {} · {}", chunk.index, range(Some(chunk.start_ms), Some(chunk.end_ms)));
            egui::CollapsingHeader::new(title).id_salt((file, "chunk", position)).default_open(true).show(ui, |ui| {
                for (key, sentence) in chunk.sentences.iter().enumerate() {
                    ui.horizontal_wrapped(|ui| {
                        ui.weak(range(Some(sentence.begin_time), sentence.end_time));
                        if let Some(speaker) = sentence.speaker_id { ui.strong(format!("说话人 {speaker}")); }
                    });
                    ui.add(egui::Label::new(sentence.text.as_str()).wrap().selectable(true));
                    if !sentence.words.is_empty() {
                        egui::CollapsingHeader::new("词级时间").id_salt((file, position, key)).show(ui, |ui| {
                            for word in &sentence.words {
                                ui.horizontal_wrapped(|ui| {
                                    ui.weak(range(word.begin_time, word.end_time));
                                    if let Some(speaker) = word.speaker_id { ui.label(format!("说话人 {speaker}")); }
                                    ui.add(egui::Label::new(format!("{}{}", word.text, word.punctuation)).wrap().selectable(true));
                                });
                            }
                        });
                    }
                    ui.add_space(6.0);
                }
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use mimo_core::{FlashUsage, PolishStage, TaskSource, TaskSummary};

    #[test]
    fn status_operation_matrix() {
        for status in [TaskStatus::Waiting, TaskStatus::Completed, TaskStatus::Failed, TaskStatus::Cancelled] {
            let state = controls(status, true, false);
            assert!(state.retry && state.polish);
            assert_eq!(state.cancel, None);
            assert_eq!(controls(status, false, false).primary.unwrap().1, Action::Task(TaskAction::Retry));
        }
        assert_eq!(controls(TaskStatus::Transcribing, true, false).primary.unwrap().1, Action::Task(TaskAction::Pause));
        assert_eq!(controls(TaskStatus::Paused, true, false).primary.unwrap().1, Action::Task(TaskAction::Resume));
        assert_eq!(controls(TaskStatus::Polishing, true, false).cancel, Some(Action::CancelPolish));
        for status in [TaskStatus::Queued, TaskStatus::Processing, TaskStatus::Transcribing, TaskStatus::Pausing, TaskStatus::Paused] {
            assert_eq!(controls(status, true, false).cancel, Some(Action::Task(TaskAction::Cancel)));
            assert!(!controls(status, true, false).retry);
        }
        for status in [TaskStatus::Waiting, TaskStatus::Queued, TaskStatus::Paused, TaskStatus::Polishing, TaskStatus::Completed, TaskStatus::Cancelling] {
            assert_eq!(controls(status, true, true), Controls { primary: None, cancel: None, retry: false, polish: false });
        }
    }

    #[test]
    fn bottom_tracking_and_real_milliseconds() {
        assert!(!near_bottom(2000.0, 500.0, 800.0));
        assert!(near_bottom(2000.0, 500.0, 1490.0));
        assert_eq!(time(3_661_234), "01:01:01.234");
        assert_eq!(range(None, Some(100)), "未提供时间");
    }

    #[test]
    fn workspace_fits_960_and_wide_windows() {
        let ctx = egui::Context::default();
        let mut workspace = Workspace::default();
        let name = "很长的音频文件名".repeat(60);
        let record = TaskDetail {
            summary: TaskSummary {
                id: "one".into(), name: Some(name.clone()), filename: Some(name), source: TaskSource::Manual,
                status: Some(TaskStatus::Completed), progress: Some(100), polish_stage: Some(PolishStage::Idle),
                error: None, model: "qwen-audio-3.1-asr-flash".into(), duration_ms: 12_345, paths: Vec::new(),
            },
            text: Some("中文原文。\n\n".repeat(3000)), polished_text: Some("# 规整\n\n**重要**内容\n\n".repeat(500)),
            parameters: Default::default(), usage: FlashUsage::default(), chunks: Vec::new(), speakers: Vec::new(),
            output_dir: None, queued_operation: None,
        };
        for width in [960.0, 1280.0, 1920.0] {
            for _ in 0..2 {
                let mut output = ctx.run_ui(egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 800.0))), ..Default::default() }, |ui| {
                    let bounds = ui.max_rect();
                    assert!(workspace.show(ui, Some(&record), false).is_empty());
                    assert!(ui.min_rect().right() <= bounds.right() + 1.0, "horizontal overflow at {width}");
                });
                output.textures_delta.clear();
            }
        }
    }
}
