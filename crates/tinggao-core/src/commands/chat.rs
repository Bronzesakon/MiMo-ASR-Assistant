//! 规整/聊天域命令（清单 B-11 自 lib.rs 拆出）。
//! P2-04：规整错误与转写错误分离；P2-05：取消有终态事件与确认结果。

use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use crate::AppState;

use crate::api;
use crate::provider::BAILIAN_QWEN;
use crate::state::{
    finish_task, CommandError, PolishErrorPayload, TaggedEmitter, TaskEntry,
    TaskEventPayload, TaskOperation,
};
use crate::{cancel, prompt};

use super::StartChatRequest;

// 内置百炼不接收客户端地址或密钥；自定义服务商可以使用同名模型。
fn is_bailian(params: &super::ApiParams) -> bool {
    params.model == BAILIAN_QWEN && params.base_url.is_empty() && params.api_key.expose().is_empty()
}

fn bailian_config(settings: crate::business::Settings) -> Result<api::ApiConfig, String> {
    if settings.qwen_key.expose().trim().is_empty() {
        return Err("请先配置百炼 API Key".into());
    }
    // 只使用固定官方兼容接口地址，不接受用户输入。
    let base_url = settings.qwen.chat_base_url()?;
    Ok(api::ApiConfig {
        base_url,
        api_key: settings.qwen_key,
        model: BAILIAN_QWEN.to_string(),
        language: None,
    })
}

fn resolve_chat_config(
    api_params: super::ApiParams,
    load_settings: impl FnOnce() -> Result<crate::business::Settings, String>,
) -> Result<(bool, api::ApiConfig), String> {
    if is_bailian(&api_params) {
        let settings = load_settings().map_err(|_| "无法读取百炼账号设置".to_string())?;
        let config = bailian_config(settings)?;
        Ok((true, config))
    } else {
        Ok((false, api_params.into()))
    }
}

