//! “听稿”设置界面：配置草稿与持久化命令的独立 egui 实现。
use crate::{components, design};
use eframe::egui::{self, Align2, Color32, RichText, ScrollArea, TextEdit};
use mimo_core::{self, AppState, BusinessSettingsPatch, BusinessSettingsSnapshot, QwenContext, QwenOptions, QwenOptionsPatch};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};
use zeroize::{Zeroize, Zeroizing};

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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab { Transcribe, Polish, Prompts, Mcp, General }

impl Tab {
    fn label(self) -> &'static str { match self {
        Self::Transcribe => "转写", Self::Polish => "规整", Self::Prompts => "提示词",
        Self::Mcp => "MCP", Self::General => "通用",
    }}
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
    Config(ConfigAction, Result<ConfigView, mimo_core::settings::ConfigCommandError>),
    Business(Result<BusinessSettingsSnapshot, String>, bool, bool),
    BusinessReload(Result<BusinessSettingsSnapshot, String>),
    Prompt(Result<mimo_core::prompts::PromptDocument, String>),
    Message(Result<String, String>),
    Models(Result<Vec<String>, String>),
}

fn config_view(snapshot: mimo_core::settings::ConfigSnapshot) -> ConfigView {
    let mimo_core::settings::ConfigSnapshot { revision, config, credentials, .. } = snapshot;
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

/// Settings modal owned by the caller; no file, DPAPI or network operation is performed by `show`.
pub struct Preferences {
    open: bool,
    tab: Tab,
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
    qwen_region: String,
    qwen_workspace: String,
    qwen_base_url: String,
    qwen_speaker: bool,
    qwen_keep_dialect: bool,
    qwen_lang_hints: String,
    qwen_vocabulary: Vec<(String, String)>,
    qwen_vocabulary_id: String,
    qwen_context: Vec<(String, String)>,
    qwen_sse: bool,
    mcp_enabled: bool,
    workspace: String,
    output_dir: String,
    executable: String,
    concurrency: String,
    rpm: String,
    prompts: Vec<PromptRow>,
    selected_prompt: String,
    prompt_title: String,
    prompt_content: String,
    prompt_close_confirm: bool,
    close_after_prompt_save: bool,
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
            mimo_core::settings::load_config(&core.config),
            tokio::task::spawn_blocking({ let c = core.clone(); move || mimo_core::business_snapshot(c) }),
            mimo_core::prompts::load_prompts(core.clone()),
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

    fn from_snapshot(cfg: mimo_core::settings::ConfigSnapshot, business: BusinessSettingsSnapshot, prompts: mimo_core::prompts::PromptDocument) -> Self {
        let provider_keys=cfg.credentials.provider_keys;
        let custom_keys=cfg.credentials.custom_provider_keys;
        let custom: Vec<CustomProviderInput> = cfg.config.custom_providers.into_iter().map(|p| {
            let key_configured=custom_keys.get(&p.id).copied().unwrap_or(false);
            CustomProviderInput{id:p.id,name:p.name,base_url:p.base_url,key_configured,api_key:String::new(),models:p.models}
        }).collect();
        let q=business.qwen.clone();
        let base_qwen=q.clone();
        let base_business=business.clone();
        let vocabulary=q.vocabulary.iter().map(|(word,weight)|(word.clone(),weight.to_string())).collect();
        let context=q.context.iter().map(|round|(round.user.clone(),round.assistant.clone())).collect();
        let rows=prompts.prompts.iter().cloned().map(PromptRow::from).collect::<Vec<_>>();
        let selected=prompts.selected_prompt_id.clone();
        let selected_row=rows.iter().find(|x|x.id==selected).or_else(||rows.first());
        let (prompt_title,prompt_content)=selected_row.map(|x|(x.title.clone(),x.content.clone())).unwrap_or_default();
        let provider_rows=mimo_core::settings::get_providers().into_iter().map(|x|ProviderRow{id:x.id,name:x.name,asr_models:x.asr_models,models:x.chat_models}).chain(custom.iter().map(|x|ProviderRow{id:format!("custom_{}",x.id),name:x.name.clone(),asr_models:Vec::new(),models:x.models.clone()})).collect();
        Self {
            open:true, tab:Tab::Transcribe, revision:cfg.revision, theme_value:Some(cfg.config.theme.clone()), theme_draft:cfg.config.theme.clone(),
            asr_provider:cfg.config.asr_provider.clone(), base_asr_provider:cfg.config.asr_provider.clone(), asr_model:cfg.config.transcription_model.clone(), business_provider:business.provider.clone(), polish_provider:cfg.config.polish_provider.clone(), base_polish_provider:cfg.config.polish_provider.clone(), polish_model:cfg.config.polish_model.clone(), base_polish_model:cfg.config.polish_model.clone(),
            logging:cfg.config.logging_enabled, base_logging:cfg.config.logging_enabled, base_business, base_qwen, qwen_key_configured:business.qwen_configured, qwen_key_input:String::new(), key_provider_focus:None, provider_keys, key_inputs:HashMap::new(), key_visible:HashMap::new(),
            qwen_region:q.region, qwen_workspace:q.workspace_id, qwen_base_url:q.base_url,
            qwen_speaker:q.speaker_diarization_enabled, qwen_keep_dialect:q.keep_dialect, qwen_lang_hints:q.language_hints.join(", "),
            qwen_vocabulary:vocabulary, qwen_vocabulary_id:q.vocabulary_id, qwen_context:context, qwen_sse:q.sse,
            mcp_enabled:business.mcp_enabled, workspace:business.workspace, output_dir:business.output_dir, executable:business.executable.map(|path|path.display().to_string()).unwrap_or_default(), concurrency:business.concurrency.to_string(), rpm:business.rpm.to_string(),
            prompts:rows, selected_prompt:selected, prompt_title, prompt_content, prompt_close_confirm:false, close_after_prompt_save:false, custom, custom_edit:CustomProviderInput::default(), custom_models:String::new(), providers:provider_rows, show_key:false, busy:false, error:None, notice:None, rx:mpsc::unbounded_channel().1, tx:mpsc::unbounded_channel().0, repaint_ctx:egui::Context::default(),
        }
    }

    /// 主题为当前已加载或已预览值；未完成加载时返回 None。
    pub fn theme(&self) -> Option<String> { self.theme_value.clone() }

    pub fn focus_key_provider(&mut self, id:String) {
        if id=="qwen" || id=="bailian" {
            self.tab=Tab::Transcribe;
            self.key_provider_focus=Some("bailian".into());
            self.notice=Some("已选择百炼 Flash，请输入新的 API Key".into());
        } else if let Some(provider)=self.custom.iter().find(|p|format!("custom_{}",p.id)==id).cloned() {
            self.tab=Tab::Polish;
            self.custom_models=provider.models.join("\n");
            self.custom_edit=provider;
            self.key_provider_focus=Some(id.clone());
            self.notice=Some(format!("已选择服务商：{}",id));
        } else if self.providers.iter().any(|p|p.id==id&&!p.id.starts_with("custom_")) {
            self.tab=Tab::Transcribe;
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
                    self.providers=mimo_core::settings::get_providers().into_iter().map(|p|ProviderRow{id:p.id,name:p.name,asr_models:p.asr_models,models:p.chat_models}).chain(self.custom.iter().map(|p|ProviderRow{id:format!("custom_{}",p.id),name:p.name.clone(),asr_models:Vec::new(),models:p.models.clone()})).collect();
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
                            let result=mimo_core::settings::load_config(&state.config).await.map(config_view);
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
                            let result=tokio::task::spawn_blocking(move||mimo_core::business_snapshot(state)).await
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
                    if self.close_after_prompt_save { self.open=false; self.close_after_prompt_save=false; }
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
        if self.workspace==old.workspace { self.workspace=view.workspace.clone(); }
        if self.output_dir==old.output_dir { self.output_dir=view.output_dir.clone(); }
        if self.concurrency.parse::<usize>().ok()==Some(old.concurrency) { self.concurrency=view.concurrency.to_string(); }
        if self.rpm.parse::<usize>().ok()==Some(old.rpm) { self.rpm=view.rpm.to_string(); }
        self.executable=view.executable.as_ref().map(|path|path.display().to_string()).unwrap_or_default();
        let old_qwen=self.base_qwen.clone();
        let draft_qwen=self.qwen_value();
        if draft_qwen.region==old_qwen.region { self.qwen_region=view.qwen.region.clone(); }
        if draft_qwen.workspace_id==old_qwen.workspace_id { self.qwen_workspace=view.qwen.workspace_id.clone(); }
        if draft_qwen.base_url==old_qwen.base_url { self.qwen_base_url=view.qwen.base_url.clone(); }
        if draft_qwen.speaker_diarization_enabled==old_qwen.speaker_diarization_enabled { self.qwen_speaker=view.qwen.speaker_diarization_enabled; }
        if draft_qwen.keep_dialect==old_qwen.keep_dialect { self.qwen_keep_dialect=view.qwen.keep_dialect; }
        if draft_qwen.language_hints==old_qwen.language_hints { self.qwen_lang_hints=view.qwen.language_hints.join(", "); }
        if draft_qwen.vocabulary==old_qwen.vocabulary { self.qwen_vocabulary=view.qwen.vocabulary.iter().map(|(word,weight)|(word.clone(),weight.to_string())).collect(); }
        if draft_qwen.vocabulary_id==old_qwen.vocabulary_id { self.qwen_vocabulary_id=view.qwen.vocabulary_id.clone(); }
        if draft_qwen.context==old_qwen.context { self.qwen_context=view.qwen.context.iter().map(|round|(round.user.clone(),round.assistant.clone())).collect(); }
        if draft_qwen.sse==old_qwen.sse { self.qwen_sse=view.qwen.sse; }
        self.base_business=view.clone();
        self.base_qwen=view.qwen.clone();
        self.qwen_key_configured=view.qwen_configured;
        if clear_qwen_key { self.qwen_key_input.zeroize(); }
    }

    fn apply_prompt_doc(&mut self, doc: mimo_core::prompts::PromptDocument) {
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
        if id.is_empty() { self.prompt_job(core,mimo_core::prompts::create_prompt(core.clone(),title,content)); }
        else { self.prompt_job(core,mimo_core::prompts::update_prompt(core.clone(),id,Some(title),content)); }
    }

    fn select_prompt_local(&mut self) { if let Some(p)=self.prompts.iter().find(|p|p.id==self.selected_prompt).cloned() { self.prompt_title=p.title; self.prompt_content=p.content; } }

    fn config_job(&mut self, _core:&Arc<AppState>, action:ConfigAction, fut: impl std::future::Future<Output=Result<mimo_core::settings::ConfigSnapshot,mimo_core::settings::ConfigCommandError>> + Send + 'static) { if self.busy { return; } self.busy=true; let tx=self.tx.clone(); let ctx=self.repaint_ctx.clone(); tokio::spawn(async move { let result=fut.await.map(config_view); send_repaint(&tx,Job::Config(action,result),&ctx); }); }

    fn save_theme(&mut self, core:&Arc<AppState>) { let rev=self.revision; let value=design::Theme::parse(&self.theme_draft).value().to_owned(); let c=core.clone(); self.config_job(core,ConfigAction::Theme,async move { mimo_core::settings::set_theme(&c.config,rev,value).await }); }

    fn save_logging(&mut self, core:&Arc<AppState>) {
        let rev=self.revision; let enabled=self.logging; let c=core.clone();
        self.config_job(core,ConfigAction::Logging,async move { mimo_core::settings::set_logging_enabled(&c.config,rev,enabled).await });
    }

    fn save_general(&mut self, core:&Arc<AppState>, save_asr:bool) {
        if self.busy { return; }
        let mut patch=BusinessSettingsPatch::default();
        if save_asr {
            if self.base_business.provider!=self.business_provider { patch.provider=Some(self.business_provider.clone()); }
            let current=self.qwen_value();
            let base=&self.base_qwen;
            let qwen=QwenOptionsPatch {
                region:(current.region!=base.region).then_some(current.region.clone()),
                workspace_id:(current.workspace_id!=base.workspace_id).then_some(current.workspace_id.clone()),
                base_url:(current.base_url!=base.base_url).then_some(current.base_url.clone()),
                speaker_diarization_enabled:(current.speaker_diarization_enabled!=base.speaker_diarization_enabled).then_some(current.speaker_diarization_enabled),
                keep_dialect:(current.keep_dialect!=base.keep_dialect).then_some(current.keep_dialect),
                language_hints:(current.language_hints!=base.language_hints).then_some(current.language_hints.clone()),
                vocabulary:(current.vocabulary!=base.vocabulary).then_some(current.vocabulary.clone()),
                vocabulary_id:(current.vocabulary_id!=base.vocabulary_id).then_some(current.vocabulary_id.clone()),
                context:(current.context!=base.context).then_some(current.context.clone()),
                sse:(current.sse!=base.sse).then_some(current.sse),
            };
            if !qwen.is_empty() { patch.qwen=Some(qwen); }
        } else if self.tab==Tab::Mcp {
            if self.base_business.mcp_enabled!=self.mcp_enabled { patch.mcp_enabled=Some(self.mcp_enabled); }
            if self.base_business.workspace!=self.workspace { patch.workspace=Some(self.workspace.clone()); }
            if self.base_business.output_dir!=self.output_dir { patch.output_dir=Some(self.output_dir.clone()); }
            let concurrency=self.concurrency.parse::<usize>().unwrap_or(1);
            if self.base_business.concurrency!=concurrency { patch.concurrency=Some(concurrency); }
            let rpm=self.rpm.parse::<usize>().unwrap_or(60);
            if self.base_business.rpm!=rpm { patch.rpm=Some(rpm); }
        }
        let asr_changed=save_asr && self.business_provider=="mimo" && self.asr_provider!=self.base_asr_provider;
        let clear_qwen_key=save_asr&&!self.qwen_key_input.is_empty();
        let qwen_key=clear_qwen_key.then(||Zeroizing::new(self.qwen_key_input.clone()));
        let update_business=!patch.is_empty();
        if !update_business&&!asr_changed&&qwen_key.is_none() { self.notice=Some("没有未保存的设置".into()); return; }
        let base=Some(self.base_business.clone());
        let provider=self.asr_provider.clone();
        self.busy=true;
        let tx=self.tx.clone(); let ctx=self.repaint_ctx.clone(); let c=core.clone();
        tokio::spawn(async move {
            if update_business || qwen_key.is_some() {
                let write=c.clone();
                let result=tokio::task::spawn_blocking(move || mimo_core::business_update_typed(write,base,patch,qwen_key)).await
                    .map_err(|_|"业务保存任务异常".to_string()).and_then(|result|result);
                match result {
                    Ok(value) => send_repaint(&tx,Job::Business(Ok(value),asr_changed,clear_qwen_key),&ctx),
                    Err(error) => { send_repaint(&tx,Job::Business(Err(error),false,false),&ctx); return; }
                }
            }
            if asr_changed {
                let result=async {
                    let snapshot=mimo_core::settings::load_config(&c.config).await?;
                    mimo_core::settings::set_asr_provider(&c.config,snapshot.revision,provider.clone()).await
                }.await.map(config_view);
                send_repaint(&tx,Job::Config(ConfigAction::AsrProvider,result),&ctx);
            }
        });
    }

    fn qwen_value(&self)->QwenOptions {
        let vocabulary=self.qwen_vocabulary.iter().filter_map(|(word,weight)|weight.parse::<u8>().ok().map(|weight|(word.trim().to_owned(),weight))).collect();
        let context=self.qwen_context.iter().map(|(user,assistant)|QwenContext{user:user.clone(),assistant:assistant.clone()}).collect();
        let language_hints=if self.qwen_speaker{Vec::new()}else{self.qwen_lang_hints.split(',').map(str::trim).filter(|value|!value.is_empty()).map(str::to_owned).collect()};
        QwenOptions {
            region:self.qwen_region.clone(), workspace_id:self.qwen_workspace.clone(), base_url:self.qwen_base_url.clone(),
            speaker_diarization_enabled:self.qwen_speaker, keep_dialect:self.qwen_keep_dialect&&!self.qwen_speaker,
            language_hints, vocabulary, vocabulary_id:self.qwen_vocabulary_id.clone(), context, sse:self.qwen_sse,
        }
    }

    fn save_key(&mut self, core:&Arc<AppState>, id:String) { let key=Zeroizing::new(self.key_inputs.get(&id).cloned().unwrap_or_default()); if key.is_empty() { self.error=Some("请输入新密钥，已有密钥不会回显".into()); return; } let rev=self.revision; let c=core.clone(); self.config_job(core,ConfigAction::ProviderKey(id.clone()),async move { mimo_core::settings::set_provider_key(&c.config,rev,id,key).await }); }

    fn protect_prompt_draft(&mut self)->bool {
        if self.prompt_dirty() { self.error=Some("先保存或放弃当前提示词修改".into()); false } else { true }
    }

    fn prompt_job(&mut self, _core:&Arc<AppState>, f:impl std::future::Future<Output=Result<mimo_core::prompts::PromptDocument,String>>+Send+'static) { if self.busy { return; } self.busy=true; let tx=self.tx.clone(); let ctx=self.repaint_ctx.clone(); tokio::spawn(async move { send_repaint(&tx,Job::Prompt(f.await),&ctx); }); }

    fn show_tab(&mut self, ui:&mut egui::Ui, core:&Arc<AppState>) { match self.tab { Tab::Transcribe=>self.transcribe_tab(ui,core), Tab::Polish=>self.polish_tab(ui,core), Tab::Prompts=>self.prompts_tab(ui,core), Tab::Mcp=>self.mcp_tab(ui,core), Tab::General=>self.general_tab(ui,core) } }

    fn transcribe_tab(&mut self, ui:&mut egui::Ui, core:&Arc<AppState>) {
        components::heading(ui,"语音转写");
        egui::ComboBox::from_id_salt("asr-engine").selected_text(if self.business_provider=="qwen"{"百炼 Flash"}else{"MiMo 服务商"}).show_ui(ui,|ui|{
            ui.selectable_value(&mut self.business_provider,"mimo".into(),"MiMo 服务商");
            ui.selectable_value(&mut self.business_provider,"qwen".into(),"百炼 Flash");
        });
        if self.business_provider=="mimo" {
            components::field(ui,"服务商",|ui|{egui::ComboBox::from_id_salt("asr-provider").selected_text(&self.asr_provider).show_ui(ui,|ui|{
                for p in &self.providers { if !p.asr_models.is_empty() { ui.selectable_value(&mut self.asr_provider,p.id.clone(),&p.name); } }
            });});
            components::field(ui,"模型",|ui|{ui.add_enabled(false,TextEdit::singleline(&mut self.asr_model));});
        }
        components::heading(ui,"密钥");
        let ids=self.providers.iter().filter(|p|p.id!="bailian"&&!p.id.starts_with("custom_")).map(|p|p.id.clone()).collect::<Vec<_>>();
        for id in ids {
            let focus=self.key_provider_focus.as_deref()==Some(id.as_str());
            let mut focused=false;
            ui.horizontal(|ui|{
                ui.label(&id);
                let configured=*self.provider_keys.get(&id).unwrap_or(&false);
                components::status(ui,if configured{"已配置"}else{"未配置"},if configured{Color32::from_rgb(49,160,102)}else{Color32::GRAY});
                let visible=*self.key_visible.entry(id.clone()).or_default();
                let edit=self.key_inputs.entry(id.clone()).or_default();
                let response=ui.add(TextEdit::singleline(edit).id_salt(("provider-key",id.as_str())).password(!visible).desired_width(180.0));
                if focus { response.request_focus(); response.scroll_to_me(Some(egui::Align::Center)); focused=true; }
                if ui.button(if visible{"隐藏"}else{"显示"}).clicked(){self.key_visible.insert(id.clone(),!visible);}
                if ui.add_enabled(!self.busy,egui::Button::new("保存密钥")).clicked(){self.save_key(core,id.clone());}
            });
            if focused { self.key_provider_focus=None; }
        }
        components::muted(ui,"已有密钥仅显示配置状态，不会回显或写入界面草稿。");
        components::heading(ui,"百炼通义千问 Flash");
        ui.horizontal(|ui|{
            components::status(ui,if self.qwen_key_configured{"已配置"}else{"未配置"},if self.qwen_key_configured{Color32::from_rgb(49,160,102)}else{Color32::GRAY});
            let response=ui.add(TextEdit::singleline(&mut self.qwen_key_input).id_salt("qwen-key-input").password(true).hint_text("输入新 API Key"));
            if self.key_provider_focus.as_deref()==Some("bailian") { response.request_focus(); response.scroll_to_me(Some(egui::Align::Center)); self.key_provider_focus=None; }
        });
        components::muted(ui,"已有密钥不会回显；输入新密钥后，点击底部“保存当前页”提交。");
        egui::ComboBox::from_id_salt("qwen-region").selected_text(&self.qwen_region).show_ui(ui,|ui|{ui.selectable_value(&mut self.qwen_region,"cn-beijing".into(),"北京");ui.selectable_value(&mut self.qwen_region,"ap-southeast-1".into(),"新加坡");});
        components::field(ui,"工作空间 ID",|ui|{ui.text_edit_singleline(&mut self.qwen_workspace);});
        components::field(ui,"Workspace Base URL",|ui|{ui.text_edit_singleline(&mut self.qwen_base_url);});
        ui.checkbox(&mut self.qwen_speaker,"分离说话人");
        ui.add_enabled_ui(!self.qwen_speaker,|ui|{ui.checkbox(&mut self.qwen_keep_dialect,"保留方言");components::field(ui,"语种提示（逗号分隔）",|ui|{ui.text_edit_singleline(&mut self.qwen_lang_hints);});});
        ui.checkbox(&mut self.qwen_sse,"启用 SSE");
        components::field(ui,"热词表 ID",|ui|{ui.text_edit_singleline(&mut self.qwen_vocabulary_id);});
        components::heading(ui,"热词（词语 / 权重 1–5 或 50）");
        for (word,weight) in &mut self.qwen_vocabulary { ui.horizontal(|ui|{ui.text_edit_singleline(word);ui.add(egui::TextEdit::singleline(weight).desired_width(48.0));}); }
        if ui.button("添加热词").clicked(){self.qwen_vocabulary.push((String::new(),"3".into()));}
        components::heading(ui,"上下文示例（最多 5 轮）");
        for (i,(user,assistant)) in self.qwen_context.iter_mut().enumerate(){ui.label(format!("第 {} 轮",i+1));ui.add(TextEdit::multiline(user).hint_text("用户说的话").desired_rows(2));ui.add(TextEdit::multiline(assistant).hint_text("助手回复（可留空）").desired_rows(2));}
        if self.qwen_context.len()<5 && ui.button("添加一轮上下文").clicked(){self.qwen_context.push((String::new(),String::new()));}
    }

    fn polish_tab(&mut self, ui:&mut egui::Ui, core:&Arc<AppState>) { components::heading(ui,"规整服务商"); egui::ComboBox::from_id_salt("polish-provider").selected_text(&self.polish_provider).show_ui(ui,|ui|{ for p in &self.providers { if !p.models.is_empty(){ui.selectable_value(&mut self.polish_provider,p.id.clone(),&p.name);} } }); let models=self.providers.iter().find(|p|p.id==self.polish_provider).map(|p|p.models.clone()).unwrap_or_default(); egui::ComboBox::from_id_salt("polish-model").selected_text(&self.polish_model).show_ui(ui,|ui|{for m in models{ui.selectable_value(&mut self.polish_model,m.clone(),m);}}); components::heading(ui,"自定义服务商"); self.custom_editor(ui,core); }

    fn custom_editor(&mut self, ui:&mut egui::Ui, core:&Arc<AppState>) {
        for provider in self.custom.clone() {
            ui.horizontal(|ui| {
                ui.label(format!("{} · {}",provider.name,provider.id));
                if ui.button("编辑").clicked() { self.custom_edit=provider.clone(); self.custom_models=provider.models.join("\n"); }
                if components::danger(ui,"删除").clicked() {
                    let revision=self.revision; let id=provider.id.clone(); let state=core.clone();
                    self.config_job(core,ConfigAction::CustomProviderDelete,async move{mimo_core::settings::delete_custom_provider(&state.config,revision,id).await});
                }
            });
        }
        let focus_id=format!("custom_{}",self.custom_edit.id);
        let focus=self.key_provider_focus.as_deref()==Some(focus_id.as_str());
        components::field(ui,"名称",|ui|{ui.text_edit_singleline(&mut self.custom_edit.name);});
        components::field(ui,"ID",|ui|{ui.text_edit_singleline(&mut self.custom_edit.id);});
        components::field(ui,"Workspace Base URL",|ui|{ui.text_edit_singleline(&mut self.custom_edit.base_url);});
        let response=ui.horizontal(|ui|{
            ui.allocate_ui_with_layout(egui::vec2(132.0,design::CONTROL),egui::Layout::left_to_right(egui::Align::Center),|ui|{ui.label("API Key");});
            components::status(ui,if self.custom_edit.key_configured{"已配置"}else{"未配置"},if self.custom_edit.key_configured{Color32::from_rgb(49,160,102)}else{Color32::GRAY});
            ui.add(TextEdit::singleline(&mut self.custom_edit.api_key).id_salt("custom-provider-key").password(!self.show_key).hint_text("保存或更新时必须输入新密钥"))
        }).inner;
        if focus { response.request_focus(); response.scroll_to_me(Some(egui::Align::Center)); self.key_provider_focus=None; }
        components::field(ui,"模型（每行一个）",|ui|{ui.text_edit_multiline(&mut self.custom_models);});
        ui.horizontal(|ui|{
            if ui.button("获取模型").clicked() {
                let base=self.custom_edit.base_url.clone(); let key=Zeroizing::new(self.custom_edit.api_key.clone());
                let tx=self.tx.clone(); let ctx=self.repaint_ctx.clone(); self.busy=true;
                tokio::spawn(async move{let result=mimo_core::settings::fetch_custom_models(base,key).await;send_repaint(&tx,Job::Models(result),&ctx);});
            }
            if components::primary(ui,"保存自定义服务商").clicked() {
                if self.custom_edit.api_key.trim().is_empty() { self.error=Some("请输入 API Key；已保存的密钥不会回显".into()); return; }
                let mut provider=self.custom_edit.clone();
                provider.models=self.custom_models.lines().map(str::trim).filter(|model|!model.is_empty()).map(str::to_owned).collect();
                let input=mimo_core::settings::CustomProviderInput{
                    id:provider.id.clone(),name:provider.name.clone(),base_url:provider.base_url.clone(),
                    api_key:std::mem::take(&mut provider.api_key),models:provider.models.clone(),
                };
                let revision=self.revision; let state=core.clone();
                self.config_job(core,ConfigAction::CustomProvider,async move{
                    mimo_core::settings::upsert_custom_provider(&state.config,revision,input).await
                });
            }
        });
    }

    fn prompts_tab(&mut self, ui:&mut egui::Ui, core:&Arc<AppState>) {
        components::heading(ui,"提示词库");
        ui.horizontal(|ui|{
            if ui.add_enabled(self.prompts.len()<8&&!self.busy,egui::Button::new("新建")).clicked() && self.protect_prompt_draft() {
                self.prompt_title="新提示词".into();
                self.prompt_content.clear();
                self.selected_prompt.clear();
            }
            if ui.button("打开提示词目录").clicked() {
                let c=core.clone();let tx=self.tx.clone();let ctx=self.repaint_ctx.clone();
                tokio::spawn(async move{
                    let r=tokio::task::spawn_blocking(move||mimo_core::prompts::open_prompt_dir(c)).await.map_err(|_|"打开目录任务异常".into()).and_then(|x|x);
                    send_repaint(&tx,Job::Message(r.map(|_|"已打开提示词目录".into())),&ctx);
                });
            }
        });
        let rows=self.prompts.clone();
        for (i,p) in rows.iter().enumerate() {
            ui.horizontal(|ui|{
                if ui.add_enabled_ui(!self.busy,|ui|ui.selectable_label(self.selected_prompt==p.id,format!("{}{}",p.title,if p.is_default{"  默认"}else{""}))).inner.clicked()
                    && self.protect_prompt_draft() {
                    let id=p.id.clone();
                    self.prompt_job(core,mimo_core::prompts::select_prompt(core.clone(),id));
                }
                if i>0&&ui.add_enabled(!self.busy,egui::Button::new("↑")).clicked() && self.protect_prompt_draft() {
                    let mut ids=self.prompts.iter().map(|x|x.id.clone()).collect::<Vec<_>>();ids.swap(i,i-1);
                    self.prompt_job(core,mimo_core::prompts::reorder_prompts(core.clone(),ids));
                }
                if i+1<self.prompts.len()&&ui.add_enabled(!self.busy,egui::Button::new("↓")).clicked() && self.protect_prompt_draft() {
                    let mut ids=self.prompts.iter().map(|x|x.id.clone()).collect::<Vec<_>>();ids.swap(i,i+1);
                    self.prompt_job(core,mimo_core::prompts::reorder_prompts(core.clone(),ids));
                }
                if !p.is_default&&ui.add_enabled(!self.busy,egui::Button::new("删除")).clicked()
                    && self.protect_prompt_draft() {
                    self.prompt_job(core,mimo_core::prompts::delete_prompt(core.clone(),p.id.clone()));
                }
            });
        }
        ui.separator();
        if self.prompts.len()>=8 { components::muted(ui,"提示词最多保存 8 条。"); }
        if self.prompt_dirty()&&ui.button("放弃修改").clicked() {
            if self.selected_prompt.is_empty() { self.prompt_title.clear();self.prompt_content.clear(); }
            else { self.select_prompt_local(); }
        }
        let title_editable=!self.prompts.iter().any(|p|p.id==self.selected_prompt&&p.is_default);
        components::field(ui,"标题",|ui|{ui.add_enabled_ui(title_editable,|ui|ui.text_edit_singleline(&mut self.prompt_title));});
        ui.label("正文");
        ui.add(TextEdit::multiline(&mut self.prompt_content).desired_rows(10));
        if ui.add_enabled(!self.busy,egui::Button::new("保存提示词")).clicked(){self.save_prompt(core);}
        if ui.add_enabled(!self.busy,egui::Button::new("恢复默认正文")).clicked()
            && self.protect_prompt_draft() {
            self.prompt_content=mimo_core::prompts::builtin_default_content();
        }
    }

    fn mcp_tab(&mut self, ui:&mut egui::Ui, _core:&Arc<AppState>) { components::heading(ui,"MCP 工作区");ui.checkbox(&mut self.mcp_enabled,"启用 MCP");components::field(ui,"工作区",|ui|{ui.text_edit_singleline(&mut self.workspace);});components::field(ui,"输出目录",|ui|{ui.text_edit_singleline(&mut self.output_dir);});components::field(ui,"可执行文件",|ui|{ui.add_enabled(false,egui::TextEdit::singleline(&mut self.executable));});components::muted(ui,"MCP 可执行文件由应用托管，设置页仅允许复制查看；请只授权可信工作区。并发与 RPM 限制也会影响 MCP 请求。");components::field(ui,"并发",|ui|{ui.text_edit_singleline(&mut self.concurrency);});components::field(ui,"每分钟请求",|ui|{ui.text_edit_singleline(&mut self.rpm);});}

    fn general_tab(&mut self, ui:&mut egui::Ui, core:&Arc<AppState>) {components::heading(ui,"外观");egui::ComboBox::from_id_salt("theme").selected_text(match self.theme_draft.as_str(){"dark"=>"深色","light"=>"浅色",_=>"跟随系统"}).show_ui(ui,|ui|{for (v,l) in [("system","跟随系统"),("light","浅色"),("dark","深色")]{if ui.selectable_value(&mut self.theme_draft,v.into(),l).changed(){self.theme_value=self.theme_value.clone();}}});if ui.button("保存主题").clicked(){self.save_theme(core);}let changed=ui.add_enabled_ui(!self.busy,|ui|ui.checkbox(&mut self.logging,"启用日志")).inner.changed();if changed{self.save_logging(core);}
        if ui.button("打开日志目录").clicked(){let c=core.clone();let tx=self.tx.clone();let ctx=self.repaint_ctx.clone();tokio::spawn(async move{let r=tokio::task::spawn_blocking(move||mimo_core::fs::open_log_dir(c)).await.map_err(|_|"打开目录任务异常".into()).and_then(|x|x);send_repaint(&tx,Job::Message(r.map(|_|"已打开日志目录".into())),&ctx);});}components::muted(ui,"听稿将密钥保存在系统保护存储中；界面只展示是否已配置。");}

    /// 绘制居中的阻塞式设置窗口；true 表示仍保持打开。
    pub fn show(&mut self, ctx:&egui::Context, core:&Arc<AppState>) -> bool {
        self.repaint_ctx=ctx.clone();
        self.drain(ctx,core);
        if !self.open{return false;}
        let screen=ctx.content_rect();egui::Area::new(egui::Id::unique("settings-modal-shield")).order(egui::Order::Middle).fixed_pos(screen.min).show(ctx,|ui|{let (r,_)=ui.allocate_exact_size(screen.size(),egui::Sense::click());ui.painter().rect_filled(r,0.0,Color32::from_black_alpha(80));});
        let mut open = true;
        egui::Window::new(RichText::new("听稿 · 设置").strong().size(18.0))
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_size([design::SETTINGS_WIDTH, screen.height().min(700.0)])
            .min_width(470.0)
            .max_width(design::SETTINGS_WIDTH)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    for tab in [Tab::Transcribe, Tab::Polish, Tab::Prompts, Tab::Mcp, Tab::General] {
                        if ui.selectable_label(self.tab == tab, tab.label()).clicked() {
                            self.tab = tab;
                        }
                    }
                });
                ui.separator();
                if let Some(error) = &self.error {
                    ui.colored_label(Color32::from_rgb(210, 70, 70), error);
                }
                if let Some(notice) = &self.notice {
                    ui.colored_label(Color32::from_rgb(65, 145, 95), notice);
                }
                let can_edit = !self.busy;
                ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .max_height(screen.height().min(560.0))
                    .show(ui, |ui| {
                        ui.add_enabled_ui(can_edit, |ui| self.show_tab(ui, core));
                    });
                ui.separator();
                ui.horizontal(|ui| {
                    if self.busy {
                        ui.spinner();
                        ui.label("正在保存…");
                    } else {
                        components::muted(ui, "配置按分组提交，失败时草稿会保留");
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if components::secondary(ui, "取消").clicked() {
                            if self.prompt_dirty() {
                                self.prompt_close_confirm = true;
                            } else {
                                self.open = false;
                            }
                        }
                        if ui.add_enabled_ui(!self.busy && matches!(self.tab, Tab::Transcribe | Tab::Polish | Tab::Mcp), |ui| components::primary(ui, "保存当前页")).inner.clicked() {
                            match self.tab {
                                Tab::General => {}
                                Tab::Mcp => self.save_general(core, false),
                                Tab::Transcribe => self.save_general(core, true),
                                Tab::Polish => {
                                    let revision = self.revision;
                                    let provider = self.polish_provider.clone();
                                    let model = self.polish_model.clone();
                                    let state = core.clone();
                                    self.config_job(core, ConfigAction::PolishSelection, async move {
                                        mimo_core::settings::set_polish_selection(&state.config, revision, provider, model).await
                                    });
                                }
                                Tab::Prompts => {}
                            }
                        }
                    });
                });
            });
        if !open {
            if self.prompt_dirty() {
                self.prompt_close_confirm = true;
            } else {
                self.open = false;
            }
        }
        if self.prompt_close_confirm && self.open {
            let response = egui::Modal::new(egui::Id::unique("prompt-unsaved-close")).show(ctx, |ui| {
                ui.heading("提示词尚未保存");
                ui.label("关闭前要如何处理当前修改？");
                let mut action = None;
                ui.horizontal(|ui| {
                    if ui.button("保存并关闭").clicked() {
                        action = Some(1);
                    }
                    if ui.button("放弃修改").clicked() {
                        action = Some(2);
                    }
                    if ui.button("继续编辑").clicked() {
                        action = Some(3);
                    }
                });
                action
            });
            match response.inner {
                Some(1) => {
                    self.prompt_close_confirm = false;
                    self.close_after_prompt_save = true;
                    self.save_prompt(core);
                }
                Some(2) => {
                    self.prompt_close_confirm = false;
                    self.open = false;
                }
                Some(3) => self.prompt_close_confirm = false,
                _ => {}
            }
        }
        self.open}
}

