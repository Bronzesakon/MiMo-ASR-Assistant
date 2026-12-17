use crate::{
    components,
    design::{self, Palette},
    markdown::MarkdownView,
};
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontId, Layout, Margin, Pos2, Rect, RichText, Sense,
    Stroke, StrokeKind, UiBuilder, Vec2,
};
use eframe::egui::text::{LayoutJob, TextFormat};
use tinggao_core::{TaskDetail, TaskSource, TaskStatus};
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskAction {
    Pause,
    Resume,
    Retry,
    Cancel,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Import,
    Task(TaskAction),
    Polish,
    CancelPolish,
    Export(&'static str, &'static str),
    Remove,
}

#[derive(Debug, PartialEq, Eq)]
struct Controls {
    primary: Option<(&'static str, Action)>,
    cancel: Option<Action>,
    retry: bool,
    polish: bool,
}

#[allow(dead_code)]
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

const SCROLL_LEAVE_GAP: f32 = 60.0;
const SCROLL_RETURN_GAP: f32 = 8.0;
const TEXT_CONTENT_MARGIN: Margin = Margin::symmetric(24, 20);
const PATHS_ROW_HEIGHT: f32 = 36.0;
const PATHS_LINE_HEIGHT: f32 = 20.4;

fn streams_text(status: TaskStatus) -> bool {
    matches!(
        status,
        TaskStatus::Processing
            | TaskStatus::Transcribing
            | TaskStatus::Pausing
            | TaskStatus::Polishing
            | TaskStatus::Cancelling
    )
}

fn update_follow(follow: &mut bool, content: f32, visible: f32, offset: f32) {
    let gap = content - visible - offset;
    if *follow {
        if gap > SCROLL_LEAVE_GAP {
            *follow = false;
        }
    } else if gap < SCROLL_RETURN_GAP {
        *follow = true;
    }
}

fn word_count(text: &str) -> usize {
    if text.is_empty() {
        return 0;
    }
    let han = |c: char| ('\u{4e00}'..='\u{9fff}').contains(&c);
    let chinese = text.chars().filter(|c| han(*c)).count();
    let mut words = 0usize;
    let mut in_word = false;
    for c in text.chars() {
        if han(c) || c.is_whitespace() {
            if in_word {
                words += 1;
                in_word = false;
            }
        } else {
            in_word = true;
        }
    }
    if in_word {
        words += 1;
    }
    chinese + words
}

fn needs_markdown(text: &str) -> bool {
    if text.is_empty() {
        return false;
    }
    if text.contains("**") {
        return true;
    }
    let chars: Vec<char> = text.chars().collect();
    for (index, &c) in chars.iter().enumerate() {
        if matches!(c, '#' | '`' | '~' | '|' | '\\') {
            return true;
        }
        if matches!(c, '-' | '_' | '*' | '+' | '>') && (index == 0 || chars[index - 1].is_whitespace()) {
            return true;
        }
    }
    for line in text.lines() {
        let trimmed = line.trim_start();
        let bytes = trimmed.as_bytes();
        let digits = bytes.iter().take_while(|byte| byte.is_ascii_digit()).count();
        if digits > 0
            && bytes.get(digits).is_some_and(|byte| matches!(*byte, b'.' | b')'))
            && bytes.get(digits + 1).is_some_and(|byte| byte.is_ascii_whitespace())
        {
            return true;
        }
    }
    false
}

fn empty_hint(status: TaskStatus) -> &'static str {
    match status {
        TaskStatus::Waiting => "等待转写",
        TaskStatus::Queued => "正在排队",
        TaskStatus::Processing => "音频处理中...",
        TaskStatus::Transcribing => "正在转写...",
        TaskStatus::Pausing => "暂停中...",
        TaskStatus::Paused => "已暂停",
        TaskStatus::Polishing => "正在规整...",
        TaskStatus::Cancelling => "正在取消...",
        TaskStatus::Completed => "转写结果将在这里显示",
        TaskStatus::Failed => "转写失败",
        TaskStatus::Cancelled => "已取消",
    }
}

fn empty_text(loading: bool) -> &'static str {
    if loading {
        "正在加载转写结果…"
    } else {
        "转写结果将在此显示"
    }
}

fn with_opacity(color: Color32, opacity: f32) -> Color32 {
    let alpha = (color.a() as f32 * opacity.clamp(0.0, 1.0)).round() as u8;
    Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), alpha)
}

struct TextPane {
    markdown: MarkdownView,
    follow: bool,
    bottom: bool,
    reset_top: bool,
    last_len: usize,
    last_offset: Option<f32>,
    copied_until: Option<f64>,
}

impl Default for TextPane {
    fn default() -> Self {
        Self {
            markdown: MarkdownView::default(),
            follow: false,
            bottom: false,
            reset_top: true,
            last_len: 0,
            last_offset: None,
            copied_until: None,
        }
    }
}

