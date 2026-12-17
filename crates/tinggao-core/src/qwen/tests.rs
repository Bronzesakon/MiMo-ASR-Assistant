use super::*;
use crate::state::{TaskRegistry,TaskEntry,TaskPhase,PauseCheckpoint};
use std::sync::{Arc,atomic::AtomicBool};

const ASR_ENDPOINT: &str = "https://maas.qianwenaiapi.com/api/v1/services/aigc/multimodal-generation/generation";
const CHAT_BASE: &str = "https://maas.qianwenaiapi.com/compatible-mode/v1";

fn options() -> Options { Options::default() }

#[test]
fn official_endpoints_are_fixed_and_key_is_independent() {
    assert_eq!(BASE_URL, "https://maas.qianwenaiapi.com/api/v1");
    assert_eq!(ENDPOINT, ASR_ENDPOINT);
    assert_eq!(CHAT_BASE_URL, CHAT_BASE);
    assert!(Options::default().validate().is_ok());
    assert_eq!(Options::default().endpoint().unwrap(), ASR_ENDPOINT);
    assert_eq!(Options::default().chat_base_url().unwrap(), CHAT_BASE);
    assert!(Session::new(options(),crate::config_store::SecretString::new("key".into())).is_ok());
    assert!(Session::new(options(),crate::config_store::SecretString::new(String::new())).is_err());
    assert!(Session::new(options(),crate::config_store::SecretString::new("key\r\nsecret".into())).is_err());

    let retained: Options = serde_json::from_str(r#"{"speaker_diarization_enabled":true,"keep_dialect":false,"vocabulary":{"词":50},"vocabulary_id":"v1","context":[{"user":"u","assistant":"a"}]}"#).unwrap();
    assert!(retained.speaker_diarization_enabled);
    assert!(retained.language_hints.is_empty());
    assert_eq!(retained.vocabulary.get("词"), Some(&50));
    assert_eq!(retained.vocabulary_id, "v1");
    assert_eq!(retained.context, vec![Context { user: "u".into(), assistant: "a".into() }]);

    for legacy in [
        r#"{"base_url":"https://maas.qianwenaiapi.com/api/v1"}"#,
        r#"{"region":"ap-southeast-1"}"#,
        r#"{"workspace_id":"ws-test"}"#,
        r#"{"sse":false}"#,
        r#"{"language_hints":["zh"]}"#,
        r#"{"region":"ap-southeast-1","workspace_id":"ws-test","base_url":"https://ws-test.ap-southeast-1.maas.aliyuncs.com/api/v1"}"#,
    ] {
        assert!(serde_json::from_str::<Options>(legacy).is_err());
    }
    assert!(serde_json::from_str::<Options>(r#"{"polish":true}"#).is_err());
    assert!(serde_json::from_str::<Options>(r#"{"context":[{"user":"abc","system":"x"}]}"#).is_err());
    let serialized = serde_json::to_string(&Options::default()).unwrap();
    assert!(!serialized.contains("region") && !serialized.contains("workspace_id") && !serialized.contains("base_url") && !serialized.contains("\"sse\"") && !serialized.contains("language_hints"));
}

#[test]
fn context_and_parameter_contract() {
    let mut o=options();
    o.context.push(Context {user:"中".repeat(399),assistant:"好".into()});
    o.language_hints=vec!["zh".into(),"en".into()];
    o.vocabulary.insert("词".into(),50);
    o.keep_dialect=true;
    assert!(o.validate().is_ok());
    let body=o.request("data:audio/wav;base64,AAAA");
    let m=&body["input"]["messages"];
    assert_eq!(m[0]["content"][0]["type"],"input_text");
    assert_eq!(m[1]["content"][0],json!({"type":"text","text":"好"}));
    assert_eq!(m[2]["content"][0]["input_audio"]["data"],"data:audio/wav;base64,AAAA");
    assert_eq!(body["parameters"]["sample_rate"],"16000");
    assert_eq!(body["parameters"]["vocabulary"]["词"],50);
    assert_eq!(body["parameters"]["language_hints"], json!(["zh","en"]));
    o.context[0].user.push('字');assert!(o.validate().is_err());
    o.context=vec![Context{user:"x".into(),assistant:String::new()};6];assert!(o.validate().is_err());
    o.context.clear();o.speaker_diarization_enabled=true;assert!(o.validate().is_err());
    o.keep_dialect=false;assert!(o.validate().is_err());
    o.language_hints.clear();assert!(o.validate().is_ok());
    assert!(o.parameters().get("keep_dialect").is_none());
    o.speaker_diarization_enabled=false;
    for list in ["zh zh","zh en ja ko fr","xx"] {
        o.language_hints=list.split_whitespace().map(String::from).collect();assert!(o.validate().is_err());
    }
}

#[test]
fn vocabulary_limits() {
    let mut o=options();
    for (word,weight) in [(" ",1),("x",0),("x",6),("a b c d e f g h",5),("中文 1234567890123",50)] {
        o.vocabulary=BTreeMap::from([(word.into(),weight)]);assert!(o.validate().is_err());
    }
    o.vocabulary=(0..2000).map(|i|(i.to_string(),if i<50 {50} else {1})).collect();
    assert!(o.validate().is_ok());
    o.vocabulary.insert("50".into(),50);assert!(o.validate().is_err());
    o.vocabulary.insert("50".into(),1);o.vocabulary.insert("2000".into(),1);assert!(o.validate().is_err());
}

#[tokio::test(start_paused=true)]
async fn transient_retry_cancel_and_rpm() {
    let limiter=RateLimiter::new(1,3);
    let token=CancelToken::new();
    let mut calls=0;
    let result=retry(&token,&limiter,None,|| {
        calls+=1;std::future::ready(if calls==3 {Ok(Transcript::default())} else {Err(ApiError::Timeout)})
    }).await;
    assert!(result.is_ok());assert_eq!(calls,3);
    let wait=retry(&token,&limiter,None,|| async {panic!("重试须计入 RPM")});
    tokio::pin!(wait);
    tokio::select! { _=&mut wait=>panic!(), _=tokio::time::sleep(Duration::from_millis(1))=>token.cancel() }
    assert!(matches!(wait.await,Err(ApiError::Cancelled)));
    let token=CancelToken::new();
    let other=RateLimiter::new(1,90);
    let task=retry(&token,&other,None,||async {Err(ApiError::Timeout)});
    tokio::pin!(task);
    tokio::select! { _=&mut task=>panic!(), _=tokio::time::sleep(Duration::from_millis(1))=>token.cancel() }
    assert!(matches!(task.await,Err(ApiError::Cancelled)));
}

#[tokio::test(start_paused = true)]
async fn rate_limit_429_retries_without_attempt_cap() {
    let limiter = RateLimiter::new(1, 1000);
    let token = CancelToken::new();
    let mut calls = 0u32;
    let result = retry(&token, &limiter, None, || {
        calls += 1;
        std::future::ready(if calls < 12 {
            Err(ApiError::HttpStatus {
                status: 429,
                safe_message: "Flash 请求频率超限",
                detail: String::new(),
                retry_after: None,
            })
        } else {
            Ok(Transcript::default())
        })
    })
    .await;
    assert!(result.is_ok());
    assert_eq!(calls, 12, "429 连续出现 11 次后仍应继续自动重试");
}

#[tokio::test]
async fn rate_limit_429_wait_interrupted_by_pause() {
    let limiter = RateLimiter::new(1, 1000);
    let token = CancelToken::new();
    let pause = Arc::new(AtomicBool::new(false));
    let setter = pause.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(30)).await;
        setter.store(true, std::sync::atomic::Ordering::Release);
    });
    let mut calls = 0u32;
    let start = std::time::Instant::now();
    let result = retry(&token, &limiter, Some(pause.as_ref()), || {
        calls += 1;
        std::future::ready(Err(ApiError::HttpStatus {
            status: 429,
            safe_message: "Flash 请求频率超限",
            detail: String::new(),
            retry_after: Some(30),
        }))
    })
    .await;
    assert!(matches!(result, Err(ApiError::Paused)));
    assert_eq!(calls, 1, "暂停后不得再发起下一次尝试");
    assert!(start.elapsed() < Duration::from_secs(2), "暂停必须打断 30s 退避");
}

#[tokio::test]
async fn pause_keeps_result_and_options() {
    let registry=TaskRegistry{tasks:Default::default()};
    let mut entry=TaskEntry::new(CancelToken::new(),Arc::new(AtomicBool::new(true)));
    entry.phase=TaskPhase::PauseRequested;
    let generation=entry.generation;
    registry.try_register("f",entry).await.unwrap();
    let mut session=Session::new(options(),crate::config_store::SecretString::new("key".into())).unwrap();
    session.result.text="第一片".into();
    let ck=PauseCheckpoint{last_completed:1,total_slices:2};
    assert!(registry.commit_pause("f",generation,ck,Some(session)).await);
    let entry=registry.tasks.lock().await.remove("f").unwrap();
    let session=entry.flash.unwrap();
    assert_eq!(session.options.endpoint().unwrap(),ASR_ENDPOINT);
    assert_eq!(session.result.text,"第一片");
    assert!(!serde_json::to_string(&session.result).unwrap().contains("key"));
}
