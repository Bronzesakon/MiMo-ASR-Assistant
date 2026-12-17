//! One writer for manual and MCP jobs. Workers have one coalescing mailbox per run;
//! the wakeup is expendable, the accumulated text, metadata and terminal event are not.
use crate::{business, commands::{self, transcribe, ApiParams}, provider, AppState};
use std::{collections::VecDeque, sync::Arc, time::Duration};
use tokio::sync::{mpsc, oneshot};

mod records;
#[cfg(test)]
mod tests;
mod events;
pub(crate) use events::Events;
use events::Mail;
pub use records::{AdmissionReceipt, FlashChunk, FlashParameters, FlashSentence, FlashSnapshot, FlashUsage, FlashWord, PolishStage, QueueSnapshot, SpeakerRef, TaskDetail, TaskOperation, TaskRecord, TaskSource, TaskStage, TaskStatus, TaskSummary};
use records::PromptAction;

type Reply = Result<Receipt, String>;

#[derive(Clone, Debug, PartialEq)]
pub struct ImportItem { pub path: String, pub size: u64, pub duration: f64 }
#[derive(Clone, Debug, PartialEq)]
pub struct SubmitItem { pub id: String, pub path: String, pub output_dir: String, pub language_hints: Option<Vec<String>>, pub size: u64, pub duration: f64 }

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Queue,
    Records(Option<String>),
    PromptsList,
    PromptSelect(String),
    PromptCreate { title: String, content: String },
    PromptUpdate { id: String, title: Option<String>, content: String },
    PromptSort(Vec<String>),
    SettingsReload,
    Import(Vec<ImportItem>),
    Submit(Vec<SubmitItem>),
    TaskStatus { id: String },
    TaskPause { id: String },
    TaskResume { id: String },
    TaskRetry { id: String, language: Option<String>, language_hints: Option<Vec<String>> },
    TaskCancel { id: String },
    Remove { id: String },
    Polish { id: String, prompt_id: Option<String> },
    CancelPolish { id: String },
}

#[derive(Debug)]
pub enum Receipt {
    Queue(QueueSnapshot),
    Records(Vec<TaskSummary>),
    Record(Box<TaskDetail>),
    Admissions(Vec<AdmissionReceipt>),
    Task(TaskSummary),
    Prompts(commands::prompts::PromptDocument),
    SettingsReloaded,
    Removed,
}

pub(crate) struct Request { command: Command, reply: oneshot::Sender<Reply> }
pub async fn dispatch(app: &Arc<AppState>, command: Command) -> Result<Receipt, String> {
    let (reply, rx) = oneshot::channel();
    app.requests.try_send(Request { command, reply }).map_err(|_| "应用忙，请稍后重试")?;
    tokio::time::timeout(Duration::from_secs(35), rx).await.map_err(|_| "应用响应超时，操作可能已提交，请查询记录")?.map_err(|_| "应用已退出")?
}

