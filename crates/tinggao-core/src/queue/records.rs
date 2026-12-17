use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[cfg(test)]
use serde_json::json;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TaskStatus {
    #[default]
    Waiting,
    Queued,
    Processing,
    Transcribing,
    Pausing,
    Paused,
    Polishing,
    Cancelling,
    Completed,
    Failed,
    Cancelled,
}
impl TaskStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Waiting => "waiting", Self::Queued => "queued", Self::Processing => "processing",
            Self::Transcribing => "transcribing", Self::Pausing => "pausing", Self::Paused => "paused",
            Self::Polishing => "polishing", Self::Cancelling => "cancelling", Self::Completed => "completed",
            Self::Failed => "failed", Self::Cancelled => "cancelled",
        }
    }
    pub fn is_active(self) -> bool {
        matches!(self, Self::Queued | Self::Processing | Self::Transcribing | Self::Pausing | Self::Paused | Self::Polishing | Self::Cancelling)
    }
    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Failed | Self::Cancelled | Self::Paused)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TaskOperation { Transcription, Polish }

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TaskSource { #[default] Manual, Mcp }

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PolishStage { #[default] Idle, Sending, Streaming, Completed, Failed }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TaskStage {
    #[serde(rename = "转码中")]
    Transcoding,
    #[serde(rename = "分片中")]
    Slicing,
}

/// Unknown top-level legacy history fields are explicitly ignored and omitted on the next save.
/// The status/source/operation enums below remain closed and reject unknown variants.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TaskRecord {
    pub id: String,
    pub source: TaskSource,
    pub name: Option<String>,
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<TaskStatus>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub progress: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language_hints: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transcription: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transcription_word_count: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub polished: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub polished_word_count: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub polish_stage: Option<PolishStage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub flash: Option<FlashSnapshot>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paths: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_dir: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip, default)]
    pub stage: Option<TaskStage>,
    #[serde(skip, default)]
    pub run_id: String,
    #[serde(skip, default)]
    pub generation: u64,
    #[serde(skip, default)]
    pub tokens: Option<String>,
    #[serde(skip, default)]
    pub queued_operation: Option<TaskOperation>,
}
impl Default for TaskRecord {
    fn default() -> Self {
        Self {
            id: String::new(), source: TaskSource::Manual, name: None, path: String::new(), size: None,
            duration: None, status: None, progress: None, language: None, language_hints: None, transcription: None,
            transcription_word_count: None, polished: None, polished_word_count: None, polish_stage: None,
            flash: None, model: None, paths: None, output_dir: None, error: None, stage: None,
            run_id: String::new(), generation: 0, tokens: None, queued_operation: None,
        }
    }
}
impl TaskRecord {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn admitted(id: String, source: TaskSource, name: String, path: String, size: u64, duration: f64, output_dir: Option<String>, language_hints: Option<Vec<String>>) -> Self {
        let language_hints = language_hints.filter(|hints| !hints.is_empty());
        Self {
            id, source, name: Some(name), path, size: Some(size), duration: Some(duration),
            status: Some(TaskStatus::Waiting), progress: Some(0), language: Some("auto".into()), language_hints,
            transcription: Some(String::new()), transcription_word_count: Some(0), polished: Some(String::new()),
            polished_word_count: Some(0), polish_stage: Some(PolishStage::Idle), flash: None, model: None,
            paths: None, output_dir, error: None, stage: None, run_id: String::new(), generation: 0,
            tokens: None, queued_operation: None,
        }
    }
    pub fn current_status(&self) -> TaskStatus { self.status.unwrap_or(TaskStatus::Waiting) }
    pub fn is_active(&self) -> bool { self.current_status().is_active() }
    pub fn summary(&self) -> TaskSummary {
        let model = self.flash.as_ref().map(|flash| flash.model.as_str()).filter(|s| !s.is_empty())
            .or(self.model.as_deref()).unwrap_or_default().to_owned();
        let duration_ms = self.flash.as_ref().map(|flash| flash.duration_ms)
            .unwrap_or_else(|| (self.duration.unwrap_or(0.0) * 1000.0).round() as u64);
        TaskSummary {
            id: self.id.clone(), name: self.name.clone(), filename: self.name.clone(), source: self.source,
            status: self.status, progress: self.progress, polish_stage: self.polish_stage,
            error: self.error.clone(), model, duration_ms, paths: self.paths.clone().unwrap_or_default(),
        }
    }
    pub fn detail(&self) -> TaskDetail {
        let mut parameters = self.flash.as_ref().map(|flash| flash.parameters.clone()).unwrap_or_default();
        if self.flash.is_none() {
            parameters.language = Some(self.language.clone().unwrap_or_else(|| "auto".into()));
            parameters.language_hints = self.language_hints.clone().filter(|hints| !hints.is_empty());
        }
        let usage = self.flash.as_ref().map(|flash| flash.usage.clone()).unwrap_or_default();
        let chunks = self.flash.as_ref().map(|flash| flash.chunks.clone()).unwrap_or_default();
        let mut speakers = Vec::new();
        for chunk in &chunks {
            let mut ids = HashSet::new();
            for sentence in &chunk.sentences {
                for speaker_id in sentence.speaker_id.into_iter().chain(sentence.words.iter().filter_map(|word| word.speaker_id)) {
                    if ids.insert(speaker_id) { speakers.push(SpeakerRef { index: Some(u64::from(chunk.index)), speaker_id }); }
                }
            }
        }
        TaskDetail {
            summary: self.summary(), text: self.transcription.clone(), polished_text: self.polished.clone(),
            parameters, usage, chunks, speakers, output_dir: self.output_dir.clone(),
            queued_operation: (self.current_status() == TaskStatus::Queued).then_some(self.queued_operation).flatten(),
        }
    }
    pub fn recover(&mut self) -> Result<bool, String> {
        if self.id.trim().is_empty() || self.path.trim().is_empty() { return Err("参数无效".into()); }
        if self.is_active() {
            if self.current_status() == TaskStatus::Polishing { self.polish_stage = Some(PolishStage::Failed); }
            self.status = Some(TaskStatus::Failed);
            self.error = Some("任务因应用退出而中断，请重试".into());
            return Ok(true);
        }
        Ok(false)
    }
    pub fn fail(&mut self, polish: bool) {
        self.status = Some(if polish { TaskStatus::Completed } else { TaskStatus::Failed });
        if polish { self.polish_stage = Some(PolishStage::Failed); }
        self.error = Some(if polish { "规整失败" } else { "转写失败" }.into());
    }
    pub(super) fn finish(&mut self, mail: super::events::Mail) {
        use super::events::TerminalEvent;
        self.stage = None;
        match mail.terminal {
            Some(TerminalEvent::Completed) => {
                self.status = Some(TaskStatus::Completed);
                self.progress = Some(100);
                if mail.polish { self.polish_stage = Some(PolishStage::Completed); }
                else if let Some(flash) = mail.flash {
                    self.transcription = Some(flash.text.clone());
                    self.model = Some(flash.model.clone());
                    self.duration = Some(flash.duration_ms as f64 / 1000.0);
                    self.flash = Some(flash);
                } else if let Some(text) = mail.text { self.transcription = Some(text); }
            }
            Some(TerminalEvent::Paused(checkpoint)) if checkpoint.is_valid() => {
                self.status = Some(TaskStatus::Paused);
                self.progress = Some(
                    100 * u64::from(checkpoint.last_completed)
                        / u64::from(checkpoint.total_slices).max(1),
                );
            }
            Some(TerminalEvent::Paused(_)) => self.fail(false),
            Some(TerminalEvent::Failed(Some(crate::state::TaskFailurePayload::Transcription(error)))) => {
                self.fail(false);
                let detail = crate::api::sanitize_error_text(&error.error, 500, None);
                if detail.is_empty() {
                    let fallback = if error.checkpoint_valid {
                        "断点有效"
                    } else if error.retryable {
                        "临时故障"
                    } else {
                        "请重新转写"
                    };
                    self.error = Some(format!("转写失败（{fallback}）"));
                } else {
                    self.error = Some(detail);
                }
            }
            Some(TerminalEvent::Failed(Some(crate::state::TaskFailurePayload::Polish(error)))) => {
                self.fail(true);
                let detail = crate::api::sanitize_error_text(&error.error, 500, None);
                if detail.is_empty() {
                    self.error = Some(if error.retryable {
                        "规整失败（可重试）"
                    } else {
                        "规整失败"
                    }.into());
                } else {
                    self.error = Some(detail);
                }
            }
            Some(TerminalEvent::Failed(None)) | None => self.fail(mail.polish),
            Some(TerminalEvent::Cancelled) => {
                if mail.polish { self.status = Some(TaskStatus::Completed); self.polish_stage = Some(PolishStage::Idle); }
                else { self.status = Some(TaskStatus::Cancelled); }
            }
        }
        self.transcription_word_count = Some(count(self.transcription.as_deref().unwrap_or_default()) as u64);
        self.polished_word_count = Some(count(self.polished.as_deref().unwrap_or_default()) as u64);
    }
}

