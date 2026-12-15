//! Qwen Audio Flash 只使用独立凭据；暂停时保留整个会话，不重新读取服务商。
mod response;
#[cfg(test)]
mod tests;

use crate::api::{self, ApiError, Emitter};
use crate::{cancel::CancelToken, endpoint, rate_limiter::RateLimiter};
use response::{Chunk, Transcript, Usage};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::BTreeMap, time::Duration};

pub const LANGUAGES: &[&str] = &[
    "zh", "en", "ja", "ko", "vi", "th", "id", "ms", "tl", "hi", "ar", "fr", "de", "es", "pt", "ru",
    "it", "nl", "sv", "da", "fi", "no", "el", "pl", "cs", "hu", "ro", "bg", "hr", "sk", "tr", "fa",
    "mr", "ml", "ne", "ky", "az", "ka", "hy", "sl", "sq", "et", "lv", "lt", "ca", "eu", "gl", "or",
    "dv", "as", "kmr", "tig", "fy", "ba", "be", "tt", "ia", "mhr", "tok",
];
const MODEL: &str = "qwen-audio-3.1-asr-flash";
const ORIGIN: &str = "https://maas.qianwenaiapi.com";
pub const BASE_URL: &str = "https://maas.qianwenaiapi.com/api/v1";
const COMPATIBLE_BASE_URL: &str = "https://maas.qianwenaiapi.com/compatible-mode/v1";
const PATH: &str = "/api/v1/services/aigc/multimodal-generation/generation";
pub(crate) const MAX_SECONDS: u32 = 300;
pub(crate) const OVERLAP: u32 = 1;
// 16 kHz 单声道 PCM16 的 5 分钟数据加头部余量，严于文件上限；并非网关限制。
pub(crate) const MAX_WAV: usize = MAX_SECONDS as usize * 32000 + 4096;
pub(crate) const MAX_ENCODED: usize = MAX_WAV.div_ceil(3) * 4;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Context {
    pub user: String,
    pub assistant: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "snake_case")]
pub struct Options {
    // 旧版 Rust 设置文件可能含这两个字段；保留用于反序列化和忽略，不再参与地址解析。
    #[serde(skip_serializing)]
    #[doc(hidden)]
    pub region: String,
    #[serde(skip_serializing)]
    #[doc(hidden)]
    pub workspace_id: String,
    pub base_url: String,
    pub speaker_diarization_enabled: bool,
    pub keep_dialect: bool,
    pub language_hints: Vec<String>,
    pub vocabulary: BTreeMap<String, u8>,
    pub vocabulary_id: String,
    pub context: Vec<Context>,
    pub sse: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            region: String::new(), workspace_id: String::new(), base_url: String::new(),
            speaker_diarization_enabled: false, keep_dialect: false, language_hints: vec![],
            vocabulary: BTreeMap::new(), vocabulary_id: String::new(), context: vec![], sse: true,
        }
    }
}

fn is_legacy_official_base_url(value: &str) -> bool {
    let raw = value.trim().trim_end_matches('/');
    let Some(rest) = raw.strip_prefix("https://") else { return false };
    let split = rest.find('/').unwrap_or(rest.len());
    let (host, path) = rest.split_at(split);
    let Some((workspace, region_host)) = host.split_once('.') else { return false };
    if workspace.is_empty() || workspace.contains('.') { return false; }
    if !matches!(region_host, "cn-beijing.maas.aliyuncs.com" | "ap-southeast-1.maas.aliyuncs.com") { return false; }
    matches!(path, "" | "/api/v1" | PATH)
}

impl Options {
    /// 旧版设置里的地域/工作空间不再进入地址；旧官方地址归一为空，改用当前官方 Base URL。
    pub(crate) fn normalize_legacy(&mut self) {
        self.region.clear();
        self.workspace_id.clear();
        if is_legacy_official_base_url(&self.base_url) {
            self.base_url.clear();
        }
    }

