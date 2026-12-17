//! MCP adapters. No network client, task scheduler or model credentials live here.
use crate::{business, queue::{self, Command, Receipt, SubmitItem}, outputs, provider, qwen};
use serde_json::{json, Value};
use crate::AppState;

const FLASH: &str = "qwen-audio-3.1-asr-flash";
fn tool(name:&str, description:&str, properties:Value, required:&[&str]) -> Value {
    json!({"name":name,"description":description,"inputSchema":{"type":"object","properties":properties,"required":required,"additionalProperties":false}})
}

pub fn list() -> Value {
    let string=json!({"type":"string","minLength":1});
    let strings=json!({"type":"array","items":string,"minItems":1});
    let id=json!({"id":string});
    let boolean=json!({"type":"boolean"});
    let options=json!({"type":"object","additionalProperties":false,"properties":{
        "speaker_diarization_enabled":boolean,"keep_dialect":boolean,
        "vocabulary_id":{"type":"string"},"vocabulary":{"type":"object","maxProperties":2000,"additionalProperties":{"enum":[1,2,3,4,5,50]}},
        "context":{"type":"array","maxItems":5,"items":{"type":"object","required":["user"],"additionalProperties":false,"properties":{"user":string,"assistant":{"type":"string"}}}}
    }});
    Value::Array(vec![
        tool("capabilities","发现模型、限制、当前队列和并发。current 为当前生效配置，providers/qwen/mimo 为静态能力目录",json!({}),&[]),
        tool("settings","读取当前业务设置（密钥仅返回掩码）",json!({}),&[]),
        tool("configure","单次修改一个设置。qwen 接受局部参数，多字段在本机确认。切换服务商即选择其固定转写模型；MiMo 与 Qwen Flash 的并发和 RPM 独立配置。",json!({"provider":{"enum":["mimo","qwen"]},"mimo_provider":{"enum":["mimo-api","mimo-token-plan"]},"qwen":options,"mimo_concurrency":{"type":"integer","minimum":1,"maximum":crate::constants::MIMO_ASR_MAX_CONCURRENT},"mimo_rpm":{"type":"integer","minimum":1,"maximum":crate::constants::MIMO_ASR_RPM_LIMIT},"qwen_concurrency":{"type":"integer","minimum":1,"maximum":crate::constants::QWEN_ASR_MAX_CONCURRENT},"qwen_rpm":{"type":"integer","minimum":1,"maximum":crate::constants::QWEN_ASR_RPM_LIMIT},"slice_seconds":{"enum":crate::constants::SLICE_SECONDS_OPTIONS},"polish":{"type":"object","properties":{"provider":string,"model":string},"required":["provider","model"],"additionalProperties":false}}),&[]),
        tool("set_key","在应用内请求用户填写指定服务商的密钥。禁止在对话或参数中提供密钥。",json!({"provider":{"enum":["qwen","mimo-api","mimo-token-plan"]}}),&["provider"]),
        tool("queue","查看运行与排队任务",json!({}),&[]),
        tool("submit","按输入顺序提交本机音视频文件，直接指定输出目录，可传按批次的语种提示，返回各项任务 ID 或错误",json!({"paths":strings,"output_dir":string,"language_hints":{"type":"array","items":{"enum":qwen::LANGUAGES},"maxItems":4}}),&["paths","output_dir"]),
        tool("task","查询或控制一个任务。status 返回轻量状态摘要",json!({"id":string,"action":{"enum":["status","pause","resume","cancel","retry"]}}),&["id","action"]),
        tool("records","不传 id 列出记录；传 id 获取全文（text 与 polished_text 始终完整返回）、时间轴、分片、用量和文件。默认省略逐词时间轴 words 以控制响应体积，可传 include_words 获取完整逐词时间轴，并用 chunk_start/chunk_limit 对 chunks 分页",json!({"id":string,"include_words":boolean,"chunk_start":{"type":"integer","minimum":0},"chunk_limit":{"type":"integer","minimum":1,"maximum":1000}}),&[]),
        tool("export","导出记录：txt 为原文 TXT（speakers 控制说话人标注）；md 为规整稿 Markdown；polished_txt 为规整稿 TXT。默认 formats=[\"txt\"]，不生成 JSON/meta；文件名冲突时自动改名，不覆盖已有文件",json!({"id":string,"output_dir":string,"speakers":boolean,"formats":{"type":"array","items":{"enum":["txt","md","polished_txt"]},"minItems":1,"maxItems":3}}),&["id"]),
        tool("open_output","在本机打开任务输出目录",id.clone(),&["id"]),
        tool("polish","按当前模型与指定或已选提示词规整",json!({"id":string,"prompt_id":string}),&["id"]),
        tool("cancel_polish","取消规整",id,&["id"]),
        tool("prompts","管理提示词。创建需 title/content，更新需 id/content，排序需 ordered_ids，修改和排序须在本机确认。",json!({"action":{"enum":["list","create","update","sort","select"]},"id":string,"title":string,"content":string,"ordered_ids":strings}),&["action"]),
    ])
}

