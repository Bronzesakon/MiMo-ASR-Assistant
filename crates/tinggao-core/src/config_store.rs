//! 单实例 SettingsRepository：配置、业务设置与全部 API Key 共用一个
//! settings.v2.dpapi 文档、revision、事务锁和加密边界。

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use zeroize::Zeroizing;

use crate::config::{AppConfig, CustomProvider};
use crate::{config as cfg, dpapi, provider, qwen, Paths};

pub const SETTINGS_SCHEMA_VERSION: u64 = 2;
const ALLOWED_SLICE_SECONDS: &[u32] = &[10, 30, 60, 150];
/// v2 旧版共享并发/RPM 字段的默认值；迁移到按模型独立字段时用于识别未改动配置。
const LEGACY_SHARED_CONCURRENCY_DEFAULT: usize = 8;
const LEGACY_SHARED_RPM_DEFAULT: usize = 90;

/// 持有明文凭据的唯一字符串类型。底层 Zeroizing<String> 在 Drop 时清零；
/// 序列化只用于构造整体 DPAPI 明文文档，不用于任何 UI 快照。
#[derive(Clone)]
pub(crate) struct SecretString(Zeroizing<String>);

impl SecretString {
    pub(crate) fn new(value: String) -> Self {
        Self(Zeroizing::new(value))
    }

    pub(crate) fn expose(&self) -> &str {
        self.0.as_str()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.expose().is_empty()
    }
}

impl Default for SecretString {
    fn default() -> Self {
        Self::new(String::new())
    }
}

impl Serialize for SecretString {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(self.expose())
    }
}

impl<'de> Deserialize<'de> for SecretString {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        String::deserialize(deserializer).map(Self::new)
    }
}

impl fmt::Debug for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretString(<redacted>)")
    }
}

/// 集中保存各服务商的凭据。字段名在 UI 快照中不会出现。
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Credentials {
    provider_keys: HashMap<String, SecretString>,
    custom_provider_keys: HashMap<String, SecretString>,
    qwen_key: Option<SecretString>,
}

impl Credentials {
    pub(crate) fn provider_key(&self, provider_id: &str) -> Option<&SecretString> {
        self.provider_keys.get(provider_id)
    }

    pub(crate) fn custom_provider_key(&self, provider_id: &str) -> Option<&SecretString> {
        self.custom_provider_keys.get(provider_id)
    }

    pub(crate) fn qwen_key(&self) -> Option<&SecretString> {
        self.qwen_key.as_ref()
    }

    fn set_provider_key(&mut self, provider_id: String, key: SecretString) {
        if key.expose().is_empty() {
            self.provider_keys.remove(&provider_id);
        } else {
            self.provider_keys.insert(provider_id, key);
        }
    }

    fn set_custom_provider_key(&mut self, provider_id: String, key: SecretString) {
        if key.expose().is_empty() {
            self.custom_provider_keys.remove(&provider_id);
        } else {
            self.custom_provider_keys.insert(provider_id, key);
        }
    }

    fn set_qwen_key(&mut self, key: SecretString) {
        if key.expose().is_empty() {
            self.qwen_key = None;
        } else {
            self.qwen_key = Some(key);
        }
    }

    fn status(&self) -> CredentialSnapshot {
        CredentialSnapshot {
            provider_keys: self
                .provider_keys
                .iter()
                .map(|(id, value)| (id.clone(), !value.expose().is_empty()))
                .collect(),
            custom_provider_keys: self
                .custom_provider_keys
                .iter()
                .map(|(id, value)| (id.clone(), !value.expose().is_empty()))
                .collect(),
            qwen_configured: self
                .qwen_key
                .as_ref()
                .is_some_and(|value| !value.expose().is_empty()),
        }
    }
}

impl fmt::Debug for Credentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Credentials")
            .field("provider_keys", &format_args!("{} configured", self.provider_keys.len()))
            .field(
                "custom_provider_keys",
                &format_args!("{} configured", self.custom_provider_keys.len()),
            )
            .field("qwen_key", &self.qwen_key.as_ref().map(|_| "<redacted>"))
            .finish()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct BusinessSettings {
    pub provider: String,
    pub qwen: qwen::Options,
    pub mimo_concurrency: usize,
    pub mimo_rpm: usize,
    pub qwen_concurrency: usize,
    pub qwen_rpm: usize,
    pub mcp_enabled: bool,
}

impl Default for BusinessSettings {
    fn default() -> Self {
        Self {
            provider: "mimo".into(),
            qwen: qwen::Options::default(),
            mimo_concurrency: crate::constants::MIMO_ASR_MAX_CONCURRENT,
            mimo_rpm: crate::constants::MIMO_ASR_RPM_LIMIT,
            qwen_concurrency: crate::constants::QWEN_ASR_DEFAULT_CONCURRENT,
            qwen_rpm: crate::constants::QWEN_ASR_RPM_LIMIT,
            mcp_enabled: false,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
struct SettingsDocument {
    schema_version: u64,
    revision: u64,
    config: AppConfig,
    business: BusinessSettings,
    credentials: Credentials,
    qwen_key_revision: u64,
}

impl Default for SettingsDocument {
    fn default() -> Self {
        Self::default_doc()
    }
}

impl SettingsDocument {
    fn default_doc() -> Self {
        Self {
            schema_version: SETTINGS_SCHEMA_VERSION,
            revision: 0,
            config: AppConfig::default(),
            business: BusinessSettings::default(),
            credentials: Credentials::default(),
            qwen_key_revision: 0,
        }
    }
}

#[derive(Clone)]
pub(crate) struct RuntimeSettings {
    pub(crate) config: AppConfig,
    pub(crate) business: BusinessSettings,
    pub(crate) credentials: Credentials,
}

#[derive(Clone, Serialize, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct CredentialSnapshot {
    pub provider_keys: HashMap<String, bool>,
    pub custom_provider_keys: HashMap<String, bool>,
    pub qwen_configured: bool,
}

/// 单个无法读取的 key 问题字段保留为空数组；整体文档 DPAPI 解密失败时只返回
/// 通用 notice，不暴露密文、明文或密钥片段。
#[derive(Clone, Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct SecretIssue {
    pub path: String,
    pub reason: String,
}

/// 对 UI 的配置快照只携带凭据是否已配置，不携带任何凭据值。
#[derive(Clone, Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ConfigSnapshot {
    pub revision: u64,
    #[serde(flatten)]
    pub config: AppConfig,
    pub credentials: CredentialSnapshot,
    pub notice: Option<String>,
    pub secret_issues: Vec<SecretIssue>,
}

