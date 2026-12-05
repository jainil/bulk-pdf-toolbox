//! In-app updates via `tauri-plugin-updater`.
//!
//! The UI calls `check_update`, which fetches `latest.json` from the GitHub
//! release (see `plugins.updater` in tauri.conf.json) and remembers the result.
//! `install_update` downloads and verifies that update, shuts every tool's engine down
//! (killing their workers and persisting the queues so interrupted files
//! resume after the restart), installs it, and restarts the app.
//!
//! The download and install run here rather than in JS so the engines always
//! shut down first. On Windows the NSIS installer exits the process, and on
//! macOS the bundle the workers run from gets replaced.

use std::sync::Mutex;

use serde::Serialize;
use tauri::{AppHandle, Emitter, State};
use tauri_plugin_updater::{Update, UpdaterExt};

use crate::engines::Engines;

#[derive(Default)]
pub struct PendingUpdate(Mutex<Option<Update>>);

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    version: String,
    current_version: String,
    notes: Option<String>,
}

#[tauri::command]
pub async fn check_update(
    app: AppHandle,
    pending: State<'_, PendingUpdate>,
) -> Result<Option<UpdateInfo>, String> {
    let update = app
        .updater()
        .map_err(|e| e.to_string())?
        .check()
        .await
        .map_err(|e| e.to_string())?;
    let info = update.as_ref().map(|u| UpdateInfo {
        version: u.version.clone(),
        current_version: u.current_version.clone(),
        notes: u.body.clone().filter(|b| !b.trim().is_empty()),
    });
    *pending.0.lock().unwrap() = update;
    Ok(info)
}

/// Emits `app://update-progress` `{ downloaded, total }` while downloading.
/// On success the app restarts and this never returns.
#[tauri::command]
pub async fn install_update(
    app: AppHandle,
    pending: State<'_, PendingUpdate>,
    engines: State<'_, Engines>,
) -> Result<(), String> {
    let update = pending
        .0
        .lock()
        .unwrap()
        .clone()
        .ok_or("No update available. Check for updates first.")?;

    let mut downloaded: u64 = 0;
    let bytes = update
        .download(
            |chunk, total| {
                downloaded += chunk as u64;
                let _ = app.emit(
                    "app://update-progress",
                    serde_json::json!({ "downloaded": downloaded, "total": total }),
                );
            },
            || {},
        )
        .await
        .map_err(|e| format!("Download failed: {e}"))?;

    // Point of no return: every tool's workers are killed and every queue
    // is saved, so interrupted files resume after the restart.
    engines.shutdown_all();
    update
        .install(bytes)
        .map_err(|e| format!("Install failed: {e}"))?;
    app.restart();
}

#[tauri::command]
pub fn is_busy(engines: State<'_, Engines>) -> bool {
    engines.is_busy()
}

/// Relaunches the app. The UI offers this after a failed install, because
/// the engine has already been shut down by then.
#[tauri::command]
pub fn restart_app(app: AppHandle, engines: State<'_, Engines>) {
    engines.shutdown_all();
    app.restart();
}
