//! Shared runtime business settings, encrypted history, and the bridge to the
//! single UI task store. Persisted business settings live in SettingsRepository.

use crate::config_store::SecretString;
use crate::queue::TaskRecord;
use crate::{atomic, config, dpapi, mcp, outputs, qwen};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{atomic::{AtomicU64, Ordering}, Mutex};
use zeroize::Zeroizing;
use crate::AppState;

/// Non-secret business settings snapshot for native UI callers.
#[derive(Clone, Debug)]
pub struct BusinessSettingsSnapshot {
    pub provider: String,
    pub qwen: qwen::Options,
    pub qwen_configured: bool,
    pub qwen_key_revision: u64,
    pub mimo_concurrency: usize,
    pub mimo_rpm: usize,
    pub qwen_concurrency: usize,
    pub qwen_rpm: usize,
    pub mcp_enabled: bool,
    pub executable: Option<PathBuf>,
}

/// Partial Qwen settings update. Credentials are accepted through a separate zeroizing argument.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "snake_case")]
pub struct QwenOptionsPatch {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speaker_diarization_enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keep_dialect: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vocabulary: Option<std::collections::BTreeMap<String, u8>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vocabulary_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context: Option<Vec<qwen::Context>>,
}

impl QwenOptionsPatch {
    pub fn is_empty(&self) -> bool {
        self.speaker_diarization_enabled.is_none() && self.keep_dialect.is_none()
            && self.vocabulary.is_none() && self.vocabulary_id.is_none()
            && self.context.is_none()
    }
}

/// Partial business settings update, excluding all credentials.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "snake_case")]
pub struct BusinessSettingsPatch {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub qwen: Option<QwenOptionsPatch>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mimo_concurrency: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mimo_rpm: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub qwen_concurrency: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub qwen_rpm: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mcp_enabled: Option<bool>,
}

impl BusinessSettingsPatch {
    pub fn is_empty(&self) -> bool {
        self.provider.is_none() && self.qwen.as_ref().is_none_or(QwenOptionsPatch::is_empty)
            && self.mimo_concurrency.is_none() && self.mimo_rpm.is_none()
            && self.qwen_concurrency.is_none() && self.qwen_rpm.is_none()
            && self.mcp_enabled.is_none()
    }
}

/// Runtime compatibility view for existing queue/output/tool consumers.
/// The key is copied from the repository only for the duration of an operation
/// and zeroized when this value is dropped; UI snapshots use a masked type.
pub struct Settings {
    pub provider: String,
    pub qwen: qwen::Options,
    pub qwen_key: SecretString,
    pub mimo_concurrency: usize,
    pub mimo_rpm: usize,
    pub qwen_concurrency: usize,
    pub qwen_rpm: usize,
    pub mcp_enabled: bool,
    pub slice_seconds: u32,
}

impl Settings {
    /// 当前选中转写模型对应的并发上限（用于队列限制；限流窗口由各模型独立实例维护）。
    pub fn active_asr_concurrency(&self) -> usize {
        if self.provider == "qwen" {
            self.qwen_concurrency
        } else {
            self.mimo_concurrency
        }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            provider: "mimo".into(),
            qwen: qwen::Options::default(),
            qwen_key: SecretString::default(),
            mimo_concurrency: crate::constants::MIMO_ASR_MAX_CONCURRENT,
            mimo_rpm: crate::constants::MIMO_ASR_RPM_LIMIT,
            qwen_concurrency: crate::constants::QWEN_ASR_DEFAULT_CONCURRENT,
            qwen_rpm: crate::constants::QWEN_ASR_RPM_LIMIT,
            mcp_enabled: false,
            slice_seconds: crate::constants::DEFAULT_SLICE_SECONDS,
        }
    }
}

impl std::fmt::Debug for Settings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Settings")
            .field("provider", &self.provider)
            .field("qwen", &"<omitted>")
            .field("qwen_key", &"<redacted>")
            .field("mimo_concurrency", &self.mimo_concurrency)
            .field("mimo_rpm", &self.mimo_rpm)
            .field("qwen_concurrency", &self.qwen_concurrency)
            .field("qwen_rpm", &self.qwen_rpm)
            .field("mcp_enabled", &self.mcp_enabled)
            .field("slice_seconds", &self.slice_seconds)
            .finish()
    }
}

static UPDATE: Mutex<()> = Mutex::new(());
static HISTORY: Mutex<()> = Mutex::new(());
const HISTORY_FILE: &str = "history.v2.dpapi";
const HISTORY_SCHEMA_VERSION: u64 = 2;

