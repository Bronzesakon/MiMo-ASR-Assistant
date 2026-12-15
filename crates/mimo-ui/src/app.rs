use crate::{
    components,
    design::{self, Palette},
    desktop,
    file_list::{Action as ListAction, FileList, TaskOp},
    preferences,
    workspace::{Action as WorkspaceAction, TaskAction as WorkspaceTaskAction, Workspace},
};
use eframe::egui::{
    self, epaint::text::LayoutJob, Color32, CornerRadius, FontId, Margin, Pos2, Rect, RichText,
    Sense, Stroke, Vec2, ViewportCommand,
};
use mimo_core::{
    dispatch, fs, AppState, Command, Desktop, ImportItem, Paths, QueueSnapshot, Receipt,
    TaskDetail, TaskStatus, TaskSummary,
};
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ToastKind {
    Info,
    Success,
    Error,
}

enum Message {
    Snapshot(String, Vec<TaskSummary>, QueueSnapshot, Option<Box<TaskDetail>>),
    Finished(Option<(String, ToastKind)>),
    Failed(String),
    Info(String),
    RefreshFailed(String),
    Selected(String),
    SettingsReady(Box<preferences::Preferences>),
    SettingsFailed(String),
    OpenSettingsProvider(String),
}

type Error = Box<dyn std::error::Error + Send + Sync>;

