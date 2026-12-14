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
    let mut e = json!({"schemaVersion":1,"runId":"run","operation":"transcription",
        "generation":4,"sequence":1,"kind":"chunk","payload":{"text":"甲"}});
    assert!(m.accept(&e));
    assert!(!m.accept(&e));
    e["sequence"] = json!(2);
    for (key, wrong) in [("schemaVersion", json!(2)), ("runId", json!("old")),
                         ("operation", json!("polish")), ("generation", json!(3))] {
        let mut stale = e.clone();
        stale[key] = wrong;
        assert!(!m.accept(&stale));
    }
    e["payload"]["text"] = json!("乙");
    assert!(m.accept(&e));
    assert_eq!(m.delta, "甲乙");
    e["sequence"] = json!(3);
    e["kind"] = json!("completed");
    e["payload"]["text"] = json!("完整原文");
    assert!(m.accept(&e));
    e["sequence"] = json!(4);
    e["kind"] = json!("failed");
    assert!(!m.accept(&e));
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
