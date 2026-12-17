//! “听稿”设置界面：配置草稿与持久化命令的独立 egui 实现。
use crate::{components, design};
use eframe::egui::{
    self, CornerRadius, FontId, Margin, Pos2, RichText, ScrollArea, Stroke, StrokeKind, Vec2,
};
use tinggao_core::{
    self, AppState, BusinessSettingsPatch, BusinessSettingsSnapshot, QWEN_BASE_URL,
    QWEN_CHAT_BASE_URL, QwenContext, QwenOptions, QwenOptionsPatch,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};
use zeroize::{Zeroize, Zeroizing};

const KEY_TOGGLE_WIDTH: f32 = 56.0;
const KEY_SAVE_WIDTH: f32 = 88.0;
const KEY_CELL_WIDTH: f32 = 48.0;

/// 对外传递自定义服务商表单的数据形状；密钥只在提交任务中短暂存在。
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomProviderInput {
    pub id: String,
    pub name: String,
    pub base_url: String,
    pub api_key: String,
    pub models: Vec<String>,
    #[serde(skip)]
    pub key_configured: bool,
}

impl std::fmt::Debug for CustomProviderInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CustomProviderInput")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("base_url", &"<redacted>")
            .field("api_key", &"<redacted>")
            .field("models", &self.models)
            .field("key_configured", &self.key_configured)
            .finish()
    }
}

impl Drop for CustomProviderInput {
    fn drop(&mut self) {
        self.api_key.zeroize();
    }
}

#[derive(Clone, Debug, Default)]
struct PromptRow { id: String, title: String, content: String, is_default: bool }

struct ProviderRow { id: String, name: String, asr_models: Vec<String>, models: Vec<String> }

struct ConfigView {
    revision: u64,
    theme: String,
    asr_provider: String,
    transcription_model: String,
    polish_provider: String,
    polish_model: String,
    logging_enabled: bool,
    provider_keys: HashMap<String, bool>,
    custom: Vec<CustomProviderInput>,
}

enum ConfigAction { Theme, Logging, AsrProvider, PolishSelection, ProviderKey(String), CustomProvider, CustomProviderDelete, Reload }

enum Job {
    Config(ConfigAction, Result<ConfigView, tinggao_core::settings::ConfigCommandError>),
    Business(Result<BusinessSettingsSnapshot, String>, bool, bool),
    BusinessReload(Result<BusinessSettingsSnapshot, String>),
    Prompt(Result<tinggao_core::prompts::PromptDocument, String>),
    Message(Result<String, String>),
    Models(Result<Vec<String>, String>),
}

fn config_view(snapshot: tinggao_core::settings::ConfigSnapshot) -> ConfigView {
    let tinggao_core::settings::ConfigSnapshot { revision, config, credentials, .. } = snapshot;
    let provider_keys=credentials.provider_keys;
    let custom_keys=credentials.custom_provider_keys;
    let custom=config.custom_providers.into_iter().map(|p| {
        let key_configured=custom_keys.get(&p.id).copied().unwrap_or(false);
        CustomProviderInput{id:p.id,name:p.name,base_url:p.base_url,key_configured,api_key:String::new(),models:p.models}
    }).collect();
    ConfigView{revision,theme:config.theme,asr_provider:config.asr_provider,transcription_model:config.transcription_model,polish_provider:config.polish_provider,polish_model:config.polish_model,logging_enabled:config.logging_enabled,provider_keys,custom}
}

fn send_repaint(tx: &UnboundedSender<Job>, job: Job, ctx: &egui::Context) {
    let _ = tx.send(job);
    ctx.request_repaint();
}

fn vocabulary_text(vocabulary: &BTreeMap<String, u8>) -> String {
    vocabulary.iter().map(|(word, weight)| format!("{word} {weight}")).collect::<Vec<_>>().join("\n")
}

fn parse_vocabulary(text: &str) -> BTreeMap<String, u8> {
    let mut vocabulary = BTreeMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() { continue; }
        let Some((word, weight)) = line.rsplit_once(|c: char| c.is_whitespace()) else { continue; };
        let word = word.trim();
        let Ok(weight) = weight.trim().parse::<u8>() else { continue; };
        if !word.is_empty() { vocabulary.insert(word.to_owned(), weight); }
    }
    vocabulary
}

/// 生成可直接粘贴到支持 stdio MCP 客户端配置的示例 JSON；command 使用当前探测到的程序路径。
fn mcp_config_example(executable: &str) -> String {
    let detected = executable.trim();
    let command = if detected.is_empty() { "C:/path/to/tinggao.exe" } else { detected };
    serde_json::to_string_pretty(&serde_json::json!({
        "mcpServers": {
            "TingGao": {
                "command": command,
                "args": ["--mcp"]
            }
        }
    }))
    .unwrap_or_default()
}

fn sized_secondary(ui: &mut egui::Ui, text: &str, width: f32) -> egui::Response {
    ui.allocate_ui_with_layout(
        egui::vec2(width, design::CONTROL),
        egui::Layout::top_down(egui::Align::Center),
        |ui| components::secondary(ui, text),
    ).inner
}

fn sized_action(ui: &mut egui::Ui, text: &str, kind: components::ActionKind, width: f32) -> egui::Response {
    ui.allocate_ui_with_layout(
        egui::vec2(width, design::ACTION_HEIGHT),
        egui::Layout::top_down(egui::Align::Center),
        |ui| components::action_button(ui, text, kind),
    ).inner
}

fn close_button(ui: &mut egui::Ui, p: &design::Palette) -> egui::Response {
    let enabled = ui.is_enabled();
    let (rect, response) = ui.allocate_exact_size(Vec2::new(28.0, 28.0), egui::Sense::click());
    let hover = ui.ctx().animate_bool_with_time(response.id.with("hover"), response.hovered() && enabled, design::MOTION_FAST);
    if hover > 0.0 {
        let fill = p.hover.lerp_to_gamma(p.active, hover);
        ui.painter().rect_filled(rect, CornerRadius::same(design::RADIUS_SM), fill);
    }
    let color = p.text_tertiary.lerp_to_gamma(p.text_secondary, hover);
    components::paint_icon(ui.painter(), rect, components::Icon::Close, color, 10.0);
    if response.hovered() && enabled {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, "关闭设置"));
    response
}