/// 业务设置快照沿用 business_get 的扁平字段形状；qwen_key 仅为掩码。
#[derive(Clone, Serialize)]
pub(crate) struct BusinessSettingsSnapshot {
    #[serde(flatten)]
    pub settings: BusinessSettings,
    pub qwen_key: String,
    pub qwen_configured: bool,
    pub qwen_key_revision: u64,
    pub languages: &'static [&'static str],
    pub slice_seconds: u32,
    pub mcp_running: bool,
    pub executable: Option<PathBuf>,
}

/// 操作型命令入参：API Key 仅用于更新，绝不放入 CustomProvider。
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomProviderInput {
    pub id: String,
    pub name: String,
    pub base_url: String,
    pub api_key: String,
    pub models: Vec<String>,
}

impl Drop for CustomProviderInput {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.api_key.zeroize();
    }
}

impl fmt::Debug for CustomProviderInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CustomProviderInput")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("base_url", &"<redacted>")
            .field("api_key", &"<redacted>")
            .field("models", &self.models)
            .finish()
    }
}

/// 命令错误（结构化返回，前端可据此识别 REVISION_CONFLICT）。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigCommandError {
    pub code: String,
    pub message: String,
    pub current_revision: Option<u64>,
}

impl ConfigCommandError {
    fn revision_conflict(expected: u64, current: u64) -> Self {
        Self {
            code: "REVISION_CONFLICT".into(),
            message: format!(
                "配置已被其他操作修改，请刷新后重试（期望版本 {}，当前版本 {}）",
                expected, current
            ),
            current_revision: Some(current),
        }
    }

    fn validation(message: String) -> Self {
        Self {
            code: "VALIDATION".into(),
            message,
            current_revision: None,
        }
    }

    fn io(message: String) -> Self {
        Self {
            code: "IO".into(),
            message,
            current_revision: None,
        }
    }
}

struct SettingsRepoState {
    doc: SettingsDocument,
    notice: Option<String>,
    read_only_reason: Option<String>,
}

/// 唯一设置仓库。所有配置、业务设置与凭据写入共用锁、revision 和 DPAPI 文件。
pub struct SettingsRepository {
    inner: Mutex<SettingsRepoState>,
    path: PathBuf,
}

impl SettingsRepository {
    pub fn init(handle: &Paths) -> Self {
        let path = cfg::config_path(handle);
        let mut state = load_repository(&path);
        if state.read_only_reason.is_none() {
            normalize_polish_config(&mut state.doc.config);
        }
        crate::log::set_enabled(state.doc.config.logging_enabled);
        Self {
            inner: Mutex::new(state),
            path,
        }
    }

    fn lock(&self) -> MutexGuard<'_, SettingsRepoState> {
        self.inner.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// 返回缓存中的非敏感配置与受 Zeroize 保护的凭据副本；不会重新读盘或调用 DPAPI。
    pub(crate) fn runtime_settings(&self) -> RuntimeSettings {
        let state = self.lock();
        RuntimeSettings {
            config: state.doc.config.clone(),
            business: state.doc.business.clone(),
            credentials: state.doc.credentials.clone(),
        }
    }

    pub(crate) fn business_snapshot(&self) -> BusinessSettingsSnapshot {
        business_snapshot(&self.lock())
    }

    pub(crate) fn business_snapshot_typed(&self) -> crate::business::BusinessSettingsSnapshot {
        business_snapshot_typed(&self.lock())
    }

    pub async fn snapshot(&self) -> ConfigSnapshot {
        snapshot_state(&self.lock())
    }

    pub async fn set_theme(
        &self,
        expected_revision: u64,
        theme: String,
    ) -> Result<ConfigSnapshot, ConfigCommandError> {
        self.transact(Some(expected_revision), false, move |_, candidate| {
            candidate.config.theme = theme;
            Ok(())
        }, snapshot_state)
    }

    pub async fn set_slice_seconds(
        &self,
        expected_revision: u64,
        seconds: u32,
    ) -> Result<ConfigSnapshot, ConfigCommandError> {
        self.transact(Some(expected_revision), false, move |_, candidate| {
            candidate.config.slice_seconds = seconds;
            Ok(())
        }, snapshot_state)
    }

    pub async fn set_asr_provider(
        &self,
        expected_revision: u64,
        provider_id: String,
    ) -> Result<ConfigSnapshot, ConfigCommandError> {
        self.transact(Some(expected_revision), false, move |_, candidate| {
            candidate.config.asr_provider = provider_id;
            Ok(())
        }, snapshot_state)
    }

    pub async fn set_polish_selection(
        &self,
        expected_revision: u64,
        provider_id: String,
        model_id: String,
    ) -> Result<ConfigSnapshot, ConfigCommandError> {
        self.transact(Some(expected_revision), false, move |_, candidate| {
            candidate.config.polish_provider = provider_id;
            candidate.config.polish_model = model_id;
            Ok(())
        }, snapshot_state)
    }

    pub(crate) async fn set_provider_key(
        &self,
        expected_revision: u64,
        provider_id: String,
        key: SecretString,
    ) -> Result<ConfigSnapshot, ConfigCommandError> {
        self.transact(Some(expected_revision), false, move |_, candidate| {
            if provider_id == provider::BAILIAN {
                return Err("请在百炼账号中配置密钥".into());
            }
            candidate
                .credentials
                .set_provider_key(provider_id, key);
            Ok(())
        }, snapshot_state)
    }

    pub async fn upsert_custom_provider(
        &self,
        expected_revision: u64,
        mut input: CustomProviderInput,
    ) -> Result<ConfigSnapshot, ConfigCommandError> {
        let key = SecretString::new(std::mem::take(&mut input.api_key));
        let custom_provider = CustomProvider {
            id: std::mem::take(&mut input.id).trim().to_string(),
            name: std::mem::take(&mut input.name).trim().to_string(),
            base_url: std::mem::take(&mut input.base_url).trim().to_string(),
            models: std::mem::take(&mut input.models),
        };
        self.transact(Some(expected_revision), false, move |_, candidate| {
            validate_custom_provider(&custom_provider)?;
            if let Some(existing) = candidate
                .config
                .custom_providers
                .iter_mut()
                .find(|item| item.id == custom_provider.id)
            {
                *existing = custom_provider.clone();
            } else {
                candidate.config.custom_providers.push(custom_provider.clone());
            }
            candidate
                .credentials
                .set_custom_provider_key(custom_provider.id.clone(), key);
            Ok(())
        }, snapshot_state)
    }