fn validate(schema:&Value,v:&Value)->Result<(),String>{
    let invalid="参数不符合工具声明，请查看 tools/list";
    if let Some(values)=schema["enum"].as_array(){ if !values.contains(v){return Err(invalid.into());} }
    match schema["type"].as_str(){
        Some("object")=>{
            let obj=v.as_object().ok_or(invalid)?;
            if obj.len() as u64>schema["maxProperties"].as_u64().unwrap_or(u64::MAX){return Err(invalid.into());}
            for k in schema["required"].as_array().into_iter().flatten(){ if !obj.contains_key(k.as_str().ok_or(invalid)?){return Err(invalid.into());} }
            for(k,item) in obj {
                let prop=schema["properties"].get(k).unwrap_or(&schema["additionalProperties"]);
                if !prop.is_object(){return Err(invalid.into());}
                validate(prop,item)?;
            }
        }
        Some("array")=>{
            let items=v.as_array().ok_or(invalid)?;
            if !(schema["minItems"].as_u64().unwrap_or(0)..=schema["maxItems"].as_u64().unwrap_or(500)).contains(&(items.len() as u64)){return Err(invalid.into());}
            for item in items { validate(&schema["items"],item)?; }
        }
        Some("integer") if !(schema["minimum"].as_u64().unwrap_or(0)..=schema["maximum"].as_u64().unwrap_or(u64::MAX)).contains(&v.as_u64().ok_or(invalid)?)=>return Err(invalid.into()),
        Some("string") if v.as_str().ok_or(invalid)?.trim().len() < schema["minLength"].as_u64().unwrap_or(0) as usize=>return Err(invalid.into()),
        Some("boolean") if !v.is_boolean()=>return Err(invalid.into()),
        _=>{}
    }
    Ok(())
}

