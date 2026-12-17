use crate::{
    components::{self, ActionKind, Icon},
    design::{self, Palette, MOTION_FAST, MOTION_NORMAL, RADIUS_LG, RADIUS_MD, RADIUS_SM},
};
use eframe::egui::{
    self, epaint::text::LayoutJob, Color32, CornerRadius, FontId, Margin, Pos2, Rect, RichText,
    Sense, Stroke, StrokeKind, Vec2,
};
use tinggao_core::{PolishStage, TaskSource, TaskStatus, TaskSummary};
use std::{sync::Arc, time::Duration};

const SEARCH_HEIGHT: f32 = 56.0;
const BOTTOM_BAR_HEIGHT: f32 = 58.0;

#[derive(Default)]
pub struct FileList {
    search: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskOp {
    Pause,
    Resume,
    Retry,
    Cancel,
}

pub enum Action {
    Select(String),
    Remove(String),
    Task { id: String, op: TaskOp },
    Polish(String),
    CancelPolish(String),
    Export { id: String, format: &'static str, field: &'static str },
    ToggleSettings,
}

pub fn label(status: TaskStatus) -> &'static str {
    match status {
        TaskStatus::Waiting => "等待转写",
        TaskStatus::Queued => "排队中",
        TaskStatus::Processing => "准备中",
        TaskStatus::Transcribing => "转写中",
        TaskStatus::Pausing => "正在暂停",
        TaskStatus::Paused => "已暂停",
        TaskStatus::Polishing => "规整中",
        TaskStatus::Cancelling => "取消中",
        TaskStatus::Completed => "已完成",
        TaskStatus::Failed => "失败",
        TaskStatus::Cancelled => "已取消",
    }
}

pub fn active(status: TaskStatus) -> bool {
    matches!(
        status,
        TaskStatus::Queued
            | TaskStatus::Processing
            | TaskStatus::Transcribing
            | TaskStatus::Pausing
            | TaskStatus::Polishing
            | TaskStatus::Cancelling
    )
}

pub fn duration(ms: u64) -> String {
    let seconds = ms / 1000;
    if seconds >= 3600 {
        format!("{}:{:02}:{:02}", seconds / 3600, (seconds / 60) % 60, seconds % 60)
    } else {
        format!("{}:{:02}", seconds / 60, seconds % 60)
    }
}