    pub async fn delete_custom_provider(
        &self,
        expected_revision: u64,
        provider_id: String,
    ) -> Result<ConfigSnapshot, ConfigCommandError> {
        self.transact(Some(expected_revision), false, move |_, candidate| {
            let before = candidate.config.custom_providers.len();
            candidate
                .config
                .custom_providers
                .retain(|item| item.id != provider_id);
            if candidate.config.custom_providers.len() == before {
                return Err(format!("自定义服务商不存在: {}", provider_id));
            }
            candidate.credentials.custom_provider_keys.remove(&provider_id);
            Ok(())
        }, snapshot_state)
    }

    pub async fn set_logging_enabled(
        &self,
        expected_revision: u64,
        enabled: bool,
    ) -> Result<ConfigSnapshot, ConfigCommandError> {
        self.transact(Some(expected_revision), false, move |_, candidate| {
            candidate.config.logging_enabled = enabled;
            Ok(())
        }, snapshot_state)
    }

    pub(crate) fn update_business_with_key(
        &self,
        base: Option<Value>,
        mut patch: Value,
        qwen_key: Option<SecretString>,
    ) -> Result<BusinessSettingsSnapshot, String> {
        let key_supplied = qwen_key.is_some();
        let result = self.transact(None, true, |current, candidate| {
            if let Some(base) = &base {
                let current_view = business_snapshot_from_doc(current);
                let current_value = serde_json::to_value(current_view)
                    .map_err(|_| "无法读取业务设置".to_string())?;
                let key_conflict = key_supplied
                    && current_value["qwen_key_revision"] != base["qwen_key_revision"];
                if key_conflict || business_conflict(&current_value, base, &patch) {
                    return Err("设置已被其他操作更新，请重新载入后确认".into());
                }
            }
            apply_business_patch(candidate, &mut patch, qwen_key)
        }, business_snapshot);
        zeroize_business_patch(&mut patch);
        result.map_err(|error| error.message)
    }

    pub(crate) fn update_business_typed(
        &self,
        base: Option<crate::business::BusinessSettingsSnapshot>,
        patch: crate::business::BusinessSettingsPatch,
        qwen_key: Option<SecretString>,
    ) -> Result<crate::business::BusinessSettingsSnapshot, String> {
        let key_supplied = qwen_key.is_some();
        self.transact(None, true, move |current, candidate| {
            if let Some(base) = &base {
                let current_view = business_snapshot_typed_from_doc(current);
                if (key_supplied && current_view.qwen_key_revision != base.qwen_key_revision)
                    || business_typed_conflict(&current_view, base, &patch)
                {
                    return Err("设置已被其他操作更新，请重新载入后确认".into());
                }
            }
            apply_business_typed_patch(candidate, &patch, qwen_key)
        }, business_snapshot_typed)
        .map_err(|error| error.message)
    }

    fn transact<T, F, S>(
        &self,
        expected_revision: Option<u64>,
        validate_business_settings: bool,
        mutate: F,
        snapshot: S,
    ) -> Result<T, ConfigCommandError>
    where
        F: FnOnce(&SettingsDocument, &mut SettingsDocument) -> Result<(), String>,
        S: FnOnce(&SettingsRepoState) -> T,
    {
        let mut state = self.lock();
        if let Some(expected) = expected_revision {
            if state.doc.revision != expected {
                return Err(ConfigCommandError::revision_conflict(
                    expected,
                    state.doc.revision,
                ));
            }
        }
        if let Some(reason) = &state.read_only_reason {
            return Err(ConfigCommandError::validation(format!(
                "设置处于只读状态：{}",
                reason
            )));
        }

        let mut candidate = state.doc.clone();
        mutate(&state.doc, &mut candidate).map_err(ConfigCommandError::validation)?;
        candidate.schema_version = SETTINGS_SCHEMA_VERSION;
        candidate.revision = state.doc.revision.wrapping_add(1);
        normalize_polish_config(&mut candidate.config);
        validate_config(&candidate.config).map_err(ConfigCommandError::validation)?;
        if validate_business_settings {
            validate_business(&candidate).map_err(ConfigCommandError::validation)?;
        }

        persist_document(&self.path, &candidate).map_err(ConfigCommandError::io)?;
        state.doc = candidate;
        crate::log::set_enabled(state.doc.config.logging_enabled);
        Ok(snapshot(&state))
    }
}

fn snapshot_state(state: &SettingsRepoState) -> ConfigSnapshot {
    ConfigSnapshot {
        revision: state.doc.revision,
        config: state.doc.config.clone(),
        credentials: state.doc.credentials.status(),
        notice: state.notice.clone(),
        secret_issues: Vec::new(),
    }
}

fn business_snapshot(state: &SettingsRepoState) -> BusinessSettingsSnapshot {
    business_snapshot_from_doc(&state.doc)
}

fn business_snapshot_from_doc(doc: &SettingsDocument) -> BusinessSettingsSnapshot {
    let qwen_configured = doc
        .credentials
        .qwen_key()
        .is_some_and(|key| !key.expose().is_empty());
    BusinessSettingsSnapshot {
        settings: doc.business.clone(),
        qwen_key: if qwen_configured { "********" } else { "" }.into(),
        qwen_configured,
        qwen_key_revision: doc.qwen_key_revision,
        languages: qwen::LANGUAGES,
        slice_seconds: doc.config.slice_seconds,
        mcp_running: doc.business.mcp_enabled && crate::mcp::status(),
        executable: std::env::current_exe().ok(),
    }
}

fn business_snapshot_typed(state: &SettingsRepoState) -> crate::business::BusinessSettingsSnapshot {
    business_snapshot_typed_from_doc(&state.doc)
}

fn business_snapshot_typed_from_doc(doc: &SettingsDocument) -> crate::business::BusinessSettingsSnapshot {
    let snapshot = business_snapshot_from_doc(doc);
    let settings = snapshot.settings;
    crate::business::BusinessSettingsSnapshot {
        provider: settings.provider,
        qwen: settings.qwen,
        qwen_configured: snapshot.qwen_configured,
        qwen_key_revision: snapshot.qwen_key_revision,
        mimo_concurrency: settings.mimo_concurrency,
        mimo_rpm: settings.mimo_rpm,
        qwen_concurrency: settings.qwen_concurrency,
        qwen_rpm: settings.qwen_rpm,
        mcp_enabled: settings.mcp_enabled,
        executable: snapshot.executable,
    }
}

#[derive(Deserialize)]
struct SchemaProbe {
    #[serde(default)]
    schema_version: u64,
}

#[derive(Debug)]
enum LoadError {
    Corrupt,
    Future(Box<SettingsDocument>),
}