#[derive(Deserialize)]
struct HistorySchemaProbe {
    schema_version: u64,
}

#[derive(Deserialize, Serialize)]
struct HistoryDocument {
    schema_version: u64,
    records: Vec<TaskRecord>,
}

impl HistoryDocument {
    fn empty() -> Self {
        Self {
            schema_version: HISTORY_SCHEMA_VERSION,
            records: Vec::new(),
        }
    }
}

/// Read the cached in-memory settings and make a zeroizing runtime copy.
pub fn load(handle: &std::sync::Arc<AppState>) -> Result<Settings, String> {
    let runtime = handle.config.runtime_settings();
    Ok(Settings {
        provider: runtime.business.provider.clone(),
        qwen: runtime.business.qwen.clone(),
        qwen_key: runtime
            .credentials
            .qwen_key()
            .cloned()
            .unwrap_or_default(),
        mimo_concurrency: runtime.business.mimo_concurrency,
        mimo_rpm: runtime.business.mimo_rpm,
        qwen_concurrency: runtime.business.qwen_concurrency,
        qwen_rpm: runtime.business.qwen_rpm,
        mcp_enabled: runtime.business.mcp_enabled,
        slice_seconds: runtime.config.slice_seconds,
    })
}

pub fn business_get(handle: std::sync::Arc<AppState>) -> Result<Value, String> {
    serde_json::to_value(handle.config.business_snapshot()).map_err(|_| "无法加载业务设置".into())
}

/// Typed desktop snapshot; no API key value or masked key field crosses this boundary.
pub fn business_snapshot(handle: std::sync::Arc<AppState>) -> BusinessSettingsSnapshot {
    handle.config.business_snapshot_typed()
}

/// Typed business update. The key remains a separate zeroizing input.
pub fn business_update_typed(
    handle: std::sync::Arc<AppState>,
    base: Option<BusinessSettingsSnapshot>,
    patch: BusinessSettingsPatch,
    mut qwen_key: Option<Zeroizing<String>>,
) -> Result<BusinessSettingsSnapshot, String> {
    let _guard = UPDATE.lock().map_err(|_| "设置忙")?;
    let qwen_key = qwen_key
        .take()
        .map(|mut key| SecretString::new(std::mem::take(&mut *key)));
    let snapshot = handle.config.update_business_typed(base, patch, qwen_key)?;
    handle.apply_asr_limits(
        snapshot.mimo_concurrency,
        snapshot.mimo_rpm,
        snapshot.qwen_concurrency,
        snapshot.qwen_rpm,
    );
    mcp::settings_changed();
    handle.changed.notify_one();
    Ok(snapshot)
}

pub fn business_set(handle: std::sync::Arc<AppState>, patch: Value) -> Result<Value, String> {
    update(handle, None, patch)
}

/// Desktop drafts compare edited fields under the repository lock used by MCP writes.
pub fn business_update(
    handle: std::sync::Arc<AppState>,
    base: Value,
    patch: Value,
) -> Result<Value, String> {
    update(handle, Some(base), patch)
}

/// Desktop-only update path for a separately protected Qwen key.
pub fn business_update_with_key(
    handle: std::sync::Arc<AppState>,
    base: Value,
    patch: Value,
    mut qwen_key: Option<Zeroizing<String>>,
) -> Result<Value, String> {
    let qwen_key = qwen_key
        .take()
        .map(|mut key| SecretString::new(std::mem::take(&mut *key)));
    update_with_secret(handle, Some(base), patch, qwen_key)
}

fn update(
    handle: std::sync::Arc<AppState>,
    base: Option<Value>,
    patch: Value,
) -> Result<Value, String> {
    update_with_secret(handle, base, patch, None)
}

fn update_with_secret(
    handle: std::sync::Arc<AppState>,
    base: Option<Value>,
    patch: Value,
    qwen_key: Option<SecretString>,
) -> Result<Value, String> {
    let _guard = UPDATE.lock().map_err(|_| "设置忙")?;
    let snapshot = handle
        .config
        .update_business_with_key(base, patch, qwen_key)?;
    handle.apply_asr_limits(
        snapshot.settings.mimo_concurrency,
        snapshot.settings.mimo_rpm,
        snapshot.settings.qwen_concurrency,
        snapshot.settings.qwen_rpm,
    );
    mcp::settings_changed();
    handle.changed.notify_one();
    serde_json::to_value(snapshot).map_err(|_| "无法加载业务设置".into())
}