fn operation(polish: bool) -> TaskOperation { if polish { TaskOperation::Polish } else { TaskOperation::Transcription } }
fn event_operation(polish: bool) -> crate::state::TaskOperation {
    if polish { crate::state::TaskOperation::Polish } else { crate::state::TaskOperation::Transcription }
}
struct AdmissionItem { id: Option<String>, path: String, output_dir: Option<String>, language_hints: Option<Vec<String>>, size: u64, duration: f64 }
struct Job { id: String, resume: bool, prompt: Option<String> }
struct Queue { files: Vec<TaskRecord>, pending: VecDeque<Job>, running: Vec<String>, limit: usize }
impl Queue {
    fn find(&self, id: &str) -> Result<usize, String> { self.files.iter().position(|f| f.id == id).ok_or_else(|| "任务不存在".into()) }
    fn enqueue(&mut self, index: usize, resume: bool, prompt: Option<String>) -> Result<(), String> {
        let file = &mut self.files[index];
        let status = file.current_status();
        if status.is_active() && !(resume && status == TaskStatus::Paused) || resume != (status == TaskStatus::Paused) {
            return Err("当前任务状态不支持此操作".into());
        }
        file.status = Some(TaskStatus::Queued);
        file.error = None;
        file.queued_operation = Some(operation(prompt.is_some()));
        self.pending.push_back(Job { id: file.id.clone(), resume, prompt });
        Ok(())
    }
    fn admit_items(&mut self, items: &[AdmissionItem], source: TaskSource) -> Result<Vec<AdmissionReceipt>, String> {
        if items.is_empty() || items.len() > crate::constants::MAX_IMPORT_BATCH { return Err("请检查导入数量".into()); }
        let manual = source == TaskSource::Manual;
        let mut new = Vec::new();
        let mut rows = Vec::new();
        for input in items {
            let path = required_text(Some(&input.path))?.to_owned();
            let id = if manual { format!("ui-{}", business::next_id()) }
                else { required_text(input.id.as_deref())?.to_owned() };
            if !manual { required_text(input.output_dir.as_deref())?; }
            let key = path_key(&path);
            if let Some(file) = self.files.iter().chain(&new).find(|f| f.id == id || path_key(&f.path) == key) {
                rows.push(AdmissionReceipt { summary: file.summary(), duplicate: Some(true) });
                continue;
            }
            let name = path.rsplit(['/', '\\']).next().unwrap_or_default();
            if manual && !crate::constants::IMPORT_EXTENSIONS.iter().any(|ext| name.rsplit_once('.').is_some_and(|(_, e)| e.eq_ignore_ascii_case(ext))) {
                return Err("不支持的文件格式".into());
            }
            let file = TaskRecord::admitted(id, source, name.to_owned(), path, input.size, input.duration, input.output_dir.clone(), input.language_hints.clone());
            rows.push(AdmissionReceipt { summary: file.summary(), duplicate: None });
            new.push(file);
        }
        if self.files.len() + new.len() > crate::constants::MAX_FILE_LIST_ITEMS { return Err("文件列表已达上限".into()); }
        for file in new {
            self.files.push(file);
            if !manual { self.enqueue(self.files.len() - 1, false, None)?; }
        }
        Ok(rows)
    }
    async fn pump(&mut self, app: &Arc<AppState>) {
        while self.running.len() < self.limit {
            let Some(job) = self.pending.pop_front() else { break };
            let index = self.find(&job.id).unwrap();
            let file = &mut self.files[index];
            let polish = job.prompt.is_some();
            let run = business::next_id();
            let resume_model = job.resume.then_some(file.model.clone().unwrap_or_default());
            let language = file.language.clone().unwrap_or_else(|| "auto".into());
            let hints = file.language_hints.clone().unwrap_or_default();
            let params = match parameters(app, polish, resume_model.as_deref(), &language, &hints).await {
                Ok(params) => params,
                Err(msg) => {
                    file.fail(polish); file.error = Some(msg);
                    if job.resume { file.status = Some(TaskStatus::Paused); }
                    continue;
                }
            };
            if polish {
                file.polished = Some(String::new()); file.polished_word_count = Some(0);
                file.polish_stage = Some(PolishStage::Sending);
            } else if !job.resume {
                file.transcription = Some(String::new()); file.polished = Some(String::new());
                file.transcription_word_count = Some(0); file.polished_word_count = Some(0); file.progress = Some(0);
                file.flash = None; file.paths = None; file.polish_stage = Some(PolishStage::Idle);
                file.model = Some(params.model.clone());
            }
            file.stage = None; file.queued_operation = None;
            file.status = Some(if polish { TaskStatus::Polishing } else { TaskStatus::Processing });
            file.run_id = run.clone(); file.generation = 0;
            self.running.push(job.id.clone());
            app.events.slots.lock().unwrap().insert(job.id.clone(), Mail { run: run.clone(), polish, ..Default::default() });
            let name = file.name.clone().unwrap_or_default();
            let path = file.path.clone();
            let text = file.transcription.clone().unwrap_or_default();
            let app = app.clone();
            tokio::spawn(async move {
                let id = job.id;
                let work = async {
                    if let Some(system_prompt) = job.prompt {
                        commands::chat::start_chat(app.clone(), commands::StartChatRequest { file_id: id.clone(), file_name: name, system_prompt, user_text: text, audio_data_url: None, response_format: None, api_params: params }, run.clone()).await
                    } else if job.resume {
                        transcribe::resume_transcription(app.clone(), id.clone(), name, crate::state::TaskOperation::Transcription, run.clone(), params).await
                    } else {
                        transcribe::process_and_transcribe(app.clone(), id.clone(), path, crate::state::TaskOperation::Transcription, run.clone(), params).await
                    }
                };
                use futures::FutureExt;
                let ok = std::panic::AssertUnwindSafe(work).catch_unwind().await.is_ok_and(|result| result.is_ok());
                let _ = app.mail(&id, |mail| {
                    if mail.run != run { return false; }
                    mail.done = true;
                    if mail.terminal.is_none() {
                        mail.terminal = Some(if ok {
                            events::TerminalEvent::Cancelled
                        } else {
                            events::TerminalEvent::Failed(None)
                        });
                    }
                    true
                });
            });
        }
    }
    async fn drain(&mut self, app: &Arc<AppState>) -> bool {
        let mut dirty = false;
        for id in self.running.clone() {
            let index = self.find(&id).unwrap();
            let file = &mut self.files[index];
            let terminal = {
                let mut slots = app.events.slots.lock().unwrap();
                let Some(mail) = slots.get_mut(&id) else { continue };
                file.generation = mail.generation;
                if let Some(tokens) = mail.tokens.take() { file.tokens = Some(tokens); }
                if let Some(stage) = mail.stage.take() { file.stage = Some(stage); }
                if let Some(progress) = mail.progress.take() {
                    file.progress = Some(progress);
                    if file.current_status() == TaskStatus::Processing { file.status = Some(TaskStatus::Transcribing); dirty = true; }
                }
                if !mail.delta.is_empty() {
                    if mail.polish { file.polish_stage = Some(PolishStage::Streaming); }
                    let target = if mail.polish { &mut file.polished } else { &mut file.transcription };
                    if let Some(text) = target { text.push_str(&mail.delta); }
                    mail.delta.clear();
                }
                if !mail.done { continue; }
                slots.remove(&id).unwrap()
            };
            dirty = true;
            let export = !terminal.polish && matches!(&terminal.terminal, Some(events::TerminalEvent::Completed));
            file.finish(terminal);
            if export && file.source == TaskSource::Mcp {
                let detail = file.detail();
                let speakers = !detail.speakers.is_empty();
                match business::job_export(app.clone(), id.clone(), detail, vec!["txt".into(), "json".into(), "meta".into()], speakers).await {
                    Ok(paths) => file.paths = Some(paths),
                    Err(_) => file.error = Some("自动导出失败，转写结果已保留".into()),
                }
            }
            self.running.retain(|key| key != &id);
        }
        dirty
    }
    async fn cancel(&mut self, app: &Arc<AppState>, index: usize, polish: bool) -> Result<(), String> {
        let file = &mut self.files[index];
        let id = file.id.clone();
        let queued = self.pending.iter().position(|job| job.id == id);
        let queued_polish = queued.map(|position| self.pending[position].prompt.is_some()).unwrap_or(file.current_status() == TaskStatus::Polishing);
        if !file.is_active() || queued_polish != polish { return Err("当前任务无法取消".into()); }
        if queued.is_none_or(|position| self.pending[position].resume) {
            let run = file.run_id.clone();
            while self.running.contains(&id) && !app.registry.tasks.lock().await.get(&id).is_some_and(|entry| entry.run_id == run) {
                if app.events.slots.lock().unwrap().get(&id).is_none_or(|mail| mail.done) { return Err("任务已经结束".into()); }
                tokio::task::yield_now().await;
            }
            transcribe::cancel_task(app.clone(), id.clone(), file.name.clone().unwrap_or_default(), event_operation(polish), run, file.generation).await.map_err(|_| "取消失败，记录已保留")?;
        }
        if let Some(position) = queued { self.pending.remove(position); }
        self.running.retain(|key| key != &id);
        app.events.slots.lock().unwrap().remove(&id);
        file.queued_operation = None;
        file.status = Some(if polish { TaskStatus::Completed } else { TaskStatus::Cancelled });
        if polish { file.polish_stage = Some(PolishStage::Idle); }
        Ok(())
    }
    async fn schedule(&mut self, app: &Arc<AppState>, id: &str, resume: bool, language: Option<String>, language_hints: Option<Vec<String>>) -> Reply {
        let index = self.find(id)?;
        let (model, current_language, current_hints) = {
            let file = &self.files[index];
            (resume.then_some(file.model.clone().unwrap_or_default()),
             file.language.clone().unwrap_or_else(|| "auto".into()),
             file.language_hints.clone().unwrap_or_default())
        };
        let selected_language = if resume { current_language } else { language.unwrap_or(current_language) };
        let selected_hints = if resume { current_hints } else { language_hints.unwrap_or(current_hints) };
        parameters(app, false, model.as_deref(), &selected_language, &selected_hints).await?;
        if !resume {
            self.files[index].language = Some(selected_language);
            self.files[index].language_hints = (!selected_hints.is_empty()).then_some(selected_hints);
        }
        self.enqueue(index, resume, None)?;
        self.pump(app).await;
        Ok(Receipt::Task(self.files[index].summary()))
    }
    async fn command(&mut self, app: &Arc<AppState>, command: Command) -> Reply {
        match command {
            Command::Queue => Ok(Receipt::Queue(QueueSnapshot {
                concurrency: self.limit,
                running: self.running.iter().map(|id| self.files[self.find(id).unwrap()].summary()).collect(),
                queued: self.pending.iter().map(|job| self.files[self.find(&job.id).unwrap()].summary()).collect(),
            })),
            Command::Records(None) => Ok(Receipt::Records(self.files.iter().map(TaskRecord::summary).collect())),
            Command::Records(Some(id)) => { let index = self.find(&id)?; Ok(Receipt::Record(Box::new(self.files[index].detail()))) }
            Command::TaskStatus { id } => { let index = self.find(&id)?; Ok(Receipt::Task(self.files[index].summary())) }
            Command::PromptsList => Ok(Receipt::Prompts(records::prompts(app, PromptAction::List).await?)),
            Command::PromptSelect(id) => Ok(Receipt::Prompts(records::prompts(app, PromptAction::Select(id)).await?)),
            Command::PromptCreate { title, content } => Ok(Receipt::Prompts(records::prompts(app, PromptAction::Create { title, content }).await?)),
            Command::PromptUpdate { id, title, content } => Ok(Receipt::Prompts(records::prompts(app, PromptAction::Update { id, title, content }).await?)),
            Command::PromptSort(ids) => Ok(Receipt::Prompts(records::prompts(app, PromptAction::Sort(ids)).await?)),
            Command::SettingsReload => Ok(Receipt::SettingsReloaded),
            Command::Import(files) => {
                let items = files.into_iter().map(|item| AdmissionItem { id: None, path: item.path, output_dir: None, language_hints: None, size: item.size, duration: item.duration }).collect::<Vec<_>>();
                let mut rows = self.admit_items(&items, TaskSource::Manual)?;
                self.pump(app).await;
                for row in &mut rows { if row.duplicate != Some(true) { row.summary = self.files[self.find(&row.summary.id)?].summary(); } }
                Ok(Receipt::Admissions(rows))
            }
            Command::Submit(files) => {
                let mut checked: Vec<Vec<String>> = Vec::new();
                for item in &files {
                    let hints = item.language_hints.clone().unwrap_or_default();
                    if hints.is_empty() || checked.contains(&hints) { continue; }
                    parameters(app, false, None, "auto", &hints).await?;
                    checked.push(hints);
                }
                if checked.is_empty() { parameters(app, false, None, "auto", &[]).await?; }
                let items = files.into_iter().map(|item| AdmissionItem { id: Some(item.id), path: item.path, output_dir: Some(item.output_dir), language_hints: item.language_hints, size: item.size, duration: item.duration }).collect::<Vec<_>>();
                let mut rows = self.admit_items(&items, TaskSource::Mcp)?;
                self.pump(app).await;
                for row in &mut rows { if row.duplicate != Some(true) { row.summary = self.files[self.find(&row.summary.id)?].summary(); } }
                Ok(Receipt::Admissions(rows))
            }
            Command::TaskRetry { id, language, language_hints } => self.schedule(app, &id, false, language, language_hints).await,
            Command::TaskResume { id } => self.schedule(app, &id, true, None, None).await,
            Command::TaskPause { id } => {
                let index = self.find(&id)?;
                let file = &self.files[index];
                if file.current_status() != TaskStatus::Transcribing { return Err("当前任务状态不支持此操作".into()); }
                transcribe::pause_task(app.clone(), id, file.name.clone().unwrap_or_default(), file.run_id.clone(), file.generation).await.map_err(|_| "暂停失败")?;
                self.files[index].status = Some(TaskStatus::Pausing);
                self.pump(app).await;
                Ok(Receipt::Task(self.files[index].summary()))
            }
            Command::TaskCancel { id } => {
                let index = self.find(&id)?;
                if self.files[index].is_active() {
                    if let Err(error) = self.cancel(app, index, false).await {
                        // A terminal transition that raced with cancellation is an idempotent success.
                        if self.files[index].is_active() { return Err(error); }
                    }
                    self.pump(app).await;
                }
                Ok(Receipt::Task(self.files[index].summary()))
            }
            Command::CancelPolish { id } => {
                let index = self.find(&id)?; self.cancel(app, index, true).await?; self.pump(app).await;
                Ok(Receipt::Task(self.files[index].summary()))
            }
            Command::Remove { id } => {
                let index = self.find(&id)?;
                if self.files[index].is_active() {
                    let polish = self.files[index].current_status() == TaskStatus::Polishing || self.files[index].queued_operation == Some(TaskOperation::Polish);
                    self.cancel(app, index, polish).await?;
                }
                self.files.remove(index);
                Ok(Receipt::Removed)
            }
            Command::Polish { id, prompt_id } => {
                let index = self.find(&id)?;
                if self.files[index].is_active() || self.files[index].transcription.as_deref().unwrap_or_default().is_empty() {
                    return Err("暂无可规整的转写结果".into());
                }
                parameters(app, true, None, "auto", &[]).await?;
                let document = app.prompts.load().await?;
                let content = polish_prompt_content(&document, prompt_id)?;
                self.enqueue(index, false, Some(content))?;
                self.pump(app).await;
                Ok(Receipt::Task(self.files[index].summary()))
            }
        }
    }
}

