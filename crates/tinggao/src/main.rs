#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() -> Result<(), Box<dyn std::error::Error>> {
    if std::env::args_os().skip(1).any(|arg|arg=="--mcp") {
        if tinggao_core::mcp::stdio().is_err() {
            std::process::exit(1);
        }
        return Ok(());
    }
    let rt = tokio::runtime::Runtime::new()?;
    let guard = rt.enter();
    let result = tinggao_ui::run();
    drop(guard);
    tinggao_core::flush();
    result
}