impl Drop for Preferences {
    fn drop(&mut self) {
        self.clear_sensitive_inputs();
    }
}

impl From<mimo_core::prompts::PromptEntry> for PromptRow {
    fn from(prompt: mimo_core::prompts::PromptEntry) -> Self {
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
            qwen_key_revision:0, concurrency:1, rpm:60, workspace:String::new(),
            output_dir:String::new(), mcp_enabled:false, executable:None,
        };
        assert!(snapshot.qwen_configured);
    }

    #[test]
    fn vocabulary_is_simple_rows() {
        let mut preferences=Preferences::dummy();
        preferences.qwen_vocabulary.push(("术语".into(),"5".into()));
        assert_eq!(preferences.qwen_value().vocabulary["术语"],5);
    }

    impl Preferences {
        fn dummy()->Self {
            let(tx,rx)=mpsc::unbounded_channel();
            Self {
                open:true,tab:Tab::General,revision:0,theme_value:None,theme_draft:"system".into(),
                asr_provider:String::new(),base_asr_provider:String::new(),asr_model:String::new(),
                business_provider:"mimo".into(),polish_provider:String::new(),base_polish_provider:String::new(),
                polish_model:String::new(),base_polish_model:String::new(),logging:true,base_logging:true,
                base_business:BusinessSettingsSnapshot {
                    provider:"mimo".into(),qwen:QwenOptions::default(),qwen_configured:false,qwen_key_revision:0,
                    concurrency:1,rpm:60,workspace:String::new(),output_dir:String::new(),mcp_enabled:false,executable:None,
                },
                base_qwen:QwenOptions::default(),qwen_key_configured:false,qwen_key_input:String::new(),
                key_provider_focus:None,provider_keys:HashMap::new(),key_inputs:HashMap::new(),key_visible:HashMap::new(),
                qwen_region:"cn-beijing".into(),qwen_workspace:String::new(),qwen_base_url:String::new(),qwen_speaker:false,
                qwen_keep_dialect:false,qwen_lang_hints:String::new(),qwen_vocabulary:vec![],qwen_vocabulary_id:String::new(),
                qwen_context:vec![],qwen_sse:true,mcp_enabled:false,workspace:String::new(),output_dir:String::new(),
                executable:String::new(),concurrency:"1".into(),rpm:"60".into(),prompts:vec![],selected_prompt:String::new(),
                prompt_title:String::new(),prompt_content:String::new(),prompt_close_confirm:false,close_after_prompt_save:false,
                custom:vec![],custom_edit:CustomProviderInput::default(),custom_models:String::new(),providers:vec![],show_key:false,
                busy:false,error:None,notice:None,rx,tx,repaint_ctx:egui::Context::default(),
            }
        }
    }
}
