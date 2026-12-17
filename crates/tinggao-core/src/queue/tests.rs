use super::*;

#[test]
fn manual_and_mcp_share_fifo_and_deduplicate_paths() {
    let mut q = Queue { files: vec![], pending: VecDeque::new(), running: vec![], limit: 1 };
    let manual = q.admit_items(&[AdmissionItem {
        id: None, path: "C:/音频/A.wav".into(), output_dir: None, language_hints: None, size: 0, duration: 0.0,
    }], TaskSource::Manual).unwrap();
    assert!(q.pending.is_empty());
    q.enqueue(0, false, None).unwrap();
    let manual_id = manual[0].summary.id.clone();
    let rows = q.admit_items(&[
        AdmissionItem { id: Some("copy".into()), path: r"c:\音频\a.WAV".into(), output_dir: Some("C:/out".into()), language_hints: None, size: 0, duration: 0.0 },
        AdmissionItem { id: Some("b".into()), path: "C:/音频/b.wav".into(), output_dir: Some("C:/out".into()), language_hints: None, size: 0, duration: 0.0 },
        AdmissionItem { id: Some("c".into()), path: "C:/音频/c.wav".into(), output_dir: Some("C:/out".into()), language_hints: None, size: 0, duration: 0.0 },
    ], TaskSource::Mcp).unwrap();
    assert_eq!(rows[0].duplicate, Some(true));
    assert_eq!(rows[0].summary.id, manual_id);
    assert_eq!(q.files.len(), 3);
    assert!(q.enqueue(0, false, None).is_err());
    let first = q.pending.pop_front().unwrap();
    assert_eq!(first.id, manual_id);
    q.files[0].status = Some(TaskStatus::Paused);
    assert!(q.enqueue(0, false, None).is_err());
    q.enqueue(0, true, None).unwrap();
    assert_eq!(q.pending.pop_front().unwrap().id, "b");
    assert_eq!(q.pending.pop_front().unwrap().id, "c");
    let last = q.pending.pop_front().unwrap();
    assert!(last.resume);
    assert_eq!(last.id, first.id);
}

#[test]
fn missing_duration_backfill_only_targets_records_without_result_or_duration() {
    let mut manual = TaskRecord::admitted("a".into(), TaskSource::Manual, "a.m4a".into(), "C:/a.m4a".into(), 0, 0.0, None, None);
    assert!(needs_duration_backfill(&manual));
    manual.duration = Some(12.5);
    assert!(!needs_duration_backfill(&manual));
    manual.duration = Some(0.0);
    manual.flash = Some(FlashSnapshot::default());
    assert!(!needs_duration_backfill(&manual));
}

