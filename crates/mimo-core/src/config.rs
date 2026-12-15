//! 应用配置数据模型与持久化路径。

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use crate::Paths;

/// 自定义 OpenAI 兼容服务商的非敏感配置；API Key 统一保存在凭据容器中。
#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct CustomProvider {
    pub id: String,
    pub name: String,
    pub base_url: String,
    pub models: Vec<String>,
}

impl std::fmt::Debug for CustomProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CustomProvider")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("base_url", &"<redacted>")
            .field("models", &self.models)
            .finish()
    }
}

/// 对 UI 开放的非敏感配置。所有服务商凭据均存放在 Credentials 中。
#[derive(Serialize, Deserialize, Clone)]
#[serde(default, deny_unknown_fields)]
pub struct AppConfig {
    pub transcription_model: String,
    pub polish_model: String,
    pub theme: String,
    #[serde(default = "default_true")]
    pub logging_enabled: bool,
    pub asr_provider: String,
    pub polish_provider: String,
    #[serde(default = "default_slice_seconds")]
    pub slice_seconds: u32,
    pub custom_providers: Vec<CustomProvider>,
}

impl std::fmt::Debug for AppConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppConfig")
            .field("transcription_model", &self.transcription_model)
            .field("polish_model", &self.polish_model)
            .field("theme", &self.theme)
            .field("logging_enabled", &self.logging_enabled)
            .field("asr_provider", &self.asr_provider)
            .field("polish_provider", &self.polish_provider)
            .field("slice_seconds", &self.slice_seconds)
            .field("custom_providers", &self.custom_providers)
            .finish()
    }
}

fn default_true() -> bool {
    true
}

fn default_slice_seconds() -> u32 {
    crate::constants::DEFAULT_SLICE_SECONDS
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            transcription_model: "mimo-v2.5-asr".to_string(),
            polish_model: crate::provider::BAILIAN_QWEN.to_string(),
            theme: "system".to_string(),
            logging_enabled: true,
            asr_provider: "mimo-api".to_string(),
            polish_provider: crate::provider::BAILIAN.to_string(),
            slice_seconds: crate::constants::DEFAULT_SLICE_SECONDS,
            custom_providers: Vec::new(),
        }
    }
}

/// 新版设置仓库目录。Paths::installed 将根目录定位到
/// %APPDATA%\\com.mimo.asr.assistant。
pub fn config_dir(handle: &Paths) -> PathBuf {
    handle.config.clone()
}

/// 整份设置文档以 DPAPI 加密后保存在此文件中。
pub fn config_path(handle: &Paths) -> PathBuf {
    config_dir(handle).join("settings.v2.dpapi")
}

pub fn log_dir_for(handle: &Paths) -> PathBuf {
    handle.log.clone()
}

/// 原子写：旧文件先进入备份，再以临时文件替换主文件。
pub fn atomic_write_text(path: &Path, content: &str) -> std::io::Result<()> {
    crate::atomic::atomic_write_text_with_backup(path, content)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_config_and_custom_provider_have_no_credential_fields() {
        let config = AppConfig {
            custom_providers: vec![CustomProvider {
                id: "local".into(),
                name: "本地服务".into(),
                base_url: "https://example.com/v1".into(),
                models: vec!["m1".into()],
            }],
            ..Default::default()
        };
        let value = serde_json::to_value(&config).unwrap();
        assert!(value.get("api_key").is_none());
        assert!(value.get("base_url").is_none());
        assert!(value.get("provider_keys").is_none());
        assert!(value["custom_providers"][0].get("api_key").is_none());
    }

    #[test]
    fn debug_redacts_custom_provider_url() {
        let provider = CustomProvider {
            id: "local".into(),
            name: "local".into(),
            base_url: "https://user:password@example.com/v1?key=secret".into(),
            models: vec!["m1".into()],
        };
        let debug = format!("{provider:?}");
        assert!(!debug.contains("password"));
        assert!(!debug.contains("secret"));
    }
}