pub struct App {
    core: Arc<AppState>,
    tx: mpsc::Sender<Message>,
    rx: mpsc::Receiver<Message>,
    _tray: tray_icon::TrayIcon,
    quit: Arc<AtomicBool>,
    selected: String,
    files: Vec<TaskSummary>,
    queue: QueueSnapshot,
    record: Option<TaskDetail>,
    notice: String,
    notice_kind: ToastKind,
    notice_start: f64,
    notice_until: f64,
    refreshing: bool,
    refresh_pending: Arc<AtomicBool>,
    next_refresh: Instant,
    settings: Option<preferences::Preferences>,
    settings_open: bool,
    settings_loading: bool,
    pending_key_provider: Option<String>,
    file_list: FileList,
    workspace: Workspace,
    pending: bool,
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

fn export_payload(
    record: &TaskDetail,
    format: &'static str,
    field: &'static str,
) -> Result<(String, String, fs::ExportFormat), String> {
    let name = record.summary.name.as_deref().or(record.summary.filename.as_deref()).unwrap_or("转写");
    let stem = name.rsplit_once('.').map(|(s, _)| s).unwrap_or(name);
    let (content, suffix) = if field.is_empty() {
        (serde_json::to_string(record).unwrap_or_default(), "完整记录")
    } else if field == "text" {
        (record.text.clone().unwrap_or_default(), "原文")
    } else {
        (record.polished_text.clone().unwrap_or_default(), "规整")
    };
    if content.trim().is_empty() {
        return Err(if field == "polished_text" {
            "该文件暂无规整结果，无法导出".into()
        } else if field == "text" {
            "该文件暂无转写原文，无法导出".into()
        } else {
            "暂无可导出的内容".into()
        });
    }
    let kind = match format {
        "txt" => fs::ExportFormat::Txt,
        "md" => fs::ExportFormat::Md,
        _ => fs::ExportFormat::Json,
    };
    let ext = match format {
        "txt" => "txt",
        "md" => "md",
        _ => "json",
    };
    let suggested = format!("{}_{}.{}", stem, suffix, ext);
    Ok((content, suggested, kind))
}

fn toolbar_badge(ui: &egui::Ui, full: Rect, left_bound: f32, p: &Palette, name: &str, duration_ms: u64) {
    if name.is_empty() {
        return;
    }
    let duration = (duration_ms > 0).then(|| crate::file_list::duration(duration_ms));
    let dur_galley = duration.map(|text| {
        ui.painter()
            .layout_no_wrap(text, FontId::monospace(10.0), p.text_disabled)
    });
    let badge_width = dur_galley.as_ref().map(|g| g.size().x + 8.0).unwrap_or(0.0);
    let gap = if dur_galley.is_some() { 8.0 } else { 0.0 };
    let half_room = (full.center().x - left_bound - 6.0).max(40.0);
    let max_name_width = (half_room * 2.0 - badge_width - gap).max(40.0);
    let mut job = LayoutJob::simple_singleline(
        name.to_owned(),
        FontId::proportional(12.0),
        p.text_secondary,
    );
    job.wrap = egui::epaint::text::TextWrapping::truncate_at_width(max_name_width);
    let name_galley = ui.painter().layout_job(job);
    let name_width = name_galley.size().x;
    let total = name_width + gap + badge_width;
    let start_x = full.center().x - total / 2.0;
    let cy = full.center().y;
    ui.painter().galley(
        Pos2::new(start_x, cy - name_galley.size().y / 2.0),
        name_galley,
        p.text_secondary,
    );
    if let Some(galley) = dur_galley {
        let bx = start_x + name_width + gap;
        let badge_rect = Rect::from_min_size(
            Pos2::new(bx, cy - 8.0),
            Vec2::new(galley.size().x + 8.0, 16.0),
        );
        ui.painter()
            .rect_filled(badge_rect, CornerRadius::same(6), p.elevated);
        ui.painter().galley(
            Pos2::new(bx + 4.0, cy - galley.size().y / 2.0),
            galley,
            p.text_disabled,
        );
    }
}

fn status_separator(ui: &mut egui::Ui, p: &Palette) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(1.0, 10.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::ZERO, with_alpha(p.border, 0.5));
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Result<Self, Error> {
        desktop::fonts(&cc.egui_ctx)?;
        design::install(&cc.egui_ctx);
        let quit = Arc::new(AtomicBool::new(false));
        let tray = desktop::tray(cc, quit.clone())?;
        let (tx, rx) = mpsc::channel();
        let ctx = cc.egui_ctx.clone();
        let notices = tx.clone();
        let key_requests = tx.clone();
        let wake = ctx.clone();
        let notify = ctx.clone();
        let refresh_pending = Arc::new(AtomicBool::new(true));
        let pending = refresh_pending.clone();
        let desktop = Desktop {
            save: |name, ext| {
                rfd::FileDialog::new()
                    .set_file_name(name)
                    .add_filter(ext, &[ext])
                    .save_file()
            },
            confirm: |what| {
                rfd::MessageDialog::new()
                    .set_title("听稿 · 操作确认")
                    .set_description(what)
                    .set_buttons(rfd::MessageButtons::OkCancel)
                    .show()
                    == rfd::MessageDialogResult::Ok
            },
            request_key: Box::new(move |provider| {
                let _ = key_requests.send(Message::OpenSettingsProvider(provider));
                wake.send_viewport_cmd(ViewportCommand::Visible(true));
                wake.send_viewport_cmd(ViewportCommand::Focus);
                wake.request_repaint();
                Ok(())
            }),
            notice: Box::new(move |text| {
                let _ = notices.send(Message::Info(text));
                notify.request_repaint();
            }),
            repaint: Box::new(move || {
                if !pending.swap(true, Ordering::AcqRel) {
                    ctx.request_repaint();
                }
            }),
        };
        let core = AppState::open(Paths::installed()?, desktop)?;

        // Load the saved theme/settings once at startup so the first frame already
        // uses the configured appearance. The settings pane only toggles visibility.
        let load_core = core.clone();
        let load_tx = tx.clone();
        let load_ctx = cc.egui_ctx.clone();
        tokio::spawn(async move {
            match preferences::Preferences::load(load_core, None).await {
                Ok(settings) => {
                    let _ = load_tx.send(Message::SettingsReady(Box::new(settings)));
                }
                Err(error) => {
                    let _ = load_tx.send(Message::SettingsFailed(error));
                }
            }
            load_ctx.request_repaint();
        });

        Ok(Self {
            core,
            tx,
            rx,
            _tray: tray,
            quit,
            selected: String::new(),
            files: Vec::new(),
            queue: QueueSnapshot {
                concurrency: 1,
                running: Vec::new(),
                queued: Vec::new(),
            },
            record: None,
            notice: String::new(),
            notice_kind: ToastKind::Info,
            notice_start: 0.0,
            notice_until: 0.0,
            refreshing: false,
            refresh_pending,
            next_refresh: Instant::now(),
            settings: None,
            settings_open: false,
            settings_loading: true,
            pending_key_provider: None,
            file_list: FileList::default(),
            workspace: Workspace::default(),
            pending: false,
        })
    }

