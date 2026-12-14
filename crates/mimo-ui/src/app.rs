use crate::desktop;
use eframe::egui::{self, ViewportCommand};
use mimo_core::{business_get, business_set, dispatch, fs, settings, AppState, Desktop, Paths};
use serde_json::{json, Value};
use std::{
    path::PathBuf,
    sync::{atomic::{AtomicBool, Ordering}, mpsc, Arc},
    time::{Duration, Instant},
};

enum Message {
    Snapshot(String, Vec<Value>, Value),
    Selected(String),
    Key(String),
    Notice(String),
    RefreshFailed(String),
}

type Error = Box<dyn std::error::Error + Send + Sync>;

pub struct App {
    core: Arc<AppState>,
    tx: mpsc::Sender<Message>,
    rx: mpsc::Receiver<Message>,
    _tray: tray_icon::TrayIcon,
    quit: Arc<AtomicBool>,
    selected: String,
    files: Vec<Value>,
    record: Value,
    notice: String,
    refreshing: bool,
    refresh_pending: Arc<AtomicBool>,
    next_refresh: Instant,
    settings: Option<Preferences>,
}

struct Preferences {
    business: Value,
    provider: String,
    key: String,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Result<Self, Error> {
        desktop::fonts(&cc.egui_ctx)?;
        let quit = Arc::new(AtomicBool::new(false));
        let tray = desktop::tray(cc, quit.clone())?;
        let (tx, rx) = mpsc::channel();
        let ctx = cc.egui_ctx.clone();
        let keys = tx.clone();
        let notices = tx.clone();
        let wake = ctx.clone();
        let notify = ctx.clone();
        let refresh_pending = Arc::new(AtomicBool::new(true));
        let pending = refresh_pending.clone();
        let desktop = Desktop {
            save: |name, ext| rfd::FileDialog::new().set_file_name(name).add_filter(ext, &[ext]).save_file(),
            confirm: |what| rfd::MessageDialog::new().set_title("MiMo · MCP 操作确认")
                .set_description(what).set_buttons(rfd::MessageButtons::OkCancel).show() == rfd::MessageDialogResult::Ok,
            request_key: Box::new(move |provider| {
                keys.send(Message::Key(provider)).map_err(|_| "窗口已关闭")?;
                wake.send_viewport_cmd(ViewportCommand::Visible(true));
                wake.send_viewport_cmd(ViewportCommand::Focus);
                wake.request_repaint();
                Ok(())
            }),
            notice: Box::new(move |text| {
                let _ = notices.send(Message::Notice(text));
                notify.request_repaint();
            }),
            repaint: Box::new(move || {
                if !pending.swap(true, Ordering::AcqRel) { ctx.request_repaint(); }
            }),
        };
        let core = AppState::open(Paths::installed()?, desktop)?;
        Ok(Self { core, tx, rx, _tray: tray, quit, selected: String::new(), files: Vec::new(),
            record: Value::Null, notice: String::new(), refreshing: false, refresh_pending, next_refresh: Instant::now(), settings: None })
    }