fn fmt_duration(ms: u64) -> String {
    if ms == 0 { "--:--".into() } else { duration(ms) }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PulseKind {
    None,
    Active,
    Fade,
}

struct StatusView {
    text: String,
    color: Color32,
    pulse: PulseKind,
}

fn status_view(p: &Palette, file: &TaskSummary) -> StatusView {
    let status = file.status.unwrap_or(TaskStatus::Waiting);
    let polish_failed = status == TaskStatus::Completed && file.polish_stage == Some(PolishStage::Failed);
    let has_error = file.error.as_deref().is_some_and(|e| !e.is_empty());
    let failed = has_error || status == TaskStatus::Failed || polish_failed;
    let text = match status {
        TaskStatus::Transcribing => format!("转写中 {}%", file.progress.unwrap_or(0)),
        TaskStatus::Polishing => match file.polish_stage {
            Some(PolishStage::Sending) => "发送中…".to_owned(),
            Some(PolishStage::Streaming) => "接收中…".to_owned(),
            Some(PolishStage::Failed) => "规整失败".to_owned(),
            _ => "规整中".to_owned(),
        },
        TaskStatus::Completed if polish_failed => "规整失败".to_owned(),
        TaskStatus::Failed => "转写失败".to_owned(),
        _ => label(status).to_owned(),
    };
    let color = if failed {
        p.danger
    } else {
        match status {
            TaskStatus::Completed | TaskStatus::Cancelled => p.success,
            TaskStatus::Pausing | TaskStatus::Paused | TaskStatus::Cancelling => p.warning,
            TaskStatus::Waiting | TaskStatus::Queued => p.text_disabled,
            _ => p.accent,
        }
    };
    let pulse = if failed
        || !active(status)
        || matches!(status, TaskStatus::Waiting | TaskStatus::Queued | TaskStatus::Paused)
    {
        PulseKind::None
    } else {
        match status {
            TaskStatus::Pausing | TaskStatus::Cancelling => PulseKind::Fade,
            _ => PulseKind::Active,
        }
    };
    StatusView { text, color, pulse }
}

fn ease(t: f32) -> f32 {
    egui::emath::easing::cubic_out(t.clamp(0.0, 1.0))
}

fn with_alpha(color: Color32, t: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(
        color.r(),
        color.g(),
        color.b(),
        (color.a() as f32 * t.clamp(0.0, 1.0)) as u8,
    )
}

fn blend(a: Color32, b: Color32, t: f32) -> Color32 {
    a.lerp_to_gamma(b, t.clamp(0.0, 1.0))
}

fn line_galley(painter: &egui::Painter, text: &str, font: FontId, color: Color32, max_width: f32) -> Arc<egui::Galley> {
    let mut job = LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap = egui::epaint::text::TextWrapping::truncate_at_width(max_width.max(1.0));
    painter.layout_job(job)
}

fn matches_query(file: &TaskSummary, query: &str) -> bool {
    query.is_empty()
        || file
            .name
            .as_deref()
            .or(file.filename.as_deref())
            .unwrap_or_default()
            .to_lowercase()
            .contains(query)
}

impl FileList {
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        files: &[TaskSummary],
        selected: &str,
        settings_open: bool,
        dragging: bool,
    ) -> Vec<Action> {
        let mut actions = Vec::new();
        let p = design::current_palette(ui);
        let start_rect = ui.max_rect();
        let width = start_rect.width();

        // Search header, mirroring the legacy 12px padding + 32px input.
        let (search_rect, _) = ui.allocate_exact_size(Vec2::new(width, SEARCH_HEIGHT), Sense::hover());
        // Keep the sidebar chrome opaque so scrolled card content can never show through the header.
        ui.painter().rect_filled(search_rect, CornerRadius::ZERO, p.surface);
        ui.painter().hline(
            search_rect.x_range(),
            search_rect.bottom() - 0.5,
            Stroke::new(1.0, p.border),
        );
        let input_rect = Rect::from_min_size(
            Pos2::new(search_rect.left() + 12.0, search_rect.top() + 12.0),
            Vec2::new((search_rect.width() - 24.0).max(40.0), 32.0),
        );
        let mut search_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(input_rect)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        search_ui.spacing_mut().interact_size.y = 32.0;
        search_ui.spacing_mut().item_spacing = Vec2::ZERO;
        components::search_input(&mut search_ui, &mut self.search);

        let query = self.search.trim().to_lowercase();
        let visible: Vec<&TaskSummary> = files.iter().filter(|f| matches_query(f, &query)).collect();

        let list_top = search_rect.bottom();
        let list_bottom = start_rect.bottom() - BOTTOM_BAR_HEIGHT;
        let list_height = (list_bottom - list_top).max(48.0);
        let list_rect = Rect::from_min_max(
            Pos2::new(start_rect.left(), list_top),
            Pos2::new(start_rect.right(), list_bottom),
        );

        egui::ScrollArea::vertical()
            .id_salt("file-list")
            .max_height(list_height)
            .min_scrolled_height(list_height)
            .auto_shrink([false, false])
            .wheel_scroll_multiplier(Vec2::splat(design::FILE_LIST_WHEEL_MULTIPLIER))
            .show(ui, |ui| {
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Min), |ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.add_space(8.0);
                    ui.vertical(|ui| {
                        ui.set_width((ui.available_width() - 8.0).max(40.0));
                        ui.add_space(8.0);
                        ui.spacing_mut().item_spacing.y = 4.0;
                        if visible.is_empty() {
                            ui.add_space(16.0);
                            ui.vertical_centered(|ui| {
                                let text = if query.is_empty() {
                                    "点击左上角导入音频/视频开始使用"
                                } else {
                                    "无匹配文件"
                                };
                                ui.label(RichText::new(text).size(12.0).color(p.text_disabled));
                            });
                            ui.add_space(16.0);
                        } else {
                            for file in &visible {
                                let is_selected = file.id == selected;
                                let card_actions = ui
                                    .push_id(file.id.as_str(), |ui| draw_card(ui, file, is_selected, &p))
                                    .inner;
                                actions.extend(card_actions);
                            }
                        }
                        ui.add_space(8.0);
                    });
                });
            });

        let drag_alpha = ui.ctx().animate_bool_with_time_and_easing(
            ui.scope_id().with("drag-overlay"),
            dragging,
            0.15,
            ease,
        );
        if drag_alpha > 0.01 {
            paint_drag_overlay(ui, list_rect, &p, drag_alpha);
        }

        // Settings navigation pinned to the bottom of the fixed-width sidebar.
        let bar_rect = Rect::from_min_max(
            Pos2::new(start_rect.left(), list_bottom),
            Pos2::new(start_rect.right(), start_rect.bottom()),
        );
        let mut bar_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(bar_rect)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        // Draw an opaque footer surface before the border and settings button.
        bar_ui.painter().rect_filled(bar_rect, CornerRadius::ZERO, p.surface);
        bar_ui.painter().hline(
            bar_rect.x_range(),
            bar_rect.top() + 0.5,
            Stroke::new(1.0, p.border),
        );
        let button_resp = {
            let inner_width = (bar_rect.width() - 24.0).max(40.0);
            let inner_rect = Rect::from_min_size(
                Pos2::new(bar_rect.left() + 12.0, bar_rect.top() + 12.0),
                Vec2::new(inner_width, 34.0),
            );
            let mut inner = bar_ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(inner_rect)
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
            );
            components::nav_button(&mut inner, Icon::Settings, "设置", settings_open)
        };
        if button_resp.clicked() {
            actions.push(Action::ToggleSettings);
        }

        let painter = ui.painter().with_clip_rect(start_rect);
        painter.vline(
            start_rect.right() - 0.5,
            start_rect.y_range(),
            Stroke::new(1.0, p.border),
        );
        actions
    }
}