impl TextPane {
    fn reset_for(&mut self, follow_bottom: bool, has_text: bool) {
        self.markdown = MarkdownView::default();
        self.follow = follow_bottom;
        self.bottom = follow_bottom && has_text;
        self.reset_top = !follow_bottom;
        self.last_len = 0;
        self.last_offset = None;
        self.copied_until = None;
    }
}

#[derive(Clone, Copy, Debug)]
struct ScrollMetrics {
    offset: f32,
    content_height: f32,
    viewport_height: f32,
}

impl ScrollMetrics {
    fn max_offset(self) -> f32 {
        (self.content_height - self.viewport_height).max(0.0)
    }
}

#[derive(Default)]
pub struct Workspace {
    file: String,
    original: TextPane,
    polished: TextPane,
    paths_open: bool,
    empty_since: Option<f64>,
}

impl Workspace {
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        record: Option<&TaskDetail>,
        pending: bool,
        loading: bool,
    ) -> Vec<Action> {
        let _ = pending;
        let palette = design::current_palette(ui);
        let available = ui.available_size();
        let size = Vec2::new(available.x.max(0.0), available.y.max(0.0));
        egui::Frame::new().fill(palette.base).show(ui, |ui| {
            let (area, _) = ui.allocate_exact_size(size, Sense::hover());
            if let Some(record) = record.filter(|record| !record.summary.id.is_empty()) {
                self.show_record(ui, area, record, palette);
            } else {
                self.show_empty(ui, area, palette, loading);
            }
        });
        Vec::new()
    }

    fn show_empty(&mut self, ui: &mut egui::Ui, area: Rect, palette: Palette, loading: bool) {
        if !self.file.is_empty() {
            self.file.clear();
            self.original = TextPane::default();
            self.polished = TextPane::default();
            self.paths_open = false;
        }
        let now = ui.ctx().input(|input| input.time);
        let start = *self.empty_since.get_or_insert(now);
        let duration = design::MOTION_SLOW * 2.0;
        let elapsed = (now - start) as f32;
        let progress = (elapsed / duration).clamp(0.0, 1.0);
        let eased = egui::emath::easing::cubic_out(progress);
        if progress < 1.0 {
            ui.ctx().request_repaint_after(Duration::from_millis(16));
        }
        let offset_y = (1.0 - eased) * 8.0;
        let icon_color = with_opacity(palette.text_disabled, 0.5 * eased);
        let text_color = with_opacity(palette.text_disabled, eased);
        let content_height = 32.0 + 12.0 + 16.0;
        let center = area.center();
        let top = center.y - content_height / 2.0 + offset_y;
        let icon_rect = Rect::from_center_size(Pos2::new(center.x, top + 16.0), Vec2::splat(32.0));
        paint_document_icon(ui.painter(), icon_rect, icon_color);
        ui.painter().text(
            Pos2::new(center.x, top + 32.0 + 12.0 + 8.0),
            Align2::CENTER_CENTER,
            empty_text(loading),
            FontId::proportional(13.0),
            text_color,
        );
    }

    fn show_record(&mut self, ui: &mut egui::Ui, area: Rect, record: &TaskDetail, palette: Palette) {
        self.empty_since = None;
        let file = record.summary.id.as_str();
        let text = record.text.as_deref().unwrap_or_default();
        let polished = record.polished_text.as_deref().unwrap_or_default();
        let status = record.summary.status.unwrap_or(TaskStatus::Waiting);
        let streaming = streams_text(status);
        if self.file != file {
            self.file.clear();
            self.file.push_str(file);
            self.original.reset_for(streaming, !text.is_empty());
            self.polished.reset_for(streaming, !polished.is_empty());
            self.paths_open = false;
        }
        let dual = !text.is_empty() && (!polished.is_empty() || status == TaskStatus::Polishing);
        let paths = record.summary.paths.as_slice();
        let footer_height = if paths.is_empty() {
            0.0
        } else {
            paths_footer_height(ui, area, paths, self.paths_open, palette)
        };
        let main_bottom = (area.bottom() - footer_height).max(area.top());
        let main = Rect::from_min_max(area.min, Pos2::new(area.right(), main_bottom));
        if dual {
            let panel_width = ((main.width() - 1.0) / 2.0).max(0.0);
            let left = Rect::from_min_max(main.min, Pos2::new(main.left() + panel_width, main.bottom()));
            let divider = Rect::from_min_max(
                Pos2::new(left.right(), main.top()),
                Pos2::new((left.right() + 1.0).min(main.right()), main.bottom()),
            );
            let right = Rect::from_min_max(Pos2::new(divider.right(), main.top()), main.max);
            ui.painter().rect_filled(divider, CornerRadius::ZERO, palette.border_subtle);
            let _ = show_panel(ui, left, &mut self.original, file, "text", "转写原文", text, "等待转写完成", streaming, palette);
            let _ = show_panel(ui, right, &mut self.polished, file, "polished_text", "AI 规整", polished, "等待转写完成", streaming, palette);
        } else {
            let _ = show_panel(ui, main, &mut self.original, file, "text", "转写结果", text, empty_hint(status), streaming, palette);
        }
        if !paths.is_empty() {
            let footer = Rect::from_min_max(Pos2::new(area.left(), main_bottom), area.max);
            show_paths(ui, footer, file, paths, record.summary.source, &mut self.paths_open, palette);
        }
    }
}