fn encode<T:serde::Serialize>(value:&T)->Result<Value,String>{
    serde_json::to_value(value).map_err(|_|"无法编码队列回执".into())
}
fn receipt_value(receipt:Receipt)->Result<Value,String>{
    match receipt {
        Receipt::Queue(value)=>encode(&value),
        Receipt::Records(value)=>encode(&value),
        Receipt::Record(value)=>encode(&value),
        Receipt::Admissions(value)=>encode(&value),
        Receipt::Task(value)=>encode(&value),
        Receipt::Prompts(value)=>encode(&value),
        Receipt::SettingsReloaded=>Ok(json!({"ok":true})),
        Receipt::Removed=>Ok(Value::Null),
    }
}
async fn dispatch_value(h:&std::sync::Arc<AppState>,command:Command)->Result<Value,String>{
    receipt_value(queue::dispatch(h,command).await?)
}
fn prompt_command(args:&Value)->Result<Command,String>{
    let id=||args.get("id").unwrap_or(&args["prompt_id"]).as_str().filter(|s|!s.trim().is_empty()).map(str::to_owned).ok_or_else(||"参数无效".to_string());
    let required=|key:&str|args[key].as_str().filter(|s|!s.trim().is_empty()).map(str::to_owned).ok_or_else(||"参数无效".to_string());
    match args["action"].as_str(){
        Some("list")=>Ok(Command::PromptsList),
        Some("select")=>Ok(Command::PromptSelect(id()?)),
        Some("create")=>Ok(Command::PromptCreate{title:required("title")?,content:required("content")?}),
        Some("update")=>Ok(Command::PromptUpdate{id:id()?,title:args["title"].as_str().map(str::to_owned),content:required("content")?}),
        Some("sort")=>Ok(Command::PromptSort(serde_json::from_value(args.get("ordered_ids").unwrap_or(&args["ids"]).clone()).map_err(|_|"缺少排序列表")?)),
        _=>Err("未知提示词操作".into()),
    }
}
fn task_command(args:&Value)->Result<Command,String>{
    let id=args["id"].as_str().filter(|s|!s.trim().is_empty()).ok_or("参数无效")?.to_owned();
    match args["action"].as_str(){
        Some("status")=>Ok(Command::TaskStatus{id}),
        Some("pause")=>Ok(Command::TaskPause{id}),
        Some("resume")=>Ok(Command::TaskResume{id}),
        Some("retry")=>Ok(Command::TaskRetry{id,language:None,language_hints:None}),
        Some("cancel")=>Ok(Command::TaskCancel{id}),
        _=>Err("当前任务状态不支持此操作".into()),
    }
}
fn polish_command(args:&Value)->Result<Command,String>{
    Ok(Command::Polish{
        id:args["id"].as_str().ok_or("参数无效")?.to_owned(),
        prompt_id:args["prompt_id"].as_str().map(str::to_owned),
    })
}

async fn confirm(h:&std::sync::Arc<AppState>,what:&'static str)->Result<(),String>{
    let app=h.clone();
    let approved=tokio::task::spawn_blocking(move||(app.desktop.confirm)(what)).await.unwrap_or(false);
    if !approved || !business::load(h)?.mcp_enabled {return Err("操作未获本机授权".into());}
    Ok(())
}

async fn settings(h:&std::sync::Arc<AppState>)->Result<Value,String>{
    let mut v=business::business_get(h.clone())?;
    let snapshot=h.config.snapshot().await;
    let config=&snapshot.config;
    if let Some(map)=v.as_object_mut(){map.remove("executable");}
    v["mimo_provider"]=json!(config.asr_provider);
    v["mimo_key"]=json!(if snapshot.credentials.provider_keys.get(&config.asr_provider).copied().unwrap_or(false) {"********"}else {""});
    v["polish"]=json!({"model":config.polish_model,"provider":config.polish_provider});
    v["model"]=json!(if v["provider"]=="qwen"{FLASH}else{"mimo-v2.5-asr"});
    Ok(v)
}

fn current_selection(settings:&Value)->Value{
    json!({
        "provider":settings["provider"],
        "model":settings["model"],
        "polish":settings["polish"],
    })
}

