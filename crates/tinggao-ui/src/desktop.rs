use eframe::egui::{self, FontData, FontDefinitions, FontFamily, };
use std::{
    io,
    path::PathBuf,
    ptr::null,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration},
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

pub const TITLE: &str = "听稿";
pub const BOLD_FAMILY: &str = "tinggao-bold";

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
        let handle = CreateMutexW(null(), 0, w!("Local\\TingGao.Assistant"));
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
        "听稿窗口未就绪",
    ))
}

pub fn fonts(ctx: &egui::Context) -> io::Result<String> {
    let dir = PathBuf::from(std::env::var_os("WINDIR").unwrap_or_else(|| r"C:\Windows".into()))
        .join("Fonts");
    let mut definitions = FontDefinitions::default();
    let mut loaded = Vec::new();

    // The legacy Tauri renderer used the Windows UI fonts with CJK fallbacks.
    for (file, key, family) in [
        ("segoeui.ttf", "segoeui", FontFamily::Proportional),
        ("consola.ttf", "consola", FontFamily::Monospace),
    ] {
        let Ok(data) = std::fs::read(dir.join(file)) else {
            continue;
        };
        definitions
            .font_data
            .insert(key.into(), Arc::new(FontData::from_owned(data)));
        definitions
            .families
            .entry(family)
            .or_default()
            .insert(0, key.into());
        loaded.push(file);
    }

    for (file, key) in [("msyh.ttc", "microsoft-yahei"), ("simhei.ttf", "simhei"), ("simsun.ttc", "simsun")] {
        let Ok(data) = std::fs::read(dir.join(file)) else {
            continue;
        };
        definitions
            .font_data
            .insert(key.into(), Arc::new(FontData::from_owned(data)));
        for family in [FontFamily::Proportional, FontFamily::Monospace] {
            definitions.families.entry(family).or_default().push(key.into());
        }
        loaded.push(file);
        break;
    }

    let mut bold = Vec::new();
    for (file, key) in [("segoeuib.ttf", "segoeui-bold"), ("msyhbd.ttc", "microsoft-yahei-bold")] {
        let Ok(data) = std::fs::read(dir.join(file)) else {
            continue;
        };
        definitions
            .font_data
            .insert(key.into(), Arc::new(FontData::from_owned(data)));
        bold.push(key.to_owned());
        loaded.push(file);
    }
    if !bold.is_empty() {
        // Bold glyphs first, then the regular proportional chain so missing glyphs
        // still render as readable text instead of tofu boxes.
        if let Some(regular) = definitions.families.get(&FontFamily::Proportional) {
            for key in regular {
                if !bold.contains(key) {
                    bold.push(key.clone());
                }
            }
        }
        definitions
            .families
            .insert(FontFamily::Name(BOLD_FAMILY.into()), bold);
    }

    if loaded.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "缺少可用的系统字体",
        ));
    }
    ctx.set_fonts(definitions);
    Ok(loaded.join("+"))
}

type Error = Box<dyn std::error::Error + Send + Sync>;

pub fn tray(cc: &eframe::CreationContext<'_>, quit: Arc<AtomicBool>) -> Result<TrayIcon, Error> {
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
    let icon = crate::icon()?;
    Ok(TrayIconBuilder::new()
        .with_icon(Icon::from_rgba(icon.rgba, icon.width, icon.height)?)
        .with_tooltip(TITLE)
        .with_menu_on_left_click(false)
        .with_menu(Box::new(menu))
        .build()?)
}
