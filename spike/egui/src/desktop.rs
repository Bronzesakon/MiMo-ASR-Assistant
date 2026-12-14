use crate::{
    markdown::{self, DEMO, Preview, Transcript},
    stream::{LIMIT, Run},
};
use eframe::egui::{self, FontData, FontDefinitions, FontFamily, ViewportCommand};
use std::{
    io,
    path::PathBuf,
    ptr::null,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tray_icon::{
    Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
    menu::{Menu, MenuEvent, MenuItem},
};
use windows_sys::{
    Win32::{
        Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE},
        System::Threading::CreateMutexW,
        UI::WindowsAndMessaging::{FindWindowW, SW_RESTORE, SetForegroundWindow, ShowWindow},
    },
    core::w,
};

pub const TITLE: &str = "MiMo · egui Phase 1";

pub struct Instance(HANDLE);
impl Drop for Instance {
    fn drop(&mut self) {
        // This instance owns one successful CreateMutexW handle, not the mutex lock.
        unsafe {
            CloseHandle(self.0);
        }
    }
}

pub fn claim_instance() -> io::Result<Option<Instance>> {
    // The object lives as long as the first process keeps its handle open.
    let (handle, error) = unsafe {
        let handle = CreateMutexW(null(), 0, w!("Local\\MiMo.egui.spike.v1"));
        (handle, GetLastError())
    };
    if handle.is_null() {
        return Err(io::Error::from_raw_os_error(error as i32));
    }
    let guard = Instance(handle);
    if error != ERROR_ALREADY_EXISTS {
        return Ok(Some(guard));
    }
    let title: Vec<u16> = TITLE.encode_utf16().chain([0]).collect();
    for _ in 0..100 {
        // The other instance may still be creating its native window.
        let hwnd = unsafe { FindWindowW(null(), title.as_ptr()) };
        if !hwnd.is_null() {
            unsafe {
                ShowWindow(hwnd, SW_RESTORE);
                SetForegroundWindow(hwnd);
            }
            return Ok(None);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Err(io::Error::new(
        io::ErrorKind::TimedOut,
        "MiMo spike window not ready",
    ))
}

fn fonts(ctx: &egui::Context) -> io::Result<String> {
    let dir = PathBuf::from(std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into()))
        .join("Fonts");
    for name in ["msyh.ttc", "simhei.ttf", "simsun.ttc"] {
        let Ok(data) = std::fs::read(dir.join(name)) else {
            continue;
        };
        let mut fonts = FontDefinitions::default();
        fonts
            .font_data
            .insert(name.into(), Arc::new(FontData::from_owned(data)));
        for family in [FontFamily::Proportional, FontFamily::Monospace] {
            fonts.families.entry(family).or_default().push(name.into());
        }
        ctx.set_fonts(fonts);
        return Ok(name.to_owned());
    }
    Err(io::Error::new(
        io::ErrorKind::NotFound,
        "缺少可用的中文系统字体",
    ))
}

type Error = Box<dyn std::error::Error + Send + Sync>;

fn tray(cc: &eframe::CreationContext<'_>, quit: Arc<AtomicBool>) -> Result<TrayIcon, Error> {
    let window = Arc::downgrade(cc.winit_window().ok_or("No native window")?);
    let ctx = cc.egui_ctx.clone();
    // A hidden window need not receive redraws. Restore it before waking egui.
    let show = move || {
        if let Some(window) = window.upgrade() {
            window.set_visible(true);
            window.set_minimized(false);
            window.focus_window();
            ctx.request_repaint();
        }
    };
    let left_click = show.clone();
    TrayIconEvent::set_event_handler(Some(move |event| {
        if matches!(
            event,
            TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            }
        ) {
            left_click();
        }
    }));
    let restore = MenuItem::with_id("show", "显示主窗口", true, None);
    let exit = MenuItem::with_id("quit", "退出", true, None);
    let menu = Menu::with_items(&[&restore, &exit])?;
    MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
        if event.id.as_ref() == "quit" {
            quit.store(true, Ordering::Release);
        }
        show();
    })));
    let mut rgba = Vec::new();
    for y in 0..32 {
        for x in 0..32 {
            let bar = matches!(x, 5..=8 | 23..=26) && (11..21).contains(&y)
                || matches!(x, 11..=14 | 17..=20) && (6..26).contains(&y);
            rgba.extend(if bar {
                [245, 250, 255, 255]
            } else {
                [22, 116, 108, 255]
            });
        }
    }
    Ok(TrayIconBuilder::new()
        .with_icon(Icon::from_rgba(rgba, 32, 32)?)
        .with_tooltip(TITLE)
        .with_menu_on_left_click(false)
        .with_menu(Box::new(menu))
        .build()?)
}