    fn submit<F>(&self, ctx: &egui::Context, work: F)
    where
        F: std::future::Future<Output = Result<Message, String>> + Send + 'static,
    {
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        tokio::spawn(async move {
            let message = match work.await {
                Ok(message) => message,
                Err(error) => Message::Failed(error),
            };
            let _ = tx.send(message);
            ctx.request_repaint();
        });
    }

    fn set_toast(&mut self, ctx: &egui::Context, text: String, kind: ToastKind) {
        if text.is_empty() {
            return;
        }
        let now = ctx.input(|i| i.time);
        let same = self.notice == text && self.notice_kind == kind && now < self.notice_until + 0.25;
        if !same {
            self.notice = text;
            self.notice_kind = kind;
            self.notice_start = now;
            self.notice_until = now + 3.0;
        }
        ctx.request_repaint();
    }

    fn import(&mut self, ctx: &egui::Context, paths: Vec<PathBuf>) {
        self.pending = true;
        let core = self.core.clone();
        self.submit(ctx, async move {
            if paths.is_empty() || paths.len() > mimo_core::constants::MAX_IMPORT_BATCH {
                return Err("请检查导入数量".into());
            }
            let mut items = Vec::with_capacity(paths.len());
            for path in paths {
                let meta = tokio::fs::metadata(&path).await.map_err(|_| "文件不可读")?;
                if !meta.is_file() {
                    return Err("请选择普通媒体文件".into());
                }
                let path = path
                    .into_os_string()
                    .into_string()
                    .map_err(|_| "文件名无法转换")?;
                let duration = fs::get_audio_duration(core.clone(), path.clone())
                    .await
                    .unwrap_or_default();
                items.push(ImportItem {
                    path,
                    size: meta.len(),
                    duration,
                });
            }
            let receipt = dispatch(&core, Command::Import(items)).await?;
            let Receipt::Admissions(rows) = receipt else {
                return Err("导入回执格式错误".into());
            };
            let first = rows
                .iter()
                .find(|row| row.duplicate != Some(true))
                .or_else(|| rows.first())
                .ok_or("没有导入文件")?;
            Ok(Message::Selected(first.summary.id.clone()))
        });
    }

    fn action(&mut self, ctx: &egui::Context, command: Command) {
        self.pending = true;
        let core = self.core.clone();
        self.submit(ctx, async move {
            dispatch(&core, command).await?;
            Ok(Message::Finished(None))
        });
    }

    fn export_record(
        &mut self,
        ctx: &egui::Context,
        record: TaskDetail,
        format: &'static str,
        field: &'static str,
    ) {
        match export_payload(&record, format, field) {
            Ok((content, suggested, kind)) => {
                self.pending = true;
                let core = self.core.clone();
                self.submit(ctx, async move {
                    let path = fs::export_file(core, content, suggested, kind).await?;
                    Ok(Message::Finished(path.map(|_| ("已导出".to_owned(), ToastKind::Success))))
                });
            }
            Err(error) => {
                self.submit(ctx, async move { Err::<Message, String>(error) });
            }
        }
    }

    fn export_by_id(
        &mut self,
        ctx: &egui::Context,
        id: String,
        format: &'static str,
        field: &'static str,
    ) {
        self.pending = true;
        let core = self.core.clone();
        self.submit(ctx, async move {
            let Receipt::Record(record) = dispatch(&core, Command::Records(Some(id))).await? else {
                return Err("记录详情格式错误".into());
            };
            let (content, suggested, kind) = export_payload(&record, format, field)?;
            let path = fs::export_file(core, content, suggested, kind).await?;
            Ok(Message::Finished(path.map(|_| ("已导出".to_owned(), ToastKind::Success))))
        });
    }