    fn validate_base_url(&self) -> Result<(), String> {
        let err = "Flash 地址须为官方 HTTPS 地址 https://maas.qianwenaiapi.com/api/v1";
        let raw = self.base_url.trim().trim_end_matches('/');
        if raw.is_empty() {
            return Ok(());
        }
        let rest = raw.strip_prefix(ORIGIN).ok_or(err)?;
        if rest.is_empty() || rest == "/api/v1" || rest == PATH {
            Ok(())
        } else {
            Err(err.into())
        }
    }

    pub(crate) fn endpoint(&self) -> Result<String, String> {
        self.validate_base_url()?;
        Ok(format!("{ORIGIN}{PATH}"))
    }

    pub(crate) fn chat_base_url(&self) -> Result<String, String> {
        self.validate_base_url()?;
        Ok(COMPATIBLE_BASE_URL.into())
    }

    pub fn validate(&self) -> Result<(), String> {
        self.validate_base_url()?;
        if self.speaker_diarization_enabled && (self.keep_dialect || !self.language_hints.is_empty()) {
            return Err("分离说话人时不能设置保留方言或语种提示".into());
        }
        if self.language_hints.len() > 4 || self.language_hints.iter().enumerate().any(|(i, code)| {
            !LANGUAGES.contains(&code.as_str()) || self.language_hints[..i].contains(code)
        }) { return Err("请选择最多 4 个不同的 Flash 支持语种".into()); }
        if self.vocabulary.len() > 2000 || self.vocabulary.values().filter(|&&n|n == 50).count() > 50 {
            return Err("热词最多 2000 个，其中超级热词最多 50 个".into());
        }
        for (word, &weight) in &self.vocabulary {
            if !matches!(weight, 1..=5 | 50) { return Err("热词权重只能是 1–5 或 50".into()); }
            if word.trim().is_empty() || word.chars().any(char::is_control)
                || if word.is_ascii() { word.split_whitespace().count() > 7 } else { word.chars().count() > 15 } {
                return Err("热词不能为空或含控制符；纯 ASCII 最多 7 段，其他最多 15 个字符（含空格）".into());
            }
        }
        if self.vocabulary_id.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return Err("热词表 ID 不能含空白或控制符".into());
        }
        if self.context.len() > 5 || self.context.iter().any(|round| {
            round.user.trim().is_empty() || (!round.assistant.is_empty() && round.assistant.trim().is_empty())
                || round.user.chars().count() + round.assistant.chars().count() > 400
        }) { return Err("上下文最多 5 轮，每轮须有用户内容且合计不超过 400 个字符".into()); }
        Ok(())
    }

    fn parameters(&self) -> Value {
        let mut p = json!({"format":"wav", "sample_rate":"16000", "speaker_diarization_enabled":self.speaker_diarization_enabled});
        if !self.speaker_diarization_enabled {
            p["keep_dialect"] = json!(self.keep_dialect);
            if !self.language_hints.is_empty() { p["language_hints"] = json!(self.language_hints); }
        }
        if !self.vocabulary.is_empty() { p["vocabulary"] = json!(self.vocabulary); }
        if !self.vocabulary_id.is_empty() { p["vocabulary_id"] = json!(self.vocabulary_id); }
        p
    }

    fn request(&self, data: &str) -> Value {
        let mut messages = Vec::new();
        for round in &self.context {
            messages.push(json!({"role":"user","content":[{"type":"input_text","text":round.user}]}));
            if !round.assistant.is_empty() {
                messages.push(json!({"role":"assistant","content":[{"type":"text","text":round.assistant}]}));
            }
        }
        let mut body = json!({"model":MODEL,"input":{"messages":[]},"parameters": self.parameters()});
        messages.push(json!({"role":"user","content":[{"type":"input_audio","input_audio":{"data":data}}]}));
        body["input"]["messages"] = Value::Array(messages);
        body
    }
}

