use super::{ApiError, FlashResult};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Usage {
    duration: f64,
    input_tokens: u64,
    output_tokens: u64,
    total_tokens: u64,
}

#[derive(Serialize, Deserialize)]
struct Word {
    text: String,
    #[serde(default)]
    punctuation: String,
    begin_time: Option<u64>,
    end_time: Option<u64>,
    fixed: Option<bool>,
    speaker_id: Option<u64>,
}

#[derive(Serialize, Deserialize)]
struct Sentence {
    sentence_id: u64,
    speaker_id: Option<u64>,
    text: String,
    begin_time: u64,
    end_time: Option<u64>,
    sentence_end: bool,
    #[serde(default)]
    words: Vec<Word>,
}

#[derive(Serialize)]
pub(super) struct Chunk {
    index:u32, start_ms:u64, end_ms:u64, sentences:Vec<Sentence>,
}

#[derive(Default)]
pub(super) struct Transcript {
    text:Option<String>,
    sentences:BTreeMap<u64,Sentence>,
    usage:Option<Usage>,
}

#[derive(Deserialize)]
struct Frame {
    output:Option<Output>,
    usage:Option<Usage>,
    code:Option<String>,
}
#[derive(Deserialize)]
struct Output {
    text:Option<String>,
    sentence:Option<Sentence>,
    sentences:Option<Vec<Sentence>>,
}

fn invalid() -> ApiError { ApiError::Config("Flash 响应结构无效".into()) }
fn interrupted() -> ApiError { ApiError::Http("Flash 响应不完整".into()) }

fn failure(status:u16, code:&str, retry_after:Option<u64>, detail:String) -> ApiError {
    let code = code.to_ascii_lowercase();
    if ["quotaexhausted", "insufficientquota", "insufficient_quota", "quota.exhausted", "allocationquota", "arrearage", "balance", "overdue", "freequota", "outofquota", "quotaexceeded"]
        .iter().any(|s|code.contains(*s)) {
        return ApiError::Config(format!("Flash 额度不足或账户欠费，请检查额度及账单{detail}"));
    }
    if ["datainspection", "contentinspection", "inappropriate", "riskcontrol", "sensitivecontent"]
        .iter().any(|s|code.contains(*s)) {
        return ApiError::HttpStatus {status:400,safe_message:"Flash 音频内容未通过服务商审核，请更换音频或分片",detail,retry_after:None};
    }
    // 部分网关会用非 200 状态携带可判定错误码；已知限流/服务异常仍按可重试分类，
    // 其余保留原始 HTTP 状态，消息始终使用静态安全文案且不回显服务商正文。
    let status = if status == 200 || status == 400 {
        if code.contains("throttl") || code.contains("ratelimit") {429}
        else if code.contains("internalerror") || code.contains("serviceunavailable") {503}
        else if code.contains("invalidapikey") {401}
        else if code.contains("forbidden") || code.contains("accessdenied") {403}
        else if status == 200 {400}
        else {status}
    } else {status};
    let message = match status {
        400 => "Flash 参数或音频无效，请检查配置和格式",
        401 => "Flash 鉴权失败，请检查 API Key",
        403 => "Flash 无权限，请检查 API Key 所属业务空间和模型授权",
        408 => "Flash 请求超时",
        413 => "Flash 请求体过大，请缩短分片",
        429 => "Flash 请求频率超限，请稍后重试或检查额度",
        500..=599 => "Flash 服务异常，请稍后重试",
        _ => "Flash 请求失败，请检查地址和配置",
    };
    ApiError::HttpStatus {status,safe_message:message,detail,retry_after}
}

impl Transcript {
    fn frame(&mut self, bytes:&[u8]) -> Result<(),ApiError> {
        let frame:Frame = serde_json::from_slice(bytes).map_err(|e|if e.is_eof(){interrupted()}else{invalid()})?;
        if let Some(code) = frame.code.filter(|s|!s.is_empty() && s!="Success") { return Err(failure(200,&code,None,String::new())); }
        if let Some(usage) = frame.usage {
            if !(0.0..=301.0).contains(&usage.duration) { return Err(invalid()); }
            self.usage = Some(usage);
        } else if frame.output.is_none() { return Err(invalid()); }
        if let Some(output) = frame.output {
            if let Some(text) = output.text { self.text = Some(text); }
            // 分离模式返回历史修订的完整快照，以它为准；普通模式按 ID 替换当前句。
            if output.sentence.as_ref().is_some_and(|s| !s.sentence_end || s.end_time.is_none()) {
                self.usage = None;
            }
            if let Some(history) = output.sentences.filter(|s|!s.is_empty()) {
                self.sentences.clear();
                for sentence in history { self.sentences.insert(sentence.sentence_id,sentence); }
                if let Some(current) = output.sentence {
                    if !current.sentence_end || current.end_time.is_none() { self.sentences.insert(current.sentence_id,current); }
                    else { self.sentences.entry(current.sentence_id).or_insert(current); }
                }
            } else if let Some(current) = output.sentence { self.sentences.insert(current.sentence_id,current); }
        }
        Ok(())
    }

