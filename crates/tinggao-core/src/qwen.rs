//! Qwen Audio Flash 只使用独立凭据；暂停时保留整个会话，不重新读取服务商。
mod response;
#[cfg(test)]
mod tests;

use crate::api::{self, ApiError, Emitter};
use crate::{cancel::CancelToken, endpoint, rate_limiter::RateLimiter};
use response::{Chunk, Transcript, Usage};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::BTreeMap, sync::atomic::AtomicBool, time::Duration};

pub const LANGUAGES: &[&str] = &[
    "zh", "en", "ja", "ko", "vi", "th", "id", "ms", "tl", "hi", "ar", "fr", "de", "es", "pt", "ru",
    "it", "nl", "sv", "da", "fi", "no", "el", "pl", "cs", "hu", "ro", "bg", "hr", "sk", "tr", "fa",
    "mr", "ml", "ne", "ky", "az", "ka", "hy", "sl", "sq", "et", "lv", "lt", "ca", "eu", "gl", "or",
    "dv", "as", "kmr", "tig", "fy", "ba", "be", "tt", "ia", "mhr", "tok",
];
pub(crate) const MODEL: &str = "qwen-audio-3.1-asr-flash";
pub const BASE_URL: &str = "https://maas.qianwenaiapi.com/api/v1";
pub const ENDPOINT: &str =
    "https://maas.qianwenaiapi.com/api/v1/services/aigc/multimodal-generation/generation";
pub const CHAT_BASE_URL: &str = "https://maas.qianwenaiapi.com/compatible-mode/v1";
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

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "snake_case")]
pub struct Options {
    pub speaker_diarization_enabled: bool,
    pub keep_dialect: bool,
    /// 按任务传入的语种提示，不进入全局设置序列化。
    #[serde(skip)]
    pub language_hints: Vec<String>,
    pub vocabulary: BTreeMap<String, u8>,
    pub vocabulary_id: String,
    pub context: Vec<Context>,
}

impl Options {
    pub(crate) fn endpoint(&self) -> Result<String, String> {
        Ok(ENDPOINT.into())
    }

    pub(crate) fn chat_base_url(&self) -> Result<String, String> {
        Ok(CHAT_BASE_URL.into())
    }

    pub fn validate(&self) -> Result<(), String> {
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

    pub async fn transcribe(&mut self, slice: &crate::audio::Slice, emitter:&impl Emitter, cancel:&CancelToken, limiter:&RateLimiter, pause:Option<&AtomicBool>) -> Result<(),ApiError> {
        if slice.index as usize != self.result.chunks.len()+1 || slice.start_ms != self.result.duration_ms.saturating_sub(u64::from(OVERLAP)*1000)
            || slice.end_ms <= self.result.duration_ms || slice.end_ms - slice.start_ms > u64::from(MAX_SECONDS)*1000 {
            return Err(ApiError::Config("Flash 切片时间或顺序异常，请重新转写".into()));
        }
        let body = self.options.request(&slice.data_url);
        let transcript = match retry(cancel, limiter, pause, || self.send(&body)).await {
            Ok(transcript) => transcript,
            Err(error @ ApiError::HttpStatus { status: 400, .. }) if !self.options.language_hints.is_empty() => {
                // 语种提示是可选加速参数；若服务商对该分片的提示组合返回 400，
                // 去掉提示按自动识别重试一次，避免单个分片拖垮整份音频。
                crate::warn!("Flash 分片 {} 带语种提示被拒绝，改为自动识别重试：{}", slice.index, error);
                let mut fallback = self.options.clone();
                fallback.language_hints.clear();
                let body = fallback.request(&slice.data_url);
                retry(cancel, limiter, pause, || self.send(&body)).await?
            }
            Err(error) => return Err(error),
        };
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
        let request = api::http_client().post(ep.url().clone()).bearer_auth(self.key.expose())
            .header("X-DashScope-SSE", "enable").json(body);
        let response = request.send().await.map_err(|_|ApiError::Http("Flash 连接失败，请检查网络".into()))?;
        response::read(response, self.options.speaker_diarization_enabled, self.key.expose()).await
    }
}

// 命令层持有原有并发许可。每次尝试单独记 RPM；响应在整片校验通过前不写入任务。
// 普通临时错误最多 3 次尝试；HTTP 429 限流默认无尝试次数上限自动重试，
// 退避封顶 60s，等待期间可被取消/转写暂停即时打断（不打断在途请求）。
async fn retry<F, Fut>(cancel:&CancelToken, limiter:&RateLimiter, pause:Option<&AtomicBool>, mut send:F) -> Result<Transcript,ApiError>
where F: FnMut()->Fut, Fut: std::future::Future<Output=Result<Transcript,ApiError>> {
    let run = async {
        let mut transient_retries = 0u32;
        let mut rate_limit_retries = 0u32;
        loop {
            if api::pause_requested(pause) {
                return Err(ApiError::Paused);
            }
            let wait = limiter.wait_rpm_slot(cancel);
            tokio::select! {
                biased;
                _ = api::wait_for_pause(pause) => return Err(ApiError::Paused),
                result = wait => result.map_err(|_| ApiError::Cancelled)?,
            }
            let result = tokio::time::timeout(Duration::from_secs(360),send()).await.unwrap_or(Err(ApiError::Timeout));
            match result {
                Ok(transcript) => return Ok(transcript),
                Err(e) if e.is_cancelled() || e.is_paused() => return Err(e),
                Err(e) if e.is_rate_limit() => {
                    rate_limit_retries = rate_limit_retries.saturating_add(1);
                    let delay = api::rate_limit_sleep_duration(&e, rate_limit_retries);
                    crate::warn!(
                        "Flash 请求触发 429 限流，{} 毫秒后自动重试（第 {} 次）: {}",
                        delay.as_millis(),
                        rate_limit_retries,
                        e
                    );
                    api::wait_with_cancel(delay, cancel, pause).await?;
                }
                Err(e) if e.is_retryable() && transient_retries < 2 => {
                    let seconds = e.retry_after_secs().filter(|s| *s>0).unwrap_or(2 << transient_retries).min(60);
                    api::wait_with_cancel(Duration::from_secs(seconds), cancel, pause).await?;
                    transient_retries += 1;
                }
                Err(e) => return Err(e),
            }
        }
    };
    tokio::select! { biased; _ = cancel.cancelled() => Err(ApiError::Cancelled), r = run => r }
}
