mod commands;
pub mod drivers;
pub mod export;
pub mod guard;
mod store;

use tauri::Manager;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let dir = app.path().app_config_dir()?;
            app.manage(commands::AppState::new(store::Store::new(dir)));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::list_connections,
            commands::test_connection,
            commands::save_connection,
            commands::duplicate_connection,
            commands::delete_connection,
            commands::connect,
            commands::disconnect,
            commands::tree_children,
            commands::completion,
            commands::run_query,
            commands::cancel_query,
            commands::set_writable,
            commands::export_data,
            commands::cancel_export,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