    fn finish(mut self, diarize:bool) -> Result<Self,ApiError> {
        if self.text.is_none() || self.sentences.is_empty() { return Err(interrupted()); }
        for sentence in self.sentences.values_mut() {
            if !sentence.sentence_end || sentence.end_time.is_none() { return Err(interrupted()); }
            if sentence.sentence_id == 0 || !valid_times(sentence.begin_time,sentence.end_time) { return Err(invalid()); }
            if !diarize { sentence.speaker_id = None; }
            for word in &mut sentence.words {
                if !diarize {
                    word.speaker_id = None;
                    if word.fixed != Some(true) { word.begin_time = None; word.end_time = None; }
                }
                if let Some(start) = word.begin_time {
                    if !valid_times(start,word.end_time) { return Err(invalid()); }
                } else if word.end_time.is_some() { return Err(invalid()); }
            }
        }
        Ok(self)
    }
}
fn valid_times(start:u64,end:Option<u64>) -> bool {
    end.is_some_and(|t| t>=start && t<=u64::from(super::MAX_SECONDS)*1000)
}

// 分块只按字节缓存到事件边界，避免网络包截断中文。累计帧不能逐帧追加。
#[derive(Default)]
struct Stream {
    line:Vec<u8>, data:Vec<u8>, done:bool, result:Transcript,
}
impl Stream {
    fn feed(&mut self, bytes:&[u8]) -> Result<(),ApiError> {
        for part in bytes.split_inclusive(|&b| b==b'\n') {
            if self.done { break; }
            self.line.extend_from_slice(part);
            if self.line.len()+self.data.len()>8*1024*1024 { return Err(invalid()); }
            if !part.ends_with(b"\n") { continue; }
            self.line.pop();
            if self.line.last()==Some(&b'\r') { self.line.pop(); }
            if self.line.is_empty() && !self.data.is_empty() {
                if self.data==b"[DONE]" { self.done=true; }
                else { self.result.frame(&self.data)?; }
                self.data.clear();
            } else if let Some(data)=self.line.strip_prefix(b"data:") {
                if !self.data.is_empty() { self.data.push(b'\n'); }
                self.data.extend_from_slice(data.strip_prefix(b" ").unwrap_or(data));
            }
            self.line.clear();
        }
        Ok(())
    }

    fn finish(mut self, diarize:bool) -> Result<Transcript,ApiError> {
        self.feed(b"\n\n")?;
        self.result.finish(diarize)
    }
}

fn no_words_response(body:&str) -> bool {
    body.to_ascii_uppercase().contains("ASR_RESPONSE_HAVE_NO_WORDS")
}

pub(super) async fn read(mut response:reqwest::Response,diarize:bool,secret:&str) -> Result<Transcript,ApiError> {
    use reqwest::header::{CONTENT_TYPE,RETRY_AFTER};
    if !response.status().is_success() {
        let status = response.status().as_u16();
        let retry_after=response.headers().get(RETRY_AFTER).and_then(|v|v.to_str().ok()?.trim().parse().ok());
        let body = crate::endpoint::read_body_limited(response,64*1024).await.ok();
        if body.as_deref().is_some_and(no_words_response) {
            // 静音/无语音分片会被服务商以 400 + ASR_RESPONSE_HAVE_NO_WORDS 拒绝；
            // 按空分片推进时间轴并继续后续分片，不能中断整份音频。
            crate::warn!("Flash 分片返回 ASR_RESPONSE_HAVE_NO_WORDS（未识别到语音），按空结果继续");
            return Ok(Transcript::default());
        }
        let error = body.as_deref().and_then(crate::api::provider_error_json);
        let (code, _, _) = error.as_ref().map(crate::api::provider_error_fields).unwrap_or((None, None, None));
        let code = code.unwrap_or_default();
        let detail = crate::api::provider_error_detail(error.as_ref(), body.as_deref(), Some(secret));
        return Err(failure(status,code,retry_after,detail));
    }
    let sse = response.headers().get(CONTENT_TYPE).and_then(|v|v.to_str().ok()).is_some_and(|s|s.split(';').next().unwrap_or("").trim().eq_ignore_ascii_case("text/event-stream"));
    let mut stream = Stream::default();
    let mut body = Vec::new();
    let idle = std::time::Duration::from_secs(crate::constants::SSE_IDLE_TIMEOUT_SECS);
    while let Some(bytes)=tokio::time::timeout(idle,response.chunk()).await.map_err(|_|ApiError::Timeout)?.map_err(|_|interrupted())? {
        if sse {
            stream.feed(&bytes)?;
            if stream.done { break; }
        } else {
            if body.len()+bytes.len()>8*1024*1024 { return Err(invalid()); }
            body.extend_from_slice(&bytes);
        }
    }
    if sse { stream.finish(diarize) }
    else { stream.result.frame(&body)?; stream.result.finish(diarize) }
}