fn paint_document_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let scale = (rect.width() / 32.0).max(0.01);
    let min = rect.min;
    let point = |x: f32, y: f32| Pos2::new(min.x + x * scale, min.y + y * scale);
    let document = Rect::from_min_max(point(3.0, 3.0), point(29.0, 29.0));
    painter.rect_stroke(
        document,
        CornerRadius::same((4.0 * scale).round() as u8),
        Stroke::new(1.5 * scale, color),
        StrokeKind::Inside,
    );
    let line = Stroke::new(1.2 * scale, color);
    painter.line_segment([point(10.0, 12.0), point(22.0, 12.0)], line);
    painter.line_segment([point(10.0, 16.0), point(18.0, 16.0)], line);
    painter.line_segment([point(10.0, 20.0), point(20.0, 20.0)], line);
}

#[allow(clippy::too_many_arguments)]
fn show_panel(
    ui: &mut egui::Ui,
    rect: Rect,
    pane: &mut TextPane,
    file: &str,
    field: &'static str,
    title: &'static str,
    text: &str,
    empty_hint: &str,
    streaming: bool,
    palette: Palette,
) -> Option<ScrollMetrics> {
    if rect.width() <= 0.0 || rect.height() <= 0.0 {
        return None;
    }
    let follow_before = pane.follow;
    let header_height = rect.height().min(36.0);
    let header_rect = Rect::from_min_size(rect.min, Vec2::new(rect.width(), header_height));
    let body_rect = Rect::from_min_max(Pos2::new(rect.left(), header_rect.bottom()), rect.max);
    ui.painter().rect_filled(header_rect, CornerRadius::ZERO, palette.surface);
    ui.painter().hline(
        header_rect.x_range(),
        header_rect.bottom() - 0.5,
        Stroke::new(1.0, palette.border),
    );
    let left = header_rect.left() + 16.0;
    let right = (header_rect.right() - 16.0).max(left);
    let header_inner = Rect::from_min_max(
        Pos2::new(left, header_rect.top()),
        Pos2::new(right, header_rect.bottom()),
    );
    let mut header = ui.new_child(
        UiBuilder::new()
            .id_salt(("ws-header", file, field))
            .max_rect(header_inner)
            .layout(Layout::left_to_right(Align::Center)),
    );
    header.spacing_mut().item_spacing = Vec2::new(12.0, 0.0);
    header.label(RichText::new(title).size(11.0).strong().color(palette.text_tertiary));
    let count = word_count(text);
    if count > 0 {
        header.label(RichText::new(format!("{count} 字")).monospace().size(10.0).color(palette.text_disabled));
    }
    let now = ui.ctx().input(|input| input.time);
    if let Some(until) = pane.copied_until {
        if now >= until {
            pane.copied_until = None;
        } else {
            ui.ctx().request_repaint_after(Duration::from_secs_f64((until - now).max(0.0)));
        }
    }
    header.with_layout(Layout::right_to_left(Align::Center), |ui| {
        ui.spacing_mut().item_spacing = Vec2::new(4.0, 0.0);
        if !text.is_empty()
            && !pane.follow
            && components::ws_icon_button(ui, components::Icon::ArrowDown).clicked()
        {
            pane.follow = true;
            pane.bottom = true;
        }
        if !text.is_empty() {
            let copied = pane.copied_until.is_some_and(|until| now < until);
            if components::ws_button(ui, if copied { "已复制" } else { "复制" }, copied).clicked() {
                ui.ctx().copy_text(text.to_owned());
                pane.copied_until = Some(now + 1.5);
                ui.ctx().request_repaint();
            }
        }
    });
    pane.markdown.update(text);
    if text.is_empty() {
        pane.follow = streaming;
        pane.bottom = false;
        pane.reset_top = !streaming;
        pane.last_len = 0;
        pane.last_offset = None;
        pane.copied_until = None;
        ui.painter().text(
            body_rect.center(),
            Align2::CENTER_CENTER,
            empty_hint,
            FontId::proportional(13.0),
            palette.text_disabled,
        );
        return None;
    }
    let was_empty = pane.last_len == 0;
    pane.last_len = text.len();
    if was_empty && streaming && pane.follow {
        pane.bottom = true;
    }
    let formatted = needs_markdown(text);
    let scroll_to_bottom = std::mem::take(&mut pane.bottom);
    if scroll_to_bottom {
        pane.follow = true;
    }
    let reset_top = std::mem::take(&mut pane.reset_top) && !scroll_to_bottom;
    let mut body_ui = ui.new_child(
        UiBuilder::new()
            .id_salt(("ws-body", file, field))
            .max_rect(body_rect)
            .layout(Layout::top_down(Align::Min)),
    );
    let mut scroll = egui::ScrollArea::vertical()
        .id_salt(("workspace-text", file, field))
        .auto_shrink([false, false])
        .content_margin(TEXT_CONTENT_MARGIN)
        .stick_to_bottom(pane.follow)
        .animated(false);
    if reset_top {
        scroll = scroll.vertical_scroll_offset(0.0);
    }
    let result = {
        let markdown = &mut pane.markdown;
        scroll.show_viewport(&mut body_ui, |ui, viewport| {
            markdown.show_viewport(ui, viewport, formatted, text);
            if scroll_to_bottom {
                let content_bottom = ui.min_rect().bottom() + TEXT_CONTENT_MARGIN.bottom as f32;
                let x_range = ui.max_rect().x_range();
                let target = Rect::from_min_max(
                    Pos2::new(x_range.min, content_bottom),
                    Pos2::new(x_range.max, content_bottom),
                );
                ui.scroll_to_rect(target, Some(Align::BOTTOM));
            }
        })
    };
    let metrics = ScrollMetrics {
        offset: result.state.clamped_offset().y,
        content_height: result.content_size.y,
        viewport_height: result.inner_rect.height(),
    };
    let moved = pane.last_offset.is_some_and(|last| (last - metrics.offset).abs() > 0.5);
    pane.last_offset = Some(metrics.offset);
    if scroll_to_bottom {
        pane.follow = true;
    } else {
        let was_follow = pane.follow;
        update_follow(&mut pane.follow, metrics.content_height, metrics.viewport_height, metrics.offset);
        if !was_follow && pane.follow && metrics.max_offset() > 0.5 {
            pane.bottom = true;
        }
    }
    if moved || pane.follow != follow_before {
        ui.ctx().request_repaint();
    }
    Some(metrics)
}

