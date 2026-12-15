use crate::{components, design, desktop, file_list::{Action as ListAction, FileList}, preferences, workspace::{Action as WorkspaceAction, TaskAction as WorkspaceTaskAction, Workspace}};
use eframe::egui::{self, RichText, ViewportCommand};
use mimo_core::{dispatch, fs, AppState, Command, Desktop, ImportItem, Paths, QueueSnapshot, Receipt, TaskDetail, TaskStatus, TaskSummary};
use std::{path::PathBuf, sync::{atomic::{AtomicBool, Ordering}, mpsc, Arc}, time::{Duration, Instant}};

enum Message {
    Snapshot(String, Vec<TaskSummary>, QueueSnapshot, Option<Box<TaskDetail>>),
    Notice(String),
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
    refreshing: bool,
    refresh_pending: Arc<AtomicBool>,
    next_refresh: Instant,
    settings: Option<preferences::Preferences>,
    settings_loading: bool,
    pending_key_provider: Option<String>,
    file_list: FileList,
    workspace: Workspace,
    pending: bool,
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
            save: |name, ext| rfd::FileDialog::new().set_file_name(name).add_filter(ext, &[ext]).save_file(),
            confirm: |what| rfd::MessageDialog::new().set_title("听稿 · 操作确认").set_description(what).set_buttons(rfd::MessageButtons::OkCancel).show() == rfd::MessageDialogResult::Ok,
            request_key: Box::new(move |provider| {
                let _ = key_requests.send(Message::OpenSettingsProvider(provider));
                wake.send_viewport_cmd(ViewportCommand::Visible(true));
                wake.send_viewport_cmd(ViewportCommand::Focus);
                wake.request_repaint();
                Ok(())
            }),
            notice: Box::new(move |text| { let _ = notices.send(Message::Notice(text)); notify.request_repaint(); }),
            repaint: Box::new(move || { if !pending.swap(true, Ordering::AcqRel) { ctx.request_repaint(); } }),
        };
        let core = AppState::open(Paths::installed()?, desktop)?;
        Ok(Self {
            core, tx, rx, _tray: tray, quit, selected: String::new(), files: Vec::new(),
            queue: QueueSnapshot { concurrency: 1, running: Vec::new(), queued: Vec::new() }, record: None,
            notice: String::new(), refreshing: false, refresh_pending, next_refresh: Instant::now(), settings: None,
            settings_loading:false, pending_key_provider:None,
            file_list: FileList::default(), workspace: Workspace::default(), pending: false,
        })
    }

    fn submit<F>(&self, ctx: &egui::Context, work: F)
    where F: std::future::Future<Output = Result<Message, String>> + Send + 'static {
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        tokio::spawn(async move { let _ = tx.send(work.await.unwrap_or_else(Message::Notice)); ctx.request_repaint(); });
    }

    fn import(&self, ctx: &egui::Context, paths: Vec<PathBuf>) {
        let core = self.core.clone();
        self.submit(ctx, async move {
            if paths.is_empty() || paths.len() > mimo_core::constants::MAX_IMPORT_BATCH { return Err("请检查导入数量".into()); }
            let mut items = Vec::with_capacity(paths.len());
            for path in paths {
                let meta = tokio::fs::metadata(&path).await.map_err(|_| "文件不可读")?;
                if !meta.is_file() { return Err("请选择普通媒体文件".into()); }
                let path = path.into_os_string().into_string().map_err(|_| "文件名无法转换")?;
                let duration = fs::get_audio_duration(core.clone(), path.clone()).await.unwrap_or_default();
                items.push(ImportItem { path, size: meta.len(), duration });
            }
            let receipt = dispatch(&core, Command::Import(items)).await?;
            let Receipt::Admissions(rows) = receipt else { return Err("导入回执格式错误".into()); };
            let first = rows.iter().find(|row| row.duplicate != Some(true)).or_else(|| rows.first()).ok_or("没有导入文件")?;
            Ok(Message::Selected(first.summary.id.clone()))
        });
    }

    fn action(&mut self, ctx:&egui::Context, command:Command) {
        self.pending=true;
        let core=self.core.clone();
        self.submit(ctx,async move {dispatch(&core,command).await?;Ok(Message::Notice(String::new()))});
    }

    fn export(&self, ctx:&egui::Context, format:&str, field:&str) {
        let Some(record)=self.record.clone() else{return};
        let name=record.summary.name.as_deref().unwrap_or("转写").to_owned();
        let content=if field.is_empty(){serde_json::to_string(&record).unwrap_or_default()}else{match field{"text"=>record.text.unwrap_or_default(),"polished_text"=>record.polished_text.unwrap_or_default(),_=>String::new()}};
        let kind=match format {"txt"=>fs::ExportFormat::Txt,"md"=>fs::ExportFormat::Md,_=>fs::ExportFormat::Json};
        let core=self.core.clone();
        self.submit(ctx,async move {let path=fs::export_file(core,content,name,kind).await?;Ok(Message::Notice(if path.is_some(){"已导出".into()}else{String::new()}))});
    }

    fn refresh(&mut self, ctx:&egui::Context) {
        if self.refreshing || !self.refresh_pending.load(Ordering::Acquire) { return; }
        if let Some(delay)=self.next_refresh.checked_duration_since(Instant::now()){ctx.request_repaint_after(delay);return;}
        self.refresh_pending.store(false,Ordering::Release);self.refreshing=true;
        let core=self.core.clone();let id=self.selected.clone();
        self.submit(ctx,async move {
            let snapshot=async {
                let queue=match dispatch(&core,Command::Queue).await? { Receipt::Queue(queue)=>queue, _=>return Err("队列快照格式错误".into()) };
                let rows=match dispatch(&core,Command::Records(None)).await? { Receipt::Records(rows)=>rows, _=>return Err("记录列表格式错误".into()) };
                let selected=rows.iter().find(|row|row.id==id).or_else(||rows.first());
                let detail=match selected {
                    Some(row)=>match dispatch(&core,Command::Records(Some(row.id.clone()))).await? { Receipt::Record(record)=>Some(*record), _=>return Err("记录详情格式错误".into()) },
                    None=>None,
                };
                Ok(Message::Snapshot(id,rows,queue,detail.map(Box::new)))
            }.await;
            Ok(snapshot.unwrap_or_else(Message::RefreshFailed))
        });
    }

    fn open_settings(&mut self, ctx:&egui::Context, provider:Option<String>) {
        if let Some(settings)=&mut self.settings {
            if let Some(provider)=provider { settings.focus_key_provider(provider); }
            ctx.request_repaint();
            return;
        }
        if let Some(provider)=provider { self.pending_key_provider=Some(provider); }
        if self.settings_loading { return; }
        self.settings_loading=true;
        let core=self.core.clone();let tx=self.tx.clone();let ctx=ctx.clone();
        tokio::spawn(async move {
            match preferences::Preferences::load(core,None).await {
                Ok(settings) => { let _ = tx.send(Message::SettingsReady(Box::new(settings))); }
                Err(error) => { let _ = tx.send(Message::SettingsFailed(error)); }
            }
            ctx.request_repaint();
        });
        self.pending=true;
    }

    fn handle_list(&mut self, ctx:&egui::Context, actions:Vec<ListAction>) {
        for action in actions {match action {
            ListAction::Import=>if let Some(paths)=rfd::FileDialog::new().add_filter("音视频",mimo_core::constants::IMPORT_EXTENSIONS).pick_files(){self.import(ctx,paths)},
            ListAction::Select(id)=>{self.selected=id;self.record=None;self.refresh_pending.store(true,Ordering::Release);self.next_refresh=Instant::now();}
            ListAction::Remove(id)=>{if rfd::MessageDialog::new().set_title("听稿 · 移除记录").set_description("移除记录会取消进行中的任务，但不会删除磁盘上的源文件。继续吗？").set_buttons(rfd::MessageButtons::YesNo).show()==rfd::MessageDialogResult::Yes{self.action(ctx,Command::Remove{id});}},
        }}
    }

    fn handle_workspace(&mut self,ctx:&egui::Context,actions:Vec<WorkspaceAction>){for action in actions {match action {
        WorkspaceAction::Import=>if let Some(paths)=rfd::FileDialog::new().add_filter("音视频",mimo_core::constants::IMPORT_EXTENSIONS).pick_files(){self.import(ctx,paths)},
        WorkspaceAction::Task(op)=>{let id=self.selected.clone();let command=match op{WorkspaceTaskAction::Pause=>Command::TaskPause{id},WorkspaceTaskAction::Resume=>Command::TaskResume{id},WorkspaceTaskAction::Retry=>Command::TaskRetry{id},WorkspaceTaskAction::Cancel=>Command::TaskCancel{id}};self.action(ctx,command)},
        WorkspaceAction::Polish=>self.action(ctx,Command::Polish{id:self.selected.clone(),prompt_id:None}),
        WorkspaceAction::CancelPolish=>self.action(ctx,Command::CancelPolish{id:self.selected.clone()}),
        WorkspaceAction::Export(format,field)=>self.export(ctx,format,field),
        WorkspaceAction::Remove=>self.action(ctx,Command::Remove{id:self.selected.clone()}),
    }}}
}