// 无词时间或同步只给末句时，仅在重叠边界匹配短前后缀，绝不重构缺失的历史句。
fn overlap_prefix(previous:&str, next:&str) -> usize {
    let significant = |c:char| !c.is_whitespace() && !"。，！？、；：,.!?;:".contains(c);
    let suffix:Vec<_> = previous.chars().rev().filter(|&c|significant(c)).take(48).collect();
    let prefix:Vec<_> = next.char_indices().filter(|&(_,c)|significant(c)).take(49).collect();
    for n in (1..=suffix.len().min(prefix.len())).rev() {
        if suffix[..n].iter().rev().copied().eq(prefix[..n].iter().map(|&(_,c)|c)) {
            return prefix.get(n).map_or(next.len(),|&(i,_)|i);
        }
    }
    0
}

impl FlashResult {
    pub(super) fn append(&mut self,slice:&crate::audio::Slice,transcript:Transcript) -> &str {
        let start = slice.start_ms;
        let overlap = self.duration_ms.saturating_sub(start);
        let original = transcript.text.unwrap_or_default();
        let mut remaining = original.as_str();
        let mut sentences = Vec::new();
        let mut timed = false;
        for mut sentence in transcript.sentences.into_values() {
            let end=sentence.end_time.unwrap_or_default();
            if end<=overlap && overlap>0 {
                if let Some(tail)=remaining.strip_prefix(&sentence.text) { remaining=tail; timed=true; }
                continue;
            }
            if overlap>0 && sentence.begin_time<overlap {
                let count = sentence.words.iter().take_while(|w|w.end_time.is_some_and(|t|t<=overlap)).count();
                let mut rest = sentence.text.as_str();
                for word in &sentence.words[..count] {
                    let Some(tail) = rest.trim_start().strip_prefix(&word.text) else { break; };
                    rest=tail.strip_prefix(&word.punctuation).unwrap_or(tail);
                }
                let cut = if rest.len()!=sentence.text.len() { sentence.text.len()-rest.len() }
                    else { overlap_prefix(&self.text,&sentence.text) };
                if cut>0 {
                    if let Some(tail) = remaining.strip_prefix(&sentence.text[..cut]) { remaining=tail; timed=true; }
                    sentence.text.drain(..cut);
                }
                sentence.words.drain(..count);
                if cut > 0 && count == 0 {
                    let mut removed = 0;
                    while removed < sentence.words.len() && !sentence.text.trim_start().starts_with(&sentence.words[removed].text) { removed += 1; }
                    if removed < sentence.words.len() { sentence.words.drain(..removed); }
                }
                if sentence.text.is_empty() { continue; }
                sentence.begin_time=sentence.words.first().and_then(|w|w.begin_time).unwrap_or(overlap).max(overlap).min(end);
            } else if overlap>0 && remaining.starts_with(&sentence.text) { timed=true; }
            sentence.begin_time+=start;
            sentence.end_time=Some(end+start);
            sentence.words.retain(|word| overlap == 0 || word.end_time.is_none_or(|t| t > overlap));
            for word in &mut sentence.words {
                word.begin_time=word.begin_time.map(|t| t.max(overlap)+start);
                word.end_time=word.end_time.map(|t| t+start);
            }
            sentences.push(sentence);
        }
        if !timed && overlap>0 { remaining=&remaining[overlap_prefix(&self.text,remaining)..]; }
        let old_len=self.text.len();
        self.text.push_str(remaining);
        self.duration_ms=slice.end_ms;
        if let Some(usage)=transcript.usage {
            self.usage.duration+=usage.duration;
            self.usage.input_tokens=self.usage.input_tokens.saturating_add(usage.input_tokens);
            self.usage.output_tokens=self.usage.output_tokens.saturating_add(usage.output_tokens);
            self.usage.total_tokens=self.usage.total_tokens.saturating_add(usage.total_tokens);
        }
        self.chunks.push(Chunk {index:slice.index,start_ms:start,end_ms:slice.end_ms,sentences});
        &self.text[old_len..]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};
    use crate::{audio::Slice,qwen::{Session,Options}};