fn draw_card(ui: &mut egui::Ui, file: &TaskSummary, is_selected: bool, p: &Palette) -> Vec<Action> {
    let mut actions = Vec::new();
    let width = ui.available_width();
    let id = file.id.as_str();
    let name = file.name.as_deref().or(file.filename.as_deref()).unwrap_or("未命名");
    let status = file.status.unwrap_or(TaskStatus::Waiting);
    let inner_width = (width - 24.0).max(40.0);
    let error = file.error.as_deref().filter(|s| !s.is_empty());
    let error_galley = error.map(|text| {
        let mut job = LayoutJob::simple(text.to_owned(), FontId::proportional(10.0), p.danger, inner_width);
        job.wrap.max_rows = 3;
        job.wrap.break_anywhere = true;
        ui.painter().layout_job(job)
    });
    let error_height = error_galley.as_ref().map(|g| g.size().y.min(40.0)).unwrap_or(0.0);
    let show_progress = matches!(status, TaskStatus::Transcribing | TaskStatus::Pausing | TaskStatus::Paused);
    let progress_extra = if show_progress { 10.0 } else { 0.0 };
    let height = 12.0
        + 17.0
        + 4.0
        + 15.0
        + if error.is_some() { 4.0 + error_height } else { 0.0 }
        + progress_extra
        + 8.0
        + 26.0
        + 12.0;

    let (rect, card_resp) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());
    let ctx = ui.ctx().clone();
    let pointer_in = ctx.pointer_hover_pos().is_some_and(|pos| rect.contains(pos));
    let hover = ctx.animate_bool_with_time_and_easing(
        card_resp.id.with("hover"),
        pointer_in && ui.is_enabled(),
        MOTION_NORMAL,
        ease,
    );
    let selected_anim = ctx.animate_bool_with_time_and_easing(
        card_resp.id.with("selected"),
        is_selected,
        MOTION_NORMAL,
        ease,
    );
    let painter = ui.painter().with_clip_rect(rect.expand(2.0));

    let hover_fill = with_alpha(p.hover, hover);
    let base_fill = if selected_anim >= 0.999 {
        p.overlay
    } else if selected_anim > 0.0 {
        blend(hover_fill, p.overlay, selected_anim)
    } else {
        hover_fill
    };
    let hover_border = with_alpha(p.border, hover);
    let selected_border = with_alpha(p.accent, 0.35);
    let border = if selected_anim > 0.0 {
        blend(hover_border, selected_border, selected_anim)
    } else {
        hover_border
    };
    painter.rect(
        rect,
        CornerRadius::same(RADIUS_LG),
        base_fill,
        Stroke::new(1.0, border),
        StrokeKind::Inside,
    );
    if selected_anim > 0.01 {
        let bar = Rect::from_min_size(
            Pos2::new(rect.left(), rect.top() + 8.0),
            Vec2::new(3.0, (rect.height() - 16.0).max(0.0)),
        );
        painter.rect_filled(bar, CornerRadius::same(2), with_alpha(p.accent, selected_anim));
    }

    let inner = Rect::from_min_max(rect.min + Vec2::splat(12.0), rect.max - Vec2::splat(12.0));
    let mut y = inner.top();

    // Name + remove button.
    let remove_rect = Rect::from_center_size(
        Pos2::new(inner.right() - 8.0, y + 8.5),
        Vec2::splat(16.0),
    );
    let name_galley = line_galley(
        &painter,
        name,
        FontId::proportional(12.0),
        p.text,
        (inner.width() - 16.0 - 8.0).max(20.0),
    );
    painter.galley(
        Pos2::new(inner.left(), y + (17.0 - name_galley.size().y) / 2.0),
        name_galley,
        p.text,
    );
    let remove_resp = ui.interact(remove_rect, card_resp.id.with("remove"), Sense::click());
    let remove_hover = ctx.animate_bool_with_time_and_easing(
        remove_resp.id.with("hover"),
        remove_resp.hovered() || remove_resp.has_focus(),
        MOTION_FAST,
        ease,
    );
    let remove_visible = hover.max(if remove_resp.hovered() || remove_resp.has_focus() { 1.0 } else { 0.0 });
    if remove_visible > 0.01 {
        let bg = with_alpha(p.danger_muted, remove_hover * remove_visible);
        if bg.a() > 0 {
            painter.rect_filled(remove_rect, CornerRadius::same(RADIUS_SM), bg);
        }
        let color = with_alpha(blend(p.text_disabled, p.danger, remove_hover), remove_visible);
        components::paint_icon(&painter, remove_rect, Icon::Close, color, 8.0);
    }
    let remove_resp = remove_resp.on_hover_text("移除");
    if remove_resp.clicked() {
        actions.push(Action::Remove(id.to_owned()));
    }
    y += 17.0 + 4.0;

    // Meta row: source · duration, right-aligned status dot + text.
    let source = match file.source {
        TaskSource::Mcp => "MCP",
        TaskSource::Manual => "手动",
    };
    let meta = format!("{} · {}", source, fmt_duration(file.duration_ms));
    let meta_galley = painter.layout_no_wrap(meta, FontId::monospace(10.0), p.text_disabled);
    painter.galley(
        Pos2::new(inner.left(), y + (15.0 - meta_galley.size().y) / 2.0),
        meta_galley,
        p.text_disabled,
    );
    let view = status_view(p, file);
    let status_galley = painter.layout_no_wrap(view.text.clone(), FontId::proportional(10.0), view.color);
    let status_w = 6.0 + 5.0 + status_galley.size().x;
    let status_x = inner.right() - status_w;
    let status_center_y = y + 7.5;
    let time = ctx.input(|i| i.time) as f32;
    let dot_alpha = match view.pulse {
        PulseKind::None => 1.0,
        PulseKind::Active => 0.35 + 0.65 * (0.5 + 0.5 * (time * std::f32::consts::TAU / 1.5).cos()),
        PulseKind::Fade => 0.55 + 0.45 * (0.5 + 0.5 * (time * std::f32::consts::TAU / 2.0).cos()),
    };
    if view.pulse != PulseKind::None {
        ctx.request_repaint_after(Duration::from_millis(33));
    }
    painter.circle_filled(
        Pos2::new(status_x + 3.0, status_center_y),
        3.0,
        with_alpha(view.color, dot_alpha),
    );
    painter.galley(
        Pos2::new(status_x + 11.0, status_center_y - status_galley.size().y / 2.0),
        status_galley,
        view.color,
    );
    y += 15.0;

    if let Some(galley) = error_galley {
        y += 4.0;
        let clip = Rect::from_min_size(Pos2::new(inner.left(), y), Vec2::new(inner.width(), error_height));
        painter
            .with_clip_rect(clip)
            .galley(Pos2::new(inner.left(), y), galley, p.danger);
        if let Some(text) = error {
            ui.interact(clip, card_resp.id.with("error-detail"), Sense::hover()).on_hover_text(text);
        }
        y += error_height;
    }

    if show_progress {
        y += 8.0;
        let track = Rect::from_min_size(Pos2::new(inner.left(), y), Vec2::new(inner.width(), 2.0));
        painter.rect_filled(track, CornerRadius::same(1), p.border);
        let target = (file.progress.unwrap_or(0).min(100) as f32) / 100.0;
        let progress = ctx.animate_value_with_time(card_resp.id.with("progress"), target, 0.30);
        let fill_width = track.width() * progress.clamp(0.0, 1.0);
        if fill_width > 0.5 {
            let fill_rect = Rect::from_min_size(track.min, Vec2::new(fill_width, 2.0));
            painter.rect_filled(fill_rect, CornerRadius::same(1), p.accent);
            let cycle = (time / 1.5).fract();
            let stripe_width = fill_rect.width().min(30.0);
            let x = fill_rect.left() - stripe_width + (fill_rect.width() + stripe_width) * cycle;
            let stripe = Rect::from_min_size(Pos2::new(x, fill_rect.top()), Vec2::new(stripe_width, 2.0));
            painter
                .with_clip_rect(fill_rect)
                .rect_filled(stripe, CornerRadius::ZERO, Color32::from_white_alpha(31));
        }
        ctx.request_repaint_after(Duration::from_millis(33));
        y += 2.0;
    }
    let _ = y;

    // Action row.
    let actions_rect = Rect::from_min_size(
        Pos2::new(inner.left(), inner.bottom() - 26.0),
        Vec2::new(inner.width(), 26.0),
    );
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(actions_rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    // Intersect with the ScrollArea viewport clip; replacing it would let buttons paint over the header/footer.
    child.shrink_clip_rect(actions_rect);
    child.spacing_mut().item_spacing = Vec2::new(6.0, 0.0);
    let mut child_clicked = false;

    match status {
        TaskStatus::Queued => {
            if components::action_button(&mut child, "取消排队", ActionKind::Default).clicked() {
                child_clicked = true;
                actions.push(Action::Task { id: id.to_owned(), op: TaskOp::Cancel });
            }
        }
        TaskStatus::Pausing => {
            child.add_enabled_ui(false, |ui| {
                components::action_button(ui, "正在暂停", ActionKind::Pausing);
            });
        }
        TaskStatus::Paused => {
            if components::action_button(&mut child, "继续转写", ActionKind::Primary).clicked() {
                child_clicked = true;
                actions.push(Action::Task { id: id.to_owned(), op: TaskOp::Resume });
            }
        }
        TaskStatus::Transcribing => {
            if components::action_button(&mut child, "暂停转写", ActionKind::Danger).clicked() {
                child_clicked = true;
                actions.push(Action::Task { id: id.to_owned(), op: TaskOp::Pause });
            }
        }
        _ => {
            let busy = matches!(status, TaskStatus::Processing | TaskStatus::Polishing | TaskStatus::Cancelling);
            let retry_label = if matches!(status, TaskStatus::Completed | TaskStatus::Failed | TaskStatus::Polishing) {
                "重新转写"
            } else {
                "转写"
            };
            let clicked = if busy {
                child
                    .add_enabled_ui(false, |ui| components::action_button(ui, retry_label, ActionKind::Primary))
                    .inner
                    .clicked()
            } else {
                components::action_button(&mut child, retry_label, ActionKind::Primary).clicked()
            };
            if clicked {
                child_clicked = true;
                actions.push(Action::Task { id: id.to_owned(), op: TaskOp::Retry });
            }
        }
    }

    if status == TaskStatus::Polishing {
        if components::action_button(&mut child, "停止规整", ActionKind::Danger).clicked() {
            child_clicked = true;
            actions.push(Action::CancelPolish(id.to_owned()));
        }
    } else {
        let can_polish = status == TaskStatus::Completed;
        let clicked = if can_polish {
            components::action_button(&mut child, "AI 规整", ActionKind::Default).clicked()
        } else {
            child
                .add_enabled_ui(false, |ui| components::action_button(ui, "AI 规整", ActionKind::Default))
                .inner
                .clicked()
        };
        if clicked {
            child_clicked = true;
            actions.push(Action::Polish(id.to_owned()));
        }
    }

    let export_enabled = matches!(status, TaskStatus::Completed | TaskStatus::Paused);
    let export_resp = if export_enabled {
        components::action_button(&mut child, "导出", ActionKind::Default)
    } else {
        child
            .add_enabled_ui(false, |ui| components::action_button(ui, "导出", ActionKind::Default))
            .inner
    };
    if export_enabled {
        if export_resp.clicked() {
            child_clicked = true;
        }
        let menu_frame = egui::Frame::new()
            .fill(p.surface)
            .stroke(Stroke::new(1.0, p.border))
            .corner_radius(CornerRadius::same(RADIUS_MD))
            .inner_margin(Margin::same(4))
            .shadow(egui::Shadow {
                offset: [0, 8],
                blur: 32,
                spread: 0,
                color: Color32::from_black_alpha(48),
            });
        egui::Popup::menu(&export_resp)
            .align(egui::RectAlign::TOP_START)
            .gap(5.0)
            .width(160.0)
            .frame(menu_frame)
            .show(|ui| {
                ui.set_width(150.0);
                ui.spacing_mut().item_spacing.y = 1.0;
                for (label, format, field) in [
                    ("导出原文（TXT）", "txt", "text"),
                    ("导出原文（Markdown）", "md", "text"),
                    ("导出规整稿（TXT）", "txt", "polished_text"),
                    ("导出规整稿（Markdown）", "md", "polished_text"),
                ] {
                    if export_menu_item(ui, label, p, &ctx) {
                        child_clicked = true;
                        actions.push(Action::Export {
                            id: id.to_owned(),
                            format,
                            field,
                        });
                        ui.close();
                    }
                }
            });
    }

    card_resp.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::Role::ListBoxOption,
            true,
            is_selected,
            format!("{} {}", name, view.text),
        )
    });
    if card_resp.clicked() && !child_clicked {
        actions.push(Action::Select(id.to_owned()));
    }
    actions
}