pub struct App {
    _tray: TrayIcon,
    quit: Arc<AtomicBool>,
    font: String,
    source: String,
    preview: Preview,
    dropped: String,
    auto: bool,
    warmup: u8,
    transcript: Transcript,
    run: Option<Run>,
    running: bool,
    stream_view: bool,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, auto: bool) -> Result<Self, Error> {
        let font = fonts(&cc.egui_ctx)?;
        let quit = Arc::new(AtomicBool::new(false));
        let mut preview = Preview::default();
        preview.update(DEMO);
        Ok(Self {
            _tray: tray(cc, quit.clone())?,
            quit,
            font,
            source: DEMO.into(),
            preview,
            dropped: String::new(),
            auto,
            warmup: 0,
            transcript: Transcript::default(),
            run: None,
            running: false,
            // Start on the same Markdown preview as the manual path, including syntax initialization.
            stream_view: false,
        })
    }

    fn start(&mut self, now: Instant) {
        self.transcript = Transcript::default();
        self.run = Some(Run::new(now).expect("process memory unavailable"));
        self.stream_view = true;
        self.running = true;
    }

    fn editor(&mut self, ui: &mut egui::Ui) {
        ui.columns(2, |cols| {
            cols[0].heading("Markdown");
            egui::ScrollArea::vertical()
                .id_salt("source")
                .show(&mut cols[0], |ui| {
                    let edit = egui::TextEdit::multiline(&mut self.source)
                        .desired_width(f32::INFINITY)
                        .desired_rows(28);
                    if ui.add(edit).changed() {
                        self.preview.update(&self.source);
                    }
                });
            cols[1].heading("预览");
            egui::ScrollArea::vertical()
                .id_salt("preview")
                .show(&mut cols[1], |ui| self.preview.show(ui));
        });
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        if self.quit.load(Ordering::Acquire) {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        } else if !self.auto
            && ctx.input(|i| i.viewport().close_requested())
            && let Some(window) = frame.winit_window()
        {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            window.set_visible(false);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let now = Instant::now();
        let ctx = ui.ctx().clone();
        if self.auto && self.run.is_none() {
            self.warmup += 1;
            if self.warmup >= 12 {
                self.start(now);
            }
            ctx.request_repaint();
        }
        let files = ctx.input(|i| i.raw.dropped_files.clone());
        if !files.is_empty() {
            self.dropped = files
                .iter()
                .filter_map(|file| file.path().file_name())
                .map(|name| name.to_string_lossy())
                .collect::<Vec<_>>()
                .join("、");
        }
        let dpi = ctx.native_pixels_per_point().unwrap_or(1.0) * 100.0;
        ui.horizontal(|ui| {
            ui.heading("MiMo");
            ui.separator();
            ui.add_enabled_ui(!self.running && !self.auto, |ui| {
                ui.selectable_value(&mut self.stream_view, false, "编辑与预览");
                if ui.button("开始 5 万字压测").clicked() {
                    self.start(now);
                }
            });
            ui.separator();
            ui.weak(format!("{} · DPI {dpi:.0}%", self.font));
            if let Some(run) = &self.run {
                ui.label(format!("{} 字 · {:.1} MiB", run.count, run.working_mib));
            }
        });
        if !self.dropped.is_empty() {
            ui.add(egui::Label::new(format!("已拖入：{}", self.dropped)).truncate());
        }
        ui.separator();
        if self.stream_view {
            let mut chunk = None;
            if self.running
                && let Some(run) = &mut self.run
            {
                let completed = run.count == LIMIT;
                chunk = run
                    .tick(now, frame.info().cpu_usage)
                    .expect("memory sample");
                if completed {
                    run.finish(self.transcript.len()).expect("memory report");
                    self.running = false;
                    if self.auto {
                        ctx.send_viewport_cmd(ViewportCommand::Close);
                    }
                }
                ctx.request_repaint();
            }
            let visible = self.transcript.show(ui, chunk, &mut self.preview.cache);
            if self.running
                && let Some(run) = &mut self.run
            {
                run.rendered(now.elapsed(), visible);
            }
        } else {
            self.editor(ui);
        }
        markdown::guard_links(&ctx);
    }
}