/// 启动时唯一一次读取磁盘并 DPAPI 解密，后续 load/runtime 均走内存缓存。
fn load_repository(path: &Path) -> SettingsRepoState {
    let main = match std::fs::read_to_string(path) {
        Ok(text) => Some(text),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => {
            return SettingsRepoState {
                doc: SettingsDocument::default_doc(),
                notice: Some("设置文件无法读取".into()),
                read_only_reason: Some("设置文件无法读取，已进入只读状态".into()),
            };
        }
    };

    let Some(main_text) = main else {
        return SettingsRepoState {
            doc: SettingsDocument::default_doc(),
            notice: None,
            read_only_reason: None,
        };
    };

    match decode_document(&main_text) {
        Ok(doc) => SettingsRepoState {
            doc,
            notice: None,
            read_only_reason: None,
        },
        Err(LoadError::Future(doc)) => SettingsRepoState {
            doc: *doc,
            notice: Some("设置文件由较新版本创建，当前以只读方式打开".into()),
            read_only_reason: Some("设置 schema 高于当前应用支持版本".into()),
        },
        Err(LoadError::Corrupt) => {
            preserve_corrupt(path, &main_text);
            let backup = path.with_extension("json.bak");
            let backup_text = match std::fs::read_to_string(&backup) {
                Ok(text) => text,
                Err(_) => {
                    return SettingsRepoState {
                        doc: SettingsDocument::default_doc(),
                        notice: Some("设置文件损坏，已使用默认值；原文件已保留".into()),
                        read_only_reason: None,
                    };
                }
            };
            match decode_document(&backup_text) {
                Ok(doc) => {
                    if let Err(error) =
                        crate::atomic::atomic_write_text_no_backup(path, &backup_text)
                    {
                        crate::warn!("设置备份恢复回写失败: {}", error);
                    }
                    SettingsRepoState {
                        doc,
                        notice: Some("设置文件损坏，已从备份恢复".into()),
                        read_only_reason: None,
                    }
                }
                Err(LoadError::Future(doc)) => SettingsRepoState {
                    doc: *doc,
                    notice: Some("设置备份由较新版本创建，当前以只读方式打开".into()),
                    read_only_reason: Some("设置 schema 高于当前应用支持版本".into()),
                },
                Err(LoadError::Corrupt) => SettingsRepoState {
                    doc: SettingsDocument::default_doc(),
                    notice: Some("设置文件损坏，已使用默认值；原文件已保留".into()),
                    read_only_reason: None,
                },
            }
        }
    }
}

/// 旧版曾持久化 Qwen 连接字段、SSE 开关、MCP 工作区/默认输出目录与共享并发/RPM；
/// 这些旧字段仅在加载时清洗，原文件在未保存前保持不变。
/// 共享并发/RPM 迁移到两个 ASR 模型：MiMo 沿用旧值；Qwen 若旧值为未改动的默认值
/// 8/90，则采用 Qwen 自己的默认 16 并发/540 RPM，否则保留用户显式设置的旧值。
fn strip_legacy_settings_fields(value: &mut Value) {
    let Some(business) = value.get_mut("business").and_then(Value::as_object_mut) else {
        return;
    };
    for field in ["workspace", "output_dir"] {
        business.remove(field);
    }
    if let Some(qwen) = business.get_mut("qwen").and_then(Value::as_object_mut) {
        for field in ["region", "workspace_id", "base_url", "sse", "language_hints"] {
            qwen.remove(field);
        }
    }
    let legacy_concurrency = business.remove("concurrency");
    let legacy_rpm = business.remove("rpm");
    if let Some(legacy) = legacy_concurrency {
        if !business.contains_key("mimo_concurrency") {
            business.insert("mimo_concurrency".into(), legacy.clone());
        }
        if !business.contains_key("qwen_concurrency") {
            let migrated = if legacy.as_u64() == Some(LEGACY_SHARED_CONCURRENCY_DEFAULT as u64) {
                Value::from(crate::constants::QWEN_ASR_DEFAULT_CONCURRENT)
            } else {
                legacy
            };
            business.insert("qwen_concurrency".into(), migrated);
        }
    }
    if let Some(legacy) = legacy_rpm {
        if !business.contains_key("mimo_rpm") {
            business.insert("mimo_rpm".into(), legacy.clone());
        }
        if !business.contains_key("qwen_rpm") {
            let migrated = if legacy.as_u64() == Some(LEGACY_SHARED_RPM_DEFAULT as u64) {
                Value::from(crate::constants::QWEN_ASR_RPM_LIMIT)
            } else {
                legacy
            };
            business.insert("qwen_rpm".into(), migrated);
        }
    }
}

fn decode_document(text: &str) -> Result<SettingsDocument, LoadError> {
    let encoded = crate::base64::base64_decode(text).map_err(|_| LoadError::Corrupt)?;
    let plaintext = Zeroizing::new(dpapi::decrypt(&encoded).map_err(|_| LoadError::Corrupt)?);
    let probe: SchemaProbe = serde_json::from_slice(&plaintext).map_err(|_| LoadError::Corrupt)?;
    let mut value: Value = serde_json::from_slice(&plaintext).map_err(|_| LoadError::Corrupt)?;
    strip_legacy_settings_fields(&mut value);
    if probe.schema_version > SETTINGS_SCHEMA_VERSION {
        let doc = serde_json::from_value(value).unwrap_or_else(|_| SettingsDocument::default_doc());
        return Err(LoadError::Future(Box::new(doc)));
    }
    let mut doc: SettingsDocument = serde_json::from_value(value).map_err(|_| LoadError::Corrupt)?;
    doc.schema_version = SETTINGS_SCHEMA_VERSION;
    Ok(doc)
}

fn preserve_corrupt(path: &Path, text: &str) {
    let corrupt = path.with_extension("dpapi.corrupt");
    if std::fs::write(&corrupt, text).is_err() {
        crate::warn!("设置损坏文件留证失败");
    }
}

fn persist_document(path: &Path, doc: &SettingsDocument) -> Result<(), String> {
    let plaintext = Zeroizing::new(serde_json::to_vec(doc).map_err(|_| "设置序列化失败")?);
    let ciphertext = dpapi::encrypt(&plaintext).map_err(|_| "设置加密失败")?;
    let encoded = crate::base64::base64_encode(&ciphertext);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|_| "设置目录不可写")?;
    }
    cfg::atomic_write_text(path, &encoded).map_err(|_| "设置保存失败".into())
}

