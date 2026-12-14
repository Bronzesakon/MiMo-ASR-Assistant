#[cfg(not(all(windows, target_arch = "x86_64")))]
compile_error!("MiMo Phase 1 requires Windows x64");

mod desktop;
mod markdown;
mod stream;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let auto = std::env::args_os().skip(1).any(|arg| arg == "--stress");
    let Some(_instance) = desktop::claim_instance()? else {
        return Ok(());
    };
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([1200.0, 800.0])
            .with_min_inner_size([960.0, 640.0])
            .with_drag_and_drop(true),
        ..Default::default()
    };
    eframe::run_native(
        desktop::TITLE,
        options,
        Box::new(move |cc| Ok(Box::new(desktop::App::new(cc, auto)?))),
    )?;
    Ok(())
}