    fn refresh(&mut self, ctx: &egui::Context) {
        if self.refreshing || !self.refresh_pending.load(Ordering::Acquire) {
            return;
        }
        if let Some(delay) = self.next_refresh.checked_duration_since(Instant::now()) {
            ctx.request_repaint_after(delay);
            return;
        }
        self.refresh_pending.store(false, Ordering::Release);
        self.refreshing = true;
        let core = self.core.clone();
        let id = self.selected.clone();
        self.submit(ctx, async move {
            let result: Result<Message, String> = async {
                let queue = match dispatch(&core, Command::Queue).await? {
                    Receipt::Queue(queue) => queue,
                    _ => return Err("队列快照格式错误".into()),
                };
                let rows = match dispatch(&core, Command::Records(None)).await? {
                    Receipt::Records(rows) => rows,
                    _ => return Err("记录列表格式错误".into()),
                };
                let selected = rows.iter().find(|row| row.id == id).or_else(|| rows.first());
                let detail = match selected {
                    Some(row) => match dispatch(&core, Command::Records(Some(row.id.clone()))).await? {
                        Receipt::Record(record) => Some(*record),
                        _ => return Err("记录详情格式错误".into()),
                    },
                    None => None,
                };
                Ok(Message::Snapshot(id, rows, queue, detail.map(Box::new)))
            }
            .await;
            Ok(result.unwrap_or_else(Message::RefreshFailed))
        });
    }

    fn open_settings(&mut self, ctx: &egui::Context, provider: Option<String>) {
        self.settings_open = true;
        if let Some(provider) = provider {
            if let Some(settings) = &mut self.settings {
                settings.focus_key_provider(provider);
                ctx.request_repaint();
                return;
            }
            self.pending_key_provider = Some(provider);
        }
        if let Some(settings) = &mut self.settings {
            if let Some(provider) = self.pending_key_provider.take() {
                settings.focus_key_provider(provider);
            }
            ctx.request_repaint();
            return;
        }
        ctx.request_repaint();
        if self.settings_loading {
            return;
        }
        self.settings_loading = true;
        let core = self.core.clone();
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        tokio::spawn(async move {
            match preferences::Preferences::load(core, None).await {
                Ok(settings) => {
                    let _ = tx.send(Message::SettingsReady(Box::new(settings)));
                }
                Err(error) => {
                    let _ = tx.send(Message::SettingsFailed(error));
                }
            }
            ctx.request_repaint();
        });
    }

    fn close_settings(&mut self) {
        if let Some(mut settings) = self.settings.take() {
            settings.clear_sensitive_inputs();
        }
        self.settings_open = false;
        self.settings_loading = false;
        self.pending_key_provider = None;
    }

    fn handle_list(&mut self, ctx: &egui::Context, actions: Vec<ListAction>) {
        for action in actions {
            match action {
                ListAction::Select(id) => {
                    self.selected = id;
                    self.record = None;
                    self.settings_open = false;
                    self.refresh_pending.store(true, Ordering::Release);
                    self.next_refresh = Instant::now();
                    ctx.request_repaint();
                }
                ListAction::Remove(id) => {
                    if rfd::MessageDialog::new()
                        .set_title("听稿 · 移除记录")
                        .set_description("移除记录会取消进行中的任务，但不会删除磁盘上的源文件。继续吗？")
                        .set_buttons(rfd::MessageButtons::YesNo)
                        .show()
                        == rfd::MessageDialogResult::Yes
                    {
                        self.action(ctx, Command::Remove { id });
                    }
                }
                ListAction::Task { id, op } => match op {
                    TaskOp::Pause => self.action(ctx, Command::TaskPause { id }),
                    TaskOp::Resume => self.action(ctx, Command::TaskResume { id }),
                    TaskOp::Cancel => self.action(ctx, Command::TaskCancel { id }),
                    TaskOp::Retry => {
                        let status = self
                            .files
                            .iter()
                            .find(|f| f.id == id)
                            .and_then(|f| f.status)
                            .unwrap_or(TaskStatus::Waiting);
                        let overwrite = matches!(
                            status,
                            TaskStatus::Completed | TaskStatus::Failed | TaskStatus::Cancelled
                        );
                        if overwrite
                            && rfd::MessageDialog::new()
                                .set_title("听稿 · 重新转写")
                                .set_description(
                                    "重新转写会覆盖现有转写原文、规整稿与时间轴，建议先导出需要保留的结果。继续吗？",
                                )
                                .set_buttons(rfd::MessageButtons::YesNo)
                                .show()
                                != rfd::MessageDialogResult::Yes
                        {
                            continue;
                        }
                        self.action(ctx, Command::TaskRetry { id });
                    }
                },
                ListAction::Polish(id) => self.action(ctx, Command::Polish { id, prompt_id: None }),
                ListAction::CancelPolish(id) => self.action(ctx, Command::CancelPolish { id }),
                ListAction::Export { id, format, field } => {
                    self.export_by_id(ctx, id, format, field);
                }
                ListAction::ToggleSettings => {
                    if self.settings_open {
                        self.close_settings();
                    } else {
                        self.open_settings(ctx, None);
                    }
                }
            }
        }
    }

