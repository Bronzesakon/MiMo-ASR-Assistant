//! Shared desktop settings, durable history and the bridge to the single UI task store.
use crate::{atomic, config, dpapi, mcp, outputs, qwen};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{fs, path::Path, sync::{atomic::{AtomicU64, Ordering}, Mutex}};
use crate::AppState;

#[derive(Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub provider: String,
    pub qwen: qwen::Options,
    pub qwen_key: String,
    pub concurrency: usize,
    pub rpm: usize,
    pub workspace: String,
    pub output_dir: String,
    pub mcp_enabled: bool,
    #[serde(skip)]
    pub slice_seconds: u32,
}

static UPDATE: Mutex<()> = Mutex::new(());
static HISTORY: Mutex<()> = Mutex::new(());
const SETTINGS_FILE: &str = "business.v1.dpapi";
const HISTORY_FILE: &str = "history.v1.dpapi";

fn read(path: &Path) -> Result<Option<String>, String> {
    match fs::read_to_string(path) {
        Ok(cipher) => dpapi::decrypt_string(&cipher).map(Some).map_err(|_| "无法解密本机数据，请确认 Windows 账号".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err("无法读取应用数据".into()),
    }
}

fn save(handle: &std::sync::Arc<AppState>, name: &str, data: &impl Serialize) -> Result<(), String> {
    let dir = config::config_dir(&handle.paths);
    fs::create_dir_all(&dir).map_err(|_| "应用目录不可写")?;
    let raw = serde_json::to_string(data).map_err(|_| "数据无法序列化")?;
    let cipher = dpapi::encrypt_string(&raw).map_err(|_| "无法加密应用数据")?;
    atomic::atomic_write_text_no_backup(&dir.join(name), &cipher).map_err(|_| "应用数据保存失败".into())
}

pub fn load(handle: &std::sync::Arc<AppState>) -> Result<Settings, String> {
    let mut settings = match read(&config::config_dir(&handle.paths).join(SETTINGS_FILE))? {
        Some(s) => serde_json::from_str::<Settings>(&s).map_err(|_| "业务配置损坏，已停止自动操作")?,
        None => Settings { provider: "mimo".into(), concurrency: crate::constants::ASR_MAX_CONCURRENT, rpm: crate::constants::ASR_RPM_LIMIT, ..Default::default() },
    };
    settings.slice_seconds = config::load_config_inner(&handle.paths).slice_seconds;
    Ok(settings)
}

fn view(s: &Settings) -> Result<Value, String> {
    let mut result = serde_json::to_value(s).map_err(|_| "无法加载业务设置")?;
    result["qwen_key"] = json!(if s.qwen_key.is_empty() { "" } else { "********" });
    result["qwen_configured"] = json!(!s.qwen_key.is_empty());
    result["languages"] = json!(qwen::LANGUAGES);
    result["slice_seconds"] = json!(s.slice_seconds);
    result["mcp_running"] = json!(s.mcp_enabled && mcp::status());
    result["executable"] = json!(std::env::current_exe().ok());
    Ok(result)
}

pub fn business_get(handle: std::sync::Arc<AppState>) -> Result<Value, String> {
    view(&load(&handle)?)
}

fn apply(s: &Settings, patch: Value) -> Result<Settings, String> {
    let mut v = serde_json::to_value(s).map_err(|_| "设置读取失败")?;
    let fields = patch.as_object().ok_or("需要设置对象")?;
    for (key, value) in fields {
        if v.get(key).is_none() || value.is_null() { return Err("未知或无效设置".into()); }
        if key == "qwen" {
            for (k, val) in value.as_object().ok_or("需要 Flash 参数对象")? {
                if v[key].get(k).is_none() { return Err("未知 Flash 参数".into()); }
                v[key][k] = val.clone();
            }
        } else { v[key] = value.clone(); }
    }
    let mut next: Settings = serde_json::from_value(v).map_err(|_| "设置类型错误")?;
    next.slice_seconds = s.slice_seconds;
    if !matches!(next.provider.as_str(), "qwen" | "mimo") || !(1..=crate::constants::ASR_MAX_CONCURRENT).contains(&next.concurrency) || !(1..=crate::constants::ASR_RPM_LIMIT).contains(&next.rpm) { return Err("请检查服务商、并发和每分钟请求上限".into()); }
    if next.qwen_key.len() > 4096 || next.qwen_key.contains(char::is_whitespace) || next.qwen_key.contains('*') || !next.qwen_key.is_ascii() || next.qwen_key.chars().any(char::is_control) { return Err("百炼密钥格式不正确".into()); }
    next.qwen.validate()?;
    if next.mcp_enabled && next.workspace.is_empty() { return Err("请先在应用中授权 MCP 工作区".into()); }
    outputs::check_settings(&next)?;
    Ok(next)
}

pub fn business_set(handle: std::sync::Arc<AppState>, patch: Value) -> Result<Value, String> {
    let _lock = UPDATE.lock().map_err(|_| "设置忙")?;
    let next = apply(&load(&handle)?, patch)?;
    save(&handle, SETTINGS_FILE, &next)?;
    handle.asr.0.set_rpm(next.rpm);
    mcp::settings_changed();
    handle.changed.notify_one();
    view(&next)
}

pub fn history_get(handle: std::sync::Arc<AppState>) -> Result<Vec<Value>, String> {
    let _guard = HISTORY.lock().map_err(|_| "记录忙")?;
    match read(&config::config_dir(&handle.paths).join(HISTORY_FILE))? {
        None => Ok(Vec::new()),
        Some(raw) => serde_json::from_str(&raw).map_err(|_| "历史记录损坏，无法恢复".into()),
    }
}

pub fn history_save(handle: std::sync::Arc<AppState>, files: Vec<Value>) -> Result<(), String> {
    let _guard = HISTORY.lock().map_err(|_| "记录忙")?;
    if files.len() > crate::constants::MAX_FILE_LIST_ITEMS { return Err("记录超过上限".into()); }
    save(&handle, HISTORY_FILE, &files)
}

pub async fn job_export(handle: std::sync::Arc<AppState>, id: String, record: Value, formats: Vec<String>, speakers: bool) -> Result<Vec<String>, String> {
    if record["id"].as_str() != Some(id.as_str()) { return Err("记录标识不匹配".into()); }
    tokio::task::spawn_blocking(move || outputs::export(&handle, &record, &formats, speakers, None)).await.map_err(|_| "无法完成导出")?
}

static SEQ: AtomicU64 = AtomicU64::new(1);
pub fn next_id() -> String {
    format!("mcp-{}-{}", chrono::Utc::now().timestamp_micros(), SEQ.fetch_add(1, Ordering::Relaxed))
}

pub use crate::queue::dispatch;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn credentials_and_read_only_fields_are_not_round_tripped() {
        let s = Settings { qwen_key:"sensitive-placeholder".into(), ..Default::default() };
        assert!(!view(&s).unwrap().to_string().contains("sensitive-placeholder"));
        assert!(apply(&s, json!({"slice_seconds":1})).is_err());
        assert!(apply(&s, json!({"qwen":{"unknown":true}})).is_err());
    }
}
