//! Central Tauri v2 application entry point.
//! Exclusively owned by the Lead Orchestrator Agent.

pub mod analysis;
pub mod audit;
pub mod auth;
pub mod commands;
pub mod contracts;
pub mod db;
pub mod documents;
pub mod error;
pub mod evidence;
pub mod fixtures;
pub mod integrity;
pub mod llm;
pub mod parsers;
pub mod templates;
pub mod updater;

use std::path::PathBuf;
use tauri::Manager;
use tracing_subscriber::EnvFilter;

use crate::commands::AppState;

#[tauri::command]
fn app_health_check() -> serde_json::Value {
    serde_json::json!({
        "app": "ThadayamDesk",
        "version": env!("CARGO_PKG_VERSION"),
        "offlineOnly": true,
        "status": "ready"
    })
}

fn init_safe_tracing() {
    // NFR Security: never emit case records or PII to external logs; log only operational warnings/errors.
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("warn"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .try_init();
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    init_safe_tracing();

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let runtime_dir = std::env::var("THADAYAM_RUNTIME_DIR")
                .map(PathBuf::from)
                .unwrap_or_else(|_| {
                    app.path()
                        .app_local_data_dir()
                        .unwrap_or_else(|_| PathBuf::from("runtime-data"))
                });
            let _ = std::fs::create_dir_all(&runtime_dir);
            let app_state = AppState::from_env(runtime_dir);
            app.manage(app_state);
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                let state = handle.state::<AppState>();
                state.auto_start_ollama_if_configured().await;
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            app_health_check,
            commands::auth_login,
            commands::auth_logout,
            commands::auth_get_session,
            commands::auth_touch_activity,
            commands::auth_lock_session,
            commands::auth_unlock_session,
            commands::case_list,
            commands::case_create,
            commands::case_get,
            commands::case_update_status,
            commands::case_assign_folder,
            commands::evidence_scan_folder,
            commands::evidence_list,
            commands::evidence_reclassify,
            commands::evidence_verify_integrity,
            commands::evidence_parse_selected,
            commands::records_query_cdr,
            commands::records_query_ipdr,
            commands::records_query_caf,
            commands::records_query_bank,
            commands::analysis_suspect_profile,
            commands::analysis_detect_patterns,
            commands::analysis_cross_case_links,
            commands::evidence_inspect_source,
            commands::chat_get_history,
            commands::chat_send_message,
            commands::doc_list_templates,
            commands::doc_save_template,
            commands::doc_generate,
            commands::doc_list_generated,
            commands::admin_list_users,
            commands::admin_create_user,
            commands::admin_update_user_status,
            commands::admin_query_audit_logs,
            commands::admin_export_audit_logs,
            commands::admin_export_anonymised_data,
            commands::admin_list_models,
            commands::admin_register_model,
            commands::llm_get_config,
            commands::llm_update_config,
            commands::llm_ollama_status,
            commands::llm_ollama_start,
            commands::llm_ollama_pull,
            commands::llm_test_connection,
            commands::app_check_update,
            commands::app_download_and_install_update,
            commands::app_install_offline_update,
            commands::app_open_external_url,
            commands::app_open_local_path,
        ])
        .run(tauri::generate_context!())
        .expect("error while running ThadayamDesk application");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn health_check_reports_offline_ready() {
        let val = app_health_check();
        assert_eq!(val["app"], "ThadayamDesk");
        assert_eq!(val["offlineOnly"], true);
        assert_eq!(val["status"], "ready");
    }
}
