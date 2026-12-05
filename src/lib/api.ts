import { invoke } from "@tauri-apps/api/core";
import type { AddResult, JobStatus, RuntimeInfo, Snapshot, ToolId, UpdateInfo } from "./types";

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
  /** Merge: reorder/drop a group's files, move files between groups, set its output. */
  mergeReorder: (groupId: number, inputs: string[]) => invoke<void>("merge_reorder", { groupId, inputs }),
  mergeMove: (fromGroup: number, toGroup: number | null, paths: string[]) =>
    invoke<void>("merge_move", { fromGroup, toGroup, paths }),
  mergeSetOutput: (groupId: number, path: string | null) => invoke<void>("merge_set_output", { groupId, path }),
  pageCounts: (paths: string[]) => invoke<(number | null)[]>("page_counts", { paths }),
  /** Split: number of parts a range list makes, or the syntax error. */
  validateRanges: (ranges: string) => invoke<number>("validate_ranges", { ranges }),
  revealPath: (path: string) => invoke<void>("reveal_path", { path }),
  quit: () => invoke<void>("quit_app"),
  checkUpdate: () => invoke<UpdateInfo | null>("check_update"),
  /** Downloads, installs and restarts; only returns (rejecting) on failure. */
  installUpdate: () => invoke<void>("install_update"),
  isBusy: () => invoke<boolean>("is_busy"),
  restart: () => invoke<void>("restart_app"),
};
