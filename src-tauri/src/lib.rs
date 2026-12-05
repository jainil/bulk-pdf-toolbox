pub mod engine;
pub mod engines;
pub mod groups;
pub mod model;
pub mod natord;
pub mod output;
pub mod proc;
pub mod runtime;
pub mod shared;
pub mod tool;
pub mod tools;
mod updater;

use std::path::PathBuf;

use tauri::{Emitter, Manager, RunEvent, State, WindowEvent};
use tauri_plugin_opener::OpenerExt;

use engine::{AddResult, EventSink};
use engines::Engines;
use model::JobStatus;
use runtime::{Runtime, RuntimeInfo};
use serde_json::Value;
use shared::Shared;
use tools::compress::Compress;
use tools::extract::Extract;
use tools::merge::Merge;
use tools::ocr::Ocr;
use tools::split::Split;

type Engs<'a> = State<'a, Engines>;

/// The bundled runtime, located once at startup; shared by every tool.
struct AppRuntime(Result<Runtime, String>);

struct TauriSink(tauri::AppHandle);

impl EventSink for TauriSink {
    fn emit(&self, event: &str, payload: serde_json::Value) {
        let _ = self.0.emit(event, payload);
    }
    fn attention(&self) {
        if let Some(w) = self.0.get_webview_window("main") {
            let _ = w.request_user_attention(Some(tauri::UserAttentionType::Informational));
        }
    }
}

// Every queue command names the tool whose engine it is for.

#[tauri::command]
fn get_snapshot(engines: Engs, tool: String) -> Result<Value, String> {
    Ok(engines.get(&tool)?.snapshot())
}

#[tauri::command]
async fn runtime_info(rt: State<'_, AppRuntime>) -> Result<RuntimeInfo, ()> {
    Ok(match &rt.0 {
        Ok(rt) => rt.info().await,
        Err(e) => runtime::missing_info(e.clone()),
    })
}

#[tauri::command]
async fn add_paths(
    engines: Engs<'_>,
    tool: String,
    paths: Vec<String>,
) -> Result<AddResult, String> {
    let engine = engines.get(&tool)?.clone();
    let paths = paths.into_iter().map(PathBuf::from).collect();
    tauri::async_runtime::spawn_blocking(move || engine.add_paths(paths))
        .await
        .map_err(|e| e.to_string())
}

/// Merge: reorder or drop a group's files.
#[tauri::command]
fn merge_reorder(engines: Engs, group_id: u64, inputs: Vec<PathBuf>) -> Result<(), String> {
    engines.get("merge")?.set_inputs(group_id, inputs)
}

/// Merge: move files to another group (`to_group` null: a new one).
#[tauri::command]
fn merge_move(
    engines: Engs,
    from_group: u64,
    to_group: Option<u64>,
    paths: Vec<PathBuf>,
) -> Result<(), String> {
    engines
        .get("merge")?
        .move_inputs(from_group, to_group, paths)
}

/// Merge: a group's output path from the Save dialog (null: default name).
#[tauri::command]
fn merge_set_output(engines: Engs, group_id: u64, path: Option<PathBuf>) -> Result<(), String> {
    engines.get("merge")?.set_target(group_id, path)
}

/// Page counts of PDFs (null where unreadable), for Merge's file list.
#[tauri::command]
async fn page_counts(
    rt: State<'_, AppRuntime>,
    paths: Vec<PathBuf>,
) -> Result<Vec<Option<u32>>, String> {
    let rt = rt.0.clone()?;
    tauri::async_runtime::spawn_blocking(move || rt.page_counts(&paths))
        .await
        .map_err(|e| e.to_string())?
}

/// Split: check a page-range list as the user types (syntax only).
#[tauri::command]
fn validate_ranges(ranges: String) -> Result<usize, String> {
    tools::split::parse_ranges(&ranges)
        .map(|r| r.len())
        .map_err(|e| e.0)
}

#[tauri::command]
fn set_settings(engines: Engs, tool: String, settings: Value) -> Result<(), String> {
    engines.get(&tool)?.set_settings_json(settings)
}

#[tauri::command]
fn start(engines: Engs, tool: String) -> Result<(), String> {
    engines.get(&tool)?.start()
}