fn validate_config(config: &AppConfig) -> Result<(), String> {
    if !matches!(config.theme.as_str(), "system" | "light" | "dark") {
        return Err("主题必须是 system / light / dark 之一".into());
    }
    if !ALLOWED_SLICE_SECONDS.contains(&config.slice_seconds) {
        return Err(format!("切片时长必须是以下值之一: {:?}", ALLOWED_SLICE_SECONDS));
    }
    let providers = provider::get_providers();
    let asr = providers
        .iter()
        .find(|item| item.id == config.asr_provider)
        .ok_or_else(|| format!("ASR 服务商不存在: {}", config.asr_provider))?;
    if asr.asr_models.is_empty() {
        return Err(format!("服务商 {} 不支持语音转写", config.asr_provider));
    }
    let mut seen: HashSet<&str> = HashSet::new();
    for custom in &config.custom_providers {
        validate_custom_provider(custom)?;
        if !seen.insert(custom.id.as_str()) {
            return Err(format!("自定义服务商 ID 重复: {}", custom.id));
        }
        if providers.iter().any(|item| item.id == custom.id) {
            return Err(format!("自定义服务商 ID 与内置服务商冲突: {}", custom.id));
        }
    }
    Ok(())
}

fn validate_custom_provider(custom: &CustomProvider) -> Result<(), String> {
    if custom.id.is_empty() {
        return Err("自定义服务商 ID 不能为空".into());
    }
    if custom.id.starts_with("custom_") {
        return Err("自定义服务商 ID 不能以 custom_ 开头".into());
    }
    if custom.name.is_empty() {
        return Err("自定义服务商名称不能为空".into());
    }
    if custom.models.is_empty() {
        return Err(format!("自定义服务商 {} 至少需要一个模型", custom.id));
    }
    crate::endpoint::validate_endpoint(&custom.base_url, crate::endpoint::EndpointPolicy::DEFAULT)
        .map_err(|error| format!("自定义服务商地址无效: {}", error))?;
    Ok(())
}

fn normalize_polish_config(config: &mut AppConfig) {
    use crate::provider::{BAILIAN as DEFAULT_PROVIDER, BAILIAN_QWEN as DEFAULT_MODEL};

    let builtin_chat = |id: &str| -> Vec<String> {
        provider::get_providers()
            .into_iter()
            .find(|item| item.id == id)
            .map(|item| item.chat_models)
            .unwrap_or_default()
    };

    let mut provider_id = config.polish_provider.clone();
    let mut allowed = if let Some(custom_id) = provider_id.strip_prefix("custom_") {
        match config.custom_providers.iter().find(|item| item.id == custom_id) {
            Some(custom) => custom.models.clone(),
            None => {
                provider_id = DEFAULT_PROVIDER.into();
                builtin_chat(&provider_id)
            }
        }
    } else {
        builtin_chat(&provider_id)
    };
    if allowed.is_empty() {
        provider_id = DEFAULT_PROVIDER.into();
        allowed = builtin_chat(&provider_id);
    }
    if !allowed.contains(&config.polish_model) {
        config.polish_model = allowed
            .first()
            .cloned()
            .unwrap_or_else(|| DEFAULT_MODEL.into());
    }
    config.polish_provider = provider_id;
}

fn validate_business(doc: &SettingsDocument) -> Result<(), String> {
    let settings = &doc.business;
    if !matches!(settings.provider.as_str(), "qwen" | "mimo")
        || !(1..=crate::constants::MIMO_ASR_MAX_CONCURRENT).contains(&settings.mimo_concurrency)
        || !(1..=crate::constants::MIMO_ASR_RPM_LIMIT).contains(&settings.mimo_rpm)
        || !(1..=crate::constants::QWEN_ASR_MAX_CONCURRENT).contains(&settings.qwen_concurrency)
        || !(1..=crate::constants::QWEN_ASR_RPM_LIMIT).contains(&settings.qwen_rpm)
    {
        return Err("请检查服务商、MiMo/Qwen 并发和每分钟请求上限".into());
    }
    settings.qwen.validate()?;
    if let Some(key) = doc.credentials.qwen_key() {
        validate_qwen_key(key.expose())?;
    }
    Ok(())
}

fn validate_qwen_key(key: &str) -> Result<(), String> {
    if key.len() > 4096
        || key.contains(char::is_whitespace)
        || key.contains('*')
        || !key.is_ascii()
        || key.chars().any(char::is_control)
    {
        return Err("百炼密钥格式不正确".into());
    }
    Ok(())
}

fn apply_business_patch(
    doc: &mut SettingsDocument,
    patch: &mut Value,
    typed_qwen_key: Option<SecretString>,
) -> Result<(), String> {
    let fields = patch.as_object_mut().ok_or("需要设置对象")?;
    let json_qwen_key = fields.remove("qwen_key");
    let key_input = match (json_qwen_key, typed_qwen_key) {
        (Some(Value::String(key)), None) => Some(SecretString::new(key)),
        (Some(_), None) => return Err("百炼密钥格式不正确".into()),
        (None, typed) => typed,
        (Some(mut value), Some(_)) => {
            use zeroize::Zeroize;
            if let Value::String(key) = &mut value {
                key.zeroize();
            }
            return Err("百炼密钥不能同时通过两个字段提交".into());
        }
    };
    if let Some(secret) = &key_input {
        validate_qwen_key(secret.expose())?;
    }
    let old_key = Zeroizing::new(
        doc.credentials
            .qwen_key()
            .map(|key| key.expose().to_owned())
            .unwrap_or_default(),
    );

    let mut next = serde_json::to_value(&doc.business).map_err(|_| "设置读取失败")?;
    for (field, value) in fields.iter() {
        if value.is_null() {
            return Err("未知或无效设置".into());
        }
        if field == "qwen" {
            let nested = value.as_object().ok_or("需要 Flash 参数对象")?;
            for (name, next_value) in nested {
                if next["qwen"].get(name).is_none() {
                    return Err("未知 Flash 参数".into());
                }
                next["qwen"][name] = next_value.clone();
            }
        } else if next.get(field).is_some() {
            next[field] = value.clone();
        } else {
            return Err("未知或无效设置".into());
        }
    }
    let business: BusinessSettings = serde_json::from_value(next).map_err(|_| "设置类型错误")?;

    if let Some(secret) = key_input {
        doc.credentials.set_qwen_key(secret);
        let new_key = doc
            .credentials
            .qwen_key()
            .map(|key| key.expose())
            .unwrap_or_default();
        if old_key.as_str() != new_key {
            doc.qwen_key_revision = doc.qwen_key_revision.wrapping_add(1);
        }
    }
    doc.business = business;
    Ok(())
}

fn typed_field_conflict<T: PartialEq>(current: &T, base: &T, next: Option<&T>) -> bool {
    next.is_some_and(|next| current != base && current != next)
}