    fn handle_workspace(&mut self, ctx: &egui::Context, actions: Vec<WorkspaceAction>) {
        for action in actions {
            match action {
                WorkspaceAction::Import => {
                    if let Some(paths) = rfd::FileDialog::new()
                        .add_filter("音频或视频文件", mimo_core::constants::IMPORT_EXTENSIONS)
                        .pick_files()
                    {
                        self.import(ctx, paths);
                    }
                }
                WorkspaceAction::Task(op) => {
                    let id = self.selected.clone();
                    let command = match op {
                        WorkspaceTaskAction::Pause => Command::TaskPause { id },
                        WorkspaceTaskAction::Resume => Command::TaskResume { id },
                        WorkspaceTaskAction::Retry => Command::TaskRetry { id },
                        WorkspaceTaskAction::Cancel => Command::TaskCancel { id },
                    };
                    self.action(ctx, command);
                }
                WorkspaceAction::Polish => self.action(
                    ctx,
                    Command::Polish {
                        id: self.selected.clone(),
                        prompt_id: None,
                    },
                ),
                WorkspaceAction::CancelPolish => self.action(
                    ctx,
                    Command::CancelPolish {
                        id: self.selected.clone(),
                    },
                ),
                WorkspaceAction::Export(format, field) => {
                    if let Some(record) = self.record.clone() {
                        self.export_record(ctx, record, format, field);
                    }
                }
                WorkspaceAction::Remove => {
                    self.action(ctx, Command::Remove { id: self.selected.clone() });
                }
            }
        }
    }