fn required_text(value: Option<&str>) -> Result<&str, String> {
    value.filter(|text| !text.trim().is_empty()).ok_or_else(|| "参数无效".into())
}
fn path_key(path: &str) -> String { path.replace('\\', "/").to_lowercase() }
fn polish_prompt_content(document: &commands::prompts::PromptDocument, prompt_id: Option<String>) -> Result<String, String> {
    let prompt_id = prompt_id.unwrap_or_else(|| document.selected_prompt_id.clone());
    document.prompts.iter().find(|prompt| prompt.id == prompt_id)
        .map(|prompt| prompt.content.clone()).ok_or_else(|| "提示词不存在".into())
}

// 百炼转写/规整的官方地址与密钥由业务设置托管，不随任务参数传递。
// start_chat 以空 base_url + 空 api_key 识别内置百炼规整路由，密钥由 chat 层重新加载；
// 这里只确认已配置密钥，避免把密钥放进 ApiParams 导致路由被误判为自定义服务商。
pub(crate) fn qwen_task_params(
    polish: bool,
    configured_key: &crate::config_store::SecretString,
    hints: &[String],
) -> Result<ApiParams, String> {
    if configured_key.expose().trim().is_empty() {
        return Err("请先配置百炼 API Key".into());
    }
    Ok(ApiParams {
        base_url: String::new(),
        api_key: crate::config_store::SecretString::default(),
        model: if polish { provider::BAILIAN_QWEN } else { FLASH }.into(),
        language: Some("auto".into()),
        language_hints: hints.to_vec(),
    })
}

