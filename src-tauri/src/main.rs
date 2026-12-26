// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // `teiu-studio mcp` serves an assistant and opens no window. A windowed
    // program on Windows still gets the pipes its parent gives it.
    if std::env::args().nth(1).as_deref() == Some("mcp") {
        std::process::exit(teiu_studio_lib::mcp::run_stdio());
    }
    // Run by the Windows uninstaller, before it removes the program.
    #[cfg(windows)]
    if std::env::args().nth(1).as_deref() == Some("purge-app-data") {
        std::process::exit(teiu_studio_lib::uninstall::run());
    }
    teiu_studio_lib::run()
}
