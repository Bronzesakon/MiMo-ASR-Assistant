mod app;
mod components;
mod design;
mod desktop;
mod file_list;
mod markdown;
mod preferences;
mod workspace;

use eframe::egui;

fn icon() -> Result<egui::IconData, Box<dyn std::error::Error + Send + Sync>> {
    Ok(eframe::icon_data::from_png_bytes(include_bytes!("../../../resources/icon.png"))?)
}

pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    let Some(_instance) = desktop::claim_instance()? else {return Ok(())};
    let icon=icon().map_err(|e|std::io::Error::other(e.to_string()))?;
    let options=eframe::NativeOptions {
        viewport:egui::ViewportBuilder::default().with_icon(icon)
            .with_inner_size([1200.,800.]).with_min_inner_size([960.,640.])
            .with_drag_and_drop(true),
        ..Default::default()
    };
    if let Err(err)=eframe::run_native(desktop::TITLE,options,Box::new(|cc|Ok(Box::new(app::App::new(cc)?)))) {
        rfd::MessageDialog::new().set_title(desktop::TITLE)
            .set_level(rfd::MessageLevel::Error)
            .set_description(err.to_string()).show();
        return Err(Box::new(err));
    }
    Ok(())
}