async fn parameters(app: &Arc<AppState>, polish: bool, resume: Option<&str>, language: &str, language_hints: &[String]) -> Result<ApiParams, String> {
    let runtime = app.config.runtime_settings();
    parameters_from_runtime(&runtime, polish, resume, language, language_hints)
}

fn parameters_from_runtime(
    runtime: &crate::config_store::RuntimeSettings,
    polish: bool,
    resume: Option<&str>,
    language: &str,
    language_hints: &[String],
) -> Result<ApiParams, String> {
    let cfg = &runtime.config;
    let business = &runtime.business;
    let credentials = &runtime.credentials;
    let provider_id = if polish { &cfg.polish_provider } else { &cfg.asr_provider };
    let qwen = if polish { provider_id == provider::BAILIAN } else { resume.map_or(business.provider == "qwen", |model| model == FLASH) };
    if qwen {
        let hints = if polish { &[][..] } else { language_hints };
        if !polish {
            let mut options = business.qwen.clone();
            options.language_hints = hints.to_vec();
            options.validate()?;
        }
        let api_key = credentials.qwen_key().cloned().unwrap_or_default();
        return qwen_task_params(polish, &api_key, hints);
    }
    if !polish && !language_hints.is_empty() { return Err("当前转写模型不支持语种提示".into()); }
    let (provider_name, base_url, api_key) = if let Some(provider) = cfg.custom_providers.iter().find(|provider| polish && provider_id.strip_prefix("custom_") == Some(provider.id.as_str())) {
        (provider.name.clone(), provider.base_url.clone(), credentials.custom_provider_key(&provider.id).cloned().unwrap_or_default())
    } else {
        let provider = provider::get_providers().into_iter().find(|provider| &provider.id == provider_id).ok_or("请选择服务商")?;
        (provider.name, provider.base_url, credentials.provider_key(provider_id).cloned().unwrap_or_default())
    };
    if api_key.expose().trim().is_empty() {
        let model = if polish { &cfg.polish_model } else { &cfg.transcription_model };
        return Err(format!("请先配置 {provider_name} 的 API Key（当前模型：{model}）"));
    }
    Ok(ApiParams {
        base_url, api_key,
        model: if polish { cfg.polish_model.clone() } else { cfg.transcription_model.clone() },
        language: Some(if polish || language.trim().is_empty() { "auto" } else { language }.to_owned()),
        language_hints: Vec::new(),
    })
}
const FLASH: &str = "qwen-audio-3.1-asr-flash";

