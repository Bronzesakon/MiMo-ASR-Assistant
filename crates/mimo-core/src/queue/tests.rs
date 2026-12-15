use super::*;

#[test]
fn manual_and_mcp_share_fifo_and_deduplicate_paths() {
    let mut q = Queue { files: vec![], pending: VecDeque::new(), running: vec![], limit: 1 };
    let manual = q.admit_items(&[AdmissionItem {
        id: None, path: "C:/音频/A.wav".into(), output_dir: None, size: 0, duration: 0.0,
    }], TaskSource::Manual).unwrap();
    assert!(q.pending.is_empty());
    q.enqueue(0, false, None).unwrap();
    let manual_id = manual[0].summary.id.clone();
    let rows = q.admit_items(&[
        AdmissionItem { id: Some("copy".into()), path: r"c:\音频\a.WAV".into(), output_dir: Some("C:/out".into()), size: 0, duration: 0.0 },
        AdmissionItem { id: Some("b".into()), path: "C:/音频/b.wav".into(), output_dir: Some("C:/out".into()), size: 0, duration: 0.0 },
        AdmissionItem { id: Some("c".into()), path: "C:/音频/c.wav".into(), output_dir: Some("C:/out".into()), size: 0, duration: 0.0 },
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
                error: String::new(),
                retryable: false,
                checkpoint_valid: false,
            },
        ),
    );
    assert!(!m.accept_event(&event));
    let mut file = TaskRecord::admitted("a".into(), TaskSource::Manual, "a.wav".into(), "C:/a.wav".into(), 0, 0.0, None);
    file.transcription = Some("甲乙".into());
    file.finish(m);
    assert_eq!(file.current_status(), TaskStatus::Completed);
    assert_eq!(file.transcription.as_deref(), Some("完整原文"));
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