impl eframe::App for App {
    fn logic(&mut self,ctx:&egui::Context,frame:&mut eframe::Frame){
        if self.quit.load(Ordering::Acquire) {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        } else if ctx.input(|i|i.viewport().close_requested()) {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            if let Some(settings)=&mut self.settings { settings.clear_sensitive_inputs(); }
            self.pending_key_provider=None;
            if let Some(window)=frame.winit_window() { window.set_visible(false); }
        }
        while let Ok(message)=self.rx.try_recv(){match message {
            Message::Snapshot(requested,files,queue,record)=>{self.refreshing=false;self.pending=false;if requested!=self.selected{continue;}self.files=files;self.queue=queue;if self.selected.is_empty()||record.as_ref().is_some_and(|r|r.summary.id==self.selected)||!self.files.iter().any(|r|r.id==self.selected){self.selected=record.as_ref().map(|r|r.summary.id.clone()).unwrap_or_default();self.record=record.map(|r|*r);}self.next_refresh=Instant::now()+Duration::from_millis(250);}
            Message::Notice(text)=>{self.notice=text;self.pending=false;self.refresh_pending.store(true,Ordering::Release);}
            Message::RefreshFailed(error)=>{self.refreshing=false;self.pending=false;self.notice=error;self.refresh_pending.store(true,Ordering::Release);self.next_refresh=Instant::now()+Duration::from_secs(1);}
            Message::Selected(id)=>{self.selected=id;self.record=None;self.pending=false;self.refresh_pending.store(true,Ordering::Release);self.next_refresh=Instant::now();}
            Message::SettingsReady(mut settings)=>{self.settings_loading=false;self.pending=false;if let Some(provider)=self.pending_key_provider.take(){settings.focus_key_provider(provider);}self.settings=Some(*settings);}
            Message::SettingsFailed(error)=>{self.settings_loading=false;self.pending=false;self.pending_key_provider=None;self.notice=error;}
            Message::OpenSettingsProvider(provider)=>self.open_settings(ctx,Some(provider)),
        }}
        self.refresh(ctx);
    }