fn toggle_switch(ui: &mut egui::Ui, value: &mut bool) -> egui::Response {
    let p = design::current_palette(ui);
    let enabled = ui.is_enabled();
    let (rect, mut response) = ui.allocate_exact_size(Vec2::new(36.0, 20.0), egui::Sense::click());
    if response.clicked() && enabled {
        *value = !*value;
        response.mark_changed();
    }
    let on = *value;
    let progress = ui.ctx().animate_bool_with_time(response.id.with("toggle"), on, design::MOTION_NORMAL);
    let hover = ui.ctx().animate_bool_with_time(response.id.with("hover"), response.hovered() && enabled, design::MOTION_FAST);
    let track_off = p.border.lerp_to_gamma(p.border_strong, hover);
    let track_on = p.accent.lerp_to_gamma(p.accent_hover, hover);
    let track = if enabled { track_off.lerp_to_gamma(track_on, progress) } else { p.border };
    ui.painter().rect(rect, CornerRadius::same(10), track, Stroke::new(1.0, track), StrokeKind::Inside);
    let knob_color = if enabled { p.base } else { p.text_disabled };
    let knob_center = Pos2::new(rect.left() + 10.0 + progress * 16.0, rect.center().y);
    ui.painter().circle_filled(knob_center, 8.0, knob_color);
    if response.hovered() && enabled {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

/// 平铺在调用方右侧区域中的设置页；返回 false 表示关闭设置页。
pub struct Preferences {
    revision: u64,
    theme_value: Option<String>,
    theme_draft: String,
    asr_provider: String,
    base_asr_provider: String,
    asr_model: String,
    business_provider: String,
    polish_provider: String,
    base_polish_provider: String,
    polish_model: String,
    base_polish_model: String,
    logging: bool,
    base_logging: bool,
    base_business: BusinessSettingsSnapshot,
    base_qwen: QwenOptions,
    qwen_key_configured: bool,
    qwen_key_input: String,
    key_provider_focus: Option<String>,
    provider_keys: HashMap<String, bool>,
    key_inputs: HashMap<String, String>,
    key_visible: HashMap<String, bool>,
    qwen_speaker: bool,
    qwen_keep_dialect: bool,
    qwen_vocabulary_text: String,
    qwen_vocabulary_id: String,
    qwen_context: Vec<(String, String)>,
    mcp_enabled: bool,
    executable: String,
    mimo_concurrency: String,
    mimo_rpm: String,
    qwen_concurrency: String,
    qwen_rpm: String,
    prompts: Vec<PromptRow>,
    selected_prompt: String,
    prompt_title: String,
    prompt_content: String,
    prompt_close_confirm: bool,
    close_after_prompt_save: bool,
    close_requested: bool,
    custom: Vec<CustomProviderInput>,
    custom_edit: CustomProviderInput,
    custom_models: String,
    providers: Vec<ProviderRow>,
    show_key: bool,
    busy: bool,
    error: Option<String>,
    notice: Option<String>,
    rx: UnboundedReceiver<Job>,
    tx: UnboundedSender<Job>,
    repaint_ctx: egui::Context,
}

impl Preferences {
    /// 从异步配置快照、业务设置和提示词仓库创建草稿。
    pub async fn load(core: Arc<AppState>, key_provider: Option<String>) -> Result<Preferences, String> {
        let (cfg, business, prompts) = tokio::join!(
            tinggao_core::settings::load_config(&core.config),
            tokio::task::spawn_blocking({ let c = core.clone(); move || tinggao_core::business_snapshot(c) }),
            tinggao_core::prompts::load_prompts(core.clone()),
        );
        let cfg = cfg.map_err(|e| e.message)?;
        let business = business.map_err(|_| "业务设置读取任务异常".to_string())?;
        let prompts = prompts?;
        let mut p = Self::from_snapshot(cfg, business, prompts);
        if let Some(provider)=key_provider { p.focus_key_provider(provider); }
        let (tx, rx) = mpsc::unbounded_channel();
        p.tx = tx; p.rx = rx; p.repaint_ctx=egui::Context::default();
        Ok(p)
    }

    fn from_snapshot(cfg: tinggao_core::settings::ConfigSnapshot, business: BusinessSettingsSnapshot, prompts: tinggao_core::prompts::PromptDocument) -> Self {
        let provider_keys=cfg.credentials.provider_keys;
        let custom_keys=cfg.credentials.custom_provider_keys;
        let custom: Vec<CustomProviderInput> = cfg.config.custom_providers.into_iter().map(|p| {
            let key_configured=custom_keys.get(&p.id).copied().unwrap_or(false);
            CustomProviderInput{id:p.id,name:p.name,base_url:p.base_url,key_configured,api_key:String::new(),models:p.models}
        }).collect();
        let q=business.qwen.clone();
        let base_qwen=q.clone();
        let base_business=business.clone();
        let vocabulary_text_value=vocabulary_text(&q.vocabulary);
        let context=q.context.iter().map(|round|(round.user.clone(),round.assistant.clone())).collect();
        let rows=prompts.prompts.iter().cloned().map(PromptRow::from).collect::<Vec<_>>();
        let selected=prompts.selected_prompt_id.clone();
        let selected_row=rows.iter().find(|x|x.id==selected).or_else(||rows.first());
        let (prompt_title,prompt_content)=selected_row.map(|x|(x.title.clone(),x.content.clone())).unwrap_or_default();
        let provider_rows=tinggao_core::settings::get_providers().into_iter().map(|x|ProviderRow{id:x.id,name:x.name,asr_models:x.asr_models,models:x.chat_models}).chain(custom.iter().map(|x|ProviderRow{id:format!("custom_{}",x.id),name:x.name.clone(),asr_models:Vec::new(),models:x.models.clone()})).collect();
        Self {
            revision:cfg.revision, theme_value:Some(cfg.config.theme.clone()), theme_draft:cfg.config.theme.clone(),
            asr_provider:cfg.config.asr_provider.clone(), base_asr_provider:cfg.config.asr_provider.clone(), asr_model:cfg.config.transcription_model.clone(), business_provider:business.provider.clone(), polish_provider:cfg.config.polish_provider.clone(), base_polish_provider:cfg.config.polish_provider.clone(), polish_model:cfg.config.polish_model.clone(), base_polish_model:cfg.config.polish_model.clone(),
            logging:cfg.config.logging_enabled, base_logging:cfg.config.logging_enabled, base_business, base_qwen, qwen_key_configured:business.qwen_configured, qwen_key_input:String::new(), key_provider_focus:None, provider_keys, key_inputs:HashMap::new(), key_visible:HashMap::new(),
            qwen_speaker:q.speaker_diarization_enabled, qwen_keep_dialect:q.keep_dialect,
            qwen_vocabulary_text:vocabulary_text_value, qwen_vocabulary_id:q.vocabulary_id, qwen_context:context,
            mcp_enabled:business.mcp_enabled, executable:business.executable.map(|path|path.display().to_string()).unwrap_or_default(), mimo_concurrency:business.mimo_concurrency.to_string(), mimo_rpm:business.mimo_rpm.to_string(), qwen_concurrency:business.qwen_concurrency.to_string(), qwen_rpm:business.qwen_rpm.to_string(),
            prompts:rows, selected_prompt:selected, prompt_title, prompt_content, prompt_close_confirm:false, close_after_prompt_save:false, close_requested:false, custom, custom_edit:CustomProviderInput::default(), custom_models:String::new(), providers:provider_rows, show_key:false, busy:false, error:None, notice:None, rx:mpsc::unbounded_channel().1, tx:mpsc::unbounded_channel().0, repaint_ctx:egui::Context::default(),
        }
    }

    /// 主题为当前已加载或已预览值；未完成加载时返回 None。
    pub fn theme(&self) -> Option<String> { self.theme_value.clone() }

    pub fn focus_key_provider(&mut self, id: impl AsRef<str>) {
        let id = id.as_ref().to_owned();
        if id=="qwen" || id=="bailian" {
            self.key_provider_focus=Some("bailian".into());
            self.notice=Some("已选择百炼 Flash，请输入新的 API Key".into());
        } else if let Some(provider)=self.custom.iter().find(|p|format!("custom_{}",p.id)==id).cloned() {
            self.custom_models=provider.models.join("\n");
            self.custom_edit=provider;
            self.key_provider_focus=Some(id.clone());
            self.notice=Some(format!("已选择服务商：{}",id));
        } else if self.providers.iter().any(|p|p.id==id&&!p.id.starts_with("custom_")) {
            self.key_provider_focus=Some(id.clone());
            self.notice=Some(format!("已选择服务商：{}",id));
        } else {
            self.error=Some(format!("未找到服务商：{}",id));
        }
    }

    pub fn clear_sensitive_inputs(&mut self) {
        self.qwen_key_input.zeroize();
        for input in self.key_inputs.values_mut() { input.zeroize(); }
        self.custom_edit.api_key.zeroize();
        self.key_visible.clear();
        self.show_key=false;
        self.key_provider_focus=None;
    }

    fn drain(&mut self, ctx: &egui::Context, core:&Arc<AppState>) {
        while let Ok(job) = self.rx.try_recv() {
            self.busy = match &job {
                Job::Business(_, continues, _) => *continues,
                Job::Message(_) => self.busy,
                _ => false,
            };
            match job {
                Job::Config(action, Ok(view)) => {
                    let old_theme=self.theme_value.clone().unwrap_or_default();
                    let asr_unchanged=self.asr_provider==self.base_asr_provider;
                    let polish_unchanged=self.polish_provider==self.base_polish_provider&&self.polish_model==self.base_polish_model;
                    let logging_unchanged=self.logging==self.base_logging;
                    let is_reload=matches!(&action,ConfigAction::Reload);
                    self.revision=view.revision;
                    self.theme_value=Some(view.theme.clone());
                    self.provider_keys=view.provider_keys;
                    self.custom=view.custom;
                    self.providers=tinggao_core::settings::get_providers().into_iter().map(|p|ProviderRow{id:p.id,name:p.name,asr_models:p.asr_models,models:p.chat_models}).chain(self.custom.iter().map(|p|ProviderRow{id:format!("custom_{}",p.id),name:p.name.clone(),asr_models:Vec::new(),models:p.models.clone()})).collect();
                    let notice=match action {
                        ConfigAction::Theme => { self.theme_draft=view.theme.clone(); "主题已保存" }
                        ConfigAction::Logging => { self.base_logging=view.logging_enabled; self.logging=view.logging_enabled; "日志设置已保存" }
                        ConfigAction::AsrProvider => { self.base_asr_provider=view.asr_provider.clone(); self.asr_provider=view.asr_provider.clone(); self.asr_model=view.transcription_model.clone(); "转写服务商已保存" }
                        ConfigAction::PolishSelection => { self.base_polish_provider=view.polish_provider.clone(); self.base_polish_model=view.polish_model.clone(); self.polish_provider=view.polish_provider.clone(); self.polish_model=view.polish_model.clone(); "规整服务商已保存" }
                        ConfigAction::ProviderKey(id) => { if let Some(mut key)=self.key_inputs.remove(&id) { key.zeroize(); } "密钥已保存" }
                        ConfigAction::CustomProvider => { if polish_unchanged { self.polish_provider=view.polish_provider.clone(); self.polish_model=view.polish_model.clone(); } self.base_polish_provider=view.polish_provider.clone(); self.base_polish_model=view.polish_model.clone(); self.custom_edit.key_configured=self.custom.iter().find(|p|p.id==self.custom_edit.id.trim()).is_some_and(|p|p.key_configured); self.custom_edit.api_key.zeroize(); "自定义服务商已保存" }
                        ConfigAction::CustomProviderDelete => { if polish_unchanged { self.polish_provider=view.polish_provider.clone(); self.polish_model=view.polish_model.clone(); } self.base_polish_provider=view.polish_provider.clone(); self.base_polish_model=view.polish_model.clone(); "自定义服务商已删除" }
                        ConfigAction::Reload => {
                            if self.theme_draft==old_theme { self.theme_draft=view.theme.clone(); }
                            if asr_unchanged { self.asr_provider=view.asr_provider.clone(); self.asr_model=view.transcription_model.clone(); }
                            self.base_asr_provider=view.asr_provider.clone();
                            if polish_unchanged { self.polish_provider=view.polish_provider.clone(); self.polish_model=view.polish_model.clone(); }
                            self.base_polish_provider=view.polish_provider.clone(); self.base_polish_model=view.polish_model.clone();
                            if logging_unchanged { self.logging=view.logging_enabled; }
                            self.base_logging=view.logging_enabled;
                            "最新设置已载入，草稿已保留；请确认后重新保存"
                        }
                    };
                    self.notice=Some(notice.into());
                    if is_reload { self.error=None; }
                }
                Job::Config(_, Err(error)) => {
                    if error.code=="REVISION_CONFLICT" {
                        self.error=Some("设置已被其他操作更新；正在载入最新设置并保留草稿".into());
                        self.busy=true;
                        let state=core.clone();let tx=self.tx.clone();let repaint=self.repaint_ctx.clone();
                        tokio::spawn(async move {
                            let result=tinggao_core::settings::load_config(&state.config).await.map(config_view);
                            send_repaint(&tx,Job::Config(ConfigAction::Reload,result),&repaint);
                        });
                    } else {
                        self.error=Some(format!("保存失败：{}",error.message));
                    }
                }
                Job::Business(Ok(view), _, clear_qwen_key) => {
                    self.merge_business_view(view,clear_qwen_key);
                    self.notice=Some("业务设置已保存".into());
                }
                Job::Business(Err(error), _, _) => {
                    if error.starts_with("设置已被其他操作更新") {
                        self.error=Some("业务设置已被其他操作更新；正在载入最新设置并保留草稿".into());
                        self.busy=true;
                        let state=core.clone();let tx=self.tx.clone();let repaint=self.repaint_ctx.clone();
                        tokio::spawn(async move {
                            let result=tokio::task::spawn_blocking(move||tinggao_core::business_snapshot(state)).await
                                .map_err(|_|"业务设置刷新任务异常".to_string());
                            send_repaint(&tx,Job::BusinessReload(result),&repaint);
                        });
                    } else { self.error=Some(format!("业务设置失败：{}",error)); }
                }
                Job::BusinessReload(Ok(view)) => {
                    self.merge_business_view(view,false);
                    self.error=None;
                    self.notice=Some("最新业务设置已载入，草稿已保留；请确认后重新保存".into());
                }
                Job::BusinessReload(Err(error)) => self.error=Some(format!("业务设置刷新失败：{}",error)),
                Job::Prompt(Ok(v)) => {
                    self.apply_prompt_doc(v);
                    if self.close_after_prompt_save { self.close_after_prompt_save=false; self.close_requested=true; }
                }
                Job::Prompt(Err(e)) => { self.close_after_prompt_save=false; self.error=Some(format!("提示词操作失败：{}",e)); }
                Job::Models(Ok(models)) => { self.custom_edit.models=models; self.custom_models=self.custom_edit.models.join("\n"); self.notice=Some("模型列表已更新".into()); },
                Job::Models(Err(e)) => self.error=Some(format!("获取模型失败：{}",e)),
                Job::Message(Ok(s)) => self.notice=Some(s), Job::Message(Err(e))=>self.error=Some(e),
            }
        }
        if self.theme_draft != self.theme_value.clone().unwrap_or_default() { self.theme_value=Some(self.theme_draft.clone()); design::apply(ctx, design::Theme::parse(&self.theme_draft)); }
    }

    fn merge_business_view(&mut self, view:BusinessSettingsSnapshot, clear_qwen_key:bool) {
        let old=self.base_business.clone();
        if self.business_provider==old.provider { self.business_provider=view.provider.clone(); }
        if self.mcp_enabled==old.mcp_enabled { self.mcp_enabled=view.mcp_enabled; }
        if self.mimo_concurrency.trim().parse::<usize>().ok()==Some(old.mimo_concurrency) { self.mimo_concurrency=view.mimo_concurrency.to_string(); }
        if self.mimo_rpm.trim().parse::<usize>().ok()==Some(old.mimo_rpm) { self.mimo_rpm=view.mimo_rpm.to_string(); }
        if self.qwen_concurrency.trim().parse::<usize>().ok()==Some(old.qwen_concurrency) { self.qwen_concurrency=view.qwen_concurrency.to_string(); }
        if self.qwen_rpm.trim().parse::<usize>().ok()==Some(old.qwen_rpm) { self.qwen_rpm=view.qwen_rpm.to_string(); }
        self.executable=view.executable.as_ref().map(|path|path.display().to_string()).unwrap_or_default();
        let old_qwen=self.base_qwen.clone();
        let draft_qwen=self.qwen_value();
        if draft_qwen.speaker_diarization_enabled==old_qwen.speaker_diarization_enabled { self.qwen_speaker=view.qwen.speaker_diarization_enabled; }
        if draft_qwen.keep_dialect==old_qwen.keep_dialect { self.qwen_keep_dialect=view.qwen.keep_dialect; }
        if draft_qwen.vocabulary==old_qwen.vocabulary { self.qwen_vocabulary_text=vocabulary_text(&view.qwen.vocabulary); }
        if draft_qwen.vocabulary_id==old_qwen.vocabulary_id { self.qwen_vocabulary_id=view.qwen.vocabulary_id.clone(); }
        if draft_qwen.context==old_qwen.context { self.qwen_context=view.qwen.context.iter().map(|round|(round.user.clone(),round.assistant.clone())).collect(); }
        self.base_business=view.clone();
        self.base_qwen=view.qwen.clone();
        self.qwen_key_configured=view.qwen_configured;
        if clear_qwen_key { self.qwen_key_input.zeroize(); }
    }

    fn apply_prompt_doc(&mut self, doc: tinggao_core::prompts::PromptDocument) {
        self.selected_prompt=doc.selected_prompt_id;
        self.prompts=doc.prompts.into_iter().map(Into::into).collect();
        self.select_prompt_local();
        self.notice=Some("提示词已保存".into());
    }

    fn prompt_dirty(&self) -> bool {
        match self.prompts.iter().find(|p| p.id==self.selected_prompt) {
            Some(prompt) => self.prompt_content!=prompt.content || (!prompt.is_default && self.prompt_title!=prompt.title),
            None => !self.prompt_content.trim().is_empty() || (self.prompt_title!="新提示词" && !self.prompt_title.trim().is_empty()),
        }
    }

    fn save_prompt(&mut self, core:&Arc<AppState>) {
        let id=self.selected_prompt.clone(); let title=self.prompt_title.clone(); let content=self.prompt_content.clone();
        if id.is_empty() { self.prompt_job(core,tinggao_core::prompts::create_prompt(core.clone(),title,content)); }
        else { self.prompt_job(core,tinggao_core::prompts::update_prompt(core.clone(),id,Some(title),content)); }
    }

    fn select_prompt_local(&mut self) { if let Some(p)=self.prompts.iter().find(|p|p.id==self.selected_prompt).cloned() { self.prompt_title=p.title; self.prompt_content=p.content; } }

    fn discard_prompt_changes(&mut self) {
        if self.selected_prompt.is_empty() { self.prompt_title.clear(); self.prompt_content.clear(); }
        else { self.select_prompt_local(); }
    }

    fn config_job(&mut self, _core:&Arc<AppState>, action:ConfigAction, fut: impl std::future::Future<Output=Result<tinggao_core::settings::ConfigSnapshot,tinggao_core::settings::ConfigCommandError>> + Send + 'static) { if self.busy { return; } self.busy=true; let tx=self.tx.clone(); let ctx=self.repaint_ctx.clone(); tokio::spawn(async move { let result=fut.await.map(config_view); send_repaint(&tx,Job::Config(action,result),&ctx); }); }

    fn save_theme(&mut self, core:&Arc<AppState>) { let rev=self.revision; let value=design::Theme::parse(&self.theme_draft).value().to_owned(); let c=core.clone(); self.config_job(core,ConfigAction::Theme,async move { tinggao_core::settings::set_theme(&c.config,rev,value).await }); }

    fn save_logging(&mut self, core:&Arc<AppState>) {
        let rev=self.revision; let enabled=self.logging; let c=core.clone();
        self.config_job(core,ConfigAction::Logging,async move { tinggao_core::settings::set_logging_enabled(&c.config,rev,enabled).await });
    }

    fn save_polish(&mut self, core:&Arc<AppState>) {
        if self.busy { return; }
        let revision=self.revision;
        let provider=self.polish_provider.clone();
        let model=self.polish_model.clone();
        let state=core.clone();
        self.error=None;
        self.notice=None;
        self.config_job(core, ConfigAction::PolishSelection, async move {
            tinggao_core::settings::set_polish_selection(&state.config, revision, provider, model).await
        });
    }

    /// 统一保存转写、Qwen、MiMo/Qwen 独立并发与 RPM、MCP 设置。
    fn save_business_all(&mut self, core:&Arc<AppState>) {
        if self.busy { return; }
        let parse_limit = |text: &str, max: usize| {
            text.trim().parse::<usize>().ok().filter(|value| (1..=max).contains(value))
        };
        let (mimo_concurrency, mimo_rpm, qwen_concurrency, qwen_rpm) = match (
            parse_limit(&self.mimo_concurrency, tinggao_core::constants::MIMO_ASR_MAX_CONCURRENT),
            parse_limit(&self.mimo_rpm, tinggao_core::constants::MIMO_ASR_RPM_LIMIT),
            parse_limit(&self.qwen_concurrency, tinggao_core::constants::QWEN_ASR_MAX_CONCURRENT),
            parse_limit(&self.qwen_rpm, tinggao_core::constants::QWEN_ASR_RPM_LIMIT),
        ) {
            (Some(mc), Some(mr), Some(qc), Some(qr)) => (mc, mr, qc, qr),
            _ => {
                self.notice=None;
                self.error=Some(format!(
                    "MiMo 并发须为 1–{}、RPM 须为 1–{}；Qwen 并发须为 1–{}、RPM 须为 1–{} 的整数。",
                    tinggao_core::constants::MIMO_ASR_MAX_CONCURRENT,
                    tinggao_core::constants::MIMO_ASR_RPM_LIMIT,
                    tinggao_core::constants::QWEN_ASR_MAX_CONCURRENT,
                    tinggao_core::constants::QWEN_ASR_RPM_LIMIT,
                ));
                return;
            }
        };
        let mut patch=BusinessSettingsPatch::default();
        if self.base_business.provider!=self.business_provider { patch.provider=Some(self.business_provider.clone()); }
        let current=self.qwen_value();
        let base=&self.base_qwen;
        let qwen=QwenOptionsPatch {
            speaker_diarization_enabled:(current.speaker_diarization_enabled!=base.speaker_diarization_enabled).then_some(current.speaker_diarization_enabled),
            keep_dialect:(current.keep_dialect!=base.keep_dialect).then_some(current.keep_dialect),
            vocabulary:(current.vocabulary!=base.vocabulary).then_some(current.vocabulary.clone()),
            vocabulary_id:(current.vocabulary_id!=base.vocabulary_id).then_some(current.vocabulary_id.clone()),
            context:(current.context!=base.context).then_some(current.context.clone()),
        };
        if !qwen.is_empty() { patch.qwen=Some(qwen); }
        if self.base_business.mcp_enabled!=self.mcp_enabled { patch.mcp_enabled=Some(self.mcp_enabled); }
        if self.base_business.mimo_concurrency!=mimo_concurrency { patch.mimo_concurrency=Some(mimo_concurrency); }
        if self.base_business.mimo_rpm!=mimo_rpm { patch.mimo_rpm=Some(mimo_rpm); }
        if self.base_business.qwen_concurrency!=qwen_concurrency { patch.qwen_concurrency=Some(qwen_concurrency); }
        if self.base_business.qwen_rpm!=qwen_rpm { patch.qwen_rpm=Some(qwen_rpm); }
        let asr_changed=self.business_provider=="mimo" && self.asr_provider!=self.base_asr_provider;
        let clear_qwen_key=!self.qwen_key_input.is_empty();
        let qwen_key=clear_qwen_key.then(||Zeroizing::new(self.qwen_key_input.clone()));
        let update_business=!patch.is_empty();
        if !update_business&&!asr_changed&&qwen_key.is_none() {
            self.error=None;
            self.notice=Some("没有未保存的设置".into());
            return;
        }
        self.error=None;
        self.notice=None;
        let base=Some(self.base_business.clone());
        let provider=self.asr_provider.clone();
        self.busy=true;
        let tx=self.tx.clone(); let ctx=self.repaint_ctx.clone(); let c=core.clone();
        tokio::spawn(async move {
            if update_business || qwen_key.is_some() {
                let write=c.clone();
                let result=tokio::task::spawn_blocking(move || tinggao_core::business_update_typed(write,base,patch,qwen_key)).await
                    .map_err(|_|"业务保存任务异常".to_string()).and_then(|result|result);
                match result {
                    Ok(value) => send_repaint(&tx,Job::Business(Ok(value),asr_changed,clear_qwen_key),&ctx),
                    Err(error) => { send_repaint(&tx,Job::Business(Err(error),false,false),&ctx); return; }
                }
            }
            if asr_changed {
                let result=async {
                    let snapshot=tinggao_core::settings::load_config(&c.config).await?;
                    tinggao_core::settings::set_asr_provider(&c.config,snapshot.revision,provider.clone()).await
                }.await.map(config_view);
                send_repaint(&tx,Job::Config(ConfigAction::AsrProvider,result),&ctx);
            }
        });
    }

    fn qwen_value(&self)->QwenOptions {
        let vocabulary=parse_vocabulary(&self.qwen_vocabulary_text);
        let context=self.qwen_context.iter().map(|(user,assistant)|QwenContext{user:user.clone(),assistant:assistant.clone()}).collect();
        QwenOptions {
            speaker_diarization_enabled:self.qwen_speaker, keep_dialect:self.qwen_keep_dialect&&!self.qwen_speaker,
            language_hints:Vec::new(), vocabulary, vocabulary_id:self.qwen_vocabulary_id.clone(), context,
        }
    }

    fn save_key(&mut self, core:&Arc<AppState>, id:String) { let key=Zeroizing::new(self.key_inputs.get(&id).cloned().unwrap_or_default()); if key.is_empty() { self.error=Some("请输入新密钥，已有密钥不会回显".into()); return; } let rev=self.revision; let c=core.clone(); self.config_job(core,ConfigAction::ProviderKey(id.clone()),async move { tinggao_core::settings::set_provider_key(&c.config,rev,id,key).await }); }

    fn protect_prompt_draft(&mut self)->bool {
        if self.prompt_dirty() { self.error=Some("先保存或放弃当前提示词修改".into()); false } else { true }
    }

    fn prompt_job(&mut self, _core:&Arc<AppState>, f:impl std::future::Future<Output=Result<tinggao_core::prompts::PromptDocument,String>>+Send+'static) { if self.busy { return; } self.busy=true; let tx=self.tx.clone(); let ctx=self.repaint_ctx.clone(); tokio::spawn(async move { send_repaint(&tx,Job::Prompt(f.await),&ctx); }); }

    fn provider_name(&self, id: &str) -> String {
        self.providers.iter().find(|provider| provider.id == id).map(|provider| provider.name.clone()).unwrap_or_else(|| id.to_owned())
    }

    fn open_log_dir_job(&mut self, core: &Arc<AppState>) {
        let c=core.clone();let tx=self.tx.clone();let ctx=self.repaint_ctx.clone();
        tokio::spawn(async move{
            let r=tokio::task::spawn_blocking(move||tinggao_core::fs::open_log_dir(c)).await.map_err(|_|"打开目录任务异常".to_string()).and_then(|x|x);
            send_repaint(&tx,Job::Message(r.map(|_|"已打开日志目录".into())),&ctx);
        });
    }

    fn open_prompt_dir_job(&mut self, core: &Arc<AppState>) {
        let c=core.clone();let tx=self.tx.clone();let ctx=self.repaint_ctx.clone();
        tokio::spawn(async move{
            let r=tokio::task::spawn_blocking(move||tinggao_core::prompts::open_prompt_dir(c)).await.map_err(|_|"打开目录任务异常".to_string()).and_then(|x|x);
            send_repaint(&tx,Job::Message(r.map(|_|"已打开配置目录".into())),&ctx);
        });
    }

    fn provider_key_field(&mut self, ui: &mut egui::Ui, core: &Arc<AppState>, id: &str, name: &str) {
        let p = design::current_palette(ui);
        let configured = *self.provider_keys.get(id).unwrap_or(&false);
        let focus = self.key_provider_focus.as_deref() == Some(id);
        let mut focused = false;
        let mut save = false;
        components::field(ui, &format!("{name} API Key"), |ui| {
            components::status(ui, if configured { "已配置" } else { "未配置" }, if configured { p.success } else { p.text_tertiary });
            ui.add_space(design::SPACE_2);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = design::SPACE_2;
                let input_width = (ui.available_width() - KEY_TOGGLE_WIDTH - KEY_SAVE_WIDTH - design::SPACE_2 * 2.0).max(80.0);
                let visible = self.key_visible.entry(id.to_owned()).or_default();
                let edit = self.key_inputs.entry(id.to_owned()).or_default();
                let response = ui.allocate_ui_with_layout(
                    egui::vec2(input_width, design::CONTROL),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| components::password_input(ui, edit, "输入新 API Key"),
                ).inner;
                if focus {
                    response.request_focus();
                    response.scroll_to_me(Some(egui::Align::Center));
                    focused = true;
                }
                if sized_secondary(ui, if *visible { "隐藏" } else { "显示" }, KEY_TOGGLE_WIDTH).clicked() {
                    *visible = !*visible;
                }
                if sized_secondary(ui, "保存密钥", KEY_SAVE_WIDTH).clicked() {
                    save = true;
                }
            });
            components::field_hint(ui, "已有密钥仅显示配置状态，不会回显或写入界面草稿。");
        });
        if focused { self.key_provider_focus = None; }
        if save { self.save_key(core, id.to_owned()); }
    }

    fn footer_height(&self, ui: &egui::Ui, p: &design::Palette, full_width: f32) -> Option<f32> {
        let content_width = (full_width - 48.0).max(120.0);
        let mut content = 0.0_f32;
        let mut rows = 0usize;
        if let Some(error) = &self.error {
            let galley = ui.painter().layout(error.clone(), FontId::proportional(12.0), p.danger, (content_width - 26.0).max(60.0));
            content += galley.size().y + 16.0;
            rows += 1;
        }
        if let Some(notice) = &self.notice {
            let galley = ui.painter().layout(notice.clone(), FontId::proportional(12.0), p.success, content_width);
            content += galley.size().y;
            rows += 1;
        }
        if self.busy {
            content += 20.0;
            rows += 1;
        }
        if rows == 0 { return None; }
        let spacing = if rows > 1 { (rows as f32 - 1.0) * design::SPACE_2 } else { 0.0 };
        Some(content + spacing + 24.0 + 8.0)
    }

    fn theme_section(&mut self, ui: &mut egui::Ui, core: &Arc<AppState>) {
        let p = design::current_palette(ui);
        components::field(ui, "主题", |ui| {
            let current = design::Theme::parse(&self.theme_draft);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = design::SPACE_1;
                let width = ((ui.available_width() - design::SPACE_1 * 2.0) / 3.0).max(1.0);
                for theme in [design::Theme::System, design::Theme::Light, design::Theme::Dark] {
                    let (value, label) = match theme {
                        design::Theme::System => ("system", "跟随系统"),
                        design::Theme::Light => ("light", "亮色"),
                        design::Theme::Dark => ("dark", "暗色"),
                    };
                    if components::theme_button(ui, label, width, current == theme).clicked() {
                        self.theme_draft = value.to_owned();
                        self.theme_value = Some(value.to_owned());
                        design::apply(ui.ctx(), theme);
                        self.save_theme(core);
                    }
                }
            });
        });
        let _ = p;
    }

    fn transcribe_section(&mut self, ui: &mut egui::Ui, core: &Arc<AppState>) {
        let p = design::current_palette(ui);
        components::section_divider(ui, "转文字");
        let provider_label = if self.business_provider == "qwen" {
            "Qwen Audio 3.1 Flash".to_owned()
        } else {
            "MiMo-V2.5-ASR".to_owned()
        };
        let mut provider_changed = false;
        components::field(ui, "转写模型", |ui| {
            egui::ComboBox::from_id_salt("business-provider")
                .width(ui.available_width())
                .selected_text(RichText::new(provider_label).size(13.0).color(p.text))
                .show_ui(ui, |ui| {
                    provider_changed |= ui.selectable_value(&mut self.business_provider, "mimo".to_owned(), "MiMo-V2.5-ASR").changed();
                    provider_changed |= ui.selectable_value(&mut self.business_provider, "qwen".to_owned(), "Qwen Audio 3.1 Flash").changed();
                });
        });
        if provider_changed && !self.busy { self.save_business_all(core); }
        if self.business_provider == "mimo" {
            let selected_name = self.provider_name(&self.asr_provider);
            components::field(ui, "MiMo 服务", |ui| {
                egui::ComboBox::from_id_salt("asr-provider")
                    .width(ui.available_width())
                    .selected_text(RichText::new(selected_name).size(13.0).color(p.text))
                    .show_ui(ui, |ui| {
                        for provider in &self.providers {
                            if provider.asr_models.is_empty() || provider.id == "bailian" || provider.id.starts_with("custom_") { continue; }
                            ui.selectable_value(&mut self.asr_provider, provider.id.clone(), &provider.name);
                        }
                    });
            });
            components::field(ui, "模型", |ui| {
                ui.add(egui::TextEdit::singleline(&mut self.asr_model).desired_width(f32::INFINITY).interactive(false));
            });
            let asr_id = self.asr_provider.clone();
            let asr_name = self.provider_name(&asr_id);
            self.provider_key_field(ui, core, &asr_id, &asr_name);
        }
        if self.business_provider == "qwen" || self.polish_provider == "bailian" {
            let configured = self.qwen_key_configured;
            let focus = self.key_provider_focus.as_deref() == Some("bailian");
            let mut focused = false;
            let mut save_key = false;
            components::field(ui, &format!("百炼 API Key · {}", if configured { "已配置" } else { "未配置" }), |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = design::SPACE_2;
                    let input_width = (ui.available_width() - KEY_SAVE_WIDTH - design::SPACE_2).max(80.0);
                    let response = ui.allocate_ui_with_layout(
                        egui::vec2(input_width, design::CONTROL),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| components::password_input(ui, &mut self.qwen_key_input, if configured { "留空保持不变" } else { "输入百炼 API Key" }),
                    ).inner;
                    if focus {
                        response.request_focus();
                        response.scroll_to_me(Some(egui::Align::Center));
                        focused = true;
                    }
                    if sized_secondary(ui, "保存密钥", KEY_SAVE_WIDTH).clicked() { save_key = true; }
                });
                components::field_hint(ui, &format!("Qwen 转写与百炼规整共用此密钥。官方地址固定（转写 {QWEN_BASE_URL}，规整 {QWEN_CHAT_BASE_URL}），API Key 决定业务空间，无需填写地域、Workspace 或 Base URL。"));
            });
            if focused { self.key_provider_focus = None; }
            if save_key && !self.busy {
                if self.qwen_key_input.is_empty() {
                    self.notice = None;
                    self.error = Some("请输入新的百炼 API Key".into());
                } else {
                    self.save_business_all(core);
                }
            }
        }
        if self.business_provider == "qwen" {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = design::SPACE_4;
                ui.checkbox(&mut self.qwen_speaker, "分离说话人");
                ui.add_enabled_ui(!self.qwen_speaker, |ui| {
                    ui.checkbox(&mut self.qwen_keep_dialect, "保留方言");
                });
            });
            components::field_hint(ui, if self.qwen_speaker {
                "长音频会按分段依次识别；说话人编号只在同一音频分段内有效，跨分段不保证是同一人。保存后将清除方言提示，转写时也不再提供语种提示。"
            } else {
                "方言请选择中文或自动识别。模型可能自动整理口头重复。语种提示在点击文件“转写”时按文件选择。"
            });
            ui.add_space(design::SPACE_6);
            egui::CollapsingHeader::new(RichText::new("热词和上下文").size(12.0).strong().color(p.text_secondary))
                .id_salt("qwen-hotwords")
                .default_open(true)
                .show(ui, |ui| {
                    components::field(ui, "预编译热词表 ID", |ui| {
                        components::text_input(ui, &mut self.qwen_vocabulary_id, "可选");
                        components::field_hint(ui, "可选。填写百炼平台预先生成的热词表 ID；没创建过热词表就留空，直接在下方填写即时热词。");
                    });
                    components::field(ui, "即时热词", |ui| {
                        components::multiline_input(ui, &mut self.qwen_vocabulary_text, "阿里云百炼 5\nQwen Flash 50", 4);
                        components::field_hint(ui, "每行一个热词，末尾用空格分隔权重。权重 1-5，超级热词用 50（最多 50 个）；最多 2000 个，纯 ASCII 最多 7 段，其他最多 15 个字符。无法解析的行会被忽略。");
                    });
                    components::field(ui, "上下文示例（可选，最多 5 轮）", |ui| {
                        ui.add(egui::Label::new(RichText::new("给模型的对话参考，用于统一术语、人名或表达风格；不会替代待转写音频。每轮用户与助手合计最多 400 字。").size(11.0).color(p.text_tertiary)).wrap());
                        ui.add_space(design::SPACE_2);
                        let mut remove: Option<usize> = None;
                        for (index, (user, assistant)) in self.qwen_context.iter_mut().enumerate() {
                            let chars = user.chars().count() + assistant.chars().count();
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(format!("第 {} 轮 · {}/400 字", index + 1, chars)).size(11.0).color(p.text_tertiary));
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if components::secondary(ui, "移除本轮").clicked() { remove = Some(index); }
                                });
                            });
                            ui.add_space(design::SPACE_2);
                            ui.columns(2, |cols| {
                                components::field(&mut cols[0], "用户说的话", |ui| {
                                    components::multiline_input(ui, user, "", 3);
                                });
                                components::field(&mut cols[1], "助手回复（可留空）", |ui| {
                                    components::multiline_input(ui, assistant, "", 3);
                                });
                            });
                        }
                        if let Some(index) = remove {
                            self.qwen_context.remove(index);
                        }
                        let count = self.qwen_context.len();
                        let label = format!("添加一轮上下文（{count}/5）");
                        let clicked = ui.add_enabled_ui(count < 5, |ui| components::secondary(ui, &label)).inner.clicked();
                        if clicked { self.qwen_context.push((String::new(), String::new())); }
                    });
                });
            ui.add_space(design::SPACE_2);
        }
        ui.columns(2, |cols| {
            components::field(&mut cols[0], &format!("MiMo 并发数（1-{}）", tinggao_core::constants::MIMO_ASR_MAX_CONCURRENT), |ui| {
                components::text_input(ui, &mut self.mimo_concurrency, "");
                components::field_hint(ui, "同时进行的分片请求数上限，默认 8，最大 8。");
            });
            components::field(&mut cols[1], &format!("MiMo 每分钟请求（1-{}）", tinggao_core::constants::MIMO_ASR_RPM_LIMIT), |ui| {
                components::text_input(ui, &mut self.mimo_rpm, "");
                components::field_hint(ui, "官方文档 100 RPM / 10K TPM；应用保守上限 90 RPM（留 10% 余量），窗口独立计算。");
            });
        });
        ui.add_space(design::SPACE_2);
        ui.columns(2, |cols| {
            components::field(&mut cols[0], &format!("Qwen Flash 并发数（1-{}）", tinggao_core::constants::QWEN_ASR_MAX_CONCURRENT), |ui| {
                components::text_input(ui, &mut self.qwen_concurrency, "");
                components::field_hint(ui, "官方未公布并发上限；应用默认 16，可调 1–32。");
            });
            components::field(&mut cols[1], &format!("Qwen Flash 每分钟请求（1-{}）", tinggao_core::constants::QWEN_ASR_RPM_LIMIT), |ui| {
                components::text_input(ui, &mut self.qwen_rpm, "");
                components::field_hint(ui, "官方 600 RPM（北京/新加坡，未列 TPM）；应用保守上限 540 RPM（留 10% 余量），窗口独立计算。");
            });
        });
        if components::primary(ui, "保存转写设置").clicked() && !self.busy {
            self.save_business_all(core);
        }
        ui.add_space(design::SPACE_6);
    }

    fn polish_section(&mut self, ui: &mut egui::Ui, core: &Arc<AppState>) {
        let p = design::current_palette(ui);
        components::section_divider(ui, "规整");
        let provider_label = self.provider_name(&self.polish_provider);
        components::field(ui, "规整服务商", |ui| {
            egui::ComboBox::from_id_salt("polish-provider")
                .width(ui.available_width())
                .selected_text(RichText::new(provider_label).size(13.0).color(p.text))
                .show_ui(ui, |ui| {
                    for provider in &self.providers {
                        if !provider.models.is_empty() {
                            ui.selectable_value(&mut self.polish_provider, provider.id.clone(), &provider.name);
                        }
                    }
                });
        });
        let is_custom = self.polish_provider.starts_with("custom_");
        if !is_custom && self.polish_provider != "bailian" {
            let duplicate_asr = self.business_provider == "mimo" && self.polish_provider == self.asr_provider;
            if !duplicate_asr {
                let polish_id = self.polish_provider.clone();
                if self.providers.iter().any(|provider| provider.id == polish_id) {
                    let polish_name = self.provider_name(&polish_id);
                    self.provider_key_field(ui, core, &polish_id, &polish_name);
                }
            }
        }
        let models = self.providers.iter().find(|provider| provider.id == self.polish_provider).map(|provider| provider.models.clone()).unwrap_or_default();
        let model_text = if self.polish_model.is_empty() { "请选择模型".to_owned() } else { self.polish_model.clone() };
        components::field(ui, "规整模型", |ui| {
            egui::ComboBox::from_id_salt("polish-model")
                .width(ui.available_width())
                .selected_text(RichText::new(model_text).size(13.0).color(p.text))
                .show_ui(ui, |ui| {
                    for model in models {
                        ui.selectable_value(&mut self.polish_model, model.clone(), model);
                    }
                });
        });
        if components::primary(ui, "保存规整设置").clicked() && !self.busy {
            self.save_polish(core);
        }
        ui.add_space(design::SPACE_6);
        self.custom_providers_section(ui, core);
    }

    fn custom_providers_section(&mut self, ui: &mut egui::Ui, core: &Arc<AppState>) {
        let p = design::current_palette(ui);
        ui.label(RichText::new("自定义服务商").size(11.0).strong().color(p.text_secondary));
        ui.add_space(design::SPACE_2);
        let providers = self.custom.clone();
        if providers.is_empty() {
            components::muted(ui, "尚未添加自定义服务商。");
        } else {
            for provider in providers {
                let editing = self.custom_edit.id == provider.id;
                egui::Frame::new()
                    .fill(p.elevated)
                    .stroke(Stroke::new(1.0, if editing { p.accent } else { p.border }))
                    .corner_radius(CornerRadius::same(design::RADIUS_MD))
                    .inner_margin(Margin::symmetric(10, 6))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(&provider.name).size(12.0).color(p.text));
                            ui.label(RichText::new(format!("({})", provider.id)).size(11.0).color(p.text_tertiary));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = design::SPACE_1;
                                let delete_clicked = sized_action(ui, "删除", components::ActionKind::Danger, KEY_CELL_WIDTH).clicked();
                                if delete_clicked {
                                    let revision = self.revision;
                                    let id = provider.id.clone();
                                    let state = core.clone();
                                    self.config_job(core, ConfigAction::CustomProviderDelete, async move {
                                        tinggao_core::settings::delete_custom_provider(&state.config, revision, id).await
                                    });
                                }
                                if sized_action(ui, "编辑", components::ActionKind::Default, KEY_CELL_WIDTH).clicked() {
                                    self.custom_edit = provider.clone();
                                    self.custom_models = provider.models.join("\n");
                                    self.show_key = false;
                                }
                            });
                        });
                    });
                ui.add_space(design::SPACE_2);
            }
        }
        ui.add_space(design::SPACE_2);
        components::field(ui, "名称", |ui| {
            components::text_input(ui, &mut self.custom_edit.name, "例如: OpenRouter");
        });
        components::field(ui, "ID", |ui| {
            components::text_input(ui, &mut self.custom_edit.id, "");
        });
        components::field(ui, "Base URL", |ui| {
            components::text_input(ui, &mut self.custom_edit.base_url, "https://openrouter.ai/api/v1");
        });
        let configured = self.custom_edit.key_configured;
        let focus_id = format!("custom_{}", self.custom_edit.id);
        let focus = self.key_provider_focus.as_deref() == Some(focus_id.as_str());
        let mut focused = false;
        components::field(ui, &format!("API Key · {}", if configured { "已配置" } else { "未配置" }), |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = design::SPACE_2;
                let input_width = (ui.available_width() - KEY_TOGGLE_WIDTH - design::SPACE_2).max(80.0);
                let visible = self.show_key;
                let response = ui.allocate_ui_with_layout(
                    egui::vec2(input_width, design::CONTROL),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| components::password_input(ui, &mut self.custom_edit.api_key, "保存或更新时必须输入新密钥"),
                ).inner;
                if focus {
                    response.request_focus();
                    response.scroll_to_me(Some(egui::Align::Center));
                    focused = true;
                }
                if sized_secondary(ui, if visible { "隐藏" } else { "显示" }, KEY_TOGGLE_WIDTH).clicked() {
                    self.show_key = !visible;
                }
            });
            components::field_hint(ui, "已保存的密钥不会回显；保存或更新时必须输入新密钥。");
        });
        if focused { self.key_provider_focus = None; }
        components::field(ui, "模型（每行一个）", |ui| {
            components::multiline_input(ui, &mut self.custom_models, "", 4);
        });
        ui.horizontal(|ui| {
            if components::secondary(ui, "获取模型").clicked() && !self.busy {
                let base = self.custom_edit.base_url.clone();
                let key = Zeroizing::new(self.custom_edit.api_key.clone());
                let tx = self.tx.clone();
                let ctx = self.repaint_ctx.clone();
                self.error = None;
                self.busy = true;
                tokio::spawn(async move {
                    let result = tinggao_core::settings::fetch_custom_models(base, key).await;
                    send_repaint(&tx, Job::Models(result), &ctx);
                });
            }
            if components::primary(ui, "保存自定义服务商").clicked() && !self.busy {
                if self.custom_edit.api_key.trim().is_empty() {
                    self.error = Some("请输入 API Key；已保存的密钥不会回显".into());
                } else {
                    let mut provider = self.custom_edit.clone();
                    provider.models = self.custom_models.lines().map(str::trim).filter(|model| !model.is_empty()).map(str::to_owned).collect();
                    let input = tinggao_core::settings::CustomProviderInput {
                        id: provider.id.clone(),
                        name: provider.name.clone(),
                        base_url: provider.base_url.clone(),
                        api_key: std::mem::take(&mut provider.api_key),
                        models: provider.models.clone(),
                    };
                    let revision = self.revision;
                    let state = core.clone();
                    self.config_job(core, ConfigAction::CustomProvider, async move {
                        tinggao_core::settings::upsert_custom_provider(&state.config, revision, input).await
                    });
                }
            }
        });
        ui.add_space(design::SPACE_6);
    }

    fn prompts_section(&mut self, ui: &mut egui::Ui, core: &Arc<AppState>) {
        let p = design::current_palette(ui);
        components::section_divider(ui, "提示词");
        ui.horizontal(|ui| {
            let can_new = self.prompts.len() < 8 && !self.busy;
            let clicked = ui.add_enabled_ui(can_new, |ui| components::button(ui, "新建")).inner.clicked();
            if clicked && self.protect_prompt_draft() {
                self.prompt_title = "新提示词".into();
                self.prompt_content.clear();
                self.selected_prompt.clear();
            }
            if self.prompts.len() >= 8 {
                components::muted(ui, "提示词最多保存 8 条，请先删除不需要的条目。");
            }
        });
        ui.add_space(design::SPACE_2);
        let rows = self.prompts.clone();
        let mut select_id: Option<String> = None;
        let mut reorder: Option<Vec<String>> = None;
        let mut delete_id: Option<String> = None;
        for (index, prompt) in rows.iter().enumerate() {
            let selected = self.selected_prompt == prompt.id;
            egui::Frame::new()
                .fill(p.elevated)
                .stroke(Stroke::new(1.0, if selected { p.accent } else { p.border }))
                .corner_radius(CornerRadius::same(design::RADIUS_MD))
                .inner_margin(Margin::symmetric(10, 6))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let button_count = if prompt.is_default { 2.0 } else { 3.0 };
                        let buttons_width = button_count * KEY_CELL_WIDTH + (button_count - 1.0) * design::SPACE_1;
                        let title_width = (ui.available_width() - buttons_width - design::SPACE_2).max(60.0);
                        let title = if prompt.is_default { "默认提示词".to_owned() } else { prompt.title.clone() };
                        let title_response = ui.allocate_ui_with_layout(
                            egui::vec2(title_width, design::ACTION_HEIGHT),
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| {
                                ui.add_enabled_ui(!self.busy, |ui| {
                                    ui.add(
                                        egui::Label::new(RichText::new(title).size(12.0).color(if selected { p.text } else { p.text_secondary }))
                                            .sense(egui::Sense::click())
                                            .truncate(),
                                    )
                                }).inner
                            },
                        ).inner;
                        if title_response.clicked() && self.selected_prompt != prompt.id && self.protect_prompt_draft() {
                            select_id = Some(prompt.id.clone());
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = design::SPACE_1;
                            if !prompt.is_default {
                                let delete_clicked = ui.add_enabled_ui(!self.busy, |ui| {
                                    sized_action(ui, "删除", components::ActionKind::Danger, KEY_CELL_WIDTH)
                                }).inner.clicked();
                                if delete_clicked && self.protect_prompt_draft() {
                                    delete_id = Some(prompt.id.clone());
                                }
                            }
                            let down_enabled = !self.busy && index + 1 < rows.len();
                            let down_clicked = ui.add_enabled_ui(down_enabled, |ui| {
                                sized_action(ui, "下移", components::ActionKind::Default, KEY_CELL_WIDTH)
                            }).inner.clicked();
                            if down_clicked && self.protect_prompt_draft() {
                                let mut ids = rows.iter().map(|item| item.id.clone()).collect::<Vec<_>>();
                                ids.swap(index, index + 1);
                                reorder = Some(ids);
                            }
                            let up_enabled = !self.busy && index > 0;
                            let up_clicked = ui.add_enabled_ui(up_enabled, |ui| {
                                sized_action(ui, "上移", components::ActionKind::Default, KEY_CELL_WIDTH)
                            }).inner.clicked();
                            if up_clicked && self.protect_prompt_draft() {
                                let mut ids = rows.iter().map(|item| item.id.clone()).collect::<Vec<_>>();
                                ids.swap(index, index - 1);
                                reorder = Some(ids);
                            }
                        });
                    });
                });
            ui.add_space(design::SPACE_2);
        }
        if let Some(id) = select_id {
            self.prompt_job(core, tinggao_core::prompts::select_prompt(core.clone(), id));
        }
        if let Some(ids) = reorder {
            self.prompt_job(core, tinggao_core::prompts::reorder_prompts(core.clone(), ids));
        }
        if let Some(id) = delete_id {
            self.prompt_job(core, tinggao_core::prompts::delete_prompt(core.clone(), id));
        }
        ui.add_space(design::SPACE_4);
        let is_default_selected = self.prompts.iter().any(|prompt| prompt.id == self.selected_prompt && prompt.is_default);
        let title_editable = !is_default_selected;
        components::field(ui, "标题", |ui| {
            ui.add_enabled_ui(title_editable, |ui| {
                components::text_input(ui, &mut self.prompt_title, "标题（不超过 24 字符）");
            });
            if is_default_selected {
                components::field_hint(ui, "内置默认提示词：标题固定为“默认”，正文可编辑，也可随时恢复默认正文。");
            }
        });
        components::field(ui, "正文", |ui| {
            components::multiline_input(ui, &mut self.prompt_content, "提示词正文（不超过 4000 字符）", 12);
        });
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = design::SPACE_2;
            let save_clicked = ui.add_enabled_ui(!self.busy, |ui| components::primary(ui, "保存提示词")).inner.clicked();
            if save_clicked {
                self.save_prompt(core);
            }
            let restore_clicked = ui.add_enabled_ui(!self.busy, |ui| components::secondary(ui, "恢复默认正文")).inner.clicked();
            if restore_clicked && self.protect_prompt_draft() {
                self.prompt_content = tinggao_core::prompts::builtin_default_content();
            }
            if self.prompt_dirty() {
                let discard_clicked = ui.add_enabled_ui(!self.busy, |ui| components::secondary(ui, "放弃修改")).inner.clicked();
                if discard_clicked {
                    self.discard_prompt_changes();
                }
            }
        });
        ui.add_space(design::SPACE_6);
    }

    fn mcp_section(&mut self, ui: &mut egui::Ui, core: &Arc<AppState>) {
        components::section_divider(ui, "MCP");
        components::field(ui, "内置 MCP", |ui| {
            ui.checkbox(&mut self.mcp_enabled, "启用内置 MCP");
            components::field_hint(ui, "开启后，客户端每次调用直接传入音视频路径和输出目录；文件访问权限由调用方（agent）管理。");
        });
        let detected = !self.executable.trim().is_empty();
        components::field(ui, "当前安装路径（自动探测）", |ui| {
            ui.add(egui::TextEdit::singleline(&mut self.executable).desired_width(f32::INFINITY).interactive(false));
            components::field_hint(ui, if detected {
                "自动探测到的当前运行程序完整路径，作为下方 MCP 示例配置的 command；路径由应用托管，无需手动填写。"
            } else {
                "未能探测到当前程序路径，请确认安装位置或启动方式后重试；MCP 示例中的 command 需改为实际路径。"
            });
        });
        let example = mcp_config_example(&self.executable);
        components::field(ui, "MCP 配置示例", |ui| {
            let mut displayed = example.clone();
            ui.add(
                egui::TextEdit::multiline(&mut displayed)
                    .font(egui::TextStyle::Monospace)
                    .desired_width(f32::INFINITY)
                    .desired_rows(9)
                    .interactive(false),
            );
            ui.add_space(design::SPACE_2);
            if components::secondary(ui, "复制配置示例").clicked() {
                ui.ctx().copy_text(example.clone());
                self.notice = Some("MCP 配置示例已复制".into());
            }
            components::field_hint(ui, "将示例 JSON 加入支持 stdio MCP 的客户端配置；主程序需保持运行，且仅允许可信的本机客户端连接。");
        });
        components::muted(ui, "转写并发与每分钟请求上限同时影响 MCP 请求，请在“转文字”中调整。");
        ui.add_space(design::SPACE_4);
        if components::primary(ui, "保存 MCP 设置").clicked() && !self.busy {
            self.save_business_all(core);
        }
        ui.add_space(design::SPACE_6);
    }

    fn log_section(&mut self, ui: &mut egui::Ui, core: &Arc<AppState>) {
        let p = design::current_palette(ui);
        components::section_divider(ui, "日志");
        ui.horizontal(|ui| {
            ui.label(RichText::new("启用日志").size(11.0).strong().color(p.text_secondary));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if toggle_switch(ui, &mut self.logging).changed() && !self.busy {
                    self.save_logging(core);
                }
            });
        });
        components::field_hint(ui, "关闭后不再输出运行日志，错误日志始终保留。");
        ui.add_space(design::SPACE_6);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = design::SPACE_2;
            if components::secondary(ui, "查看日志").clicked() && !self.busy {
                self.open_log_dir_job(core);
            }
            if components::secondary(ui, "打开配置目录").clicked() && !self.busy {
                self.open_prompt_dir_job(core);
            }
        });
        components::field_hint(ui, "遇到问题？请查看日志信息。");
        ui.add_space(design::SPACE_6);
    }

    fn page_body(&mut self, ui: &mut egui::Ui, core: &Arc<AppState>) {
        self.theme_section(ui, core);
        self.transcribe_section(ui, core);
        self.polish_section(ui, core);
        self.prompts_section(ui, core);
        self.mcp_section(ui, core);
        self.log_section(ui, core);
    }

    /// 在调用方提供的右侧完整区域 ui 内绘制平铺设置页；false 表示关闭设置页。
    pub fn show(&mut self, ui: &mut egui::Ui, core:&Arc<AppState>) -> bool {
        let ctx = ui.ctx().clone();
        self.repaint_ctx = ctx.clone();
        self.drain(&ctx, core);
        if self.close_requested { return false; }
        let p = design::current_palette(ui);
        let full = ui.available_rect_before_wrap();
        ui.painter().rect_filled(full, 0.0, p.surface);
        let header_rect = egui::Rect::from_min_size(full.min, Vec2::new(full.width(), 52.0));
        let mut close_clicked = false;
        egui::Panel::top("settings-header")
            .exact_size(52.0)
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(p.hover).inner_margin(Margin::symmetric(24, 0)))
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.label(RichText::new("设置").size(14.0).strong().color(p.text));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if close_button(ui, &p).clicked() {
                            close_clicked = true;
                        }
                    });
                });
            });
        ui.painter().hline(header_rect.x_range(), header_rect.bottom() - 0.5, Stroke::new(1.0, p.border));

        if let Some(footer_height) = self.footer_height(ui, &p, full.width()) {
            let footer_rect = egui::Rect::from_min_max(Pos2::new(full.left(), full.bottom() - footer_height), full.max);
            egui::Panel::bottom("settings-footer")
                .exact_size(footer_height)
                .show_separator_line(false)
                .frame(egui::Frame::new().fill(p.surface).inner_margin(Margin::symmetric(24, 12)))
                .show(ui, |ui| {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = design::SPACE_2;
                        if let Some(error) = &self.error {
                            egui::Frame::new()
                                .fill(p.danger_muted)
                                .stroke(Stroke::new(1.0, p.danger))
                                .corner_radius(CornerRadius::same(design::RADIUS_MD))
                                .inner_margin(Margin::symmetric(12, 8))
                                .show(ui, |ui| {
                                    ui.add(egui::Label::new(RichText::new(error).size(12.0).color(p.danger)).wrap());
                                });
                        }
                        if let Some(notice) = &self.notice {
                            ui.add(egui::Label::new(RichText::new(notice).size(12.0).color(p.success)).wrap());
                        }
                        if self.busy {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                ui.add(egui::Spinner::new().size(14.0));
                                ui.label(RichText::new("正在保存…").size(12.0).color(p.text_secondary));
                            });
                        }
                    });
                });
            ui.painter().hline(footer_rect.x_range(), footer_rect.top() + 0.5, Stroke::new(1.0, p.border));
        }

        if ui.available_rect_before_wrap().height() > 0.0 {
            ScrollArea::vertical()
                .id_salt("settings-page-scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    egui::Frame::new()
                        .inner_margin(Margin::symmetric(24, 24))
                        .show(ui, |ui| {
                            ui.add_enabled_ui(!self.busy, |ui| {
                                self.page_body(ui, core);
                            });
                        });
                });
        }

        if close_clicked {
            if self.prompt_dirty() {
                self.prompt_close_confirm = true;
            } else {
                self.close_requested = true;
                return false;
            }
        }
        if self.prompt_close_confirm {
            let response = egui::Modal::new(egui::Id::unique("preferences-prompt-unsaved-close")).show(&ctx, |ui| {
                ui.set_max_width(400.0);
                ui.heading("提示词尚未保存");
                ui.add_space(4.0);
                ui.add(egui::Label::new("关闭前要如何处理当前修改？").wrap());
                ui.add_space(12.0);
                let mut action = None;
                ui.horizontal(|ui| {
                    let save_clicked = ui.add_enabled_ui(!self.busy, |ui| components::secondary(ui, "保存并关闭")).inner.clicked();
                    if save_clicked { action = Some(1); }
                    if components::secondary(ui, "放弃修改").clicked() { action = Some(2); }
                    if components::primary(ui, "继续编辑").clicked() { action = Some(3); }
                });
                action
            });
            match response.inner {
                Some(1) => {
                    self.prompt_close_confirm = false;
                    if !self.busy {
                        self.close_after_prompt_save = true;
                        self.save_prompt(core);
                    }
                }
                Some(2) => {
                    self.prompt_close_confirm = false;
                    self.close_after_prompt_save = false;
                    self.discard_prompt_changes();
                    self.close_requested = true;
                }
                Some(3) => self.prompt_close_confirm = false,
                _ => {}
            }
        }
        !self.close_requested
    }
}