fn business_typed_conflict(
    current: &crate::business::BusinessSettingsSnapshot,
    base: &crate::business::BusinessSettingsSnapshot,
    patch: &crate::business::BusinessSettingsPatch,
) -> bool {
    typed_field_conflict(&current.provider, &base.provider, patch.provider.as_ref())
        || typed_field_conflict(&current.mimo_concurrency, &base.mimo_concurrency, patch.mimo_concurrency.as_ref())
        || typed_field_conflict(&current.mimo_rpm, &base.mimo_rpm, patch.mimo_rpm.as_ref())
        || typed_field_conflict(&current.qwen_concurrency, &base.qwen_concurrency, patch.qwen_concurrency.as_ref())
        || typed_field_conflict(&current.qwen_rpm, &base.qwen_rpm, patch.qwen_rpm.as_ref())
        || typed_field_conflict(&current.mcp_enabled, &base.mcp_enabled, patch.mcp_enabled.as_ref())
        || patch.qwen.as_ref().is_some_and(|patch| {
            typed_field_conflict(&current.qwen.speaker_diarization_enabled, &base.qwen.speaker_diarization_enabled, patch.speaker_diarization_enabled.as_ref())
                || typed_field_conflict(&current.qwen.keep_dialect, &base.qwen.keep_dialect, patch.keep_dialect.as_ref())
                || typed_field_conflict(&current.qwen.vocabulary, &base.qwen.vocabulary, patch.vocabulary.as_ref())
                || typed_field_conflict(&current.qwen.vocabulary_id, &base.qwen.vocabulary_id, patch.vocabulary_id.as_ref())
                || typed_field_conflict(&current.qwen.context, &base.qwen.context, patch.context.as_ref())
        })
}

fn apply_business_typed_patch(
    doc: &mut SettingsDocument,
    patch: &crate::business::BusinessSettingsPatch,
    qwen_key: Option<SecretString>,
) -> Result<(), String> {
    let old_key = Zeroizing::new(
        doc.credentials.qwen_key().map(|key| key.expose().to_owned()).unwrap_or_default(),
    );
    if let Some(secret) = &qwen_key {
        validate_qwen_key(secret.expose())?;
    }
    if let Some(provider) = &patch.provider { doc.business.provider.clone_from(provider); }
    if let Some(concurrency) = patch.mimo_concurrency { doc.business.mimo_concurrency = concurrency; }
    if let Some(rpm) = patch.mimo_rpm { doc.business.mimo_rpm = rpm; }
    if let Some(concurrency) = patch.qwen_concurrency { doc.business.qwen_concurrency = concurrency; }
    if let Some(rpm) = patch.qwen_rpm { doc.business.qwen_rpm = rpm; }
    if let Some(enabled) = patch.mcp_enabled { doc.business.mcp_enabled = enabled; }
    if let Some(qwen) = &patch.qwen {
        let options = &mut doc.business.qwen;
        if let Some(value) = qwen.speaker_diarization_enabled { options.speaker_diarization_enabled = value; }
        if let Some(value) = qwen.keep_dialect { options.keep_dialect = value; }
        if let Some(value) = &qwen.vocabulary { options.vocabulary.clone_from(value); }
        if let Some(value) = &qwen.vocabulary_id { options.vocabulary_id.clone_from(value); }
        if let Some(value) = &qwen.context { options.context.clone_from(value); }
    }
    if let Some(secret) = qwen_key {
        if old_key.as_str() != secret.expose() {
            doc.qwen_key_revision = doc.qwen_key_revision.wrapping_add(1);
        }
        doc.credentials.set_qwen_key(secret);
    }
    Ok(())
}

fn business_conflict(current: &Value, base: &Value, patch: &Value) -> bool {
    patch.as_object().is_none_or(|fields| {
        fields.iter().any(|(key, next)| {
            if key == "qwen_key" {
                return current["qwen_key_revision"] != base["qwen_key_revision"];
            }
            if key == "qwen" {
                return business_conflict(&current[key], &base[key], next);
            }
            current[key] != base[key] && current[key] != *next
        })
    })
}