async fn configure(h:&std::sync::Arc<AppState>,args:Value)->Result<Value,String>{
    if args.as_object().map(|o|o.len())!=Some(1){return Err("一次只能修改一个设置".into());}
    let repo=&h.config;
    let snap=repo.snapshot().await;
    let changed=if let Some(seconds)=args["slice_seconds"].as_u64(){repo.set_slice_seconds(snap.revision,seconds as u32).await}
    else if let Some(id)=args["mimo_provider"].as_str(){repo.set_asr_provider(snap.revision,id.into()).await}
    else if let Some(p)=args.get("polish"){
        let id=p["provider"].as_str().ok_or("缺少规整服务商")?;
        let model=p["model"].as_str().ok_or("缺少规整模型")?.to_string();
        let custom_id = id.strip_prefix("custom_").unwrap_or(id);
        let selected = if provider::get_providers().iter().any(|a|a.id==id && a.chat_models.contains(&model)) {
            id.to_owned()
        } else if snap.config.custom_providers.iter().any(|a|a.id==custom_id && a.models.contains(&model)) {
            format!("custom_{custom_id}")
        } else {return Err("请先在应用中配置该规整模型".into());};
        repo.set_polish_selection(snap.revision,selected,model).await
    }else{
        if args["qwen"].as_object().is_some_and(|q|q.len()>1) {confirm(h,"允许客户端更改多项百炼识别参数？").await?;}
        let patch: crate::business::BusinessSettingsPatch = serde_json::from_value(args)
            .map_err(|_| "设置无效，请检查服务商、识别参数、并发与速率限制")?;
        business::business_update_typed(h.clone(), None, patch, None)
            .map_err(|_| "设置无效，请检查服务商、识别参数、并发与速率限制")?;
        return settings(h).await;
    };
    changed.map_err(|_|"设置已变更或保存失败，请重新读取")?;
    queue::dispatch(h,Command::SettingsReload).await?;
    settings(h).await
}

async fn submit(h:&std::sync::Arc<AppState>,args:&Value,cwd:&str)->Result<Value,String>{
    let paths=args["paths"].as_array().ok_or("缺少音视频文件")?;
    if paths.len()>crate::constants::MAX_IMPORT_BATCH{return Err("超出单次导入上限".into());}
    let output_dir=args["output_dir"].as_str().ok_or("缺少输出目录")?;
    let language_hints:Option<Vec<String>>=args.get("language_hints").map(|value|serde_json::from_value(value.clone()).map_err(|_|"无效语种提示".to_string())).transpose()?;
    let language_hints=language_hints.filter(|hints|!hints.is_empty());
    let mut results=vec![Value::Null;paths.len()];
    let mut items=Vec::new();
    let mut indices=Vec::new();
    for(i,path) in paths.iter().enumerate(){
        match outputs::prepare(cwd,path.as_str().ok_or("无效文件名")?,Some(output_dir)){
            Ok((path,dir))=>{
                let size=std::fs::metadata(&path).map(|meta|meta.len()).unwrap_or(0);
                let duration=crate::commands::fs::get_audio_duration(h.clone(),path.clone()).await.unwrap_or_default();
                indices.push(i);
                items.push(SubmitItem{id:business::next_id(),path,output_dir:dir,language_hints:language_hints.clone(),size,duration});
            }
            Err(_)=>results[i]=json!({"status":"rejected","error":"请检查输入文件是否存在以及输出目录是否可用"}),
        }
    }
    if !items.is_empty(){
        let admitted=dispatch_value(h,Command::Submit(items)).await?;
        let rows=admitted.as_array().filter(|a|a.len()==indices.len()).ok_or("任务回执不完整，请查询记录")?;
        for(i,row) in indices.into_iter().zip(rows){results[i]=row.clone();}
    }
    Ok(Value::Array(results))
}

fn requested_formats(args:&Value)->Result<Vec<String>,String>{
    match args.get("formats") {
        None => Ok(vec!["txt".to_string()]),
        Some(value) => serde_json::from_value(value.clone()).map_err(|_| "导出格式无效".to_string()),
    }
}

