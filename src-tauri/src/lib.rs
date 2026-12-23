mod app_icon;
mod commands;
pub mod drivers;
pub mod export;
pub mod guard;
mod history;
pub mod import;
mod json_file;
mod redact;
mod saved;
pub mod ssh;
mod store;

use tauri::{DragDropEvent, Manager, WindowEvent};

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let dir = app.path().app_config_dir()?;
            let history = history::History::new(dir.clone());
            app.manage(saved::SavedQueries::new(dir.clone()));
            let known_hosts = dir.join("known_hosts");
            let store = store::Store::new(dir);
            app.manage(commands::AppState::new(store, history, known_hosts));
            Ok(())
        })
        .on_window_event(|window, event| {
            // Handled here, so the interface never names a path to read.
            if let WindowEvent::DragDrop(DragDropEvent::Drop { paths, .. }) = event {
                commands::file_dropped(window, paths);
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::list_connections,
            commands::test_connection,
            commands::trust_host_key,
            commands::save_connection,
            commands::duplicate_connection,
            commands::delete_connection,
            commands::connect,
            commands::disconnect,
            commands::disconnect_if_idle,
            commands::tree_children,
            commands::completion,
            commands::run_query,
            commands::explain_query,
            commands::profile_snapshot,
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
            app_icon::set_app_icon,
            commands::export_data,
            commands::cancel_export,
            commands::choose_import_file,
            commands::import_file,
            commands::cancel_import,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
