//! One writer for manual and MCP jobs. Workers have one coalescing mailbox per run;
//! the wakeup is expendable, the accumulated text, metadata and terminal event are not.
use crate::{business, commands::{self, transcribe, ApiParams}, provider, AppState};
use serde_json::{json, Value};
use std::{collections::{HashMap, VecDeque}, sync::{Arc, Mutex}, time::Duration};
use tokio::sync::{mpsc, oneshot, Notify};

mod records;
#[cfg(test)]
mod tests;
use records::*;
type Reply = Result<Value, String>;
pub(crate) struct Request { name: String, args: Value, reply: oneshot::Sender<Reply> }
pub async fn dispatch(app: &Arc<AppState>, name: &str, args: Value) -> Reply {
    let (reply, rx) = oneshot::channel();
    app.requests.try_send(Request {name:name.into(),args,reply}).map_err(|_|"应用忙，请稍后重试")?;
    tokio::time::timeout(Duration::from_secs(35),rx).await.map_err(|_|"应用响应超时，操作可能已提交，请查询记录")?.map_err(|_|"应用已退出")?
}

mod events;
pub(crate) use events::Events;
use events::Mail;
fn operation(polish:bool)->&'static str {if polish {"polish"}else{"transcription"}}
struct Job { id:String, resume:bool, prompt:Option<String> }
struct Queue {
    files:Vec<Value>, pending:VecDeque<Job>, running:Vec<String>, limit:usize,
}
impl Queue {
    fn find(&self,id:&str)->Result<usize,String>{self.files.iter().position(|f|f["id"]==id).ok_or_else(||"任务不存在".into())}
    fn enqueue(&mut self,index:usize,resume:bool,prompt:Option<String>)->Result<(),String>{
        let f=&mut self.files[index];
        if active(f) && !(resume && f["status"]=="paused") || resume!=(f["status"]=="paused") {return Err("当前任务状态不支持此操作".into());}
        f["status"]=json!("queued");f["error"]=Value::Null;
        f["queuedOperation"]=json!(operation(prompt.is_some()));
        self.pending.push_back(Job{id:string(f,"id").into(),resume,prompt});Ok(())
    }
    fn admit(&mut self,items:&Value,manual:bool)->Reply {
        let inputs=items.as_array().filter(|a|!a.is_empty() && a.len()<=crate::constants::MAX_IMPORT_BATCH).ok_or("请检查导入数量")?;
        let mut new=Vec::new();let mut rows=Vec::new();
        for input in inputs {
            let path=required(&input["path"])?;
            let id=if manual {format!("ui-{}",business::next_id())}else{required(&input["id"])?.to_owned()};
            if !manual {required(&input["outputDir"])?;}
            let key=path_key(path);
            if let Some(f)=self.files.iter().chain(&new).find(|f|f["id"]==id || path_key(string(f,"path"))==key) {
                let mut r=summary(f);r["duplicate"]=json!(true);rows.push(r);continue;
            }
            let name=path.rsplit(['/', '\\']).next().unwrap_or_default();
            if manual && !crate::constants::IMPORT_EXTENSIONS.iter().any(|ext|name.rsplit_once('.').is_some_and(|(_,e)|e.eq_ignore_ascii_case(ext))) {return Err("不支持的文件格式".into());}
            let f=json!({"id":id,"name":name,"path":path,"source":if manual{"manual"}else{"mcp"},"size":input["size"].as_u64().unwrap_or(0),"duration":input["duration"].as_f64().unwrap_or(0.),"outputDir":input["outputDir"],"status":"waiting","progress":0,"language":"auto","transcription":"","polished":"","transcriptionWordCount":0,"polishedWordCount":0,"polishStage":"idle"});
            rows.push(summary(&f));new.push(f);
        }
        if self.files.len()+new.len()>crate::constants::MAX_FILE_LIST_ITEMS{return Err("文件列表已达上限".into());}
        for f in new {self.files.push(f);if !manual {self.enqueue(self.files.len()-1,false,None)?;}}
        Ok(Value::Array(rows))
    }
    async fn pump(&mut self,app:&Arc<AppState>){
        while self.running.len()<self.limit {
            let Some(job)=self.pending.pop_front() else{break};
            let idx=self.find(&job.id).unwrap();let f=&mut self.files[idx];
            let polish=job.prompt.is_some();let run=business::next_id();
            let params=match parameters(app,polish,job.resume.then_some(string(f,"model"))).await {
                Ok(p)=>p,Err(msg)=>{failed(f,polish);f["error"]=json!(msg);if job.resume {f["status"]=json!("paused");}continue;}
            };
            if polish {f["polished"]=json!("");f["polishedWordCount"]=json!(0);f["polishStage"]=json!("sending");}
            else if !job.resume {
                for k in ["transcription","polished"] {f[k]=json!("");}
                for k in ["transcriptionWordCount","polishedWordCount","progress"] {f[k]=json!(0);}
                for k in ["flash","paths","tokens"] {f[k]=Value::Null;}
                f["polishStage"]=json!("idle");f["model"]=json!(params.model);
            }
            f["stage"]=Value::Null;f["queuedOperation"]=Value::Null;
            f["status"]=json!(if polish{"polishing"}else{"processing"});
            f["runId"]=json!(run);f["generation"]=json!(0);
            self.running.push(job.id.clone());
            app.events.slots.lock().unwrap().insert(job.id.clone(),Mail{run:run.clone(),polish,..Default::default()});
            let name=string(f,"name").to_owned();let path=string(f,"path").to_owned();
            let text=string(f,"transcription").to_owned();let app=app.clone();
            tokio::spawn(async move {
                let id=job.id;
                let work=async {
                    if let Some(system_prompt)=job.prompt {
                        commands::chat::start_chat(app.clone(),commands::StartChatRequest {file_id:id.clone(),file_name:name,system_prompt,user_text:text,audio_data_url:None,response_format:None,api_params:params},run.clone()).await
                    }else if job.resume {
                        transcribe::resume_transcription(app.clone(),id.clone(),name,"transcription".into(),run.clone(),params).await
                    }else{
                        transcribe::process_and_transcribe(app.clone(),id.clone(),path,"transcription".into(),run.clone(),params).await
                    }
                };
                use futures::FutureExt;
                let ok=std::panic::AssertUnwindSafe(work).catch_unwind().await.is_ok_and(|r|r.is_ok());
                let _=app.mail(&id,|m|{if m.run!=run{return false;}m.done=true;
                    if m.terminal.is_none(){m.terminal=Some(if ok{"cancelled"}else{"failed"}.into());}true});
            });
        }
    }
    async fn drain(&mut self,app:&Arc<AppState>)->bool {
        let mut dirty=false;
        for id in self.running.clone(){
            let idx=self.find(&id).unwrap();let f=&mut self.files[idx];
            let terminal={
                let mut slots=app.events.slots.lock().unwrap();
                let Some(m)=slots.get_mut(&id) else{continue};
                f["generation"]=json!(m.generation);
                if let Some(t)=m.tokens.take(){f["tokens"]=json!(t);}
                if let Some(s)=m.stage.take(){f["stage"]=json!(s);}
                if let Some(n)=m.progress.take(){f["progress"]=json!(n);if f["status"]=="processing"{f["status"]=json!("transcribing");dirty=true;}}
                if !m.delta.is_empty(){
                    let k=if m.polish{"polished"}else{"transcription"};
                    if m.polish {f["polishStage"]=json!("streaming");}
                    if let Value::String(s)=&mut f[k]{s.push_str(&m.delta);}
                    m.delta.clear();
                }
                if !m.done {continue;}
                slots.remove(&id).unwrap()
            };
            dirty=true;
            let export=!terminal.polish && terminal.terminal.as_deref()==Some("completed");
            finish(f,terminal);
            if export && f["source"]=="mcp" {
                let row=record(f);let speakers=row["speakers"].as_array().is_some_and(|a|!a.is_empty());
                match business::job_export(app.clone(),id.clone(),row,vec!["txt".into(),"json".into(),"meta".into()],speakers).await {
                    Ok(paths)=>f["paths"]=json!(paths),Err(_)=>f["error"]=json!("自动导出失败，转写结果已保留"),
                }
            }
            self.running.retain(|key|key!=&id);
        }
        dirty
    }
    async fn cancel(&mut self,app:&Arc<AppState>,i:usize,polish:bool)->Result<(),String>{
        let f=&mut self.files[i];let id=string(f,"id").to_owned();
        let queued=self.pending.iter().position(|j|j.id==id);
        if !active(f) || queued.map(|n|self.pending[n].prompt.is_some()).unwrap_or(f["status"]=="polishing")!=polish {return Err("当前任务无法取消".into());}
        if queued.is_none_or(|n|self.pending[n].resume) {
            let run=string(f,"runId").to_owned();
            // The worker can be scheduled after its first cancellation request.
            while self.running.contains(&id) && !app.registry.tasks.lock().await.get(&id).is_some_and(|e|e.run_id==run) {
                if app.events.slots.lock().unwrap().get(&id).is_none_or(|m|m.done){return Err("任务已经结束".into());}
                tokio::task::yield_now().await;
            }
            transcribe::cancel_task(app.clone(),id.clone(),string(f,"name").into(),operation(polish).into(),run,f["generation"].as_u64().unwrap_or(0)).await.map_err(|_|"取消失败，记录已保留")?;
        }
        if let Some(n)=queued {self.pending.remove(n);}
        self.running.retain(|k|k!=&id);app.events.slots.lock().unwrap().remove(&id);
        f["queuedOperation"]=Value::Null;f["status"]=json!(if polish{"completed"}else{"cancelled"});
        if polish {f["polishStage"]=json!("idle");}Ok(())
    }
    async fn command(&mut self,app:&Arc<AppState>,name:&str,a:&Value)->Reply {
        match name {
            "queue"=>return Ok(json!({"concurrency":self.limit,"running":self.running.iter().map(|id|summary(&self.files[self.find(id).unwrap()])).collect::<Vec<_>>(),"queued":self.pending.iter().map(|j|summary(&self.files[self.find(&j.id).unwrap()])).collect::<Vec<_>>()})),
            "records" if a["id"].is_null()=>return Ok(Value::Array(self.files.iter().map(summary).collect())),
            "prompts"=>return prompts(app,a).await,
            "settings_reload"=>return Ok(json!({"ok":true})),
            "import"|"submit"=>{
                if name=="submit" {parameters(app,false,None).await?;}
                let mut rows=self.admit(&a["items"],name=="import")?;
                self.pump(app).await;
                for row in rows.as_array_mut().unwrap(){if row["duplicate"]!=true {*row=summary(&self.files[self.find(string(row,"id"))?]);}}
                return Ok(rows);
            }
            _=>(),
        }
        let id=required(&a["id"])?;let i=self.find(id)?;let f=&self.files[i];
        match name {
            "records"=>return Ok(record(f)),
            "remove"=>{if active(f){self.cancel(app,i,f["status"]=="polishing" || f["queuedOperation"]=="polish").await?;}self.files.remove(i);return Ok(Value::Null);}
            "task"=>match string(a,"action") {
                "retry"|"resume"=>{let resume=a["action"]=="resume";parameters(app,false,resume.then_some(string(f,"model"))).await?;self.enqueue(i,resume,None)?;}
                "pause" if f["status"]=="transcribing"=>{
                    transcribe::pause_task(app.clone(),id.into(),string(f,"name").into(),string(f,"runId").into(),f["generation"].as_u64().unwrap_or(0)).await.map_err(|_|"暂停失败")?;
                    self.files[i]["status"]=json!("pausing");
                }
                "cancel"=>self.cancel(app,i,false).await?,_=>return Err("当前任务状态不支持此操作".into()),
            },
            "cancel_polish"=>self.cancel(app,i,true).await?,
            "polish"=>{
                if active(f)||string(f,"transcription").is_empty(){return Err("暂无可规整的转写结果".into());}
                parameters(app,true,None).await?;
                let doc=app.prompts.load().await?;
                let pid=a["prompt_id"].as_str().unwrap_or(&doc.selected_prompt_id);
                let doc=app.prompts.select(pid).await?;
                let prompt=doc.prompts.into_iter().find(|p|p.id==pid).ok_or("提示词不存在")?;
                self.enqueue(i,false,Some(prompt.content))?;
            }
            _=>return Err("未知业务操作".into()),
        }
        self.pump(app).await;Ok(summary(&self.files[i]))
    }
}

