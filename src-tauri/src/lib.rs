mod app_icon;
pub mod backup;
mod backup_commands;
mod commands;
mod cql;
mod document_commands;
pub mod drivers;
pub mod export;
pub mod guard;
mod history;
pub mod import;
mod json_file;
mod key_commands;
pub mod key_transfer;
pub mod mcp;
mod mcp_commands;
mod mysql_script;
mod oraclesql;
mod redact;
mod redis_script;
mod saved;
mod socks;
pub mod ssh;
mod store;
mod tsql;

use tauri::{DragDropEvent, Manager, WindowEvent};

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let dir = app.path().app_config_dir()?;
            let history = history::History::new(dir.clone());
            // Some Linux desktops define no documents folder.
            let documents = app
                .path()
                .document_dir()
                .or_else(|_| app.path().home_dir())?;
            app.manage(backup_commands::BackupState::new(backup::Backups::new(
                dir.clone(),
                documents.join("Teiú Studio").join("backups"),
            )));
            app.manage(saved::SavedQueries::new(dir.clone()));
            let known_hosts = dir.join("known_hosts");
            mcp_commands::start(app.handle(), &dir);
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
            commands::pick_key_file,
            commands::save_connection,
            commands::duplicate_connection,
            commands::delete_connection,
            commands::connect,
            commands::disconnect,
            commands::disconnect_if_idle,
            commands::tree_children,
            commands::object_definition,
            commands::drop_object,
            document_commands::find_documents,
            document_commands::insert_document,
            document_commands::replace_document,
            document_commands::delete_document,
            document_commands::explain_documents,
            document_commands::collection_structure,
            document_commands::create_index,
            document_commands::drop_index,
            document_commands::document_statistics,
            document_commands::profiling_level,
            document_commands::set_profiling_level,
            commands::completion,
            commands::table_keys,
            commands::run_query,
            commands::explain_query,
            commands::profile_snapshot,
            commands::cancel_query,
            commands::set_writable,
            commands::scan_keys,
            commands::read_key,
            commands::set_key_expiry,
            commands::save_key,
            commands::delete_key,
            key_commands::slow_log,
            key_commands::export_keys,
            key_commands::import_keys,
            commands::list_history,
            commands::clear_history,
            commands::list_saved,
            commands::save_query,
            commands::create_folder,
            commands::delete_saved,
            commands::rename_folder,
            commands::delete_folder,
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
            backup_commands::list_backups,
            backup_commands::set_backup_schedule,
            backup_commands::run_scheduled_backup,
            backup_commands::choose_backup_folder,
            backup_commands::check_backup_tools,
            backup_commands::back_up,
            backup_commands::choose_restore_file,
            backup_commands::restore_backup,
            backup_commands::cancel_backup,
            mcp_commands::mcp_state,
            mcp_commands::set_mcp_enabled,
            mcp_commands::create_assistant,
            mcp_commands::rotate_assistant_token,
            mcp_commands::delete_assistant,
            mcp_commands::revoke_assistant,
            mcp_commands::set_grant,
            mcp_commands::mcp_preset,
            mcp_commands::mcp_activity,
            mcp_commands::clear_mcp_activity,
            mcp_commands::mcp_approvals_ready,
            mcp_commands::mcp_pending_approvals,
            mcp_commands::mcp_answer_approval,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