/// 流式聊天文本（携带 file_id 做事件隔离，含日志）
pub async fn start_chat(
    handle: std::sync::Arc<AppState>,
    request: StartChatRequest,
    run_id: String,
) -> Result<u64, CommandError> {
    let StartChatRequest {
        file_id,
        system_prompt,
        user_text,
        audio_data_url,
        api_params,
        response_format,
        file_name,
    } = request;
    crate::info!(
        "[{}] start_chat 开始: 模型={}, 文本长度={}",
        file_name,
        api_params.model,
        user_text.len()
    );

    let (bailian, config) = resolve_chat_config(api_params, || crate::business::load(&handle))
        .map_err(|e| CommandError::new("CHAT_CONFIG", e))?;
    let limiter = &handle.chat;
    let registry = &handle.registry;

    // 注册规整任务，后端生成代际
    let token = cancel::CancelToken::new();
    let pause_flag = Arc::new(AtomicBool::new(false));
    let mut entry = TaskEntry::new(token.clone(), pause_flag.clone());
    entry.operation = TaskOperation::Polish;
    entry.run_id = run_id.clone();
    let generation = entry.generation;
    registry
        .try_register(&file_id, entry)
        .await
        .map_err(|e| CommandError::new("REGISTER", e))?;

    // 获取 Chat 并发许可
    let _permit = match limiter.0.acquire_permit(&token).await {
        Ok(p) => p,
        Err(_) => {
            finish_task(registry, &file_id, generation, false).await;
            crate::info!("[{}] start_chat 排队等待许可时已取消", file_name);
            // 取消终态事件（P2-05）
            let _ = handle.task_event(crate::state::TaskEvent::new(
                file_id.clone(),
                TaskOperation::Polish,
                run_id.clone(),
                generation,
                crate::state::next_task_event_sequence(),
                TaskEventPayload::Cancelled,
            ));
            return Ok(generation);
        }
    };

    let template = prompt::PromptTemplate {
        system: system_prompt,
        user_prefix: String::new(),
        user_suffix: String::new(),
    };
    let final_system_prompt = prompt::build_prompt(&template, "");

    let tagged_emitter = TaggedEmitter::new(
        handle.clone(),
        &file_id,
        TaskOperation::Polish,
        &run_id,
        generation,
    );

    match api::chat_with_retry(api::ChatRequest {
        bailian,
        system_prompt: &final_system_prompt,
        user_text: &user_text,
        audio_data_url: audio_data_url.as_deref(),
        config: &config,
        response_format: response_format.as_deref(),
        emitter: &tagged_emitter,
        cancel: &token,
        limiter: Some(&limiter.0),
    })
    .await
    {
        Ok(()) => {}
        Err(e) if e.is_cancelled() => {
            finish_task(registry, &file_id, generation, false).await;
            crate::info!("[{}] start_chat 已取消", file_name);
            // 取消终态事件（P2-05）
            let _ = handle.task_event(crate::state::TaskEvent::new(
                file_id.clone(),
                TaskOperation::Polish,
                run_id.clone(),
                generation,
                crate::state::next_task_event_sequence(),
                TaskEventPayload::Cancelled,
            ));
            return Ok(generation);
        }
        Err(e) => {
            finish_task(registry, &file_id, generation, false).await;
            let error_text = api::sanitize_error_text(&e.to_string(), 500, Some(config.api_key.expose()));
            crate::error!(
                "[{}] start_chat 最终失败: {} (模型={}, 文本长度={})",
                file_id,
                error_text,
                config.model,
                user_text.len()
            );
            // P2-04：规整失败与转写失败分离；与转写一致保存脱敏后的具体错误详情
            let _ = handle.task_event(crate::state::TaskEvent::new(
                file_id.clone(),
                TaskOperation::Polish,
                run_id.clone(),
                generation,
                crate::state::next_task_event_sequence(),
                TaskEventPayload::from(PolishErrorPayload {
                    error: error_text.clone(),
                    retryable: e.is_retryable(),
                }),
            ));
            return Err(CommandError::new("CHAT_ERR", error_text));
        }
    }

    finish_task(registry, &file_id, generation, false).await;

    if token.is_cancelled() {
        crate::info!("[{}] start_chat 已取消", file_name);
        return Ok(generation);
    }

    let _ = handle.task_event(crate::state::TaskEvent::new(
        file_id.clone(),
        TaskOperation::Polish,
        run_id.clone(),
        generation,
        crate::state::next_task_event_sequence(),
        TaskEventPayload::Completed(None),
    ));
    crate::info!("[{}] start_chat 完成", file_name);
    Ok(generation)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::business::Settings;

    #[test]
    fn bailian_route_is_distinct_from_custom_models() {
        let mut params = super::super::ApiParams {
            base_url: String::new(),
            api_key: crate::config_store::SecretString::new(String::new()),
            model: BAILIAN_QWEN.into(),
            language: None,
            language_hints: Vec::new(),
        };
        assert!(is_bailian(&params));
        params.base_url = "https://example.com/v1".into();
        assert!(!is_bailian(&params));
        params.base_url.clear();
        params.api_key = crate::config_store::SecretString::new("custom-key".into());
        assert!(!is_bailian(&params));
    }

    #[test]
    fn bailian_uses_only_official_endpoint_and_business_key() {
        let settings = Settings::default();
        assert!(bailian_config(settings).is_err());
        let settings = Settings { qwen_key: crate::config_store::SecretString::new("test-key".into()), ..Default::default() };
        let cfg = bailian_config(settings).unwrap();
        assert_eq!(cfg.model, "qwen3.8-flash");
        assert_eq!(cfg.api_key.expose(), "test-key");
        assert_eq!(cfg.base_url, "https://maas.qianwenaiapi.com/compatible-mode/v1");
        assert_eq!(cfg.base_url, crate::qwen::CHAT_BASE_URL);
    }

    #[test]
    fn configured_bailian_task_params_resolve_to_official_chat_base_url() {
        let params = crate::queue::qwen_task_params(
            true,
            &crate::config_store::SecretString::new("test-key".into()),
            &[],
        )
        .unwrap();
        assert!(is_bailian(&params));
        let (bailian, cfg) = resolve_chat_config(params, || Ok(Settings {
            qwen_key: crate::config_store::SecretString::new("test-key".into()),
            ..Default::default()
        }))
        .unwrap();
        assert!(bailian);
        assert_eq!(cfg.base_url, crate::qwen::CHAT_BASE_URL);
        assert_eq!(cfg.model, BAILIAN_QWEN);
        assert_eq!(cfg.api_key.expose(), "test-key");
    }

    #[test]
    fn empty_bailian_key_fails_before_request() {
        let params = crate::queue::qwen_task_params(
            true,
            &crate::config_store::SecretString::new("test-key".into()),
            &[],
        )
        .unwrap();
        let error = resolve_chat_config(params, || Ok(Settings::default())).unwrap_err();
        assert_eq!(error, "请先配置百炼 API Key");
    }
}