#[tauri::command]
fn pause(engines: Engs, tool: String) -> Result<(), String> {
    engines.get(&tool)?.pause();
    Ok(())
}

#[tauri::command]
fn stop(engines: Engs, tool: String) -> Result<(), String> {
    engines.get(&tool)?.stop();
    Ok(())
}

#[tauri::command]
fn cancel_jobs(engines: Engs, tool: String, ids: Vec<u64>) -> Result<(), String> {
    engines.get(&tool)?.cancel(&ids);
    Ok(())
}

#[tauri::command]
fn retry_jobs(engines: Engs, tool: String, ids: Vec<u64>) -> Result<(), String> {
    engines.get(&tool)?.retry(&ids);
    Ok(())
}

#[tauri::command]
fn retry_failed(engines: Engs, tool: String) -> Result<(), String> {
    engines.get(&tool)?.retry_failed();
    Ok(())
}

#[tauri::command]
fn remove_jobs(engines: Engs, tool: String, ids: Vec<u64>) -> Result<(), String> {
    engines.get(&tool)?.remove(&ids);
    Ok(())
}

#[tauri::command]
fn prioritize_jobs(engines: Engs, tool: String, ids: Vec<u64>) -> Result<(), String> {
    engines.get(&tool)?.prioritize(&ids);
    Ok(())
}

#[tauri::command]
fn clear_jobs(engines: Engs, tool: String, statuses: Vec<JobStatus>) -> Result<(), String> {
    engines.get(&tool)?.clear(&statuses);
    Ok(())
}

#[tauri::command]
fn job_log(engines: Engs, tool: String, id: u64) -> Result<Vec<String>, String> {
    Ok(engines.get(&tool)?.job_log(id))
}

#[tauri::command]
fn open_path(app: tauri::AppHandle, path: String) -> Result<(), String> {
    app.opener()
        .open_path(path, None::<&str>)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn reveal_path(app: tauri::AppHandle, path: String) -> Result<(), String> {
    app.opener()
        .reveal_item_in_dir(path)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn quit_app(app: tauri::AppHandle, engines: State<'_, Engines>) {
    engines.shutdown_all();
    app.exit(0);
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(updater::PendingUpdate::default())
        .setup(|app| {
            let rt = runtime::locate(app.handle());
            let dir = app
                .path()
                .app_data_dir()
                .unwrap_or_else(|_| std::env::temp_dir().join("bulk-pdf-toolbox"));
            let mut engines = Engines::new(Shared::new());
            engines.add::<Ocr>(TauriSink(app.handle().clone()), dir.clone(), rt.clone());
            engines.add::<Extract>(TauriSink(app.handle().clone()), dir.clone(), rt.clone());
            engines.add::<Compress>(TauriSink(app.handle().clone()), dir.clone(), rt.clone());
            engines.add::<Split>(TauriSink(app.handle().clone()), dir.clone(), rt.clone());
            engines.add::<Merge>(TauriSink(app.handle().clone()), dir, rt.clone());
            app.manage(engines);
            app.manage(AppRuntime(rt));
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                if window.state::<Engines>().is_busy() {
                    api.prevent_close();
                    let _ = window.emit("app://confirm-quit", ());
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_snapshot,
            runtime_info,
            add_paths,
            set_settings,
            validate_ranges,
            merge_reorder,
            merge_move,
            merge_set_output,
            page_counts,
            start,
            pause,
            stop,
            cancel_jobs,
            retry_jobs,
            retry_failed,
            remove_jobs,
            prioritize_jobs,
            clear_jobs,
            job_log,
            open_path,
            reveal_path,
            quit_app,
            updater::check_update,
            updater::install_update,
            updater::is_busy,
            updater::restart_app,
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application");

    app.run(|handle, event| match event {
        // Cmd+Q / last window closed while files are processing: ask first.
        RunEvent::ExitRequested {
            code: None, api, ..
        } => {
            if handle.state::<Engines>().is_busy() {
                api.prevent_exit();
                let _ = handle.emit("app://confirm-quit", ());
            }
        }
        RunEvent::Exit => handle.state::<Engines>().shutdown_all(),
        _ => {}
    });
}
