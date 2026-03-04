mod app_state;
mod auth;
mod commands;
mod models;
mod sources;
mod store;
mod sync_engine;
mod utils;

use std::sync::Arc;

use app_state::AppState;
use store::Store;
use tauri::Manager;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    init_tracing();

    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let store = Arc::new(
                Store::new(app.handle()).expect("failed to initialize encrypted local store"),
            );
            let state = Arc::new(AppState::new(store));
            sync_engine::spawn_background_sync(app.handle().clone(), state.clone());
            app.manage(state);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::list_aws_profiles,
            commands::login_sso,
            commands::set_active_profile,
            commands::get_source_capabilities,
            commands::sync_now,
            commands::get_sync_status,
            commands::list_messages,
            commands::get_message,
            commands::set_message_read,
            commands::get_active_profile,
            commands::set_notification_regions,
            commands::get_notification_regions,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

fn init_tracing() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .try_init();
}
