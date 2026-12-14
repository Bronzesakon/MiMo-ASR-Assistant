use super::*;
#[derive(Default)]
pub(super) struct Mail {
    pub(super) generation: u64, pub(super) sequence: u64, pub(super) delta: String, pub(super) stage: Option<String>, pub(super) progress: Option<u64>,
    pub(super) flash: Option<Value>, pub(super) terminal: Option<String>, pub(super) text: Option<String>, pub(super) tokens: Option<String>,
    pub(super) done: bool, pub(super) polish: bool, pub(super) run: String,
}
impl Mail {
    pub(super) fn accept(&mut self, e:&Value) -> bool {
        let generation=e["generation"].as_u64().unwrap_or(0);
        let seq=e["sequence"].as_u64().unwrap_or(0);
        if e["schemaVersion"]!=1 || e["runId"]!=self.run || e["operation"]!=operation(self.polish)
            || generation==0 || (self.generation!=0 && self.generation!=generation) || seq<=self.sequence || self.terminal.is_some() {return false;}
        let p=&e["payload"];
        match string(e,"kind") {
            "progress" => self.progress=Some(100*p["current"].as_u64().unwrap_or(0)/p["total"].as_u64().unwrap_or(1).max(1)),
            "stage" => self.stage=p["stage"].as_str().map(String::from),
            "chunk" => self.delta.push_str(string(p,"text")),
            kind @ ("completed"|"failed"|"cancelled"|"paused") => {
                self.terminal=Some(kind.to_owned());
                if kind=="completed" {self.text=p["text"].as_str().map(String::from);}
            }
            "started"=>(), _=>return false,
        }
        self.generation=generation;
        self.sequence=seq;
        true
    }
}
#[derive(Default)]
pub(crate) struct Events { pub(super) slots: Mutex<HashMap<String,Mail>>, pub(super) wake: Notify }
impl AppState {
    pub(super) fn mail(&self,id:&str, update:impl FnOnce(&mut Mail)->bool)->Result<(),String>{
        let mut slots=self.events.slots.lock().map_err(|_|"事件队列不可用")?;
        if slots.get_mut(id).is_some_and(update) { self.events.wake.notify_one(); }
        Ok(())
    }
    pub(crate) fn task_event(&self,raw:&str)->Result<(),String>{
        let event:Value=serde_json::from_str(raw).map_err(|_|"任务事件无效")?;
        self.mail(string(&event,"fileId"), |m|m.accept(&event))
    }
    pub(crate) fn tokens(&self,id:&str,run:&str,token:&str)->Result<(),String>{
        self.mail(id,|m| {if m.run!=run{return false;}m.tokens=Some(token.into());true})
    }
    pub(crate) fn flash(&self,id:&str,run:&str,generation:u64,result:&crate::qwen::FlashResult)->Result<(),String>{
        let mut v=serde_json::to_value(result).map_err(|_|"Flash 结果无效")?;
        scrub(&mut v);
        self.mail(id,|m| {
            if m.run!=run || m.polish || m.terminal.is_some() || (m.generation!=0 && m.generation!=generation) {return false;}
            m.generation=generation;
            m.flash=Some(v);true
        })
    }
}