#[test]
fn mailbox_rejects_old_runs_and_preserves_terminal_text() {
    let mut m = Mail { run: "run".into(), ..Default::default() };
    let mut event = crate::state::TaskEvent::new(
        "a",
        crate::state::TaskOperation::Transcription,
        "run",
        4,
        1,
        crate::state::TaskEventPayload::Chunk("甲".into()),
    );
    assert!(m.accept_event(&event));
    assert!(!m.accept_event(&event));
    event.sequence = 2;
    let mut stale = event.clone();
    stale.schema_version = 2;
    assert!(!m.accept_event(&stale));
    stale = event.clone();
    stale.run_id = "old".into();
    assert!(!m.accept_event(&stale));
    stale = event.clone();
    stale.operation = crate::state::TaskOperation::Polish;
    assert!(!m.accept_event(&stale));
    stale = event.clone();
    stale.generation = 3;
    assert!(!m.accept_event(&stale));
    event.payload = crate::state::TaskEventPayload::Chunk("乙".into());
    assert!(m.accept_event(&event));
    assert_eq!(m.delta, "甲乙");
    event.sequence = 3;
    event.payload = crate::state::TaskEventPayload::Completed(Some("完整原文".into()));
    assert!(m.accept_event(&event));
    event.sequence = 4;
    event.payload = crate::state::TaskEventPayload::Failed(
        crate::state::TaskFailurePayload::Transcription(
            crate::state::TranscriptionErrorPayload {
                error: "服务端原始错误不得写入任务记录".into(),
                retryable: true,
                checkpoint_valid: false,
            },
        ),
    );
    assert!(!m.accept_event(&event));
    let mut file = TaskRecord::admitted("a".into(), TaskSource::Manual, "a.wav".into(), "C:/a.wav".into(), 0, 0.0, None, None);
    file.transcription = Some("甲乙".into());
    file.finish(m);
    assert_eq!(file.current_status(), TaskStatus::Completed);
    assert_eq!(file.transcription.as_deref(), Some("完整原文"));

    let mut failed_mail = Mail { run: "failed".into(), ..Default::default() };
    let failure = crate::state::TaskEvent::new(
        "b",
        crate::state::TaskOperation::Transcription,
        "failed",
        2,
        1,
        crate::state::TaskEventPayload::Failed(
            crate::state::TaskFailurePayload::Transcription(
                crate::state::TranscriptionErrorPayload {
                    error: "HTTP 错误: 400: Flash 参数或音频无效 [code=InvalidParameter; message=bad audio]".into(),
                    retryable: true,
                    checkpoint_valid: false,
                },
            ),
        ),
    );
    assert!(failed_mail.accept_event(&failure));
    let mut failed = TaskRecord::admitted("b".into(), TaskSource::Manual, "b.wav".into(), "C:/b.wav".into(), 0, 0.0, None, None);
    failed.finish(failed_mail);
    assert_eq!(failed.current_status(), TaskStatus::Failed);
    assert_eq!(failed.error.as_deref(), Some("HTTP 错误: 400: Flash 参数或音频无效 [code=InvalidParameter; message=bad audio]"));

    let mut paused_mail = Mail { run: "paused".into(), ..Default::default() };
    let paused = crate::state::TaskEvent::new(
        "c",
        crate::state::TaskOperation::Transcription,
        "paused",
        3,
        1,
        crate::state::TaskEventPayload::Paused(crate::state::PauseCheckpoint {
            last_completed: 2,
            total_slices: 4,
        }),
    );
    assert!(paused_mail.accept_event(&paused));
    let mut paused = TaskRecord::admitted("c".into(), TaskSource::Manual, "c.wav".into(), "C:/c.wav".into(), 0, 0.0, None, None);
    paused.finish(paused_mail);
    assert_eq!(paused.current_status(), TaskStatus::Paused);
    assert_eq!(paused.progress, Some(50));
}

#[test]
fn invalid_pause_checkpoint_does_not_mark_task_paused() {
    let mut mail = Mail { run: "paused".into(), ..Default::default() };
    let event = crate::state::TaskEvent::new(
        "a",
        crate::state::TaskOperation::Transcription,
        "paused",
        1,
        1,
        crate::state::TaskEventPayload::Paused(crate::state::PauseCheckpoint {
            last_completed: 5,
            total_slices: 4,
        }),
    );
    assert!(mail.accept_event(&event));
    let mut file = TaskRecord::admitted("a".into(), TaskSource::Manual, "a.wav".into(), "C:/a.wav".into(), 0, 0.0, None, None);
    file.finish(mail);
    assert_eq!(file.current_status(), TaskStatus::Failed);
}

#[test]
fn polish_failure_keeps_retry_state_and_shows_sanitized_error_detail() {
    let mut mail = Mail { run: "polish".into(), polish: true, ..Default::default() };
    let event = crate::state::TaskEvent::new(
        "a",
        crate::state::TaskOperation::Polish,
        "polish",
        1,
        1,
        crate::state::TaskEventPayload::Failed(
            crate::state::TaskFailurePayload::Polish(crate::state::PolishErrorPayload {
                error: "HTTP 错误: 400: 百炼规整请求失败 [code=data_inspection_failed; message=Input text data may contain inappropriate content.]\n第二行".into(),
                retryable: false,
            }),
        ),
    );
    assert!(mail.accept_event(&event));
    let mut file = TaskRecord::admitted("a".into(), TaskSource::Manual, "a.wav".into(), "C:/a.wav".into(), 0, 0.0, None, None);
    file.finish(mail);
    assert_eq!(file.current_status(), TaskStatus::Completed);
    assert_eq!(file.polish_stage, Some(PolishStage::Failed));
    assert_eq!(
        file.error.as_deref(),
        Some("HTTP 错误: 400: 百炼规整请求失败 [code=data_inspection_failed; message=Input text data may contain inappropriate content.] 第二行")
    );

    let mut empty_mail = Mail { run: "polish-empty".into(), polish: true, ..Default::default() };
    let empty_event = crate::state::TaskEvent::new(
        "b",
        crate::state::TaskOperation::Polish,
        "polish-empty",
        1,
        1,
        crate::state::TaskEventPayload::Failed(
            crate::state::TaskFailurePayload::Polish(crate::state::PolishErrorPayload {
                error: "  \n ".into(),
                retryable: true,
            }),
        ),
    );
    assert!(empty_mail.accept_event(&empty_event));
    let mut empty = TaskRecord::admitted("b".into(), TaskSource::Manual, "b.wav".into(), "C:/b.wav".into(), 0, 0.0, None, None);
    empty.finish(empty_mail);
    assert_eq!(empty.error.as_deref(), Some("规整失败（可重试）"));
}