impl Drop for Preferences {
    fn drop(&mut self) {
        self.clear_sensitive_inputs();
    }
}

impl From<tinggao_core::prompts::PromptEntry> for PromptRow {
    fn from(prompt: tinggao_core::prompts::PromptEntry) -> Self {
        Self { id: prompt.id, title: prompt.title, content: prompt.content, is_default: prompt.is_default }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_provider_debug_redacts_key() {
        let mut input = CustomProviderInput::default();
        input.api_key.push_str("sentinel-secret");
        assert!(!format!("{input:?}").contains("sentinel-secret"));
    }

    #[test]
    fn typed_business_snapshot_exposes_key_status() {
        let snapshot=BusinessSettingsSnapshot {
            provider:"mimo".into(), qwen:QwenOptions::default(), qwen_configured:true,
            qwen_key_revision:0, mimo_concurrency:8, mimo_rpm:90,
            qwen_concurrency:16, qwen_rpm:540, mcp_enabled:false, executable:None,
        };
        assert!(snapshot.qwen_configured);
    }

    #[test]
    fn mcp_config_example_uses_detected_installation_path() {
        let path = r"C:\Users\wdn32\AppData\Local\Programs\听稿\tinggao.exe";
        let text = mcp_config_example(path);
        let value: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(value["mcpServers"]["TingGao"]["command"].as_str(), Some(path));
        assert_eq!(value["mcpServers"]["TingGao"]["args"], serde_json::json!(["--mcp"]));
        assert!(text.contains("TingGao"));
        let fallback: serde_json::Value = serde_json::from_str(&mcp_config_example("   ")).unwrap();
        assert_eq!(fallback["mcpServers"]["TingGao"]["command"].as_str(), Some("C:/path/to/tinggao.exe"));
    }

    #[test]
    fn vocabulary_is_simple_rows() {
        let mut preferences=Preferences::dummy();
        preferences.qwen_vocabulary_text="术语 5\nQwen Flash 50\n无效行\n阿里云百炼 3".into();
        let options=preferences.qwen_value();
        assert_eq!(options.vocabulary["术语"],5);
        assert_eq!(options.vocabulary["Qwen Flash"],50);
        assert_eq!(options.vocabulary["阿里云百炼"],3);
        assert_eq!(options.vocabulary.len(),3);
        let value=serde_json::to_value(&options).unwrap();
        for field in ["region","workspace_id","base_url","sse","language_hints"] {
            assert!(value.get(field).is_none());
        }
    }

    impl Preferences {
        fn dummy()->Self {
            let(tx,rx)=mpsc::unbounded_channel();
            Self {
                revision:0,theme_value:None,theme_draft:"system".into(),
                asr_provider:String::new(),base_asr_provider:String::new(),asr_model:String::new(),
                business_provider:"mimo".into(),polish_provider:String::new(),base_polish_provider:String::new(),
                polish_model:String::new(),base_polish_model:String::new(),logging:true,base_logging:true,
                base_business:BusinessSettingsSnapshot {
                    provider:"mimo".into(),qwen:QwenOptions::default(),qwen_configured:false,qwen_key_revision:0,
                    mimo_concurrency:8,mimo_rpm:90,qwen_concurrency:16,qwen_rpm:540,mcp_enabled:false,executable:None,
                },
                base_qwen:QwenOptions::default(),qwen_key_configured:false,qwen_key_input:String::new(),
                key_provider_focus:None,provider_keys:HashMap::new(),key_inputs:HashMap::new(),key_visible:HashMap::new(),
                qwen_speaker:false,
                qwen_keep_dialect:false,qwen_vocabulary_text:String::new(),qwen_vocabulary_id:String::new(),
                qwen_context:vec![],mcp_enabled:false,
                executable:String::new(),mimo_concurrency:"8".into(),mimo_rpm:"90".into(),qwen_concurrency:"16".into(),qwen_rpm:"540".into(),prompts:vec![],selected_prompt:String::new(),
                prompt_title:String::new(),prompt_content:String::new(),prompt_close_confirm:false,close_after_prompt_save:false,close_requested:false,
                custom:vec![],custom_edit:CustomProviderInput::default(),custom_models:String::new(),providers:vec![],show_key:false,
                busy:false,error:None,notice:None,rx,tx,repaint_ctx:egui::Context::default(),
            }
        }
    }
}