fn export_menu_item(ui: &mut egui::Ui, text: &str, p: &Palette, ctx: &egui::Context) -> bool {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 26.0), Sense::click());
    let hover = ctx.animate_bool_with_time_and_easing(
        response.id.with("hover"),
        response.hovered(),
        MOTION_FAST,
        ease,
    );
    if hover > 0.01 {
        ui.painter().rect_filled(rect, CornerRadius::same(RADIUS_SM), with_alpha(p.hover, hover));
    }
    let galley = ui.painter().layout_no_wrap(text.to_owned(), FontId::proportional(11.0), p.text);
    ui.painter().galley(
        Pos2::new(rect.left() + 8.0, rect.center().y - galley.size().y / 2.0),
        galley,
        p.text,
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, text));
    response.clicked()
}

fn paint_drag_overlay(ui: &mut egui::Ui, rect: Rect, p: &Palette, alpha: f32) {
    if alpha <= 0.01 {
        return;
    }
    let painter = ui.painter().with_clip_rect(rect);
    painter.rect_filled(rect, CornerRadius::same(RADIUS_LG), with_alpha(p.surface, alpha));
    let inset = 1.0;
    let r = rect.shrink(inset);
    let stroke = Stroke::new(2.0, with_alpha(p.accent, alpha));
    for (a, b) in [
        (r.left_top(), r.right_top()),
        (r.right_top(), r.right_bottom()),
        (r.right_bottom(), r.left_bottom()),
        (r.left_bottom(), r.left_top()),
    ] {
        painter.extend(egui::Shape::dashed_line(&[a, b], stroke, 6.0, 4.0));
    }
    let center = r.center();
    let icon_center = Pos2::new(center.x, center.y - 14.0);
    let icon_stroke = Stroke::new(1.5, with_alpha(p.accent, alpha));
    painter.line_segment([icon_center + Vec2::new(0.0, -10.0), icon_center + Vec2::new(0.0, 7.0)], icon_stroke);
    painter.line_segment([icon_center + Vec2::new(-4.5, 3.0), icon_center + Vec2::new(0.0, 8.0)], icon_stroke);
    painter.line_segment([icon_center + Vec2::new(4.5, 3.0), icon_center + Vec2::new(0.0, 8.0)], icon_stroke);
    let tray = Rect::from_min_size(Pos2::new(icon_center.x - 9.0, icon_center.y + 12.0), Vec2::new(18.0, 4.0));
    painter.rect_stroke(tray, CornerRadius::same(2), icon_stroke, StrokeKind::Inside);
    painter.text(
        Pos2::new(center.x, center.y + 20.0),
        egui::Align2::CENTER_CENTER,
        "将文件拖动到此处加入队列",
        FontId::proportional(12.0),
        with_alpha(p.accent, alpha),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use tinggao_core::TaskSource;

    fn summary(name: &str) -> TaskSummary {
        TaskSummary {
            id: "one".into(),
            name: Some(name.into()),
            filename: Some(name.into()),
            source: TaskSource::Manual,
            status: Some(TaskStatus::Completed),
            progress: Some(100),
            polish_stage: None,
            error: None,
            model: String::new(),
            duration_ms: 0,
            paths: Vec::new(),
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
        assert_eq!(fmt_duration(0), "--:--");
    }

    #[test]
    fn all_transition_states_have_labels() {
        for status in [
            TaskStatus::Waiting,
            TaskStatus::Queued,
            TaskStatus::Processing,
            TaskStatus::Transcribing,
            TaskStatus::Pausing,
            TaskStatus::Paused,
            TaskStatus::Polishing,
            TaskStatus::Cancelling,
            TaskStatus::Completed,
            TaskStatus::Failed,
            TaskStatus::Cancelled,
        ] {
            assert_ne!(label(status), "状态未知");
        }
        assert!(!active(TaskStatus::Paused));
        assert!(active(TaskStatus::Queued));
    }
    #[test]
    fn cards_render_inside_fixed_sidebar_without_overflow() {
        let ctx = egui::Context::default();
        let mut list = FileList::default();
        let statuses = [
            (TaskStatus::Waiting, None, None),
            (TaskStatus::Queued, Some(0), None),
            (TaskStatus::Processing, Some(0), None),
            (TaskStatus::Transcribing, Some(42), None),
            (TaskStatus::Pausing, Some(42), None),
            (TaskStatus::Paused, Some(42), None),
            (TaskStatus::Polishing, Some(100), Some(PolishStage::Sending)),
            (TaskStatus::Completed, Some(100), None),
            (TaskStatus::Completed, Some(100), Some(PolishStage::Failed)),
            (TaskStatus::Cancelled, None, None),
        ];
        let files: Vec<TaskSummary> = statuses
            .iter()
            .enumerate()
            .map(|(index, (status, progress, polish_stage))| TaskSummary {
                id: format!("id-{index}"),
                name: Some(format!("第 {index} 份很长很长的会议录音文件名称.wav")),
                filename: None,
                source: if index % 2 == 0 { TaskSource::Manual } else { TaskSource::Mcp },
                status: Some(*status),
                progress: *progress,
                polish_stage: *polish_stage,
                error: (*status == TaskStatus::Completed && *polish_stage == Some(PolishStage::Failed))
                    .then(|| "服务商暂时不可用，请稍后重试".to_owned()),
                model: "mimo-v2.5-asr".into(),
                duration_ms: 12_000 + index as u64,
                paths: Vec::new(),
            })
            .collect();
        for _ in 0..2 {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(280.0, 700.0))),
                    ..Default::default()
                },
                |ui| {
                    let bounds = ui.max_rect();
                    let actions = list.show(ui, &files, "id-3", false, true);
                    assert!(actions.is_empty());
                    assert!(ui.min_rect().right() <= bounds.right() + 1.0);
                },
            );
            output.textures_delta.clear();
        }
    }

    #[test]
    fn card_action_buttons_stay_clipped_to_scroll_viewport() {
        let ctx = egui::Context::default();
        let mut list = FileList::default();
        let files: Vec<TaskSummary> = (0..14)
            .map(|index| TaskSummary {
                id: format!("id-{index}"),
                name: Some(format!("第 {index} 份很长很长的会议录音文件名称.wav")),
                filename: None,
                source: TaskSource::Mcp,
                status: Some(TaskStatus::Transcribing),
                progress: Some(42),
                polish_stage: None,
                error: None,
                model: "qwen-audio-3.1-asr-flash".into(),
                duration_ms: 12_000 + index as u64,
                paths: Vec::new(),
            })
            .collect();
        let height = 360.0;
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(280.0, height))),
                ..Default::default()
            },
            |ui| {
                let _ = list.show(ui, &files, "", false, false);
            },
        );
        let viewport = Rect::from_min_max(
            Pos2::new(0.0, SEARCH_HEIGHT),
            Pos2::new(280.0, height - BOTTOM_BAR_HEIGHT),
        )
        .expand(1.0);
        let mut buttons = 0usize;
        for clipped in &output.shapes {
            if let egui::epaint::Shape::Text(text) = &clipped.shape {
                if matches!(text.galley.text(), "暂停转写" | "重新转写" | "AI 规整" | "导出") {
                    buttons += 1;
                    assert!(
                        clipped.clip_rect.is_negative() || viewport.contains_rect(clipped.clip_rect),
                        "action button painted outside scroll viewport: clip={:?} viewport={:?}",
                        clipped.clip_rect,
                        viewport
                    );
                }
            }
        }
        assert!(buttons > 0, "expected visible card action buttons");
        output.textures_delta.clear();
    }

}
