mod app_icon;
pub mod backup;
mod backup_commands;
mod commands;
mod cql;
mod document_commands;
pub mod drivers;
pub mod export;
mod fonts;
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
mod role_commands;
mod saved;
mod socks;
mod sql_files;
pub mod ssh;
mod store;
mod system_integration;
mod tsql;
pub mod uninstall;
mod updates;
mod versions;

use tauri::{DragDropEvent, Manager, WindowEvent};

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default();
    // Opening a file while the app runs starts it again on Windows and Linux: the
    // second launch hands its arguments to the first and ends. macOS does this
    // itself. A development run stays apart from an installed one.
    #[cfg(any(windows, target_os = "linux"))]
    let builder = if tauri::is_dev() {
        builder
    } else {
        builder.plugin(tauri_plugin_single_instance::init(|app, args, cwd| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.set_focus();
            }
            let args = args.into_iter().map(Into::into);
            sql_files::opened_by_system(app, sql_files::from_args(args, cwd.as_ref()));
        }))
    };
    builder
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(updates::Updates::default())
        // Managed before setup: macOS may ask for a file before it runs.
        .manage(sql_files::Waiting::default())
        .setup(|app| {
            let dir = app.path().app_config_dir()?;
            let history = history::History::new(dir.clone());
            // Some Linux desktops define no documents folder.
            let documents = app
                .path()
                .document_dir()
                .or_else(|_| app.path().home_dir())?;
            // Large, and only for this computer: not the folder that may follow the user.
            let tools = app.path().app_local_data_dir()?.join("tools");
            app.manage(backup_commands::BackupState::new(
                backup::Backups::new(dir.clone(), documents.join("Teiú Studio").join("backups")),
                backup::Downloads::new(tools),
            ));
            app.manage(saved::SavedQueries::new(dir.clone()));
            app.manage(sql_files::Recent::new(dir.clone()));
            let cwd = std::env::current_dir().unwrap_or_default();
            sql_files::opened_by_system(
                app.handle(),
                sql_files::from_args(std::env::args_os(), &cwd),
            );
            let known_hosts = dir.join("known_hosts");
            mcp_commands::start(app.handle(), &dir);
            let store = store::Store::new(dir);
            app.manage(commands::AppState::new(store, history, known_hosts));
            Ok(())
        })
        .on_window_event(|window, event| {
            // Handled here, so the interface never names a path to read.
            if let WindowEvent::DragDrop(event) = event {
                if let DragDropEvent::Drop { paths, .. } = event {
                    commands::file_dropped(window, paths);
                }
                sql_files::drag(window, event);
            }
        })
        .invoke_handler(tauri::generate_handler![
            fonts::installed_fonts,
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
            commands::uncommitted_work,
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
            role_commands::list_roles,
            role_commands::role_privileges,
            role_commands::preview_role_changes,
            role_commands::preview_role_drop,
            role_commands::apply_role_changes,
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
            commands::create_key,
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
            system_integration::system_integration,
            system_integration::apply_system_integration,
            sql_files::take_system_files,
            sql_files::take_dropped_files,
            sql_files::choose_sql_files,
            sql_files::recent_files,
            sql_files::open_recent_file,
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
            backup_commands::backup_tool_offer,
            backup_commands::list_downloaded_tools,
            backup_commands::download_backup_tools,
            backup_commands::cancel_download,
            backup_commands::remove_downloaded_tools,
            backup_commands::list_dump_tables,
            backup_commands::preview_sql_dump,
            backup_commands::choose_dump_file,
            backup_commands::export_sql_dump,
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
            updates::check_update,
            updates::download_update,
            updates::cancel_update_download,
            updates::install_update_on_quit,
            updates::forget_update_on_quit,
            updates::install_update_and_restart,
            updates::session::save_session,
            updates::session::take_session,
            updates::session::clear_session,
        ])
        .build(tauri::generate_context!())
        .expect("error while running tauri application")
        .run(|_app, _event| {
            if let tauri::RunEvent::Exit = _event {
                updates::install_on_quit(_app);
            }
            // How macOS opens a file, on a cold start and while the app runs.
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Opened { urls } = _event {
                let paths = urls.iter().filter_map(|url| url.to_file_path().ok());
                sql_files::opened_by_system(_app, paths.collect());
            }
        });
}
