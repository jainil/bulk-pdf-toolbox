import { invoke } from "@tauri-apps/api/core";
import type { AddResult, JobStatus, RuntimeInfo, Settings, Snapshot } from "./types";

// Until the UI shell is generic (Phase 3), the only tool is OCR.
const tool = "ocr";

export const api = {
  snapshot: () => invoke<Snapshot>("get_snapshot", { tool }),
  runtimeInfo: () => invoke<RuntimeInfo>("runtime_info"),
  addPaths: (paths: string[]) => invoke<AddResult>("add_paths", { tool, paths }),
  setSettings: (settings: Settings) => invoke<void>("set_settings", { tool, settings }),
  start: () => invoke<void>("start", { tool }),
  pause: () => invoke<void>("pause", { tool }),
  stop: () => invoke<void>("stop", { tool }),
  cancel: (ids: number[]) => invoke<void>("cancel_jobs", { tool, ids }),
  retry: (ids: number[]) => invoke<void>("retry_jobs", { tool, ids }),
  retryFailed: () => invoke<void>("retry_failed", { tool }),
  remove: (ids: number[]) => invoke<void>("remove_jobs", { tool, ids }),
  prioritize: (ids: number[]) => invoke<void>("prioritize_jobs", { tool, ids }),
  clear: (statuses: JobStatus[]) => invoke<void>("clear_jobs", { tool, statuses }),
  jobLog: (id: number) => invoke<string[]>("job_log", { tool, id }),
  openPath: (path: string) => invoke<void>("open_path", { path }),
  revealPath: (path: string) => invoke<void>("reveal_path", { path }),
  quit: () => invoke<void>("quit_app"),
};