/// Flash extension members unknown to this version are ignored when reading history and omitted on save.
/// This is the explicit compatibility policy for provider-owned payload evolution.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "snake_case")]
pub struct FlashSnapshot {
    pub model: String,
    pub parameters: FlashParameters,
    pub duration_ms: u64,
    pub usage: FlashUsage,
    pub text: String,
    pub chunks: Vec<FlashChunk>,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "snake_case")]
pub struct FlashParameters {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sample_rate: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speaker_diarization_enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keep_dialect: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language_hints: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vocabulary: Option<std::collections::BTreeMap<String, u8>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vocabulary_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "snake_case")]
pub struct FlashUsage {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_tokens: Option<u64>,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "snake_case")]
pub struct FlashChunk { pub index: u32, pub start_ms: u64, pub end_ms: u64, pub sentences: Vec<FlashSentence> }
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "snake_case")]
pub struct FlashSentence {
    pub sentence_id: u64,
    pub speaker_id: Option<u64>,
    pub text: String,
    pub begin_time: u64,
    pub end_time: Option<u64>,
    pub sentence_end: bool,
    pub words: Vec<FlashWord>,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "snake_case")]
pub struct FlashWord {
    pub text: String,
    pub punctuation: String,
    pub begin_time: Option<u64>,
    pub end_time: Option<u64>,
    pub fixed: Option<bool>,
    pub speaker_id: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskSummary {
    pub id: String,
    pub name: Option<String>,
    pub filename: Option<String>,
    pub source: TaskSource,
    pub status: Option<TaskStatus>,
    pub progress: Option<u64>,
    pub polish_stage: Option<PolishStage>,
    pub error: Option<String>,
    pub model: String,
    #[serde(rename = "duration_ms")]
    pub duration_ms: u64,
    pub paths: Vec<String>,
}
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskDetail {
    #[serde(flatten)]
    pub summary: TaskSummary,
    pub text: Option<String>,
    #[serde(rename = "polished_text")]
    pub polished_text: Option<String>,
    pub parameters: FlashParameters,
    pub usage: FlashUsage,
    pub chunks: Vec<FlashChunk>,
    pub speakers: Vec<SpeakerRef>,
    #[serde(rename = "outputDir")]
    pub output_dir: Option<String>,
    #[serde(rename = "queuedOperation", skip_serializing_if = "Option::is_none")]
    pub queued_operation: Option<TaskOperation>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpeakerRef { pub index: Option<u64>, pub speaker_id: u64 }
#[derive(Clone, Debug, Serialize)]
pub struct AdmissionReceipt {
    #[serde(flatten)]
    pub summary: TaskSummary,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duplicate: Option<bool>,
}
#[derive(Clone, Debug, Serialize)]
pub struct QueueSnapshot { pub concurrency: usize, pub running: Vec<TaskSummary>, pub queued: Vec<TaskSummary> }

fn count(text: &str) -> usize {
    let han = |c: char| ('一'..='鿿').contains(&c);
    text.chars().filter(|c| han(*c)).count() + text.split(|c: char| han(c) || c.is_whitespace()).filter(|s| !s.is_empty()).count()
}

pub(super) enum PromptAction {
    List,
    Select(String),
    Create { title: String, content: String },
    Update { id: String, title: Option<String>, content: String },
    Sort(Vec<String>),
}
pub(super) async fn prompts(app: &std::sync::Arc<crate::AppState>, action: PromptAction) -> Result<crate::commands::prompts::PromptDocument, String> {
    use crate::commands::prompts::*;
    match action {
        PromptAction::List => load_prompts(app.clone()).await,
        PromptAction::Select(id) => select_prompt(app.clone(), id).await,
        PromptAction::Create { title, content } => create_prompt(app.clone(), title, content).await,
        PromptAction::Update { id, title, content } => update_prompt(app.clone(), id, title, content).await,
        PromptAction::Sort(ids) => reorder_prompts(app.clone(), ids).await,
    }
}


#[cfg(test)]
mod typed_tests {
    use super::*;

    #[test]
    fn summary_and_detail_keep_typed_state_and_compatibility_fields() {
        let file = json!({"id":"job-1","name":"audio.wav","source":"mcp","status":"queued",
            "progress":0,"polishStage":"sending","duration":1.234,"transcription":"原文",
            "polished":"规整文本","outputDir":"C:/out","queuedOperation":"polish",
            "flash":{"model":"flash-model","duration_ms":1234,"parameters":{"speaker_diarization_enabled":true},
                "usage":{"total_tokens":2},"chunks":[{"index":2,"sentences":[{"speaker_id":4,"words":[{"speaker_id":5}]}]}]}});
        let mut record: TaskRecord = serde_json::from_value(file).unwrap();
        assert!(record.queued_operation.is_none());
        record.queued_operation = Some(TaskOperation::Polish);
        let summary = record.summary();
        assert_eq!(summary.status, Some(TaskStatus::Queued));
        assert_eq!(summary.duration_ms, 1234);
        assert_eq!(summary.polish_stage, Some(PolishStage::Sending));
        let summary_value = serde_json::to_value(&summary).unwrap();
        assert_eq!(summary_value["status"], "queued");
        assert!(summary_value.get("text").is_none());
        assert!(summary_value.get("polished_text").is_none());
        assert!(summary_value.get("chunks").is_none());
        let value = serde_json::to_value(record.detail()).unwrap();
        assert_eq!(value["queuedOperation"], "polish");
        assert_eq!(value["polished_text"], "规整文本");
        assert_eq!(value["speakers"], json!([{"index":2,"speaker_id":4},{"index":2,"speaker_id":5}]));
    }

    #[test]
    fn admitted_duration_is_visible_before_flash_completion() {
        let record = TaskRecord::admitted(
            "id".into(), TaskSource::Mcp, "a.m4a".into(), "C:/a.m4a".into(), 1234, 65.432,
            Some("C:/out".into()), None,
        );
        assert_eq!(record.size, Some(1234));
        let summary = record.summary();
        assert_eq!(summary.duration_ms, 65_432);
    }

    #[test]
    fn status_enum_tracks_activity_and_terminal_wait_states() {
        assert!(TaskStatus::Paused.is_active());
        assert!(TaskStatus::Paused.is_terminal());
        assert!(!TaskStatus::Waiting.is_active());
        assert!(!TaskStatus::Processing.is_terminal());
    }

    #[test]
    fn history_ignores_unknown_legacy_fields_and_rejects_unknown_status() {
        assert!(serde_json::from_str::<TaskRecord>(r#"{"id":"a","path":"a.wav","status":"future"}"#).is_err());
        let record = serde_json::from_str::<TaskRecord>(r#"{"id":"a","path":"a.wav","unexpected":true}"#).unwrap();
        assert_eq!(record.id, "a");
    }

    #[test]
    fn per_task_language_hints_roundtrip_and_prepare_detail() {
        let file = TaskRecord::admitted(
            "a".into(), TaskSource::Manual, "a.wav".into(), "C:/a.wav".into(), 0, 0.0, None,
            Some(vec!["zh".into(), "en".into()]),
        );
        assert_eq!(file.detail().parameters.language_hints, Some(vec!["zh".into(), "en".into()]));
        let json = serde_json::to_value(&file).unwrap();
        assert_eq!(json["languageHints"], json!(["zh", "en"]));
        let round: TaskRecord = serde_json::from_value(json).unwrap();
        assert_eq!(round.language_hints, Some(vec!["zh".into(), "en".into()]));
    }

    #[test]
    fn polish_failure_keeps_transcription_and_detail_identity() {
        let mut file = TaskRecord::admitted(
            "mcp-1".into(), TaskSource::Mcp, "a.m4a".into(), "C:/a.m4a".into(), 10, 1.5,
            Some("C:/out".into()), None,
        );
        file.transcription = Some("完整转写原文".into());
        file.transcription_word_count = Some(6);
        file.polish_stage = Some(PolishStage::Sending);
        file.fail(true);
        let detail = file.detail();
        assert_eq!(detail.summary.id, "mcp-1");
        assert_eq!(detail.summary.status, Some(TaskStatus::Completed));
        assert_eq!(detail.summary.polish_stage, Some(PolishStage::Failed));
        assert_eq!(detail.text.as_deref(), Some("完整转写原文"));
        assert!(detail.polished_text.as_deref().unwrap_or_default().is_empty());
        assert_eq!(file.summary().id, detail.summary.id);
    }
}
