import { invoke } from "@tauri-apps/api/core";
import type { AddResult, JobStatus, RuntimeInfo, Snapshot, ToolId } from "./types";

/** Queue commands for one tool's engine. */
export function toolApi<S = unknown>(tool: ToolId) {
  return {
    snapshot: () => invoke<Snapshot<S>>("get_snapshot", { tool }),
    addPaths: (paths: string[]) => invoke<AddResult>("add_paths", { tool, paths }),
    setSettings: (settings: S) => invoke<void>("set_settings", { tool, settings }),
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
  };
}

// eslint-disable-next-line @typescript-eslint/no-explicit-any
export type ToolApi<S = any> = ReturnType<typeof toolApi<S>>;

/** App-wide commands. */
export const api = {
  runtimeInfo: () => invoke<RuntimeInfo>("runtime_info"),
  openPath: (path: string) => invoke<void>("open_path", { path }),
  /** Split: number of parts a range list makes, or the syntax error. */
  validateRanges: (ranges: string) => invoke<number>("validate_ranges", { ranges }),
  revealPath: (path: string) => invoke<void>("reveal_path", { path }),
  quit: () => invoke<void>("quit_app"),
};