fn shape_record(mut value:Value,args:&Value)->Result<Value,String>{
    let Some(object)=value.as_object_mut() else{return Err("记录格式错误".into());};
    let include_words=args["include_words"].as_bool().unwrap_or(false);
    let start=args.get("chunk_start").and_then(Value::as_u64).unwrap_or(0) as usize;
    let limit=args.get("chunk_limit").and_then(Value::as_u64).map(|n|n as usize);
    let paginate=args.get("chunk_start").is_some()||limit.is_some();
    let total=object.get("chunks").and_then(Value::as_array).map_or(0,Vec::len);
    if let Some(chunks)=object.get_mut("chunks").and_then(Value::as_array_mut){
        if paginate {
            let start=start.min(total);
            let end=limit.map_or(total,|n|start.saturating_add(n).min(total));
            *chunks=chunks[start..end].to_vec();
        }
        if !include_words {
            for chunk in chunks.iter_mut(){
                if let Some(sentences)=chunk.get_mut("sentences").and_then(Value::as_array_mut){
                    for sentence in sentences {
                        if let Some(fields)=sentence.as_object_mut(){fields.remove("words");}
                    }
                }
            }
        }
    }
    if paginate {
        object.insert("chunk_start".into(),json!(start.min(total)));
        object.insert("chunk_total".into(),json!(total));
    }
    Ok(value)
}

async fn records(h:&std::sync::Arc<AppState>,args:&Value)->Result<Value,String>{
    let id=args["id"].as_str().map(str::to_owned);
    let value=dispatch_value(h,Command::Records(id.clone())).await?;
    if id.is_none(){return Ok(value);}
    shape_record(value,args)
}

async fn record_operation(h:&std::sync::Arc<AppState>,name:&str,args:&Value,cwd:&str)->Result<Value,String>{
    let receipt=queue::dispatch(h,Command::Records(Some(args["id"].as_str().unwrap_or_default().to_owned()))).await?;
    let Receipt::Record(record)=receipt else{return Err("记录格式错误".into());};
    match name {
        "export"=>{
            let formats=requested_formats(args)?;
            let dir=args["output_dir"].as_str().map(|raw|outputs::resolve_directory(cwd,raw)).transpose()?;
            let paths=outputs::export_formats(&record,&formats,args["speakers"].as_bool().unwrap_or(true),dir.as_deref())?;
            Ok(json!({"id":args["id"],"paths":paths}))
        }
        "open_output"=>{outputs::open(&record)?;Ok(json!({"id":args["id"],"opened":true}))}
        _=>Err("未知记录操作".into()),
    }
}