fn paths_footer_height(ui: &egui::Ui, area: Rect, paths: &[String], open: bool, palette: Palette) -> f32 {
    if !open {
        return PATHS_ROW_HEIGHT;
    }
    let content_width = (area.width() - 32.0).max(1.0);
    let format = TextFormat {
        font_id: FontId::proportional(12.0),
        color: palette.text_secondary,
        line_height: Some(PATHS_LINE_HEIGHT),
        ..Default::default()
    };
    let mut list_height = 0.0;
    for path in paths {
        let mut job = LayoutJob::simple_format(path.clone(), format.clone());
        job.wrap.max_width = content_width;
        let galley = ui.painter().layout_job(job);
        list_height += galley.size().y.max(PATHS_LINE_HEIGHT) + 1.0;
    }
    let max_height = (area.height() * 0.25).max(PATHS_ROW_HEIGHT);
    (PATHS_ROW_HEIGHT + 8.0 + list_height).min(max_height.max(PATHS_ROW_HEIGHT))
}

fn show_paths(
    ui: &mut egui::Ui,
    rect: Rect,
    file: &str,
    paths: &[String],
    source: TaskSource,
    open: &mut bool,
    palette: Palette,
) {
    ui.painter().hline(rect.x_range(), rect.top() + 0.5, Stroke::new(1.0, palette.border));
    let summary_rect = Rect::from_min_size(rect.min, Vec2::new(rect.width(), PATHS_ROW_HEIGHT));
    let response = ui.interact(
        summary_rect,
        ui.make_persistent_id(("workspace-paths-toggle", file)),
        Sense::click(),
    );
    if response.clicked() {
        *open = !*open;
    }
    let stroke_color = if response.hovered() { palette.text_secondary } else { palette.text_tertiary };
    let stroke = Stroke::new(1.2, stroke_color);
    let chevron = Pos2::new(summary_rect.left() + 20.0, summary_rect.center().y);
    if *open {
        ui.painter().line_segment([chevron + Vec2::new(-4.0, -2.0), chevron + Vec2::new(0.0, 2.0)], stroke);
        ui.painter().line_segment([chevron + Vec2::new(4.0, -2.0), chevron + Vec2::new(0.0, 2.0)], stroke);
    } else {
        ui.painter().line_segment([chevron + Vec2::new(-2.0, -4.0), chevron + Vec2::new(2.0, 0.0)], stroke);
        ui.painter().line_segment([chevron + Vec2::new(-2.0, 4.0), chevron + Vec2::new(2.0, 0.0)], stroke);
    }
    let title = if source == TaskSource::Mcp { "MCP 输出" } else { "已导出" };
    let label = format!("{title} · {} 个文件", paths.len());
    ui.painter().text(
        Pos2::new(summary_rect.left() + 32.0, summary_rect.center().y),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(12.0),
        palette.text_secondary,
    );
    if *open {
        let list_rect = Rect::from_min_max(
            Pos2::new(rect.left(), summary_rect.bottom()),
            Pos2::new(rect.right(), rect.bottom()),
        );
        if list_rect.height() > 1.0 {
            let mut list_ui = ui.new_child(
                UiBuilder::new()
                    .id_salt(("workspace-paths", file))
                    .max_rect(list_rect)
                    .layout(Layout::top_down(Align::Min)),
            );
            egui::ScrollArea::vertical()
                .id_salt(("workspace-paths-scroll", file))
                .auto_shrink([false, false])
                .content_margin(Margin { left: 16, right: 16, top: 0, bottom: 8 })
                .show(&mut list_ui, |ui| {
                    for path in paths {
                        ui.add(
                            egui::Label::new(
                                RichText::new(path)
                                    .size(12.0)
                                    .color(palette.text_secondary)
                                    .line_height(Some(PATHS_LINE_HEIGHT)),
                            )
                            .wrap()
                            .selectable(true),
                        );
                    }
                });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tinggao_core::{FlashUsage, PolishStage, TaskSummary};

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
    fn bottom_tracking_hysteresis() {
        let mut follow = true;
        update_follow(&mut follow, 2000.0, 500.0, 800.0);
        assert!(!follow);
        update_follow(&mut follow, 2000.0, 500.0, 1445.0);
        assert!(!follow);
        update_follow(&mut follow, 2000.0, 500.0, 1495.0);
        assert!(follow);
        update_follow(&mut follow, 2000.0, 500.0, 1435.0);
        assert!(!follow);
        let mut follow = true;
        update_follow(&mut follow, 2000.0, 500.0, 1450.0);
        assert!(follow);
    }

    #[test]
    fn streaming_statuses_are_classified_for_initial_follow() {
        for status in [TaskStatus::Processing, TaskStatus::Transcribing, TaskStatus::Pausing, TaskStatus::Polishing, TaskStatus::Cancelling] {
            assert!(streams_text(status), "{status:?} should stream");
        }
        for status in [TaskStatus::Waiting, TaskStatus::Queued, TaskStatus::Paused, TaskStatus::Completed, TaskStatus::Failed, TaskStatus::Cancelled] {
            assert!(!streams_text(status), "{status:?} should be static");
        }
    }

    #[test]
    fn word_count_and_markdown_detection() {
        assert_eq!(word_count(""), 0);
        assert_eq!(word_count("你好 world"), 3);
        assert!(needs_markdown("# 标题"));
        assert!(needs_markdown("**加粗**"));
        assert!(needs_markdown("- 列表项"));
        assert!(needs_markdown("1. 第一项"));
        assert!(needs_markdown("| A | B |"));
        assert!(!needs_markdown("2026-08-04 会议记录"));
    }

    #[test]
    fn empty_state_distinguishes_loading_from_no_selection() {
        assert_eq!(empty_text(true), "正在加载转写结果…");
        assert_eq!(empty_text(false), "转写结果将在此显示");
        let ctx = egui::Context::default();
        let mut workspace = Workspace::default();
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800.0, 600.0),
                )),
                ..Default::default()
            },
            |ui| {
                assert!(workspace.show(ui, None, false, true).is_empty());
            },
        );
        let mut texts = Vec::new();
        for clipped in &output.shapes {
            if let egui::epaint::Shape::Text(text) = &clipped.shape {
                texts.push(text.galley.text().to_owned());
            }
        }
        assert!(texts.iter().any(|text| text == "正在加载转写结果…"));
        assert!(!texts.iter().any(|text| text == "转写结果将在此显示"));
        output.textures_delta.clear();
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
                    assert!(workspace.show(ui, Some(&record), false, false).is_empty());
                    assert!(ui.min_rect().right() <= bounds.right() + 1.0, "horizontal overflow at {width}");
                });
                output.textures_delta.clear();
            }
        }
    }

    const PANEL_W: f32 = 640.0;
    const PANEL_H: f32 = 420.0;
    const PANEL_FILE: &str = "record";
    const PANEL_FIELD: &str = "polished_text";

    fn panel_rect() -> Rect {
        Rect::from_min_size(Pos2::ZERO, Vec2::new(PANEL_W, PANEL_H))
    }

    fn panel_scroll_id(ui: &egui::Ui, file: &str, field: &'static str) -> egui::Id {
        let body_scope = ui.scope_id().with(egui::IdSalt::new(("ws-body", file, field)));
        body_scope.with(egui::IdSalt::new(("workspace-text", file, field)))
    }

    fn scroll_offset(ctx: &egui::Context, id: egui::Id) -> f32 {
        egui::containers::scroll_area::State::load(ctx, id)
            .expect("scroll area state should be persisted")
            .clamped_offset()
            .y
    }

    fn assert_at_bottom(label: &str, ctx: &egui::Context, id: egui::Id, metrics: ScrollMetrics) {
        assert!(metrics.max_offset() > 0.0, "{label}: content should overflow: {metrics:?}");
        assert!(
            (metrics.offset - metrics.max_offset()).abs() < 0.5,
            "{label}: offset {} != max {} ({metrics:?})",
            metrics.offset,
            metrics.max_offset()
        );
        assert!(
            (scroll_offset(ctx, id) - metrics.max_offset()).abs() < 0.5,
            "{label}: persisted scroll offset {} != max {}",
            scroll_offset(ctx, id),
            metrics.max_offset()
        );
    }

    fn run_panel(
        ctx: &egui::Context,
        pane: &mut TextPane,
        text: &str,
        streaming: bool,
        events: Vec<egui::Event>,
    ) -> (Option<ScrollMetrics>, egui::Id) {
        let mut metrics = None;
        let mut id = egui::Id::NULL;
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(panel_rect()),
                events,
                ..Default::default()
            },
            |ui| {
                let palette = design::current_palette(ui);
                id = panel_scroll_id(ui, PANEL_FILE, PANEL_FIELD);
                metrics = show_panel(
                    ui,
                    panel_rect(),
                    pane,
                    PANEL_FILE,
                    PANEL_FIELD,
                    "AI 规整",
                    text,
                    "等待转写",
                    streaming,
                    palette,
                );
            },
        );
        output.textures_delta.clear();
        (metrics, id)
    }

    fn markdown_stream(items: usize, paragraphs: usize) -> String {
        let mut text = String::from("# 会议纪要\n\n");
        for index in 1..=items {
            text.push_str(&format!(
                "- 第{index}条：我们讨论了中文转写的实时渲染与底部跟随，确保流式规整时滚动位置稳定。\n"
            ));
        }
        text.push('\n');
        for index in 1..=paragraphs {
            text.push_str(&format!(
                "## 小节 {index}\n\n这是第 {index} 段规整内容，包含 **重点** 与 `Rust` 术语，用于验证高度估算收敛。\n\n"
            ));
        }
        text
    }

    fn wheel_events(delta_y: f32) -> Vec<egui::Event> {
        let mut events = vec![egui::Event::PointerMoved(Pos2::new(PANEL_W * 0.5, PANEL_H * 0.6))];
        let sign = delta_y.signum();
        let mut remaining = delta_y.abs();
        while remaining > 0.0 {
            let step = remaining.min(7.0);
            events.push(egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: Vec2::new(0.0, sign * step),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Wheel,
                modifiers: egui::Modifiers::default(),
            });
            remaining -= step;
        }
        events
    }

    fn click_events(pos: Pos2) -> [Vec<egui::Event>; 3] {
        [
            vec![egui::Event::PointerMoved(pos)],
            vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::default(),
            }],
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::default(),
                },
            ],
        ]
    }

    fn task_detail(id: &str, status: TaskStatus, text: &str, polished: &str) -> TaskDetail {
        TaskDetail {
            summary: TaskSummary {
                id: id.into(),
                name: Some(format!("{id}.m4a")),
                filename: Some(format!("{id}.m4a")),
                source: TaskSource::Manual,
                status: Some(status),
                progress: Some(100),
                polish_stage: Some(PolishStage::Idle),
                error: None,
                model: "qwen-audio-3.1-asr-flash".into(),
                duration_ms: 12_345,
                paths: Vec::new(),
            },
            text: Some(text.into()),
            polished_text: Some(polished.into()),
            parameters: Default::default(),
            usage: FlashUsage::default(),
            chunks: Vec::new(),
            speakers: Vec::new(),
            output_dir: None,
            queued_operation: None,
        }
    }

    fn run_workspace(
        ctx: &egui::Context,
        workspace: &mut Workspace,
        record: Option<&TaskDetail>,
        loading: bool,
        events: Vec<egui::Event>,
    ) {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0))),
                events,
                ..Default::default()
            },
            |ui| {
                assert!(workspace.show(ui, record, false, loading).is_empty());
            },
        );
        output.textures_delta.clear();
    }

    #[test]
    fn streaming_markdown_follows_bottom_while_heights_converge() {
        let ctx = egui::Context::default();
        let mut pane = TextPane::default();
        pane.reset_for(true, false);
        let (metrics, _) = run_panel(&ctx, &mut pane, "", true, vec![]);
        assert!(metrics.is_none());
        assert!(pane.follow);

        let initial = markdown_stream(14, 0);
        let (metrics, id) = run_panel(&ctx, &mut pane, &initial, true, vec![]);
        let first = metrics.expect("first non-empty frame should render");
        assert!(pane.follow);
        assert_at_bottom("initial", &ctx, id, first);

        let mut previous = first.offset;
        for round in 1..=5 {
            let text = markdown_stream(14 + round * 3, round);
            let mut latest = None;
            for settle in 0..3 {
                let (metrics, _) = run_panel(&ctx, &mut pane, &text, true, vec![]);
                let metrics = metrics.expect("streaming frame should render");
                assert!(
                    pane.follow,
                    "round {round} settle {settle}: follow dropped while streaming ({metrics:?})"
                );
                assert_at_bottom(&format!("round {round} settle {settle}"), &ctx, id, metrics);
                latest = Some(metrics);
            }
            let latest = latest.expect("settled metrics");
            assert!(
                latest.offset > previous + 0.5,
                "round {round}: offset should grow with content: previous {previous}, latest {latest:?}"
            );
            previous = latest.offset;
        }
    }

    #[test]
    fn streaming_scroll_away_pauses_follow_and_near_bottom_resumes() {
        let ctx = egui::Context::default();
        let mut pane = TextPane::default();
        pane.reset_for(true, true);
        let mut text = markdown_stream(14, 2);
        let (metrics, id) = run_panel(&ctx, &mut pane, &text, true, vec![]);
        metrics.expect("initial frame");
        let mut settled = ScrollMetrics { offset: 0.0, content_height: 0.0, viewport_height: 0.0 };
        for _ in 0..3 {
            let (metrics, _) = run_panel(&ctx, &mut pane, &text, true, vec![]);
            settled = metrics.expect("settled metrics");
        }
        assert!(pane.follow);
        assert_at_bottom("before scroll", &ctx, id, settled);

        let (metrics, _) = run_panel(&ctx, &mut pane, &text, true, wheel_events(140.0));
        let away = metrics.expect("scroll away frame");
        assert!(!pane.follow, "scrolling up 140pt should leave follow: {away:?}");
        assert!(
            away.offset < settled.offset - SCROLL_LEAVE_GAP,
            "expected offset to move beyond leave gap: settled {settled:?}, away {away:?}"
        );
        assert!((scroll_offset(&ctx, id) - away.offset).abs() < 0.5);

        text = markdown_stream(20, 4);
        let (metrics, _) = run_panel(&ctx, &mut pane, &text, true, vec![]);
        let held = metrics.expect("held frame");
        assert!(!pane.follow, "appending must not resume follow after leaving");
        assert!(
            (held.offset - away.offset).abs() < 0.5,
            "appending must not pull the viewport: away {away:?}, held {held:?}"
        );
        assert!(
            held.max_offset() > held.offset + SCROLL_LEAVE_GAP,
            "viewport should remain far from the bottom: {held:?}"
        );
        let (metrics, _) = run_panel(&ctx, &mut pane, &text, true, vec![]);
        let held_settled = metrics.expect("held settle frame");
        assert!(!pane.follow);
        assert!((held_settled.offset - held.offset).abs() < 0.5);

        let needed = (held_settled.max_offset() - held_settled.offset - 4.0).max(1.0);
        let (metrics, _) = run_panel(&ctx, &mut pane, &text, true, wheel_events(-needed));
        let near = metrics.expect("near-bottom frame");
        let gap = near.max_offset() - near.offset;
        assert!(
            (0.0..SCROLL_RETURN_GAP).contains(&gap),
            "expected to land within return gap, gap {gap}, metrics {near:?}"
        );
        assert!(pane.follow, "scrolling near bottom should resume follow: {near:?}");

        let grown = markdown_stream(28, 6);
        let (metrics, _) = run_panel(&ctx, &mut pane, &grown, true, vec![]);
        let snapped = metrics.expect("restored follow frame");
        assert!(pane.follow);
        assert_at_bottom("restored explicit bottom", &ctx, id, snapped);

        let grown_more = markdown_stream(36, 8);
        let (metrics, _) = run_panel(&ctx, &mut pane, &grown_more, true, vec![]);
        let tracked = metrics.expect("sticky append frame");
        assert!(pane.follow);
        assert!(tracked.max_offset() > snapped.max_offset() - 0.5);
        assert_at_bottom("sticky append", &ctx, id, tracked);

        let (metrics, _) = run_panel(&ctx, &mut pane, &grown_more, true, vec![]);
        let tracked_settle = metrics.expect("sticky settle frame");
        assert!(pane.follow);
        assert_at_bottom("sticky settle", &ctx, id, tracked_settle);
    }

    #[test]
    fn static_history_opens_at_top_and_arrow_returns_to_bottom() {
        let ctx = egui::Context::default();
        let mut pane = TextPane::default();
        pane.reset_for(false, true);
        let text = markdown_stream(14, 2);
        let (metrics, id) = run_panel(&ctx, &mut pane, &text, false, vec![]);
        let top = metrics.expect("static frame");
        assert!(!pane.follow);
        assert_eq!(top.offset, 0.0);
        assert!(top.max_offset() > SCROLL_LEAVE_GAP);
        assert_eq!(scroll_offset(&ctx, id), 0.0);

        let (metrics, _) = run_panel(&ctx, &mut pane, &text, false, vec![]);
        let still_top = metrics.expect("second static frame");
        assert!(!pane.follow);
        assert_eq!(still_top.offset, 0.0);

        let arrow = Pos2::new(PANEL_W - 28.0, 18.0);
        let mut clicked = None;
        for events in click_events(arrow) {
            let (metrics, _) = run_panel(&ctx, &mut pane, &text, false, events);
            clicked = metrics;
        }
        let clicked = clicked.expect("click frame metrics");
        assert!(pane.follow, "arrow click should restore follow");
        assert!(
            (clicked.offset - clicked.max_offset()).abs() < 0.5,
            "arrow click should scroll to the bottom: {clicked:?}"
        );

        let (metrics, _) = run_panel(&ctx, &mut pane, &text, false, vec![]);
        let rest = metrics.expect("post-click frame");
        assert!(pane.follow);
        assert_at_bottom("post-click", &ctx, id, rest);
    }

    #[test]
    fn workspace_static_history_starts_top_and_resets_on_switch_or_loading() {
        let ctx = egui::Context::default();
        let mut workspace = Workspace::default();
        let a = task_detail("a", TaskStatus::Completed, &markdown_stream(20, 4), "");
        let b = task_detail("b", TaskStatus::Completed, &markdown_stream(24, 4), "");

        run_workspace(&ctx, &mut workspace, Some(&a), false, vec![]);
        assert_eq!(workspace.file, "a");
        assert!(!workspace.original.follow);
        assert_eq!(workspace.original.last_offset, Some(0.0));
        assert!(!workspace.original.reset_top);

        run_workspace(&ctx, &mut workspace, Some(&a), false, vec![]);
        assert!(!workspace.original.follow);
        assert_eq!(workspace.original.last_offset, Some(0.0));

        let arrow = Pos2::new(800.0 - 28.0, 18.0);
        let mut clicked = false;
        for events in click_events(arrow) {
            run_workspace(&ctx, &mut workspace, Some(&a), false, events);
            clicked |= workspace.original.follow;
        }
        assert!(clicked, "arrow click should resume follow");
        let bottom = workspace.original.last_offset.expect("bottom offset");
        assert!(bottom > 0.0, "arrow click should scroll workspace to bottom, offset={bottom}");

        run_workspace(&ctx, &mut workspace, Some(&b), false, vec![]);
        assert_eq!(workspace.file, "b");
        assert!(!workspace.original.follow);
        assert_eq!(workspace.original.last_offset, Some(0.0));

        run_workspace(&ctx, &mut workspace, Some(&a), false, vec![]);
        assert_eq!(workspace.file, "a");
        assert!(!workspace.original.follow);
        assert_eq!(workspace.original.last_offset, Some(0.0), "cache hit must reset to top");

        run_workspace(&ctx, &mut workspace, None, true, vec![]);
        assert!(workspace.file.is_empty());
        assert_eq!(workspace.original.last_offset, None);
        assert!(workspace.original.reset_top);

        run_workspace(&ctx, &mut workspace, Some(&a), false, vec![]);
        assert_eq!(workspace.original.last_offset, Some(0.0));
        assert!(!workspace.original.follow);
    }

    #[test]
    fn workspace_active_polish_record_follows_polished_text() {
        let ctx = egui::Context::default();
        let mut workspace = Workspace::default();
        let original = markdown_stream(12, 2);
        let mut polished = markdown_stream(16, 3);
        let record = task_detail("live", TaskStatus::Polishing, &original, &polished);
        run_workspace(&ctx, &mut workspace, Some(&record), false, vec![]);
        assert!(workspace.polished.follow);
        let first = workspace.polished.last_offset.expect("polished offset");
        assert!(first > 0.0, "active polish should start at the bottom, offset={first}");

        polished.push_str(&markdown_stream(14, 2));
        let record = task_detail("live", TaskStatus::Polishing, &original, &polished);
        run_workspace(&ctx, &mut workspace, Some(&record), false, vec![]);
        assert!(workspace.polished.follow);
        let second = workspace.polished.last_offset.expect("polished offset");
        assert!(second > first, "streaming append should keep following: {first} -> {second}");
    }
}