    fn ui(&mut self,ui:&mut egui::Ui,_frame:&mut eframe::Frame){
        let ctx=ui.ctx().clone();
        design::apply(&ctx,self.settings.as_ref().and_then(|s|s.theme()).map(|s|design::Theme::parse(&s)).unwrap_or(design::Theme::System));
        let dropped=ctx.input(|i|i.raw.dropped_files.iter().map(|f|f.path().to_owned()).collect::<Vec<_>>());if self.settings.is_none()&&!dropped.is_empty(){self.import(&ctx,dropped);}
        let p=design::current_palette(ui);
        egui::Panel::top("toolbar").exact_size(design::TOOLBAR).frame(egui::Frame::new().fill(p.panel).inner_margin(egui::Margin::symmetric(design::PAD as i8,0))).show(ui,|ui|{ui.horizontal_centered(|ui|{
            ui.add(egui::Label::new(RichText::new("听稿").size(19.0).strong()));
            ui.add_space(4.0);
            if components::primary(ui,"导入文件").clicked(){if let Some(paths)=rfd::FileDialog::new().add_filter("音视频",mimo_core::constants::IMPORT_EXTENSIONS).pick_files(){self.import(&ctx,paths);}}
            let current=self.record.as_ref().and_then(|r|r.summary.name.as_deref()).or_else(||self.files.iter().find(|f|f.id==self.selected).and_then(|f|f.name.as_deref().or(f.filename.as_deref()))).unwrap_or("");
            if !current.is_empty(){ui.add_space(4.0);ui.add(egui::Label::new(RichText::new(current).size(13.0).color(p.muted)).truncate());}
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{if components::secondary(ui,"设置").clicked(){self.open_settings(&ctx,None);}
            if self.pending{ui.spinner();}else if !self.notice.is_empty(){components::muted(ui,&self.notice);}});
        });});
        egui::Panel::bottom("statusbar").exact_size(design::STATUSBAR).frame(egui::Frame::new().fill(p.panel).inner_margin(egui::Margin::symmetric(design::PAD as i8,0))).show(ui,|ui|{ui.horizontal_centered(|ui|{
            components::muted(ui,&format!("{} 个文件",self.files.len()));
            let running=self.queue.running.iter().filter(|f|matches!(f.status,Some(TaskStatus::Processing|TaskStatus::Transcribing|TaskStatus::Polishing))).count();if running>0{ui.add_space(4.0);components::muted(ui,&format!("{} 个进行中",running));}
        });});
        let width=ui.available_width();let sidebar=design::sidebar_width(width);
        egui::Panel::left("files").resizable(true).default_size(sidebar).min_size(design::SIDEBAR_NARROW).max_size(design::SIDEBAR).frame(egui::Frame::new().fill(p.panel).inner_margin(egui::Margin::symmetric(14,12))).show(ui,|ui|{let actions=self.file_list.show(ui,&self.files,&self.selected);self.handle_list(&ctx,actions);});
        egui::CentralPanel::default().frame(egui::Frame::new().fill(p.canvas).inner_margin(egui::Margin::symmetric(24,18))).show(ui,|ui|{let actions=self.workspace.show(ui,self.record.as_ref(),self.pending);self.handle_workspace(&ctx,actions);});
        if let Some(settings)=&mut self.settings {let keep=settings.show(&ctx,&self.core);if !keep{self.settings=None;}}
    }
}
