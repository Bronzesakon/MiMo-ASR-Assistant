use super::*;

pub(super) fn string<'a>(v:&'a Value,k:&str)->&'a str { v[k].as_str().unwrap_or_default() }
pub(super) fn required(v:&Value)->Result<&str,String>{v.as_str().filter(|s|!s.trim().is_empty()).ok_or_else(||"参数无效".into())}
pub(super) fn path_key(path:&str)->String{path.replace('\\',"/").to_lowercase()}
pub(super) fn active(f:&Value)->bool {matches!(string(f,"status"),"queued"|"processing"|"transcribing"|"pausing"|"paused"|"polishing"|"cancelling")}
pub(super) fn scrub(v:&mut Value){
    match v {
        Value::Object(map)=>map.retain(|key,item|{
            let k=key.to_ascii_lowercase();
            if k.ends_with("token") || ["key","secret","authorization","password","credential","headers"].iter().any(|s|k.contains(s)){return false;}
            scrub(item);true
        }),
        Value::Array(items)=>items.iter_mut().for_each(scrub),_=>(),
    }
}
pub(super) fn history(f:&Value)->Value {
    let mut row=json!({});
    for k in ["id","source","name","path","size","duration","status","progress","language","transcription","transcriptionWordCount","polished","polishedWordCount","polishStage","flash","model","paths","outputDir","error"] {
        if !f[k].is_null(){row[k]=f[k].clone();}
    }
    if row["source"].is_null(){row["source"]=json!("manual");}
    if let Some(flash)=row.get_mut("flash"){scrub(flash);}
    row
}
pub(super) fn recover(f:&mut Value)->Result<bool,String>{
    required(&f["id"])?;required(&f["path"])?;
    let mut row=history(f);
    if active(&row){
        if row["status"]=="polishing"{row["polishStage"]=json!("failed");}
        row["status"]=json!("failed");row["error"]=json!("任务因应用退出而中断，请重试");
    }
    let changed=row!=*f;*f=row;Ok(changed)
}
pub(super) fn summary(f:&Value)->Value {
    let flash=&f["flash"];
    json!({"id":f["id"],"name":f["name"],"filename":f["name"],"source":f["source"],"status":f["status"],"progress":f["progress"],"polishStage":f["polishStage"],"error":f["error"],"model":flash["model"].as_str().unwrap_or(string(f,"model")),"duration_ms":flash["duration_ms"].as_u64().unwrap_or_else(||(f["duration"].as_f64().unwrap_or(0.)*1000.).round() as u64),"paths":f["paths"].as_array().cloned().unwrap_or_default()})
}
pub(super) fn record(f:&Value)->Value {
    let mut row=summary(f);let flash=&f["flash"];
    let chunks=flash["chunks"].as_array().cloned().unwrap_or_default();
    let mut speakers=vec![];
    for chunk in &chunks {
        let mut ids=std::collections::HashSet::new();
        for s in chunk["sentences"].as_array().into_iter().flatten(){
            for item in std::iter::once(s).chain(s["words"].as_array().into_iter().flatten()) {
                if let Some(id)=item["speaker_id"].as_u64(){if ids.insert(id){speakers.push(json!({"index":chunk["index"],"speaker_id":id}));}}
            }
        }
    }
    row["text"]=f["transcription"].clone();row["polished_text"]=f["polished"].clone();
    row["parameters"]=flash.get("parameters").cloned().unwrap_or_else(||json!({"language":f["language"].as_str().unwrap_or("auto")}));
    row["usage"]=flash.get("usage").cloned().unwrap_or_else(||json!({}));
    row["chunks"]=Value::Array(chunks);row["speakers"]=Value::Array(speakers);row["outputDir"]=f["outputDir"].clone();row
}
pub(super) fn failed(f:&mut Value,polish:bool){
    f["status"]=json!(if polish{"completed"}else{"failed"});
    if polish {f["polishStage"]=json!("failed");}
    f["error"]=json!(if polish{"规整失败"}else{"转写失败"});
}
fn count(text:&str)->usize {
    let han=|c:char|('一'..='鿿').contains(&c);
    text.chars().filter(|c|han(*c)).count()+text.split(|c:char|han(c)||c.is_whitespace()).filter(|s|!s.is_empty()).count()
}
pub(super) fn finish(f:&mut Value,m:Mail){
    f["stage"]=Value::Null;
    match m.terminal.as_deref(){
        Some("completed")=>{
            f["status"]=json!("completed");f["progress"]=json!(100);
            if m.polish {f["polishStage"]=json!("completed");}
            else if let Some(flash)=m.flash {
                f["transcription"]=flash["text"].clone();f["model"]=flash["model"].clone();
                f["duration"]=json!(flash["duration_ms"].as_f64().unwrap_or(0.)/1000.);f["flash"]=flash;
            }else if let Some(text)=m.text{f["transcription"]=json!(text);}
        }
        Some("paused")=>f["status"]=json!("paused"),
        Some("cancelled")=>{if m.polish {f["status"]=json!("completed");f["polishStage"]=json!("idle");}else{f["status"]=json!("cancelled");}},
        _=>failed(f,m.polish),
    }
    f["transcriptionWordCount"]=json!(count(string(f,"transcription")));f["polishedWordCount"]=json!(count(string(f,"polished")));
}
pub(super) async fn prompts(app:&Arc<AppState>,a:&Value)->Reply {
    use commands::prompts::*;
    let id=||required(a.get("id").unwrap_or(&a["prompt_id"])).map(String::from);
    let doc=match string(a,"action") {
        "list"=>load_prompts(app.clone()).await?,
        "select"=>select_prompt(app.clone(),id()?).await?,
        "create"=>create_prompt(app.clone(),required(&a["title"])?.into(),required(&a["content"])?.into()).await?,
        "update"=>update_prompt(app.clone(),id()?,a["title"].as_str().map(String::from),required(&a["content"])?.into()).await?,
        "sort"=>reorder_prompts(app.clone(),serde_json::from_value(a.get("ordered_ids").unwrap_or(&a["ids"]).clone()).map_err(|_|"缺少排序列表")?).await?,
        _=>return Err("未知提示词操作".into()),
    };Ok(json!(doc))
}