async fn parameters(app:&Arc<AppState>,polish:bool,resume:Option<&str>)->Result<ApiParams,String>{
    let cfg=app.config.snapshot().await.config;let b=business::load(app)?;
    let pid=if polish {&cfg.polish_provider}else{&cfg.asr_provider};
    if if polish {pid==provider::BAILIAN}else{resume.map_or(b.provider=="qwen",|s|s==FLASH)} {
        if b.qwen_key.is_empty(){return Err("请先配置百炼 API Key".into());}
        return Ok(ApiParams{base_url:String::new(),api_key:String::new(),model:if polish{provider::BAILIAN_QWEN}else{FLASH}.into(),language:Some("auto".into())});
    }
    let (base_url,api_key)=if let Some(p)=cfg.custom_providers.iter().find(|p|polish && &p.id==pid){(p.base_url.clone(),p.api_key.clone())}else{
        let p=provider::get_providers().into_iter().find(|p|&p.id==pid).ok_or("请选择服务商")?;
        (p.base_url,cfg.provider_keys.get(pid).cloned().unwrap_or_default())
    };
    if api_key.trim().is_empty(){return Err("请先配置服务商 API Key".into());}
    Ok(ApiParams{base_url,api_key,model:if polish{cfg.polish_model}else{cfg.transcription_model},language:Some("auto".into())})
}
const FLASH:&str="qwen-audio-3.1-asr-flash";
pub(crate) fn start(app:Arc<AppState>,mut rx:mpsc::Receiver<Request>,limit:usize)->Result<(),String>{
    let mut files=business::history_get(app.clone())?;
    let mut changed=false;
    for f in &mut files {changed|=recover(f)?;}
    let mut q=Queue{files,pending:Default::default(),running:vec![],limit};
    if changed {persist(&app,&q)?;}
    tokio::spawn(async move {
        loop {
            let mut response=None;
            let dirty=tokio::select! {
                _=app.events.wake.notified()=>q.drain(&app).await,
                _=app.changed.notified()=>{if let Ok(b)=business::load(&app){q.limit=b.concurrency;}true},
                req=rx.recv()=>{
                    let Some(req)=req else{break};
                    let result=q.command(&app,&req.name,&req.args).await;
                    let dirty=result.is_ok() && !matches!(req.name.as_str(),"queue"|"records"|"prompts");
                    response=Some((req.reply,result));dirty
                }
            };
            if dirty {
                q.pump(&app).await;
                if let Err(e)=persist(&app,&q){(app.desktop.notice)(e);}
            }
            // 读快照不能触发下一次刷新；流式事件即使无需落盘也要通知界面。
            if dirty || response.is_none() { (app.desktop.repaint)(); }
            if let Some((tx,result))=response{let _=tx.send(result);}
        }
    });Ok(())
}
fn persist(app:&Arc<AppState>,q:&Queue)->Result<(),String>{business::history_save(app.clone(),q.files.iter().map(history).collect())}
