//! Thin Tauri v2 desktop shell delegating all IPC commands to `quark-studio-bridge`.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::Arc;

use quark_studio_bridge::StudioState;
use tauri::{Manager, State};

/// Unified table-driven Studio IPC command dispatcher.
///
/// Every Studio command runs on Tauri's blocking worker pool so the WebView UI thread
/// never freezes during disc builds, verification, I-frame decoding, or MPEG-2 encodes.
#[tauri::command]
async fn bridge(
    cmd: String,
    request: String,
    state: State<'_, Arc<StudioState>>,
) -> Result<String, String> {
    let st = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || {
        quark_studio_bridge::dispatch(&cmd, &request, &st).map_err(String::from)
    })
    .await
    .map_err(|e| format!("worker task failed: {e}"))?
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let templates_dir = app.path().resource_dir().ok().map(|d| d.join("templates"));
            app.manage(Arc::new(StudioState::with_templates_dir(templates_dir)));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![bridge])
        .run(tauri::generate_context!())
        .expect("error while running Quark DVD Studio");
}
