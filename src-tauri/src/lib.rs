mod commands;
pub mod drivers;
pub mod export;
pub mod guard;
mod history;
mod json_file;
mod redact;
mod saved;
mod store;

use tauri::Manager;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let dir = app.path().app_config_dir()?;
            let history = history::History::new(dir.clone());
            app.manage(saved::SavedQueries::new(dir.clone()));
            app.manage(commands::AppState::new(store::Store::new(dir), history));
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
            commands::explain_query,
            commands::cancel_query,
            commands::set_writable,
            commands::list_history,
            commands::clear_history,
            commands::list_saved,
            commands::save_query,
            commands::create_folder,
            commands::mark_saved_run,
            commands::table_rows,
            commands::preview_changes,
            commands::apply_changes,
            commands::table_structure,
            commands::schema_diagram,
            commands::export_diagram,
            commands::preview_add_column,
            commands::add_column,
            commands::export_data,
            commands::cancel_export,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
