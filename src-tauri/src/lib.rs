mod commands;
pub mod drivers;
pub mod guard;
mod store;

use tauri::Manager;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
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
            commands::table_rows,
            commands::preview_changes,
            commands::apply_changes,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
