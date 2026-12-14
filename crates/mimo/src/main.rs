#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() -> Result<(), Box<dyn std::error::Error>> {
    if std::env::args_os().skip(1).any(|arg|arg=="--mcp") {
        if mimo_core::mcp::stdio().is_err() {
            std::process::exit(1);
        }
        return Ok(());
    }
    let rt = tokio::runtime::Runtime::new()?;
    let guard = rt.enter();
    let result = mimo_ui::run();
    drop(guard);
    mimo_core::flush();
    result
}