    fn sentence(id:u64,text:&str,end:u64) -> Value {
        json!({"sentence_id":id,"text":text,"begin_time":0,"end_time":end,"sentence_end":true,"speaker_id":0})
    }
    fn parse(text:&str,sentence:Value) -> Transcript {
        let mut t=Transcript::default();
        t.frame(json!({"output":{"text":text,"sentence":sentence},"usage":{"duration":5,"input_tokens":7,"output_tokens":2,"total_tokens":9}}).to_string().as_bytes()).unwrap();
        t.finish(true).unwrap()
    }
    #[test]
    fn sse_replaces_revisions_and_rejects_unfinished() {
        let mut partial=sentence(1,"错",100);
        partial["end_time"]=Value::Null;
        partial["sentence_end"]=json!(false);
        let first=json!({"output":{"text":"错","sentence":partial},"usage":{"duration":1}});
        let mut stream=Stream::default();
        stream.feed(format!("data: {first}\n\n").as_bytes()).unwrap();
        assert!(stream.finish(false).is_err());
        let last=json!({"output":{"text":"正确","sentences":[sentence(1,"正",100),sentence(2,"确",200)],"sentence":sentence(2,"确",200)},"usage":{"duration":2}});
        let raw=format!(": ping\r\ndata: {first}\r\n\r\nevent:result\ndata:{last}\n\n");
        let mut stream=Stream::default();
        for b in raw.as_bytes().chunks(1) { stream.feed(b).unwrap(); }
        let t=stream.finish(true).unwrap();
        assert_eq!(t.text.as_deref(),Some("正确"));
        assert_eq!(t.usage.unwrap().duration,2.0);
        assert_eq!(t.sentences.len(),2);
        assert_eq!(t.sentences[&1].speaker_id,Some(0));
    }
    #[test]
    fn sync_preserves_history_text_and_offsets_overlap_once() {
        let options=Options::default();
        let mut r=Session::new(options,crate::config_store::SecretString::new("key".into())).unwrap().result;
        let first=Slice{index:1,start_ms:0,end_ms:5000,data_url:String::new()};
        let next=Slice{index:2,start_ms:4000,end_ms:9000,data_url:String::new()};
        r.append(&first,parse("开头，重复",sentence(2,"重复",5000)));
        let mut s=sentence(1,"重复结束",2000);
        s["words"]=json!([{"text":"重复","begin_time":100,"end_time":800},{"text":"结束","begin_time":1200,"end_time":2000,"speaker_id":0}]);
        assert_eq!(r.append(&next,parse("重复结束",s)),"结束");
        assert_eq!(r.text,"开头，重复结束");
        assert_eq!(r.usage.total_tokens,18);
        assert_eq!(r.duration_ms,9000);
        assert_eq!(r.usage.duration,10.0);
        let s=&r.chunks[1].sentences[0];
        assert_eq!(s.text,"结束");
        assert_eq!(s.begin_time,5200);
        assert_eq!(s.end_time,Some(6000));
        assert_eq!(s.words.len(),1);
        assert_eq!(s.words[0].begin_time,Some(5200));
        assert_eq!(s.words[0].speaker_id,Some(0));
    }
    #[test]
    fn permanent_errors_never_leak_or_retry() {
        for status in [400,401,403] {
            let e=failure(status,"secret",None,String::new());
            assert!(!e.is_retryable());
            assert!(!e.to_string().contains("secret"));
        }
        assert!(!failure(429,"AllocationQuota.FreeTierOnly",None,String::new()).is_retryable());
        assert!(failure(429,"Throttling",Some(5),String::new()).is_retryable());
        assert!(failure(503,"",None,String::new()).is_retryable());
        let content = failure(400,"DataInspectionFailed",None,String::new());
        assert!(!content.is_retryable());
        assert!(content.to_string().contains("审核"));
        assert!(failure(400,"Throttling",Some(5),String::new()).is_retryable());
        assert!(failure(400,"InternalError",None,String::new()).is_retryable());
        let detailed = failure(400,"InvalidParameter",None," [code=InvalidParameter; message=bad audio]".into());
        let text = detailed.to_string();
        assert!(text.contains("HTTP 错误: 400"));
        assert!(text.contains("code=InvalidParameter"));
        assert!(text.contains("message=bad audio"));
        let body = r#"data:{"request_id":"req-1","code":"CLIENT_ERROR","message":"ASR_RESPONSE_HAVE_NO_WORDS"}"#;
        assert!(no_words_response(body));
        let parsed = crate::api::provider_error_json(body).expect("SSE data JSON should parse");
        assert_eq!(crate::api::provider_error_fields(&parsed), (Some("CLIENT_ERROR"), Some("ASR_RESPONSE_HAVE_NO_WORDS"), Some("req-1")));
        let detail = crate::api::provider_error_detail(Some(&parsed), Some(body), Some("secret"));
        assert!(detail.contains("code=CLIENT_ERROR"));
        assert!(detail.contains("message=ASR_RESPONSE_HAVE_NO_WORDS"));
        assert!(detail.contains("request_id=req-1"));
        assert!(!no_words_response(r#"{"code":"InvalidParameter","message":"bad audio"}"#));
    }
}
