pub mod browser_link;
mod chart_image;
pub mod db;
pub mod diagnostics;
pub mod excel;
pub mod file_grants;
pub mod i18n;
pub mod local_analysis;
pub mod logging;
mod notebook;
pub mod updater;
pub mod workspace;

use db::DbState;
use tauri::Manager;
use tauri_plugin_window_state::{StateFlags, WindowExt};

/// Shows the main window once the frontend has painted its first frame (or after
/// the fallback timeout). Restoring `MAXIMIZED` happens *after* `show()` so that
/// Windows (`tao`) does not transition from `hidden + maximized` to `visible`,
/// which strips `WS_VISIBLE` and calls `ShowWindow` twice (visible flicker).
fn reveal_main_window(window: &tauri::WebviewWindow) {
    if window.is_visible().unwrap_or(false) {
        return;
    }
    let win = window.clone();
    let _ = window.run_on_main_thread(move || {
        let _ = win.show();
        let _ = win.restore_state(StateFlags::MAXIMIZED);
        let _ = win.set_focus();
    });
}

#[tauri::command]
fn show_main_window(window: tauri::WebviewWindow) {
    reveal_main_window(&window);
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    logging::init();
    updater::cleanup_old_portable_exe();
    let db_state = DbState::new();
    let scheduler_state = db_state.clone();
    let analysis = std::sync::Arc::new(local_analysis::LocalAnalysis::new(
        local_analysis::default_root(),
    ));
    let analysis_at_start = std::sync::Arc::clone(&analysis);
    let analysis_at_exit = std::sync::Arc::clone(&analysis);

    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(w) = app.get_webview_window("main") {
                reveal_main_window(&w);
                let _ = w.unminimize();
                let _ = w.set_focus();
            }
            browser_link::notify_window(app);
        }))
        // Remembers size, position and maximized state between launches. The plugin
        // ignores a saved position that no longer lies on any monitor, so the window
        // never opens off-screen after a display change. Initial restore for "main"
        // is split between `setup` (position/size while hidden) and `reveal_main_window`
        // (maximized after show) to avoid a Windows double-show flicker.
        .plugin(
            tauri_plugin_window_state::Builder::default()
                .with_state_flags(StateFlags::SIZE | StateFlags::POSITION | StateFlags::MAXIMIZED)
                .skip_initial_state("main")
                .build(),
        )
        .setup(move |app| {
            i18n::init_from_system();
            std::thread::spawn(browser_link::refresh);
            std::thread::spawn(move || analysis_at_start.clean_orphans());
            db::script_progress::init(app.handle().clone());
            db::ssh_link::init(app.handle().clone());
            db::transfer::init_progress(app.handle().clone());
            db::backup::start_scheduler_task(scheduler_state, Some(app.handle().clone()));
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.restore_state(StateFlags::POSITION | StateFlags::SIZE);
            }
            // The window starts hidden and the frontend shows it after its first paint
            // (no white/unstyled flash on launch). Safety net: never leave it hidden if
            // the frontend fails to load.
            let handle = app.handle().clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_secs(3));
                if let Some(window) = handle.get_webview_window("main") {
                    reveal_main_window(&window);
                }
            });
            Ok(())
        })
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .manage(db_state)
        .manage(analysis)
        .manage(std::sync::Arc::new(
            workspace::service::WorkspaceManager::new(workspace::service::default_config_path()),
        ))
        .invoke_handler(tauri::generate_handler![
            show_main_window,
            browser_link::take_browser_queries,
            browser_link::get_browser_link,
            browser_link::set_browser_link,
            i18n::set_app_language,
            i18n::get_system_locale,
            db::save_credential,
            db::get_credential,
            db::has_credential,
            db::get_vault_status,
            db::delete_credential,
            db::test_connection,
            db::probe_ssh_host_key,
            db::trust_ssh_host_key,
            db::list_postgres_databases_for_config,
            db::list_postgres_databases,
            db::switch_postgres_database,
            db::open_database_file_dialog,
            db::create_database_file_dialog,
            db::create_demo_database,
            db::save_tunnel_script,
            db::connect_db,
            db::disconnect_db,
            db::get_connection_status,
            db::list_databases,
            db::list_tables,
            db::get_table_columns,
            db::get_database_completion_schema,
            db::get_table_primary_key,
            db::get_column_enum_values,
            db::ragnos_draft_spec,
            db::validate_ragnos_spec,
            db::save_ragnos_spec_dialog,
            db::pick_ragnos_project_dialog,
            db::run_ragnos_make,
            db::drop_table,
            db::truncate_table,
            db::query_table_data,
            db::fetch_table_chunk,
            db::count_table_rows,
            db::rename_table,
            db::duplicate_table,
            db::plan_sqlite_column_change,
            db::apply_sqlite_column_change,
            db::update_cell,
            db::delete_row,
            db::execute_query,
            db::execute_script,
            db::cancel_query,
            db::read_audit_log,
            db::manual_tx_begin,
            db::manual_tx_execute,
            db::manual_tx_execute_script,
            db::manual_tx_commit,
            db::manual_tx_rollback,
            db::manual_tx_acknowledge_loss,
            db::manual_tx_end,
            db::list_routines,
            db::get_routine_definition,
            db::list_triggers,
            db::get_trigger_definition,
            db::drop_routine,
            db::drop_trigger,
            db::save_routine,
            db::save_trigger,
            db::execute_routine,
            db::list_indexes,
            db::create_index,
            db::drop_index,
            db::check_sql_safety,
            db::confirm_sql_execution,
            db::get_database_dashboard,
            db::get_live_engine_metrics,
            db::get_health_report,
            db::analyze_slow_query,
            db::analyze_database_indexes,
            db::analyze_table_indexes,
            db::compare_schemas,
            db::compare_cross_connection_schemas,
            db::generate_migration_plan,
            db::get_table_inspector_details,
            db::get_table_options,
            db::preview_table_options,
            db::apply_table_options,
            db::execute_table_operation,
            db::execute_maintenance_flush,
            db::execute_kill_process,
            db::diagnose_query_with_metadata,
            db::build_sanitized_ai_context,
            db::get_server_slow_queries,
            db::get_database_tables_overview,
            db::export_sql_dump,
            db::get_masking_presets,
            db::export_masked_dump,
            db::execute_directory_backup,
            db::verify_directory_backup,
            db::execute_directory_restore,
            db::get_backup_profiles,
            db::save_backup_profile,
            db::delete_backup_profile,
            db::get_backup_history,
            db::clear_backup_history,
            db::run_backup_profile,
            db::enforce_profile_retention,
            db::check_binlog_requirements,
            db::verify_binlog_chain,
            db::execute_binlog_backup,
            db::execute_point_in_time_restore,
            db::pick_backup_directory_dialog,
            db::save_sql_dialog,
            db::open_sql_dialog,
            db::execute_sql_restore,
            db::save_file_backup_dialog,
            db::backup_database_file,
            db::firebird_gbak_status,
            db::firebird_gbak_backup,
            db::firebird_gbak_restore,
            db::cancel_firebird_gbak,
            db::save_firebird_backup_dialog,
            db::open_firebird_backup_dialog,
            db::pick_gbak_executable_dialog,
            db::explain_sql_ai,
            db::generate_sql_ai,
            db::optimize_sql_ai,
            db::fix_sql_error_ai,
            db::generate_sql_tests_ai,
            db::generate_documentation_ai,
            db::run_database_agent_ai,
            db::smart_search_schema_ai,
            db::get_database_health_summary_ai,
            db::review_schema_migration_ai,
            db::generate_database_report_ai,
            db::test_ai_provider,
            db::list_local_ai_models,
            db::profile_table,
            db::profile_rows,
            db::sample_chart_rows,
            db::cancel_profile,
            db::table_timeline,
            db::table_pivot,
            db::explain_profile_ai,
            chart_image::copy_chart_image,
            chart_image::save_chart_image,
            notebook::preview_notebook,
            notebook::pick_notebook_folder,
            notebook::create_notebook,
            db::execute_transaction,
            db::get_table_foreign_keys,
            db::get_er_schema,
            db::get_design_schema,
            db::generate_schema_migration,
            db::apply_schema_migration,
            db::get_design_columns,
            db::plan_mysql_column_change,
            db::apply_mysql_column_change,
            diagnostics::get_diagnostics_info,
            logging::set_log_level,
            logging::read_recent_log,
            db::compare_table_data,
            db::plan_test_data,
            db::generate_test_data,
            db::get_referencing_foreign_keys,
            db::preview_affected_rows,
            db::ping_database,
            db::get_connection_pool_stats,
            db::get_server_capabilities,
            db::execute_analyze_format_json,
            db::list_events,
            db::get_event_definition,
            db::toggle_event,
            db::drop_event,
            db::list_sequences,
            db::get_sequence_definition,
            db::drop_sequence,
            db::get_table_partitions,
            db::inspect_system_versioning,
            db::list_database_users,
            db::get_user_permissions,
            db::plan_user_changes,
            db::save_user_permissions,
            db::create_user,
            db::delete_user,
            db::get_user_grants,
            db::get_active_locks_and_transactions,
            db::kill_server_thread,
            db::inspect_transfer_databases,
            db::inspect_transfer_objects,
            db::preview_transfer_plan,
            db::execute_data_transfer,
            excel::pick_excel_file,
            excel::save_excel_dialog,
            excel::preview_excel_file,
            excel::import_excel_file,
            excel::cancel_excel_operation,
            excel::export_excel_file,
            excel::export_dataset_file,
            workspace::workspace_get_status,
            workspace::workspace_create_dialog,
            workspace::workspace_open_dialog,
            workspace::workspace_relocate_dialog,
            workspace::workspace_use_local,
            workspace::workspace_list_connections,
            workspace::workspace_save_connection,
            workspace::workspace_delete_connection,
            workspace::workspace_list_queries,
            workspace::workspace_read_query,
            workspace::workspace_save_query,
            workspace::workspace_delete_query,
            workspace::workspace_import_legacy,
            workspace::workspace_get_object_groups,
            workspace::workspace_save_object_groups,
            workspace::workspace_export_package,
            workspace::workspace_get_variables,
            workspace::workspace_save_variables,
            workspace::workspace_import_package,
            workspace::workspace_get_snippets,
            workspace::workspace_save_snippets,
            workspace::workspace_list_masking_profiles,
            workspace::workspace_save_masking_profile,
            workspace::workspace_delete_masking_profile,
            local_analysis::commands::local_analysis_state,
            local_analysis::commands::pick_analysis_files_dialog,
            local_analysis::commands::local_analysis_add_files,
            local_analysis::commands::local_analysis_import,
            local_analysis::commands::local_analysis_refresh,
            local_analysis::commands::local_analysis_refresh_file,
            local_analysis::commands::local_analysis_can_read,
            local_analysis::commands::local_analysis_remove,
            local_analysis::commands::local_analysis_query,
            local_analysis::commands::local_analysis_cancel,
            local_analysis::commands::save_analysis_dialog,
            local_analysis::commands::local_analysis_save,
            local_analysis::commands::open_analysis_dialog,
            local_analysis::commands::local_analysis_open,
            local_analysis::commands::local_analysis_close,
            local_analysis::commands::save_analysis_export_dialog,
            local_analysis::commands::local_analysis_export,
            updater::is_portable_mode,
            updater::install_portable_update,
        ])
        .build(tauri::generate_context!())
        .expect("error while running Pyro Studio tauri application")
        .run(move |_app, event| {
            // The unsaved analysis holds copies of the user's data.
            if matches!(event, tauri::RunEvent::Exit) {
                analysis_at_exit.cancellation.request();
                let _ = analysis_at_exit.close();
            }
        });
}