fn needs_duration_backfill(file: &TaskRecord) -> bool {
    file.flash.is_none() && file.duration.unwrap_or(0.0) <= 0.0 && !file.path.is_empty()
}

pub(crate) fn start(app: Arc<AppState>, mut rx: mpsc::Receiver<Request>, limit: usize) -> Result<(), String> {
    let mut files = business::history_get(app.clone())?;
    let mut changed = false;
    for file in &mut files { changed |= file.recover()?; }
    let mut queue = Queue { files, pending: Default::default(), running: vec![], limit };
    if changed { persist(&app, &queue)?; }
    let missing: Vec<(String, String)> = queue.files.iter()
        .filter(|file| needs_duration_backfill(file))
        .map(|file| (file.id.clone(), file.path.clone()))
        .collect();
    let (meta_tx, mut meta_rx) = mpsc::unbounded_channel::<Vec<(String, u64, f64)>>();
    let mut backfill_pending = !missing.is_empty();
    if backfill_pending {
        let probe_app = app.clone();
        tokio::spawn(async move {
            let mut updates = Vec::new();
            for (id, path) in missing {
                let size = tokio::fs::metadata(&path).await.map(|meta| meta.len()).unwrap_or(0);
                let duration = crate::commands::fs::get_audio_duration(probe_app.clone(), path).await.unwrap_or(0.0);
                if duration > 0.0 || size > 0 { updates.push((id, size, duration)); }
            }
            if !updates.is_empty() { let _ = meta_tx.send(updates); }
        });
    }
    tokio::spawn(async move {
        loop {
            let mut response = None;
            let dirty = tokio::select! {
                _ = app.events.wake.notified() => queue.drain(&app).await,
                _ = app.changed.notified() => { if let Ok(settings) = business::load(&app) { queue.limit = settings.active_asr_concurrency(); } true },
                updates = meta_rx.recv(), if backfill_pending => {
                    backfill_pending = false;
                    let mut dirty = false;
                    if let Some(updates) = updates {
                        for (id, size, duration) in updates {
                            if let Some(file) = queue.files.iter_mut().find(|file| file.id == id) {
                                if file.duration.unwrap_or(0.0) <= 0.0 && duration > 0.0 { file.duration = Some(duration); dirty = true; }
                                if file.size.unwrap_or(0) == 0 && size > 0 { file.size = Some(size); dirty = true; }
                            }
                        }
                    }
                    dirty
                }
                request = rx.recv() => {
                    let Some(request) = request else { break };
                    let Request { command, reply } = request;
                    let dirty_after = !matches!(&command, Command::Queue | Command::Records(_) | Command::TaskStatus { .. } | Command::PromptsList | Command::PromptSelect(_) | Command::PromptCreate { .. } | Command::PromptUpdate { .. } | Command::PromptSort(_));
                    let result = queue.command(&app, command).await;
                    let dirty = result.is_ok() && dirty_after;
                    response = Some((reply, result));
                    dirty
                }
            };
            if dirty {
                queue.pump(&app).await;
                if let Err(error) = persist(&app, &queue) { (app.desktop.notice)(error); }
            }
            // Read snapshots do not advance persistence; stream events still repaint the UI.
            if dirty || response.is_none() { (app.desktop.repaint)(); }
            if let Some((reply, result)) = response { let _ = reply.send(result); }
        }
    });
    Ok(())
}
fn persist(app: &Arc<AppState>, queue: &Queue) -> Result<(), String> { business::history_save(app.clone(), queue.files.clone()) }