pub async fn call(handle:std::sync::Arc<AppState>,name:&str,args:Value,cwd:&str)->Result<Value,String>{
    let h=&handle;
    if !business::load(h)?.mcp_enabled{return Err("请先在应用中开启 MCP".into());}
    let catalog=list();
    let spec=catalog.as_array().and_then(|tools| tools.iter().find(|t|t["name"]==name)).ok_or("未声明的工具")?;
    validate(&spec["inputSchema"],&args)?;
    match name {
        "capabilities"=>{
            let current=current_selection(&settings(h).await?);
            let models:Vec<_>=provider::get_providers().iter().map(|p|json!({"id":p.id,"asr":p.asr_models,"polish":p.chat_models})).collect();
            Ok(json!({"current":current,"providers":models,"qwen":{"model":FLASH,"max_seconds":300,"max_bytes":2000000000_u64,"mono":true,"languages":qwen::LANGUAGES,"language_hints_max":4,"speaker_scope":"chunk","timestamps":["sentence","word"],"speaker_excludes":["keep_dialect","language_hints"],"native_polish":"automatic","vocabulary_max":2000,"weights":[1,2,3,4,5,50],"super_words_max":50,"context_turns":5,"characters_per_turn":400,"response":["json","sse"],"rate_limits":{"official_rpm":crate::constants::QWEN_ASR_DOC_RPM,"official_tpm":Value::Null,"rpm_limit":crate::constants::QWEN_ASR_RPM_LIMIT,"max_concurrency":crate::constants::QWEN_ASR_MAX_CONCURRENT,"default_concurrency":crate::constants::QWEN_ASR_DEFAULT_CONCURRENT,"tpm_enforced":false}},"mimo":{"model":"mimo-v2.5-asr","max_slice_seconds":crate::constants::MAX_SLICE_SECONDS,"timestamps":false,"diarization":false,"rate_limits":{"official_rpm":crate::constants::MIMO_ASR_DOC_RPM,"official_tpm":crate::constants::MIMO_ASR_DOC_TPM,"rpm_limit":crate::constants::MIMO_ASR_RPM_LIMIT,"max_concurrency":crate::constants::MIMO_ASR_MAX_CONCURRENT,"default_concurrency":crate::constants::MIMO_ASR_MAX_CONCURRENT,"tpm_enforced":false}},"queue":dispatch_value(h,Command::Queue).await?}))
        }
        "settings"=>settings(h).await,
        "configure"=>configure(h,args).await,
        "set_key"=>{
            (h.desktop.request_key)(args["provider"].as_str().ok_or("缺少服务商")?.to_owned())?;
            Ok(json!({"status":"awaiting_local_input","provider":args["provider"]}))
        }
        "submit"=>submit(h,&args,cwd).await,
        "export"|"open_output"=>record_operation(h,name,&args,cwd).await,
        "prompts"=>{
            if matches!(args["action"].as_str(),Some("update"|"sort")){confirm(h,"允许客户端修改或重新排序提示词？").await?;}
            dispatch_value(h,prompt_command(&args)?).await
        }
        "queue"=>dispatch_value(h,Command::Queue).await,
        "records"=>records(h,&args).await,
        "task"=>dispatch_value(h,task_command(&args)?).await,
        "polish"=>dispatch_value(h,polish_command(&args)?).await,
        "cancel_polish"=>dispatch_value(h,Command::CancelPolish{id:args["id"].as_str().ok_or("参数无效")?.to_owned()}).await,
        _=>Err("未声明的工具".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tool_boundary_is_closed(){
        let catalog=list();
        let schema=|n:&str| catalog.as_array().unwrap().iter().find(|t|t["name"]==n).unwrap()["inputSchema"].clone();
        assert!(!catalog.as_array().unwrap().iter().any(|t|t["name"]=="wait"));
        assert!(validate(&schema("configure"),&json!({"workspace":"C:/"})).is_err());
        assert!(validate(&schema("configure"),&json!({"output_dir":"C:/"})).is_err());
        assert!(validate(&schema("configure"),&json!({"qwen":{"sse":false}})).is_err());
        assert!(validate(&schema("set_key"),&json!({"provider":"qwen","key":"secret"})).is_err());
        assert!(validate(&schema("task"),&json!({"id":"a","action":"delete"})).is_err());
        assert!(validate(&schema("task"),&json!({"id":"a","action":"status"})).is_ok());
        assert_eq!(task_command(&json!({"id":"a","action":"status"})).unwrap(), Command::TaskStatus{id:"a".into()});
        assert!(validate(&schema("configure"),&json!({"qwen":{"speaker_diarization_enabled":true}})).is_ok());
        assert!(validate(&schema("configure"),&json!({"qwen":{"base_url":"https://example.com/v1"}})).is_err());
        assert!(validate(&schema("configure"),&json!({"qwen":{"region":"cn-beijing"}})).is_err());
        assert!(validate(&schema("configure"),&json!({"qwen":{"workspace_id":"ws-test"}})).is_err());
        assert!(validate(&schema("configure"),&json!({"qwen":{"language_hints":["zh"]}})).is_err());
        assert!(validate(&schema("configure"),&json!({"mimo_concurrency":8})).is_ok());
        assert!(validate(&schema("configure"),&json!({"mimo_concurrency":9})).is_err());
        assert!(validate(&schema("configure"),&json!({"mimo_rpm":90})).is_ok());
        assert!(validate(&schema("configure"),&json!({"mimo_rpm":91})).is_err());
        assert!(validate(&schema("configure"),&json!({"qwen_concurrency":32})).is_ok());
        assert!(validate(&schema("configure"),&json!({"qwen_concurrency":33})).is_err());
        assert!(validate(&schema("configure"),&json!({"qwen_rpm":540})).is_ok());
        assert!(validate(&schema("configure"),&json!({"qwen_rpm":541})).is_err());
        assert!(validate(&schema("configure"),&json!({"concurrency":2})).is_err());
        assert!(validate(&schema("configure"),&json!({"rpm":60})).is_err());
        assert!(validate(&schema("submit"),&json!({"paths":["C:/a.wav"]})).is_err());
        assert!(validate(&schema("submit"),&json!({"paths":["C:/a.wav"],"output_dir":"C:/out"})).is_ok());
        assert!(validate(&schema("submit"),&json!({"paths":["C:/a.wav"],"output_dir":"C:/out","language_hints":["zh","en"]})).is_ok());
        assert!(validate(&schema("submit"),&json!({"paths":["C:/a.wav"],"output_dir":"C:/out","language_hints":["xx"]})).is_err());
        assert!(validate(&schema("submit"),&json!({"paths":["C:/a.wav"],"output_dir":"C:/out","language_hints":["zh","en","ja","ko","fr"]})).is_err());
    }

    #[test]
    fn export_tool_accepts_original_and_polished_formats() {
        let catalog = list();
        let schema = catalog.as_array().unwrap().iter()
            .find(|t| t["name"] == "export").unwrap()["inputSchema"].clone();
        assert!(validate(&schema, &json!({"id":"a"})).is_ok());
        assert!(validate(&schema, &json!({"id":"a","output_dir":"C:/out","speakers":true})).is_ok());
        for good in [json!(["txt"]), json!(["md"]), json!(["polished_txt"]), json!(["txt","md","polished_txt"])] {
            assert!(validate(&schema, &json!({"id":"a","formats":good})).is_ok(), "应接受格式 {good}");
        }
        for bad in [
            json!([]),
            json!(["json"]),
            json!(["meta"]),
            json!(["txt","json"]),
            json!(["txt","md","polished_txt","txt"]),
            json!("md"),
        ] {
            assert!(validate(&schema, &json!({"id":"a","formats":bad})).is_err(), "应拒绝格式 {bad}");
        }
        assert_eq!(requested_formats(&json!({"id":"a"})).unwrap(), vec!["txt"]);
        assert_eq!(requested_formats(&json!({"id":"a","formats":["md","txt"]})).unwrap(), vec!["md","txt"]);
    }

    #[test]
    fn records_tool_accepts_projection_options() {
        let catalog = list();
        let schema = catalog.as_array().unwrap().iter()
            .find(|t| t["name"] == "records").unwrap()["inputSchema"].clone();
        assert!(validate(&schema, &json!({})).is_ok());
        assert!(validate(&schema, &json!({"id":"a"})).is_ok());
        assert!(validate(&schema, &json!({"id":"a","include_words":true,"chunk_start":5,"chunk_limit":100})).is_ok());
        assert!(validate(&schema, &json!({"include_words":true})).is_ok());
        assert!(validate(&schema, &json!({"id":"a","include_words":"yes"})).is_err());
        assert!(validate(&schema, &json!({"id":"a","chunk_start":-1})).is_err());
        assert!(validate(&schema, &json!({"id":"a","chunk_limit":0})).is_err());
        assert!(validate(&schema, &json!({"id":"a","chunk_limit":1001})).is_err());
        assert!(validate(&schema, &json!({"id":"a","fields":["text"]})).is_err());
    }

    #[test]
    fn shape_record_keeps_full_text_and_bounds_default_size() {
        let long_text = "原文内容".repeat(8_000);
        let long_polished = format!("# 规整稿\n\n{}", "规整内容".repeat(8_000));
        let sentences: Vec<Value> = (0..3).map(|i| json!({
            "sentence_id": i,
            "speaker_id": 0,
            "text": "句子内容".repeat(4),
            "begin_time": i * 100,
            "end_time": (i + 1) * 100,
            "sentence_end": true,
            "words": (0..20).map(|j| json!({
                "text": "词",
                "punctuation": "",
                "begin_time": j,
                "end_time": j + 1,
                "fixed": Value::Null,
                "speaker_id": Value::Null
            })).collect::<Vec<_>>()
        })).collect();
        let chunks: Vec<Value> = (0..200).map(|i| json!({
            "index": i,
            "start_ms": i * 1000,
            "end_ms": (i + 1) * 1000,
            "sentences": sentences.clone()
        })).collect();
        let original = json!({
            "id": "mcp-test",
            "name": "会议.wav",
            "text": long_text.clone(),
            "polished_text": long_polished.clone(),
            "chunks": chunks,
            "speakers": [],
            "parameters": {},
            "usage": {},
            "outputDir": "C:/out"
        });
        let full_len = original.to_string().len();
        let shaped = shape_record(original.clone(), &json!({})).unwrap();
        assert_eq!(shaped["text"].as_str().unwrap(), long_text);
        assert_eq!(shaped["polished_text"].as_str().unwrap(), long_polished);
        assert!(shaped.get("chunk_total").is_none());
        assert_eq!(shaped["chunks"].as_array().unwrap().len(), 200);
        let sentence = &shaped["chunks"][0]["sentences"][0];
        assert!(sentence.get("words").is_none());
        assert_eq!(sentence["text"], "句子内容".repeat(4));
        let shaped_len = shaped.to_string().len();
        assert!(shaped_len < 600_000, "默认 records 详情仍过大: {shaped_len}");
        assert!(shaped_len * 3 < full_len, "默认投影未显著减负: {shaped_len} vs {full_len}");

        let full = shape_record(original.clone(), &json!({"include_words": true})).unwrap();
        assert_eq!(full["chunks"][0]["sentences"][0]["words"].as_array().unwrap().len(), 20);

        let page = shape_record(original.clone(), &json!({"chunk_start": 5, "chunk_limit": 10})).unwrap();
        assert_eq!(page["chunks"].as_array().unwrap().len(), 10);
        assert_eq!(page["chunks"][0]["index"], 5);
        assert_eq!(page["chunk_start"], 5);
        assert_eq!(page["chunk_total"], 200);
        assert_eq!(page["text"].as_str().unwrap(), long_text);
        assert_eq!(page["polished_text"].as_str().unwrap(), long_polished);
        let page_words = shape_record(original, &json!({"include_words": true, "chunk_start": 5, "chunk_limit": 10})).unwrap();
        assert_eq!(page_words["chunks"][0]["sentences"][0]["words"].as_array().unwrap().len(), 20);
        assert!(shape_record(json!([]), &json!({})).is_err());
    }

    #[test]
    fn mcp_polish_dispatches_through_shared_queue_command() {
        assert_eq!(
            polish_command(&json!({"id":"mcp-1"})).unwrap(),
            Command::Polish { id: "mcp-1".into(), prompt_id: None }
        );
        assert_eq!(
            polish_command(&json!({"id":"mcp-1","prompt_id":"p1"})).unwrap(),
            Command::Polish { id: "mcp-1".into(), prompt_id: Some("p1".into()) }
        );
        assert!(polish_command(&json!({})).is_err());
    }

    #[test]
    fn capabilities_current_reflects_selected_settings() {
        let qwen = json!({"provider":"qwen","model":FLASH,"polish":{"provider":"bailian","model":"qwen3.8-flash"},"slice_seconds":10});
        assert_eq!(current_selection(&qwen), json!({
            "provider":"qwen","model":"qwen-audio-3.1-asr-flash",
            "polish":{"provider":"bailian","model":"qwen3.8-flash"}
        }));
        let mimo = json!({"provider":"mimo","model":"mimo-v2.5-asr","polish":{"provider":"bailian","model":"qwen3.8-flash"}});
        let current = current_selection(&mimo);
        assert_eq!(current["provider"], "mimo");
        assert_eq!(current["model"], "mimo-v2.5-asr");
    }
}
