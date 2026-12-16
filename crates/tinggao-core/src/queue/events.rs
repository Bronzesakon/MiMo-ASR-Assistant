use super::records::{FlashSnapshot, TaskStage};
use crate::state::{
    PauseCheckpoint, TaskEvent, TaskEventPayload, TaskFailurePayload,
    TaskOperation as EventOperation,
};
use std::collections::HashMap;
use std::sync::Mutex;
use tokio::sync::Notify;

#[derive(Clone, Debug)]
pub(super) enum TerminalEvent {
    Completed,
    Failed(Option<TaskFailurePayload>),
    Cancelled,
    Paused(PauseCheckpoint),
}

#[derive(Default)]
pub(super) struct Mail {
    pub(super) generation: u64,
    pub(super) sequence: u64,
    pub(super) delta: String,
    pub(super) stage: Option<TaskStage>,
    pub(super) progress: Option<u64>,
    pub(super) flash: Option<FlashSnapshot>,
    pub(super) terminal: Option<TerminalEvent>,
    pub(super) text: Option<String>,
    pub(super) tokens: Option<String>,
    pub(super) done: bool,
    pub(super) polish: bool,
    pub(super) run: String,
}
impl Mail {
    pub(super) fn accept_event(&mut self, event: &TaskEvent) -> bool {
        let expected_operation = if self.polish { EventOperation::Polish } else { EventOperation::Transcription };
        if event.schema_version != 1 || event.run_id != self.run || event.operation != expected_operation
            || event.generation == 0 || (self.generation != 0 && self.generation != event.generation)
            || event.sequence <= self.sequence || self.terminal.is_some() { return false; }
        match &event.payload {
            TaskEventPayload::Progress(payload) => {
                self.progress = Some(100 * payload.current / payload.total.max(1));
            }
            TaskEventPayload::Stage(payload) => self.stage = payload.stage,
            TaskEventPayload::Chunk(text) => self.delta.push_str(text),
            TaskEventPayload::Completed(text) => {
                self.terminal = Some(TerminalEvent::Completed);
                self.text = text.clone();
            }
            TaskEventPayload::Failed(failure) => {
                self.terminal = Some(TerminalEvent::Failed(Some(failure.clone())));
            }
            TaskEventPayload::Cancelled => self.terminal = Some(TerminalEvent::Cancelled),
            TaskEventPayload::Paused(checkpoint) => {
                self.terminal = Some(TerminalEvent::Paused(checkpoint.clone()));
            }
        }
        self.generation = event.generation;
        self.sequence = event.sequence;
        true
    }
}

#[derive(Default)]
pub(crate) struct Events { pub(super) slots: Mutex<HashMap<String, Mail>>, pub(super) wake: Notify }
impl crate::AppState {
    pub(super) fn mail(&self, id: &str, update: impl FnOnce(&mut Mail) -> bool) -> Result<(), String> {
        let mut slots = self.events.slots.lock().map_err(|_| "事件队列不可用")?;
        if slots.get_mut(id).is_some_and(update) { self.events.wake.notify_one(); }
        Ok(())
    }
    pub(crate) fn task_event(&self, event: TaskEvent) -> Result<(), String> {
        self.mail(&event.file_id, |mail| mail.accept_event(&event))
    }
    pub(crate) fn tokens(&self, id: &str, run: &str, token: &str) -> Result<(), String> {
        self.mail(id, |mail| { if mail.run != run { return false; } mail.tokens = Some(token.into()); true })
    }
    pub(crate) fn flash(&self, id: &str, run: &str, generation: u64, result: &crate::qwen::FlashResult) -> Result<(), String> {
        let bytes = serde_json::to_vec(result).map_err(|_| "Flash 结果无效")?;
        let flash: FlashSnapshot = serde_json::from_slice(&bytes).map_err(|_| "Flash 结果无效")?;
        self.mail(id, |mail| {
            if mail.run != run || mail.polish || mail.terminal.is_some() || (mail.generation != 0 && mail.generation != generation) { return false; }
            mail.generation = generation;
            mail.flash = Some(flash);
            true
        })
    }
}

#[cfg(test)]
mod typed_event_tests {
    use super::*;

    #[test]
    fn stage_payload_updates_mail_with_typed_stage() {
        let mut mail = Mail { run: "r".into(), ..Default::default() };
        let event = TaskEvent::new(
            "a",
            EventOperation::Transcription,
            "r",
            1,
            1,
            TaskEventPayload::Stage(crate::state::TaskStagePayload {
                stage: Some(TaskStage::Transcoding),
                ..Default::default()
            }),
        );
        assert!(mail.accept_event(&event));
        assert_eq!(mail.stage, Some(TaskStage::Transcoding));
    }
}