fn read_history(path: &Path) -> Result<Option<Zeroizing<Vec<u8>>>, String> {
    let encoded = match fs::read_to_string(path) {
        Ok(value) => value,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err("无法读取历史记录，未覆盖原文件".into()),
    };
    let ciphertext = crate::base64::base64_decode(&encoded)
        .map_err(|_| "历史记录损坏，已拒绝读取和覆盖".to_string())?;
    let plaintext = Zeroizing::new(
        dpapi::decrypt(&ciphertext)
            .map_err(|_| "历史记录无法解密，已拒绝读取和覆盖".to_string())?,
    );
    Ok(Some(plaintext))
}

fn decode_history(raw: &[u8]) -> Result<HistoryDocument, String> {
    let probe: HistorySchemaProbe = serde_json::from_slice(raw)
        .map_err(|_| "历史记录损坏，已拒绝读取和覆盖".to_string())?;
    if probe.schema_version > HISTORY_SCHEMA_VERSION {
        return Err(format!(
            "历史记录 schema_version {} 高于当前支持版本 {}，已拒绝读取和覆盖",
            probe.schema_version, HISTORY_SCHEMA_VERSION
        ));
    }
    if probe.schema_version != HISTORY_SCHEMA_VERSION {
        return Err(format!(
            "历史记录 schema_version {} 不受支持，已拒绝读取和覆盖",
            probe.schema_version
        ));
    }
    serde_json::from_slice(raw).map_err(|_| "历史记录损坏，已拒绝读取和覆盖".into())
}

fn save_history(document: &HistoryDocument, path: &Path) -> Result<(), String> {
    let plaintext = Zeroizing::new(serde_json::to_vec(document).map_err(|_| "历史记录无法序列化")?);
    let ciphertext = dpapi::encrypt(&plaintext).map_err(|_| "无法加密历史记录")?;
    let encoded = crate::base64::base64_encode(&ciphertext);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|_| "应用目录不可写")?;
    }
    atomic::atomic_write_text_no_backup(path, &encoded).map_err(|_| "历史记录保存失败".into())
}

pub fn history_get(handle: std::sync::Arc<AppState>) -> Result<Vec<TaskRecord>, String> {
    let _guard = HISTORY.lock().map_err(|_| "记录忙")?;
    let path = config::config_dir(&handle.paths).join(HISTORY_FILE);
    match read_history(&path)? {
        None => Ok(HistoryDocument::empty().records),
        Some(raw) => {
            let document = decode_history(&raw)?;
            let normalized = Zeroizing::new(
                serde_json::to_vec(&document).map_err(|_| "历史记录无法序列化")?,
            );
            if normalized.as_slice() != raw.as_slice() {
                save_history(&document, &path)?;
            }
            Ok(document.records)
        }
    }
}

pub fn history_save(handle: std::sync::Arc<AppState>, records: Vec<TaskRecord>) -> Result<(), String> {
    let _guard = HISTORY.lock().map_err(|_| "记录忙")?;
    if records.len() > crate::constants::MAX_FILE_LIST_ITEMS {
        return Err("记录超过上限".into());
    }
    let path = config::config_dir(&handle.paths).join(HISTORY_FILE);
    if let Some(raw) = read_history(&path)? {
        decode_history(&raw)?;
    }
    save_history(
        &HistoryDocument {
            schema_version: HISTORY_SCHEMA_VERSION,
            records,
        },
        &path,
    )
}

pub async fn job_export(
    _handle: std::sync::Arc<AppState>,
    id: String,
    record: crate::queue::TaskDetail,
    formats: Vec<String>,
    speakers: bool,
) -> Result<Vec<String>, String> {
    if record.summary.id != id {
        return Err("记录标识不匹配".into());
    }
    tokio::task::spawn_blocking(move || outputs::export(&record, &formats, speakers, None))
        .await
        .map_err(|_| "无法完成导出")?
}

static SEQ: AtomicU64 = AtomicU64::new(1);
pub fn next_id() -> String {
    format!(
        "mcp-{}-{}",
        crate::log::unix_micros(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qwen_patch_rejects_removed_connection_fields() {
        for removed in [
            r#"{"base_url":"https://maas.qianwenaiapi.com/api/v1"}"#,
            r#"{"region":"cn-beijing"}"#,
            r#"{"workspace_id":"ws-test"}"#,
            r#"{"language_hints":["zh"]}"#,
        ] {
            assert!(serde_json::from_str::<QwenOptionsPatch>(removed).is_err());
        }
        assert!(serde_json::from_str::<QwenOptionsPatch>(r#"{"sse":false}"#).is_err());
        assert!(QwenOptionsPatch::default().is_empty());
    }
}
