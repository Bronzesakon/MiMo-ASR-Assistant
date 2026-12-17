#[cfg(not(all(windows,target_arch="x86_64")))]
compile_error!("TingGao 仅支持 Windows 10/11 x64");
pub mod api;
mod atomic;
mod audio;
mod base64;
mod business;
mod cancel;
mod commands;
mod config;
mod config_store;
pub mod constants;
mod dpapi;
pub mod endpoint;
mod ffmpeg_exe;
pub mod log;
pub mod mcp;
mod outputs;
mod prompt;
mod prompt_store;
pub mod provider;
mod queue;
mod qwen;
mod rate_limiter;
mod state;
#[cfg(test)]
mod task;
mod tools;
pub mod wav_codec;

pub use commands::{capabilities, config as settings, fs, prompts, transcribe::cleanup_file_temp};
pub use business::{
    business_get, business_set, business_snapshot, business_update, business_update_typed,
    business_update_with_key, BusinessSettingsPatch, BusinessSettingsSnapshot, QwenOptionsPatch,
};
pub use qwen::{
    Context as QwenContext, Options as QwenOptions, BASE_URL as QWEN_BASE_URL,
    CHAT_BASE_URL as QWEN_CHAT_BASE_URL, LANGUAGES as QWEN_LANGUAGES,
};
pub use queue::{
    dispatch, AdmissionReceipt, Command, FlashChunk, FlashParameters, FlashSentence, FlashSnapshot,
    FlashUsage, FlashWord, ImportItem, PolishStage, QueueSnapshot, Receipt, SpeakerRef, SubmitItem,
    TaskDetail, TaskOperation, TaskRecord, TaskSource, TaskStage, TaskStatus, TaskSummary,
};
use std::{path::PathBuf, sync::Arc};
use tokio::sync::{mpsc, Notify};

pub struct Paths {
    pub config: PathBuf,
    pub log: PathBuf,
    pub resources: PathBuf,
}
impl Paths {
    pub fn installed() -> std::io::Result<Self> {
        let bin = std::env::current_exe()?.parent().unwrap().to_owned();
        Self::from_root(dirs::config_dir(), bin)
    }
    fn from_root(root: Option<PathBuf>, bin: PathBuf) -> std::io::Result<Self> {
        let config=root.ok_or_else(||std::io::Error::other("无法定位 Roaming AppData"))?.join("com.tinggao.assistant");
        Ok(Self { log: config.join("logs"), config, resources:bin })
    }
}

#[test]
fn roaming_paths() {
    let p=Paths::from_root(Some("Roaming".into()),"bin".into()).unwrap();
    assert_eq!(p.config,PathBuf::from("Roaming/com.tinggao.assistant"));
    assert_eq!(p.log,p.config.join("logs"));
    assert!(Paths::from_root(None,"bin".into()).is_err());
}

pub struct Desktop {
    pub save: fn(String, &'static str) -> Option<PathBuf>,
    pub confirm: fn(&'static str) -> bool,
    pub request_key: Box<dyn Fn(String) -> Result<(),String> + Send + Sync>,
    pub notice: Box<dyn Fn(String) + Send + Sync>,
    pub repaint: Box<dyn Fn() + Send + Sync>,
}

pub struct AppState {
    paths: Paths,
    desktop: Desktop,
    pub config: config_store::SettingsRepository,
    prompts: prompt_store::PromptRepository,
    asr_mimo: rate_limiter::AsrRateLimiter,
    asr_qwen: rate_limiter::AsrRateLimiter,
    chat: rate_limiter::ChatRateLimiter,
    registry: state::TaskRegistry,
    ffmpeg: Option<ffmpeg_exe::FfmpegBin>,
    requests: mpsc::Sender<queue::Request>,
    events: queue::Events,
    changed: Notify,
}

impl AppState {
    pub fn open(paths: Paths, desktop: Desktop) -> Result<Arc<Self>,String> {
        log::init_log(&paths.log);
        let legacy = paths.resources.join("log");
        if legacy != paths.log && legacy.is_dir() {
            warn!("检测到旧安装目录下存在旧版日志目录，可从旧安装位置手动查看，本应用不会自动迁移");
        }
        fs::cleanup_legacy_temp();
        let app = Self::create(paths, desktop)?;
        mcp::start(app.clone());
        Ok(app)
    }

    fn create(paths: Paths, desktop: Desktop) -> Result<Arc<Self>,String> {
        let config = config_store::SettingsRepository::init(&paths);
        let prompts = prompt_store::PromptRepository::open(paths.config.clone());
        let ffmpeg = ffmpeg_exe::FfmpegBin::resolve(&paths.resources).map_err(|e| {
            warn!("捆绑 ffmpeg.exe 不可用，转码与媒体时长探测功能将被禁用: {}", e);
        }).ok();
        let (requests, rx) = mpsc::channel(64);
        let app = Arc::new(Self {
            paths, desktop, config, prompts, ffmpeg, requests,
            asr_mimo: rate_limiter::create_mimo_asr_limiter(),
            asr_qwen: rate_limiter::create_qwen_asr_limiter(),
            chat: rate_limiter::create_chat_limiter(),
            registry: state::TaskRegistry {tasks: Default::default()},
            events: Default::default(), changed: Notify::new(),
        });
        let cfg = business::load(&app)?;
        app.apply_asr_limits(
            cfg.mimo_concurrency,
            cfg.mimo_rpm,
            cfg.qwen_concurrency,
            cfg.qwen_rpm,
        );
        queue::start(app.clone(), rx, cfg.active_asr_concurrency())?;
        Ok(app)
    }

    /// 分别更新 MiMo 与 Qwen Flash 的并发上限和 RPM 上限；两个限流器各自维护独立窗口。
    pub(crate) fn apply_asr_limits(
        &self,
        mimo_concurrency: usize,
        mimo_rpm: usize,
        qwen_concurrency: usize,
        qwen_rpm: usize,
    ) {
        self.asr_mimo.0.set_concurrency(mimo_concurrency);
        self.asr_mimo.0.set_rpm(mimo_rpm);
        self.asr_qwen.0.set_concurrency(qwen_concurrency);
        self.asr_qwen.0.set_rpm(qwen_rpm);
    }

    /// 按任务实际使用的模型返回各自的限流器（Qwen Flash 与 MiMo 窗口互不共享）。
    pub(crate) fn asr_limiter(&self, flash: bool) -> &rate_limiter::RateLimiter {
        if flash {
            &self.asr_qwen.0
        } else {
            &self.asr_mimo.0
        }
    }
}

pub fn flush() { log::flush(); }