#[test]
fn restart_discards_unknown_credentials_and_keeps_chunk_local_speakers() {
    let mut file: TaskRecord = serde_json::from_str(r#"{"id":"a","path":"C:/a.wav","status":"polishing","transcription":"原文",
        "api_key":"placeholder","flash":{"parameters":{"headers":{"authorization":"placeholder"},
        "nested":[{"access_token":"placeholder"}]},"usage":{"input_tokens":12},"chunks":[
            {"index":1,"sentences":[{"speaker_id":0,"words":[{"speaker_id":0}]}]},
            {"index":2,"sentences":[{"speaker_id":0}]}]}}"#).unwrap();
    assert!(file.recover().unwrap());
    assert!(!serde_json::to_string(&file).unwrap().contains("placeholder"));
    assert_eq!(file.polish_stage, Some(PolishStage::Failed));
    assert!(!file.is_active());
    assert!(!file.recover().unwrap());
    let detail = file.detail();
    assert_eq!(detail.text.as_deref(), Some("原文"));
    assert_eq!(detail.usage.input_tokens, Some(12));
    assert_eq!(detail.speakers, vec![
        SpeakerRef { index: Some(1), speaker_id: 0 },
        SpeakerRef { index: Some(2), speaker_id: 0 },
    ]);
}

#[test]
fn qwen_task_params_leave_connection_settings_managed_by_backend() {
    let key = crate::config_store::SecretString::new("test-key".into());
    for (polish, model) in [(true, provider::BAILIAN_QWEN), (false, FLASH)] {
        let params = qwen_task_params(polish, &key, &["zh".into()]).unwrap();
        assert_eq!(params.model, model);
        assert!(params.base_url.is_empty());
        assert!(params.api_key.is_empty());
        assert_eq!(params.language_hints, vec!["zh".to_string()]);
    }
    assert!(qwen_task_params(true, &crate::config_store::SecretString::default(), &[]).is_err());
}

#[test]
fn configured_mcp_polish_parameters_keep_bailian_sentinel() {
    let runtime = |key: &str| crate::config_store::RuntimeSettings {
        config: crate::config::AppConfig::default(),
        business: crate::config_store::BusinessSettings::default(),
        credentials: serde_json::from_value(serde_json::json!({ "qwen_key": key })).unwrap(),
    };
    let params = parameters_from_runtime(&runtime("test-key"), true, None, "auto", &[]).unwrap();
    assert_eq!(params.model, provider::BAILIAN_QWEN);
    assert!(params.base_url.is_empty());
    assert!(params.api_key.is_empty());
    assert_eq!(
        parameters_from_runtime(&runtime(""), true, None, "auto", &[]).unwrap_err(),
        "请先配置百炼 API Key"
    );
}

#[test]
fn explicit_polish_prompt_is_one_off() {
    use crate::commands::prompts::{PromptDocument, PromptEntry};
    let document = PromptDocument {
        schema_version: 2,
        selected_prompt_id: "selected".into(),
        prompts: vec![
            PromptEntry { id: "selected".into(), title: "已选".into(), content: "当前选中正文".into(), is_default: false },
            PromptEntry { id: "other".into(), title: "其他".into(), content: "单次正文".into(), is_default: false },
        ],
    };
    assert_eq!(polish_prompt_content(&document, None).unwrap(), "当前选中正文");
    assert_eq!(polish_prompt_content(&document, Some("other".into())).unwrap(), "单次正文");
    assert!(polish_prompt_content(&document, Some("missing".into())).is_err());
    assert_eq!(document.selected_prompt_id, "selected");
}
