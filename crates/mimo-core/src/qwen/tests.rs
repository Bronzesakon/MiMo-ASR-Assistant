use super::*;
use crate::state::{TaskRegistry,TaskEntry,TaskPhase,PauseCheckpoint};
use std::sync::{Arc,atomic::AtomicBool};

const ASR_ENDPOINT: &str = "https://maas.qianwenaiapi.com/api/v1/services/aigc/multimodal-generation/generation";
const CHAT_BASE: &str = "https://maas.qianwenaiapi.com/compatible-mode/v1";

fn options() -> Options { Options::default() }

#[test]
fn official_base_url_is_default_and_key_is_independent() {
    assert!(Options::default().validate().is_ok());
    assert_eq!(Options::default().endpoint().unwrap(), ASR_ENDPOINT);
    assert_eq!(Options::default().chat_base_url().unwrap(), CHAT_BASE);
    assert!(Session::new(options(),crate::config_store::SecretString::new("key".into())).is_ok());
    assert!(Session::new(options(),crate::config_store::SecretString::new(String::new())).is_err());
    assert!(Session::new(options(),crate::config_store::SecretString::new("key\r\nsecret".into())).is_err());
    let mut opt=options();
    for base in ["http://localhost", "https://maas.qianwenaiapi.com.evil", "https://foo@maas.qianwenaiapi.com", "https://ws-test.ap-southeast-1.maas.aliyuncs.com/api/v1", "https://maas.qianwenaiapi.com/?key=x", "https://maas.qianwenaiapi.com/compatible-mode/v1"] {
        opt.base_url=base.into();assert!(opt.validate().is_err());
    }
    for base in ["https://maas.qianwenaiapi.com", "https://maas.qianwenaiapi.com/", "https://maas.qianwenaiapi.com/api/v1", "https://maas.qianwenaiapi.com/api/v1/", ASR_ENDPOINT] {
        opt.base_url=base.into();
        assert_eq!(opt.endpoint().unwrap(),ASR_ENDPOINT);
        assert_eq!(opt.chat_base_url().unwrap(),CHAT_BASE);
    }
    assert!(serde_json::from_str::<Options>(r#"{"polish":true}"#).is_err());
    assert!(serde_json::from_str::<Options>(r#"{"context":[{"user":"abc","system":"x"}]}"#).is_err());

    let mut legacy: Options = serde_json::from_str(r#"{"region":"ap-southeast-1","workspace_id":"ws-test","base_url":"https://ws-test.ap-southeast-1.maas.aliyuncs.com/api/v1"}"#).unwrap();
    legacy.normalize_legacy();
    assert!(legacy.region.is_empty() && legacy.workspace_id.is_empty() && legacy.base_url.is_empty());
    assert_eq!(legacy.endpoint().unwrap(), ASR_ENDPOINT);
    let serialized=serde_json::to_string(&legacy).unwrap();
    assert!(!serialized.contains("region") && !serialized.contains("workspace_id"));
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
    let result=retry(&token,&limiter,|| {
        calls+=1;std::future::ready(if calls==3 {Ok(Transcript::default())} else {Err(ApiError::Timeout)})
    }).await;
    assert!(result.is_ok());assert_eq!(calls,3);
    let wait=retry(&token,&limiter,|| async {panic!("重试须计入 RPM")});
    tokio::pin!(wait);
    tokio::select! { _=&mut wait=>panic!(), _=tokio::time::sleep(Duration::from_millis(1))=>token.cancel() }
    assert!(matches!(wait.await,Err(ApiError::Cancelled)));
    let token=CancelToken::new();
    let other=RateLimiter::new(1,90);
    let task=retry(&token,&other,||async {Err(ApiError::Timeout)});
    tokio::pin!(task);
    tokio::select! { _=&mut task=>panic!(), _=tokio::time::sleep(Duration::from_millis(1))=>token.cancel() }
    assert!(matches!(task.await,Err(ApiError::Cancelled)));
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
