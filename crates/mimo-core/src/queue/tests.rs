use super::*;

#[test]
fn manual_and_mcp_share_fifo_and_deduplicate_paths() {
    let mut q = Queue { files: vec![], pending: VecDeque::new(), running: vec![], limit: 1 };
    let manual = q.admit(&json!([{"path":"C:/音频/A.wav"}]), true).unwrap();
    assert!(q.pending.is_empty());
    q.enqueue(0, false, None).unwrap();
    let rows = q.admit(&json!([
        {"id":"copy", "path":r"c:\音频\a.WAV", "outputDir":"C:/out"},
        {"id":"b", "path":"C:/音频/b.wav", "outputDir":"C:/out"},
        {"id":"c", "path":"C:/音频/c.wav", "outputDir":"C:/out"}
    ]), false).unwrap();
    assert_eq!(rows[0]["duplicate"], true);
    assert_eq!(rows[0]["id"], manual[0]["id"]);
    assert_eq!(q.files.len(), 3);
    assert!(q.enqueue(0, false, None).is_err());
    let first = q.pending.pop_front().unwrap();
    assert_eq!(first.id, manual[0]["id"]);
    q.files[0]["status"] = json!("paused");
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
    let mut file = json!({"transcription":"甲乙"});
    finish(&mut file, m);
    assert_eq!(file["status"], "completed");
    assert_eq!(file["transcription"], "完整原文");
}

#[test]
fn restart_scrubs_credentials_and_keeps_chunk_local_speakers() {
    let mut f = json!({"id":"a","path":"C:/a.wav","status":"polishing","transcription":"原文",
        "api_key":"placeholder","flash":{"parameters":{"headers":{"authorization":"placeholder"},
        "nested":[{"access_token":"placeholder"}]},"usage":{"input_tokens":12},"chunks":[
            {"index":1,"sentences":[{"speaker_id":0,"words":[{"speaker_id":0}]}]},
            {"index":2,"sentences":[{"speaker_id":0}]}]}});
    assert!(recover(&mut f).unwrap());
    assert!(!f.to_string().contains("placeholder"));
    assert_eq!(f["polishStage"], "failed");
    assert!(!active(&f));
    assert!(!recover(&mut f).unwrap());
    let row = record(&f);
    assert_eq!(row["text"], "原文");
    assert_eq!(row["usage"]["input_tokens"], 12);
    assert_eq!(row["speakers"], json!([{"index":1,"speaker_id":0},{"index":2,"speaker_id":0}]));
}