    fn submit<F>(&self, ctx: &egui::Context, work: F)
    where F: std::future::Future<Output = Result<Message, String>> + Send + 'static {
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        tokio::spawn(async move {
            let _ = tx.send(work.await.unwrap_or_else(Message::Notice));
            ctx.request_repaint();
        });
    }

    fn import(&self, ctx: &egui::Context, paths: Vec<PathBuf>) {
        let core = self.core.clone();
        self.submit(ctx, async move {
            if paths.is_empty() || paths.len() > mimo_core::constants::MAX_IMPORT_BATCH {
                return Err("请检查导入数量".into());
            }
            let mut items = Vec::new();
            for path in paths {
                let meta = tokio::fs::metadata(&path).await.map_err(|_| "文件不可读")?;
                if !meta.is_file() { return Err("请拖入媒体文件".into()); }
                let path = path.into_os_string().into_string().map_err(|_| "文件名无法转换")?;
                let duration = fs::get_audio_duration(core.clone(), path.clone()).await.unwrap_or_default();
                items.push(json!({"path":path,"size":meta.len(),"duration":duration}));
            }
            let rows = dispatch(&core,"import",json!({"items":items})).await?;
            let rows = rows.as_array().ok_or("导入回执无效")?;
            let first = rows.iter().find(|r| r["duplicate"] != true).or_else(|| rows.first()).ok_or("未导入文件")?;
            Ok(Message::Selected(first["id"].as_str().ok_or("缺少文件编号")?.into()))
        });
    }

    fn action(&self, ctx: &egui::Context, name: &'static str, action: &str) {
        let args = json!({"id": self.selected, "action": action});
        let core = self.core.clone();
        self.submit(ctx, async move {
            dispatch(&core, name, args).await?;
            Ok(Message::Notice(String::new()))
        });
    }

    fn refresh(&mut self, ctx: &egui::Context) {
        if self.refreshing || !self.refresh_pending.load(Ordering::Acquire) { return; }
        if let Some(delay) = self.next_refresh.checked_duration_since(Instant::now()) {
            ctx.request_repaint_after(delay);
            return;
        }
        self.refresh_pending.store(false, Ordering::Release);
        self.refreshing = true;
        let core = self.core.clone();
        let id = self.selected.clone();
        self.submit(ctx, async move {
            let snapshot = async {
                let list = dispatch(&core, "records", json!({})).await?;
                let Value::Array(rows) = list else { return Err("记录格式错误".into()) };
                let selected = rows.iter().find(|r| r["id"] == id).or_else(|| rows.first());
                let detail = match selected {
                    Some(row) => dispatch(&core, "records", json!({"id":row["id"]})).await?,
                    None => Value::Null,
                };
                Ok(Message::Snapshot(id, rows, detail))
            }.await;
            Ok(snapshot.unwrap_or_else(Message::RefreshFailed))
        });
    }

    fn export(&self, ctx: &egui::Context, format: fs::ExportFormat, field: &str) {
        let name = self.record["name"].as_str().unwrap_or("转写").to_owned();
        let content = if field.is_empty() { self.record.to_string() } else { self.record[field].as_str().unwrap_or_default().to_owned() };
        let core = self.core.clone();
        self.submit(ctx, async move {
            let saved = fs::export_file(core, content, name, format).await?;
            Ok(Message::Notice(if saved.is_some() { "已导出".into() } else { String::new() }))
        });
    }

    fn preferences(&mut self, provider: &str) {
        match business_get(self.core.clone()) {
            Ok(business) => self.settings = Some(Preferences {business, provider:provider.into(), key:String::new()}),
            Err(e) => self.notice = e,
        }
    }

    fn show_settings(&mut self, ctx: &egui::Context) {
        let Some(form) = &mut self.settings else {return};
        let mut open = true;
        let mut save = false;
        egui::Window::new("设置").default_width(500.).open(&mut open).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label("转写服务");
                for (id, label) in [("mimo","MiMo"),("qwen","百炼 Flash 3.1")] {
                    ui.selectable_value(&mut form.business["provider"], json!(id), label);
                }
            });
            let q = &mut form.business["qwen"];
            ui.horizontal(|ui| {
                ui.label("百炼地域");
                ui.selectable_value(&mut q["region"],json!("cn-beijing"),"北京");
                ui.selectable_value(&mut q["region"],json!("ap-southeast-1"),"新加坡");
            });
            for (k,label) in [("workspace_id","Workspace ID"),("base_url","Base URL")] {
                ui.horizontal(|ui| {
                    ui.label(label);
                    if let Value::String(v) = &mut q[k] {ui.text_edit_singleline(v);}
                });
            }
            if let Value::Bool(on) = &mut q["speaker_diarization_enabled"] {
                ui.checkbox(on,"说话人分离（开启时不支持方言保留与语言提示）");
            }
            ui.separator();
            ui.label("更新密钥");
            ui.horizontal(|ui| {
                for (id,label) in [("qwen","百炼"),("mimo-api","MiMo API"),("mimo-token-plan","MiMo Token Plan")] {
                    if ui.selectable_label(form.provider==id,label).clicked() && form.provider!=id {
                        form.provider=id.into(); form.key.clear();
                    }
                }
            });
            ui.add(egui::TextEdit::singleline(&mut form.key).password(true).hint_text("留空保留现有密钥"));
            ui.separator();
            if let Value::Bool(on) = &mut form.business["mcp_enabled"] {ui.checkbox(on,"允许本机 MCP 调用");}
            if let Value::String(path) = &mut form.business["workspace"] {
                ui.horizontal(|ui| {
                    ui.label("授权目录");
                    ui.text_edit_singleline(path);
                    if ui.button("浏览").clicked() {
                        if let Some(dir) = rfd::FileDialog::new().pick_folder() { *path=dir.display().to_string(); }
                    }
                });
            }
            save=ui.button("保存设置").clicked();
        });
        if !open { self.settings=None; return; }
        if save {
            let form=self.settings.take().unwrap();
            let core=self.core.clone();
            self.submit(ctx,async move {
                let b=form.business;
                let mut patch=json!({"provider":b["provider"],"qwen":b["qwen"],"workspace":b["workspace"],"mcp_enabled":b["mcp_enabled"]});
                if form.provider=="qwen" && !form.key.is_empty() {patch["qwen_key"]=json!(form.key);}
                business_set(core.clone(),patch)?;
                if form.provider!="qwen" && !form.key.is_empty() {
                    let snapshot=core.config.snapshot().await;
                    settings::set_provider_key(&core.config,snapshot.revision,form.provider,form.key).await.map_err(|e|e.message)?;
                }
                Ok(Message::Notice("设置已保存".into()))
            });
        }
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        if self.quit.load(Ordering::Acquire) {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        } else if ctx.input(|i|i.viewport().close_requested()) {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            if let Some(window)=frame.winit_window(){window.set_visible(false);}
        }
        while let Ok(msg)=self.rx.try_recv(){
            match msg {
                Message::Snapshot(requested, files, record)=> {
                    self.refreshing=false;
                    if requested != self.selected { continue; }
                    self.files=files;
                    if self.selected.is_empty() || record["id"]==self.selected || !self.files.iter().any(|r|r["id"]==self.selected) {
                        self.selected=record["id"].as_str().unwrap_or_default().into();
                        self.record=record;
                    }
                    self.next_refresh=Instant::now()+Duration::from_millis(200);
                }
                Message::Notice(msg)=>self.notice=msg,
                Message::RefreshFailed(e)=>{
                    self.refreshing=false; self.notice=e;
                    self.refresh_pending.store(true, Ordering::Release);
                    self.next_refresh=Instant::now()+Duration::from_secs(1);
                }
                Message::Selected(id)=>{
                    self.selected=id; self.record=Value::Null;
                    self.refresh_pending.store(true, Ordering::Release);
                    self.next_refresh=Instant::now();
                }
                Message::Key(provider)=>self.preferences(&provider),
            }
        }
        self.refresh(ctx);
    }

    fn ui(&mut self, ui:&mut egui::Ui, _frame:&mut eframe::Frame) {
        let ctx=ui.ctx().clone();
        let files=ctx.input(|i|i.raw.dropped_files.iter().map(|file|file.path().to_owned()).collect::<Vec<_>>());
        if !files.is_empty(){self.import(&ctx,files);}
        egui::Frame::new().inner_margin(14).show(ui,|ui| {
            ui.horizontal(|ui| {
                ui.heading("MiMo");
                ui.separator();
                if ui.button("导入文件").clicked(){
                    if let Some(paths)=rfd::FileDialog::new().add_filter("音视频",mimo_core::constants::IMPORT_EXTENSIONS).pick_files(){self.import(&ctx,paths);}
                }
                if ui.button("设置").clicked(){self.preferences("qwen");}
                ui.label(&self.notice);
            });
            ui.separator();
            ui.horizontal_top(|ui| {
                ui.allocate_ui_with_layout(egui::vec2(260.,ui.available_height()),egui::Layout::top_down(egui::Align::Min),|ui|{
                    ui.heading("文件");
                    egui::ScrollArea::vertical().id_salt("files").show(ui,|ui|{
                        for f in &self.files {
                            let label=format!("{}   {}%",f["name"].as_str().unwrap_or_default(),f["progress"].as_u64().unwrap_or_default());
                            if ui.add(egui::Button::selectable(f["id"]==self.selected,label).truncate()).clicked(){
                                self.selected=f["id"].as_str().unwrap_or_default().into();
                                self.record=Value::Null;
                                self.next_refresh=Instant::now();
                                self.refresh_pending.store(true, Ordering::Release);
                                ctx.request_repaint();
                            }
                        }
                    });
                });
                ui.separator();
                ui.vertical(|ui|{
                    let r=&self.record;
                    if r.is_null(){ui.label("请选择音视频文件");return;}
                    let status=r["status"].as_str().unwrap_or_default();
                    let idle=matches!(status,"waiting"|"completed"|"failed"|"cancelled");
                    let has_text=r["text"].as_str().is_some_and(|t|!t.is_empty());
                    let polished=r["polished_text"].as_str().is_some_and(|t|!t.is_empty());
                    ui.horizontal_wrapped(|ui|{
                        for (enabled,label,name,action) in [(idle,"转写","task","retry"),(status=="transcribing","暂停","task","pause"),(status=="paused","恢复","task","resume"),(idle&&has_text,"规整","polish",""),(!idle,"取消",if status=="polishing"{"cancel_polish"}else{"task"},"cancel")] {
                            if ui.add_enabled(enabled,egui::Button::new(label)).clicked(){self.action(&ctx,name,action);}
                        }
                        if ui.add_enabled(has_text,egui::Button::new("导出原文")).clicked(){self.export(&ctx,fs::ExportFormat::Txt,"text");}
                        if ui.add_enabled(polished,egui::Button::new("导出规整稿")).clicked(){self.export(&ctx,fs::ExportFormat::Md,"polished_text");}
                        if ui.add_enabled(has_text,egui::Button::new("导出 JSON")).clicked(){self.export(&ctx,fs::ExportFormat::Json,"");}
                    });
                    ui.label(r["error"].as_str().unwrap_or(status));
                    ui.separator();
                    ui.columns(2,|cols|{
                        for (col,(k,label)) in cols.iter_mut().zip([("text","转写原文"),("polished_text","规整稿")]) {
                            col.heading(label);
                            egui::ScrollArea::vertical().id_salt(k).stick_to_bottom(true).show(col,|ui|{
                                ui.add(egui::Label::new(r[k].as_str().unwrap_or_default()).wrap().selectable(true));
                            });
                        }
                    });
                });
            });
        });
        self.show_settings(&ctx);
    }
}
