//! Central Tauri v2 application entry point.
//! Exclusively owned by the Lead Orchestrator Agent.

pub mod analysis;
pub mod audit;
pub mod auth;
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

#[tauri::command]
fn app_health_check() -> serde_json::Value {
    serde_json::json!({
        "app": "ThadayamDesk",
        "version": env!("CARGO_PKG_VERSION"),
        "offlineOnly": true,
        "status": "ready"
    })
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(tauri::generate_handler![app_health_check])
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