#[derive(Serialize)]
pub(crate) struct FlashResult {
    model: &'static str,
    parameters: Value,
    duration_ms: u64,
    usage: Usage,
    pub text: String,
    chunks: Vec<Chunk>,
}

pub(crate) struct Session {
    options: Options,
    url: String,
    key: crate::config_store::SecretString,
    pub result: FlashResult,
}

impl Session {
    pub fn new(options: Options, key: crate::config_store::SecretString) -> Result<Self,String> {
        options.validate()?;
        let url = options.endpoint()?;
        if key.expose().is_empty() || !key.expose().bytes().all(|c| c.is_ascii_graphic()) { return Err("请配置有效的 Flash API Key".into()); }
        let result = FlashResult { model: MODEL, parameters:options.parameters(), duration_ms:0, usage:Usage::default(), text:String::new(), chunks:vec![] };
        Ok(Self { options, url, key, result })
    }

    pub async fn transcribe(&mut self, slice: &crate::audio::Slice, emitter:&impl Emitter, cancel:&CancelToken, limiter:&RateLimiter) -> Result<(),ApiError> {
        if slice.index as usize != self.result.chunks.len()+1 || slice.start_ms != self.result.duration_ms.saturating_sub(u64::from(OVERLAP)*1000)
            || slice.end_ms <= self.result.duration_ms || slice.end_ms - slice.start_ms > u64::from(MAX_SECONDS)*1000 {
            return Err(ApiError::Config("Flash 切片时间或顺序异常，请重新转写".into()));
        }
        let body = self.options.request(&slice.data_url);
        let transcript = retry(cancel, limiter, || self.send(&body)).await?;
        if cancel.is_cancelled() { return Err(ApiError::Cancelled); }
        let new_text = self.result.append(slice, transcript);
        if !new_text.is_empty() {
            emitter.emit("transcription-chunk", new_text).map_err(|_|ApiError::Config("无法发送 Flash 转写结果".into()))?;
        }
        Ok(())
    }

    async fn send(&self, body:&Value) -> Result<Transcript,ApiError> {
        let raw = self.url.clone();
        let ep = tokio::task::spawn_blocking(move || endpoint::validate_endpoint(&raw, endpoint::EndpointPolicy::DEFAULT)).await
            .map_err(|_|ApiError::Http("Flash 域名解析失败".into()))?
            .map_err(|_|ApiError::Http("Flash 地址不可用，请检查网络和 API 配置".into()))?;
        let mut request = api::http_client().post(ep.url().clone()).bearer_auth(self.key.expose()).json(body);
        if self.options.sse { request = request.header("X-DashScope-SSE", "enable"); }
        let response = request.send().await.map_err(|_|ApiError::Http("Flash 连接失败，请检查网络".into()))?;
        response::read(response, self.options.speaker_diarization_enabled).await
    }
}

// 命令层持有原有并发许可。每次尝试单独记 RPM；响应在整片校验通过前不写入任务。
async fn retry<F, Fut>(cancel:&CancelToken, limiter:&RateLimiter, mut send:F) -> Result<Transcript,ApiError>
where F: FnMut()->Fut, Fut: std::future::Future<Output=Result<Transcript,ApiError>> {
    let run = async {
        let mut attempt = 0;
        loop {
            limiter.wait_rpm_slot(cancel).await.map_err(|_|ApiError::Cancelled)?;
            let result = tokio::time::timeout(Duration::from_secs(360),send()).await.unwrap_or(Err(ApiError::Timeout));
            match result {
                Err(e) if e.is_retryable() && attempt < 2 => {
                    let seconds = e.retry_after_secs().filter(|s| *s>0).unwrap_or(2 << attempt).min(60);
                    tokio::time::sleep(Duration::from_secs(seconds)).await;
                    attempt += 1;
                }
                other => return other,
            }
        }
    };
    tokio::select! { biased; _ = cancel.cancelled() => Err(ApiError::Cancelled), r = run => r }
}