fn zeroize_business_patch(patch: &mut Value) {
    use zeroize::Zeroize;
    if let Some(Value::String(key)) = patch
        .as_object_mut()
        .and_then(|fields| fields.get_mut("qwen_key"))
    {
        key.zeroize();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_debug_and_snapshots_never_contain_plaintext() {
        let secret = SecretString::new("sentinel-secret".into());
        assert!(!format!("{secret:?}").contains("sentinel-secret"));
        let credentials = Credentials {
            qwen_key: Some(secret),
            ..Default::default()
        };
        let status = serde_json::to_string(&credentials.status()).unwrap();
        assert!(!status.contains("sentinel-secret"));
        assert!(status.contains("qwenConfigured"));
    }

    #[test]
    fn business_key_revision_conflicts_on_rotation() {
        let current = serde_json::json!({"qwen_key_revision": 5});
        let base = serde_json::json!({"qwen_key_revision": 4});
        let patch = serde_json::json!({"qwen_key": "replacement"});
        assert!(business_conflict(&current, &base, &patch));
    }

    fn test_paths(tag: &str) -> (Paths, TestDirectory) {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let root = std::env::temp_dir().join(format!(
            "tinggao_settings_test_{}_{}_{}_{}",
            tag,
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos(),
        ));
        std::fs::create_dir_all(&root).unwrap();
        let paths = Paths {
            config: root.clone(),
            log: root.join("logs"),
            resources: root.clone(),
        };
        (paths, TestDirectory(root))
    }

    struct TestDirectory(std::path::PathBuf);

    impl Drop for TestDirectory {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn default_config_passes_validation() {
        assert!(validate_config(&AppConfig::default()).is_ok());
    }

    #[test]
    fn invalid_theme_is_rejected() {
        let config = AppConfig {
            theme: "neon".into(),
            ..Default::default()
        };
        assert!(validate_config(&config).is_err());
    }

    #[test]
    fn invalid_slice_seconds_are_rejected() {
        let config = AppConfig {
            slice_seconds: 0,
            ..Default::default()
        };
        assert!(validate_config(&config).is_err());
    }

    #[test]
    fn unknown_asr_provider_is_rejected() {
        let config = AppConfig {
            asr_provider: "unknown-provider".into(),
            ..Default::default()
        };
        assert!(validate_config(&config).is_err());
    }

    #[test]
    fn custom_provider_requires_id_name_and_models() {
        let mut custom = CustomProvider {
            id: String::new(),
            name: "Local".into(),
            base_url: String::new(),
            models: vec!["model".into()],
        };
        assert!(validate_custom_provider(&custom).is_err());

        custom.id = "local".into();
        custom.name.clear();
        assert!(validate_custom_provider(&custom).is_err());

        custom.name = "Local".into();
        custom.models.clear();
        assert!(validate_custom_provider(&custom).is_err());
    }

    #[test]
    fn custom_provider_rejects_reserved_id_prefix() {
        let custom = CustomProvider {
            id: "custom_local".into(),
            name: "Local".into(),
            base_url: String::new(),
            models: vec!["model".into()],
        };
        assert!(validate_custom_provider(&custom).is_err());
    }

    #[test]
    fn stale_polish_provider_selections_fall_back_to_default() {
        for polish_provider in ["removed-provider", "custom_missing"] {
            let mut config = AppConfig {
                polish_provider: polish_provider.into(),
                polish_model: "removed-model".into(),
                ..Default::default()
            };
            normalize_polish_config(&mut config);
            assert_eq!(config.polish_provider, provider::BAILIAN);
            let default = provider::get_providers()
                .into_iter()
                .find(|item| item.id == provider::BAILIAN)
                .unwrap();
            assert!(default.chat_models.contains(&config.polish_model));
        }
    }

    #[test]
    fn business_validation_rejects_invalid_provider_and_limits() {
        let mut doc = SettingsDocument::default_doc();
        doc.business.provider = "unsupported".into();
        assert!(validate_business(&doc).is_err());

        let assert_invalid = |mutate: fn(&mut BusinessSettings)| {
            let mut doc = SettingsDocument::default_doc();
            mutate(&mut doc.business);
            assert!(validate_business(&doc).is_err());
        };
        assert_invalid(|business| business.mimo_concurrency = 0);
        assert_invalid(|business| business.mimo_concurrency = crate::constants::MIMO_ASR_MAX_CONCURRENT + 1);
        assert_invalid(|business| business.mimo_rpm = 0);
        assert_invalid(|business| business.mimo_rpm = crate::constants::MIMO_ASR_RPM_LIMIT + 1);
        assert_invalid(|business| business.qwen_concurrency = 0);
        assert_invalid(|business| business.qwen_concurrency = crate::constants::QWEN_ASR_MAX_CONCURRENT + 1);
        assert_invalid(|business| business.qwen_rpm = 0);
        assert_invalid(|business| business.qwen_rpm = crate::constants::QWEN_ASR_RPM_LIMIT + 1);

        let mut doc = SettingsDocument::default_doc();
        doc.business.mimo_concurrency = crate::constants::MIMO_ASR_MAX_CONCURRENT;
        doc.business.mimo_rpm = crate::constants::MIMO_ASR_RPM_LIMIT;
        doc.business.qwen_concurrency = crate::constants::QWEN_ASR_MAX_CONCURRENT;
        doc.business.qwen_rpm = crate::constants::QWEN_ASR_RPM_LIMIT;
        assert!(validate_business(&doc).is_ok());
    }

    #[test]
    fn enabled_mcp_no_longer_requires_a_workspace() {
        let mut doc = SettingsDocument::default_doc();
        doc.business.mcp_enabled = true;
        assert!(validate_business(&doc).is_ok());
    }

    #[test]
    fn qwen_key_validation_rejects_malformed_values() {
        assert!(validate_qwen_key("valid-Key_123").is_ok());
        assert!(validate_qwen_key("key with spaces").is_err());
        assert!(validate_qwen_key("key*value").is_err());
        assert!(validate_qwen_key("密钥").is_err());
        assert!(validate_qwen_key(&"a".repeat(4097)).is_err());
    }

    #[tokio::test]
    async fn provider_key_is_encrypted_and_snapshots_only_expose_status() {
        let (paths, _temp) = test_paths("provider-key");
        let repo = SettingsRepository::init(&paths);
        let secret = "sentinel-provider-secret";
        let snapshot = repo
            .set_provider_key(
                0,
                "mimo-api".into(),
                SecretString::new(secret.into()),
            )
            .await
            .unwrap();

        assert!(snapshot.credentials.provider_keys["mimo-api"]);
        assert!(!serde_json::to_string(&snapshot).unwrap().contains(secret));
        let disk = std::fs::read_to_string(cfg::config_path(&paths)).unwrap();
        assert!(!disk.contains(secret));

        let reloaded = SettingsRepository::init(&paths).runtime_settings();
        assert_eq!(
            reloaded
                .credentials
                .provider_key("mimo-api")
                .unwrap()
                .expose(),
            secret
        );
    }

    #[tokio::test]
    async fn future_settings_schema_remains_read_only_and_unchanged() {
        let (paths, _temp) = test_paths("future-schema");
        let path = cfg::config_path(&paths);
        let mut future = SettingsDocument::default_doc();
        future.schema_version = SETTINGS_SCHEMA_VERSION + 1;
        persist_document(&path, &future).unwrap();
        let before = std::fs::read(&path).unwrap();

        let repo = SettingsRepository::init(&paths);
        let error = repo.set_theme(0, "dark".into()).await.unwrap_err();
        assert_eq!(error.code, "VALIDATION");
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }

    fn encrypted_document(value: &Value) -> String {
        let plaintext = Zeroizing::new(serde_json::to_vec(value).unwrap());
        let ciphertext = crate::dpapi::encrypt(&plaintext).unwrap();
        crate::base64::base64_encode(&ciphertext)
    }

    #[test]
    fn business_patch_rejects_removed_connection_workspace_and_sse_fields() {
        for removed in ["region", "workspace_id", "base_url", "sse", "language_hints"] {
            let mut doc = SettingsDocument::default_doc();
            let mut patch = serde_json::json!({"qwen": {}});
            patch["qwen"]
                .as_object_mut()
                .unwrap()
                .insert(removed.into(), serde_json::json!("ignored"));
            assert!(apply_business_patch(&mut doc, &mut patch, None).is_err());
        }
        for removed in ["workspace", "output_dir"] {
            let mut doc = SettingsDocument::default_doc();
            let mut patch = serde_json::json!({});
            patch
                .as_object_mut()
                .unwrap()
                .insert(removed.into(), serde_json::json!("C:/"));
            assert!(apply_business_patch(&mut doc, &mut patch, None).is_err());
        }
    }

    #[test]
    fn legacy_shared_limits_migrate_to_independent_model_limits() {
        let defaults = serde_json::json!({
            "schema_version": SETTINGS_SCHEMA_VERSION,
            "revision": 3,
            "business": {"provider": "qwen", "concurrency": 8, "rpm": 90}
        });
        let doc = decode_document(&encrypted_document(&defaults)).unwrap();
        assert_eq!(doc.business.mimo_concurrency, crate::constants::MIMO_ASR_MAX_CONCURRENT);
        assert_eq!(doc.business.mimo_rpm, crate::constants::MIMO_ASR_RPM_LIMIT);
        assert_eq!(doc.business.qwen_concurrency, crate::constants::QWEN_ASR_DEFAULT_CONCURRENT);
        assert_eq!(doc.business.qwen_rpm, crate::constants::QWEN_ASR_RPM_LIMIT);
        let serialized = serde_json::to_value(&doc).unwrap();
        assert!(serialized["business"].get("concurrency").is_none());
        assert!(serialized["business"].get("rpm").is_none());

        let custom = serde_json::json!({
            "schema_version": SETTINGS_SCHEMA_VERSION,
            "revision": 4,
            "business": {"provider": "mimo", "concurrency": 4, "rpm": 30}
        });
        let doc = decode_document(&encrypted_document(&custom)).unwrap();
        assert_eq!(doc.business.mimo_concurrency, 4);
        assert_eq!(doc.business.mimo_rpm, 30);
        assert_eq!(doc.business.qwen_concurrency, 4);
        assert_eq!(doc.business.qwen_rpm, 30);
    }

    #[tokio::test]
    async fn typed_business_patch_updates_provider_limits_independently() {
        let (paths, _temp) = test_paths("independent-limits");
        let repo = SettingsRepository::init(&paths);
        let base = repo.business_snapshot_typed();
        let patch: crate::business::BusinessSettingsPatch =
            serde_json::from_value(serde_json::json!({"qwen_concurrency": 20, "qwen_rpm": 300}))
                .unwrap();
        assert!(!patch.is_empty());
        let snapshot = repo.update_business_typed(Some(base.clone()), patch, None).unwrap();
        assert_eq!(snapshot.qwen_concurrency, 20);
        assert_eq!(snapshot.qwen_rpm, 300);
        assert_eq!(snapshot.mimo_concurrency, base.mimo_concurrency);
        assert_eq!(snapshot.mimo_rpm, base.mimo_rpm);
        assert!(serde_json::from_value::<crate::business::BusinessSettingsPatch>(
            serde_json::json!({"concurrency": 2})
        )
        .is_err());
        assert!(serde_json::from_value::<crate::business::BusinessSettingsPatch>(
            serde_json::json!({"rpm": 60})
        )
        .is_err());
    }

    #[test]
    fn legacy_connection_workspace_and_sse_fields_are_stripped_when_decoding() {
        let legacy = serde_json::json!({
            "schema_version": SETTINGS_SCHEMA_VERSION,
            "revision": 9,
            "business": {
                "workspace": "C:/old-workspace",
                "output_dir": "C:/old-output",
                "qwen": {
                    "region": "ap-southeast-1",
                    "workspace_id": "ws-test",
                    "base_url": "https://ws-test.ap-southeast-1.maas.aliyuncs.com/api/v1",
                    "keep_dialect": true,
                    "sse": false,
                    "language_hints": ["zh"]
                }
            }
        });
        let doc = decode_document(&encrypted_document(&legacy)).unwrap();
        assert_eq!(doc.revision, 9);
        assert!(doc.business.qwen.keep_dialect);
        let serialized = serde_json::to_value(&doc).unwrap();
        for field in ["workspace", "output_dir"] {
            assert!(serialized["business"].get(field).is_none());
        }
        for field in ["region", "workspace_id", "base_url", "sse", "language_hints"] {
            assert!(serialized["business"]["qwen"].get(field).is_none());
        }

        let unknown = serde_json::json!({
            "schema_version": SETTINGS_SCHEMA_VERSION,
            "business": {"qwen": {"endpoint": "https://example.com"}}
        });
        assert!(matches!(
            decode_document(&encrypted_document(&unknown)),
            Err(LoadError::Corrupt)
        ));
    }

    #[tokio::test]
    async fn legacy_qwen_connection_fields_load_and_allow_saving() {
        let (paths, _temp) = test_paths("legacy-qwen");
        let legacy = serde_json::json!({
            "schema_version": SETTINGS_SCHEMA_VERSION,
            "revision": 4,
            "business": {
                "workspace": "C:/old-workspace",
                "output_dir": "C:/old-output",
                "qwen": {
                    "region": "cn-beijing",
                    "workspace_id": "ws-old",
                    "base_url": "https://ws-old.cn-beijing.maas.aliyuncs.com/api/v1",
                    "vocabulary_id": "v1",
                    "sse": false,
                    "language_hints": ["zh", "en"]
                }
            },
            "credentials": {"qwen_key": "test-key"}
        });
        std::fs::write(cfg::config_path(&paths), encrypted_document(&legacy)).unwrap();
        let repo = SettingsRepository::init(&paths);
        let snapshot = repo.snapshot().await;
        assert!(snapshot.notice.is_none());
        assert_eq!(snapshot.revision, 4);
        assert!(snapshot.credentials.qwen_configured);
        let runtime = repo.runtime_settings();
        assert_eq!(runtime.business.qwen.vocabulary_id, "v1");
        assert!(runtime.business.qwen.language_hints.is_empty());
        assert_eq!(runtime.credentials.qwen_key().unwrap().expose(), "test-key");
        repo.set_theme(4, "dark".into()).await.unwrap();
    }

    #[tokio::test]
    async fn future_settings_schema_with_legacy_fields_stays_readable() {
        let (paths, _temp) = test_paths("future-legacy");
        let path = cfg::config_path(&paths);
        let mut future = serde_json::to_value(SettingsDocument::default_doc()).unwrap();
        future["schema_version"] = serde_json::json!(SETTINGS_SCHEMA_VERSION + 1);
        future["business"]["workspace"] = serde_json::json!("C:/old-workspace");
        future["business"]["output_dir"] = serde_json::json!("C:/old-output");
        future["business"]["qwen"]["region"] = serde_json::json!("cn-beijing");
        future["business"]["qwen"]["workspace_id"] = serde_json::json!("ws-future");
        future["business"]["qwen"]["base_url"] =
            serde_json::json!("https://ws-future.cn-beijing.maas.aliyuncs.com/api/v1");
        future["business"]["qwen"]["sse"] = serde_json::json!(false);
        future["business"]["qwen"]["language_hints"] = serde_json::json!(["zh"]);
        std::fs::write(&path, encrypted_document(&future)).unwrap();
        let before = std::fs::read(&path).unwrap();
        let repo = SettingsRepository::init(&paths);
        let snapshot = repo.snapshot().await;
        assert!(snapshot
            .notice
            .as_deref()
            .is_some_and(|notice| notice.contains("较新版本")));
        let error = repo.set_theme(0, "dark".into()).await.unwrap_err();
        assert_eq!(error.code, "VALIDATION");
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }
}