    fn render_toast(&mut self, ctx: &egui::Context, p: &Palette) {
        if self.notice.is_empty() {
            return;
        }
        let now = ctx.input(|i| i.time);
        if now > self.notice_until + 0.25 {
            self.notice.clear();
            return;
        }
        let enter = ease(((now - self.notice_start) / 0.25) as f32);
        let leave = if now >= self.notice_until {
            1.0 - ease(((now - self.notice_until) / 0.25) as f32)
        } else {
            1.0
        };
        let alpha = enter.min(leave);
        let offset = -6.0 * (1.0 - enter);
        let (bg, fg, border) = match self.notice_kind {
            ToastKind::Info => (p.elevated, p.text, p.border),
            ToastKind::Success => (p.success_muted, p.success, p.success),
            ToastKind::Error => (p.danger_muted, p.danger, p.danger),
        };
        let text = self.notice.clone();
        egui::Area::new(egui::Id::unique("toast-area"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_TOP, [0.0, 56.0 + offset])
            .interactable(false)
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(with_alpha(bg, alpha))
                    .stroke(Stroke::new(1.0, with_alpha(border, alpha)))
                    .corner_radius(CornerRadius::same(design::RADIUS_MD))
                    .inner_margin(Margin::symmetric(16, 8))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(text)
                                .size(12.0)
                                .color(with_alpha(fg, alpha)),
                        );
                    });
            });
        ctx.request_repaint_after(Duration::from_millis(16));
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        if self.quit.load(Ordering::Acquire) {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        } else if ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            if let Some(settings) = &mut self.settings {
                settings.clear_sensitive_inputs();
            }
            self.pending_key_provider = None;
            if let Some(window) = frame.winit_window() {
                window.set_visible(false);
            }
        }
        while let Ok(message) = self.rx.try_recv() {
            match message {
                Message::Snapshot(requested, files, queue, record) => {
                    self.refreshing = false;
                    if requested != self.selected {
                        self.refresh_pending.store(true, Ordering::Release);
                        self.next_refresh = Instant::now();
                        continue;
                    }
                    self.files = files;
                    self.queue = queue;
                    if self.selected.is_empty()
                        || !self.files.iter().any(|f| f.id == self.selected)
                    {
                        self.selected = record
                            .as_ref()
                            .map(|r| r.summary.id.clone())
                            .unwrap_or_default();
                    }
                    if record
                        .as_ref()
                        .is_some_and(|r| r.summary.id == self.selected)
                    {
                        self.record = record.map(|r| *r);
                    } else if self.selected.is_empty() {
                        self.record = None;
                    }
                    self.next_refresh = Instant::now() + Duration::from_millis(250);
                }
                Message::Finished(toast) => {
                    self.pending = false;
                    if let Some((text, kind)) = toast {
                        self.set_toast(ctx, text, kind);
                    }
                    self.refresh_pending.store(true, Ordering::Release);
                    self.next_refresh = Instant::now();
                    ctx.request_repaint();
                }
                Message::Failed(error) => {
                    self.pending = false;
                    self.set_toast(ctx, error, ToastKind::Error);
                    self.refresh_pending.store(true, Ordering::Release);
                    self.next_refresh = Instant::now();
                }
                Message::Info(text) => {
                    self.set_toast(ctx, text, ToastKind::Info);
                }
                Message::RefreshFailed(error) => {
                    self.refreshing = false;
                    self.set_toast(ctx, error, ToastKind::Error);
                    self.refresh_pending.store(true, Ordering::Release);
                    self.next_refresh = Instant::now() + Duration::from_secs(1);
                }
                Message::Selected(id) => {
                    self.selected = id;
                    self.record = None;
                    self.settings_open = false;
                    self.pending = false;
                    self.refresh_pending.store(true, Ordering::Release);
                    self.next_refresh = Instant::now();
                    ctx.request_repaint();
                }
                Message::SettingsReady(mut settings) => {
                    self.settings_loading = false;
                    if let Some(provider) = self.pending_key_provider.take() {
                        settings.focus_key_provider(provider);
                    }
                    self.settings = Some(*settings);
                    ctx.request_repaint();
                }
                Message::SettingsFailed(error) => {
                    self.settings_loading = false;
                    self.pending_key_provider = None;
                    self.set_toast(ctx, error, ToastKind::Error);
                }
                Message::OpenSettingsProvider(provider) => {
                    self.open_settings(ctx, Some(provider));
                }
            }
        }
        self.refresh(ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let theme = self
            .settings
            .as_ref()
            .and_then(|s| s.theme())
            .map(|s| design::Theme::parse(&s))
            .unwrap_or(design::Theme::System);
        design::apply(&ctx, theme);
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_owned())
                .collect()
        });
        if !dropped.is_empty() {
            self.import(&ctx, dropped);
        }
        let dragging = ctx.input(|i| !i.raw.hovered_files.is_empty());
        let p = design::current_palette(ui);

        // Toolbar: 48px surface, bottom border, import on the left, selected file centered.
        let current_summary = self
            .record
            .as_ref()
            .map(|r| &r.summary)
            .or_else(|| self.files.iter().find(|f| f.id == self.selected));
        let current_name = current_summary
            .and_then(|s| s.name.as_deref().or(s.filename.as_deref()))
            .unwrap_or("")
            .to_owned();
        let current_duration = current_summary.map(|s| s.duration_ms).unwrap_or(0);
        let selected_model = current_summary
            .map(|s| s.model.as_str())
            .filter(|s| !s.is_empty())
            .or_else(|| {
                self.files
                    .iter()
                    .map(|f| f.model.as_str())
                    .find(|s| !s.is_empty())
            })
            .unwrap_or("待机")
            .to_owned();
        egui::Panel::top("toolbar")
            .exact_size(design::TOOLBAR)
            .frame(
                egui::Frame::new()
                    .fill(p.surface)
                    .inner_margin(Margin::symmetric(16, 0)),
            )
            .show(ui, |ui| {
                let full = ui.max_rect();
                ui.painter().hline(
                    (full.left() - 16.0)..=(full.right() + 16.0),
                    full.bottom() - 0.5,
                    Stroke::new(1.0, p.border),
                );
                let left_rect = Rect::from_min_max(
                    full.min,
                    Pos2::new((full.left() + 320.0).min(full.right() - 90.0), full.bottom()),
                );
                let right_rect = Rect::from_min_max(
                    Pos2::new(full.right() - 80.0, full.top()),
                    full.max,
                );
                ui.scope_builder(
                    egui::UiBuilder::new()
                        .max_rect(left_rect)
                        .layout(egui::Layout::left_to_right(egui::Align::Center)),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        if components::button_icon(ui, components::Icon::Import, "导入").clicked() {
                            if let Some(paths) = rfd::FileDialog::new()
                                .add_filter(
                                    "音频或视频文件",
                                    mimo_core::constants::IMPORT_EXTENSIONS,
                                )
                                .pick_files()
                            {
                                self.import(&ctx, paths);
                            }
                        }
                        ui.add(
                            egui::Label::new(
                                RichText::new("可导入音频或视频文件（仅提取音轨）")
                                    .size(10.0)
                                    .color(p.text_tertiary),
                            )
                            .truncate(),
                        );
                    },
                );
                toolbar_badge(ui, full, left_rect.right(), &p, &current_name, current_duration);
                ui.scope_builder(
                    egui::UiBuilder::new()
                        .max_rect(right_rect)
                        .layout(egui::Layout::right_to_left(egui::Align::Center)),
                    |ui| {
                        if self.pending {
                            ui.spinner();
                        }
                    },
                );
            });

        // Status bar: 26px surface, top border, legacy mono labels.
        let completed = self
            .files
            .iter()
            .filter(|f| f.status == Some(TaskStatus::Completed))
            .count();
        let total = self.files.len();
        egui::Panel::bottom("statusbar")
            .exact_size(design::STATUSBAR)
            .frame(
                egui::Frame::new()
                    .fill(p.surface)
                    .inner_margin(Margin::symmetric(12, 0)),
            )
            .show(ui, |ui| {
                let full = ui.max_rect();
                ui.painter().hline(
                    (full.left() - 12.0)..=(full.right() + 12.0),
                    full.top() + 0.5,
                    Stroke::new(1.0, p.border),
                );
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.label(
                        RichText::new(selected_model.as_str())
                            .font(FontId::monospace(10.0))
                            .color(p.text_tertiary),
                    );
                    status_separator(ui, &p);
                    ui.label(RichText::new("文件").size(9.0).color(p.text_disabled));
                    ui.label(
                        RichText::new(total.to_string())
                            .font(FontId::monospace(10.0))
                            .color(p.text_tertiary),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            RichText::new(format!("{completed}/{total}"))
                                .font(FontId::monospace(10.0))
                                .color(p.text_tertiary),
                        );
                    });
                });
            });

        // Fixed 280px sidebar; the separator cannot be dragged.
        let sidebar = design::sidebar_width(ui.available_width());
        egui::Panel::left("files")
            .resizable(false)
            .show_separator_line(false)
            .exact_size(sidebar)
            .frame(
                egui::Frame::new()
                    .fill(p.surface)
                    .inner_margin(Margin::same(0)),
            )
            .show(ui, |ui| {
                let actions = self.file_list.show(
                    ui,
                    &self.files,
                    &self.selected,
                    self.settings_open,
                    dragging,
                );
                self.handle_list(&ctx, actions);
            });

        // Right pane: workspace and settings share the same flat area.
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(p.canvas).inner_margin(Margin::same(0)))
            .show(ui, |ui| {
                if self.settings_open {
                    let mut close = false;
                    let mut retry = false;
                    if let Some(settings) = self.settings.as_mut() {
                        close = !settings.show(ui, &self.core);
                    } else {
                        ui.vertical_centered(|ui| {
                            ui.add_space(80.0);
                            if self.settings_loading {
                                ui.spinner();
                                ui.add_space(8.0);
                                ui.label(
                                    RichText::new("正在读取设置…")
                                        .size(12.0)
                                        .color(p.text_tertiary),
                                );
                            } else {
                                ui.label(
                                    RichText::new("设置加载失败")
                                        .size(13.0)
                                        .color(p.text_secondary),
                                );
                                ui.add_space(12.0);
                                if components::primary(ui, "重试").clicked() {
                                    retry = true;
                                }
                            }
                        });
                    }
                    if close {
                        self.close_settings();
                    } else if retry {
                        self.open_settings(&ctx, None);
                    }
                } else {
                    let actions = self.workspace.show(ui, self.record.as_ref(), self.pending);
                    self.handle_workspace(&ctx, actions);
                }
            });

        self.render_toast(&ctx, &p);
    }
}
