import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { open } from "@tauri-apps/plugin-dialog";
import { toolApi } from "../lib/api";
import { useRuntime } from "../lib/runtime";
import { useEngine, type FinishedEvent } from "../lib/store";
import type { Job, JobStatus, QueueState, RunSettings, RuntimeInfo, ToolId } from "../lib/types";
import { duration, plural } from "../lib/format";
import { Icon } from "./Icon";
import { JobTable, type Column } from "./JobTable";
import { LogModal } from "./LogModal";

type Filter = "all" | "queued" | "active" | "done" | "failed" | "skipped";

const FILTERS: { id: Filter; label: string; match: (s: JobStatus) => boolean }[] = [
  { id: "all", label: "All", match: () => true },
  { id: "queued", label: "Queued", match: (s) => s === "queued" },
  { id: "active", label: "Processing", match: (s) => s === "running" || s === "paused" },
  { id: "done", label: "Done", match: (s) => s === "done" },
  { id: "failed", label: "Failed", match: (s) => s === "failed" },
  { id: "skipped", label: "Skipped", match: (s) => s === "skipped" || s === "cancelled" },
];

interface Toast {
  id: number;
  text: string;
  tone: "info" | "ok" | "warn" | "error";
}

export interface SettingsPanelProps<S> {
  settings: S;
  runtime: RuntimeInfo | null;
  /** Files are being processed: changes apply to files that start next. */
  locked: boolean;
  onChange: (s: S) => void;
  onClose: () => void;
  /** First selected file (else the first queued one), for previews. */
  sample?: Job;
}

export interface ListContext {
  jobs: Job[];
  selected: Job[];
  toast: (text: string, tone?: Toast["tone"]) => void;
}

/** A tool's queue at a glance, for the sidebar. */
export interface ToolStatus {
  state: QueueState;
  /** 0..1 over the whole list. */
  pct: number;
  /** Files being processed now. */
  busy: number;
  failed: number;
}

/** What App passes to every tool. */
export interface ToolProps {
  /** The tool is the visible one (tools stay mounted when hidden). */
  active: boolean;
  onStatus?: (s: ToolStatus) => void;
  /** Hand files to another tool and show it ("Send to Bulk OCR"). */
  sendTo?: (tool: ToolId, paths: string[]) => void;
}

export interface QueueToolProps<S extends RunSettings> extends ToolProps {
  tool: ToolId;
  title: string;
  subtitle: string;
  icon: string;
  SettingsPanel: (p: SettingsPanelProps<S>) => ReactNode;
  emptyState: { title: string; text: string };
  /** File dialog filter, and the noun used in messages ("PDF"). */
  accept: { name: string; extensions: string[] };
  /** Columns between name and status (default: pages, size). */
  columns?: Column[];
  rowActions?: (j: Job) => ReactNode;
  /** Problems to show before Start: `block` disables it, `warn` informs. */
  startCheck?: (jobs: Job[]) => { block?: string; warn?: string } | null;
  /** A panel beside the list (Merge's group editor). */
  aside?: (ctx: ListContext) => ReactNode;
  /** Shown instead of the filter row and table when it returns something
   * (single-merge mode's file list). */
  replaceList?: (ctx: ListContext) => ReactNode | null;
  /** Extra text in the progress summary (e.g. "Saved 1.2 GB across 340 files"). */
  summary?: (jobs: Job[]) => ReactNode;
}

export function QueueTool<S extends RunSettings>({
  tool,
  title,
  subtitle,
  icon,
  SettingsPanel,
  emptyState,
  accept,
  columns,
  rowActions,
  summary,
  startCheck,
  aside,
  replaceList,
  active,
  onStatus,
}: QueueToolProps<S>) {
  const q = useMemo(() => toolApi<S>(tool), [tool]);
  const [toasts, setToasts] = useState<Toast[]>([]);
  const toast = useCallback((text: string, tone: Toast["tone"] = "info") => {
    const id = Date.now() + Math.random();
    setToasts((t) => [...t, { id, text, tone }]);
    setTimeout(() => setToasts((t) => t.filter((x) => x.id !== id)), 5000);
  }, []);

  const onFinished = useCallback(
    (e: FinishedEvent) => {
      const parts = [`${e.done} done`];
      if (e.failed) parts.push(`${e.failed} failed`);
      if (e.skipped) parts.push(`${e.skipped} skipped`);
      toast(`Queue finished — ${parts.join(", ")}`, e.failed ? "warn" : "ok");
    },
    [toast],
  );

  const { meta, setMeta, list, version, resync } = useEngine<S>(tool, onFinished);
  const jobs = list();
  const runtime = useRuntime();
  const [filter, setFilter] = useState<Filter>("all");
  const [query, setQuery] = useState("");
  const [selected, setSelected] = useState<Set<number>>(new Set());
  const [logJob, setLogJob] = useState<number | null>(null);
  const [showSettings, setShowSettings] = useState(true);
  const [dragging, setDragging] = useState(false);
  const [adding, setAdding] = useState(false);
  const saveTimer = useRef<ReturnType<typeof setTimeout> | null>(null);

  // ---- adding files
  const addPaths = useCallback(
    async (paths: string[]) => {
      if (!paths.length) return;
      setAdding(true);
      try {
        const r = await q.addPaths(paths);
        const parts = [`Added ${plural(r.added, accept.name)}`];
        if (r.duplicates) parts.push(`${r.duplicates} already in list`);
        if (r.ignored) parts.push(`${r.ignored} not ${accept.name}s`);
        toast(parts.join(" · "), r.added ? "ok" : "warn");
      } catch (e) {
        toast(String(e), "error");
      } finally {
        setAdding(false);
      }
    },
    [toast, q, accept.name],
  );

  const pickFiles = async () => {
    const r = await open({ multiple: true, filters: [accept] });
    if (r) addPaths(Array.isArray(r) ? r : [r]);
  };
  const pickFolder = async () => {
    const r = await open({ directory: true, multiple: true });
    if (r) addPaths(Array.isArray(r) ? r : [r]);
  };

  // Only the visible tool takes dropped files.
  useEffect(() => {
    if (!active) return;
    const p = getCurrentWebview().onDragDropEvent((e) => {
      if (e.payload.type === "enter" || e.payload.type === "over") setDragging(true);
      else if (e.payload.type === "leave") setDragging(false);
      else if (e.payload.type === "drop") {
        setDragging(false);
        addPaths(e.payload.paths);
      }
    });
    return () => {
      setDragging(false);
      p.then((u) => u());
    };
  }, [addPaths, active]);

  // ---- derived stats
  const stats = useMemo(() => {
    const c: Record<JobStatus, number> = {
      queued: 0, running: 0, paused: 0, done: 0, skipped: 0, failed: 0, cancelled: 0,
    };
    let progressSum = 0;
    let doneMs = 0;
    let doneBytes = 0;
    let remainingBytes = 0;
    for (const j of jobs) {
      c[j.status]++;
      if (j.status === "done") {
        doneMs += j.activeMs;
        doneBytes += j.sizeBytes;
      }
      if (j.status === "queued") remainingBytes += j.sizeBytes;
      if (j.status === "running" || j.status === "paused") remainingBytes += j.sizeBytes * (1 - j.progress);
      progressSum += j.status === "queued" ? 0 : j.status === "running" || j.status === "paused" ? j.progress : 1;
    }
    const total = jobs.length;
    const finished = c.done + c.failed + c.skipped + c.cancelled;
    const parallel = meta?.settings.parallelFiles ?? 1;
    const eta =
      c.done >= 2 && doneBytes > 0 && remainingBytes > 0
        ? ((doneMs / doneBytes) * remainingBytes) / parallel
        : null;
    return { c, total, finished, pct: total ? progressSum / total : 0, eta };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [version, meta?.settings.parallelFiles]);

  const visible = useMemo(() => {
    const f = FILTERS.find((x) => x.id === filter)!;
    const q = query.trim().toLowerCase();
    return jobs.filter((j) => f.match(j.status) && (!q || j.input.toLowerCase().includes(q)));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [version, filter, query]);

  // Drop selection entries that disappeared.
  useEffect(() => {
    setSelected((s) => {
      const ids = new Set(visible.map((j) => j.id));
      const next = new Set([...s].filter((id) => ids.has(id)));
      return next.size === s.size ? s : next;
    });
  }, [visible]);

  const state = meta?.state ?? "idle";
  const busy = stats.c.running + stats.c.paused;
  useEffect(() => {
    onStatus?.({ state, pct: stats.pct, busy, failed: stats.c.failed });
  }, [onStatus, state, stats.pct, busy, stats.c.failed]);
  const check = useMemo(() => startCheck?.(jobs) ?? null, [startCheck, jobs]);
  const canStart = (stats.c.queued > 0 || stats.c.running + stats.c.paused > 0) && !check?.block;
  const suspendable = runtime?.supportsSuspend ?? true;

  const run = async (fn: () => Promise<unknown>) => {
    try {
      await fn();
    } catch (e) {
      toast(String(e), "error");
    }
  };

  const selectedJobs = jobs.filter((j) => selected.has(j.id));
  const listCtx: ListContext = { jobs, selected: selectedJobs, toast };
  const replaced = jobs.length > 0 ? replaceList?.(listCtx) : null;
  const selIds = [...selected];

  // Keyboard shortcuts (visible tool only)
  useEffect(() => {
    if (!active) return;
    const onKey = (e: KeyboardEvent) => {
      const tag = (e.target as HTMLElement).tagName;
      if (tag === "INPUT" || tag === "SELECT" || tag === "TEXTAREA") return;
      if ((e.metaKey || e.ctrlKey) && e.key === "a") {
        e.preventDefault();
        setSelected(new Set(visible.map((j) => j.id)));
      } else if (e.key === "Escape") {
        setSelected(new Set());
      } else if ((e.key === "Backspace" || e.key === "Delete") && selected.size) {
        q.remove([...selected]);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [visible, selected, active, q]);

  return (
    <div className="tool">
      <header className="tool-header">
        <div>
          <h1>{title}</h1>
          <p className="subtitle">{subtitle}</p>
        </div>
        <div className="header-right">
          <button className={`btn ghost icon ${showSettings ? "on" : ""}`} onClick={() => setShowSettings((s) => !s)} title="Settings">
            <Icon name="settings" />
          </button>
        </div>
      </header>

      {runtime && !runtime.ok && (
        <div className="banner error">
          <Icon name="alert" />
          <div>
            <strong>Processing engine not available.</strong> {runtime.error}
          </div>
        </div>
      )}
      {meta?.fatal && (
        <div className="banner error">
          <Icon name="alert" />
          <div>
            <strong>Queue paused:</strong> {meta.fatal}
          </div>
        </div>
      )}
      {state === "paused" && !meta?.fatal && stats.c.running + stats.c.paused === 0 && stats.c.queued > 0 && (
        <div className="banner info">
          <Icon name="pause" />
          <div>
            {plural(stats.c.queued, "file")} waiting from your last session. Press <strong>Resume</strong> to continue.
          </div>
        </div>
      )}

      {check?.block && stats.c.queued > 0 && (
        <div className="banner error">
          <Icon name="alert" />
          <div>{check.block}</div>
        </div>
      )}
      {check?.warn && !check.block && stats.c.queued > 0 && (
        <div className="banner info">
          <Icon name="alert" />
          <div>{check.warn}</div>
        </div>
      )}

      <div className="workspace">
        <div className="main-col">
          <section className="island controls">
            <div className="toolbar">
              <div className="group">
                <button className="btn" onClick={pickFiles} disabled={adding}>
                  <Icon name="file" /> Add files
                </button>
                <button className="btn" onClick={pickFolder} disabled={adding}>
                  <Icon name="folder" /> Add folder
                </button>
              </div>
              <div className="group">
                {state === "running" ? (
                  <button className="btn primary" onClick={() => run(q.pause)} title={suspendable ? "Suspend all work immediately" : "Finish current files, then pause"}>
                    <Icon name="pause" /> Pause
                  </button>
                ) : (
                  <button
                    className="btn primary"
                    disabled={!canStart || !runtime?.ok}
                    onClick={() =>
                      run(async () => {
                        // Make sure a just-edited setting reaches the engine first.
                        if (saveTimer.current && meta) {
                          clearTimeout(saveTimer.current);
                          saveTimer.current = null;
                          await q.setSettings(meta.settings);
                        }
                        await q.start();
                      })
                    }
                  >
                    <Icon name="play" /> {state === "paused" ? "Resume" : "Start"}
                  </button>
                )}
                <button
                  className="btn"
                  disabled={state === "idle" && stats.c.running + stats.c.paused === 0}
                  onClick={() => run(q.stop)}
                  title="Stop processing; files in progress go back to the queue"
                >
                  <Icon name="stop" /> Stop
                </button>
              </div>
              <div className="spacer" />
              <div className="group">
                <button className="btn ghost" disabled={!stats.c.failed} onClick={() => run(q.retryFailed)}>
                  <Icon name="retry" /> Retry failed
                </button>
                <button
                  className="btn ghost"
                  disabled={!(stats.c.done + stats.c.skipped + stats.c.cancelled)}
                  onClick={() => run(() => q.clear(["done", "skipped", "cancelled"]))}
                >
                  Clear finished
                </button>
                <button
                  className="btn ghost danger"
                  disabled={!stats.total || stats.c.running + stats.c.paused === stats.total}
                  onClick={() => run(() => q.clear(["queued", "done", "skipped", "cancelled", "failed"]))}
                  title="Remove every file that is not being processed"
                >
                  Clear all
                </button>
              </div>
            </div>

            <div className="summary">
              <div className="summary-bar">
                <div className={`summary-fill ${state}`} style={{ width: `${(stats.pct * 100).toFixed(2)}%` }} />
              </div>
              <div className="summary-text">
                <span>
                  <strong>{stats.finished.toLocaleString()}</strong> / {stats.total.toLocaleString()} files
                </span>
                {stats.c.running + stats.c.paused > 0 && (
                  <span className="pill running">
                    {state === "paused" && suspendable ? "paused" : "processing"} {stats.c.running + stats.c.paused}
                  </span>
                )}
                {stats.c.failed > 0 && <span className="pill failed">{stats.c.failed} failed</span>}
                {summary?.(jobs)}
                {state === "running" && stats.eta != null && <span className="muted">~{duration(stats.eta)} left</span>}
                {state === "paused" && !suspendable && stats.c.running > 0 && (
                  <span className="muted">Pausing — waiting for current files to finish</span>
                )}
              </div>
            </div>
          </section>

          <section className="island list-pane">
            {replaced ? (
              <>
                {replaced}
                {dragging && <div className="drop-overlay">Drop to add {accept.name}s</div>}
              </>
            ) : (
            <>
            {/* While files are selected, the action bar takes the filter row's place
                (same height) so rows never shift under the cursor between clicks. */}
            {selected.size > 0 ? (
              <div className="list-controls selection-bar">
                <span>{selected.size} selected</span>
                <button className="btn small" disabled={!selectedJobs.some((j) => j.status === "queued")} onClick={() => run(() => q.prioritize(selIds).then(resync))}>
                  <Icon name="up" /> Process next
                </button>
                <button className="btn small" disabled={!selectedJobs.some((j) => ["done", "failed", "skipped", "cancelled"].includes(j.status))} onClick={() => run(() => q.retry(selIds))}>
                  <Icon name="retry" /> Re-run
                </button>
                <button className="btn small" disabled={!selectedJobs.some((j) => ["queued", "running", "paused"].includes(j.status))} onClick={() => run(() => q.cancel(selIds))}>
                  <Icon name="x" /> Cancel
                </button>
                <button className="btn small danger" disabled={!selectedJobs.some((j) => j.status !== "running" && j.status !== "paused")} onClick={() => run(() => q.remove(selIds))}>
                  <Icon name="trash" /> Remove
                </button>
                <div className="spacer" />
                <button className="btn small ghost" onClick={() => setSelected(new Set())} title="Esc">
                  Clear selection
                </button>
              </div>
            ) : (
              <div className="list-controls">
                <div className="segmented">
                  {FILTERS.map((f) => {
                    const n = jobs.filter((j) => f.match(j.status)).length;
                    return (
                      <button key={f.id} className={filter === f.id ? "on" : ""} onClick={() => setFilter(f.id)}>
                        {f.label}
                        <span className="count">{n}</span>
                      </button>
                    );
                  })}
                </div>
                <input className="search" placeholder="Filter by name…" value={query} onChange={(e) => setQuery(e.target.value)} />
              </div>
            )}

            {jobs.length === 0 ? (
              <div className={`dropzone ${dragging ? "drag" : ""}`}>
                <Icon name={icon} size={40} />
                <h2>{emptyState.title}</h2>
                <p>{emptyState.text}</p>
                <div className="group">
                  <button className="btn primary" onClick={pickFiles}>
                    <Icon name="file" /> Add files
                  </button>
                  <button className="btn" onClick={pickFolder}>
                    <Icon name="folder" /> Add folder
                  </button>
                </div>
              </div>
            ) : (
              <>
                <JobTable
                  jobs={visible}
                  selected={selected}
                  setSelected={setSelected}
                  onShowLog={setLogJob}
                  onError={(e) => toast(e, "error")}
                  q={q}
                  queueState={state}
                  columns={columns}
                  rowActions={rowActions}
                />
                {dragging && <div className="drop-overlay">Drop to add {accept.name}s</div>}
              </>
            )}
            </>
            )}
          </section>
        </div>

        {aside?.(listCtx)}

        {showSettings && meta && (
          <SettingsPanel
            settings={meta.settings}
            runtime={runtime}
            locked={stats.c.running + stats.c.paused > 0}
            sample={selectedJobs[0] ?? jobs[0]}
            onClose={() => setShowSettings(false)}
            onChange={(s) => {
              setMeta({ ...meta, settings: s });
              if (saveTimer.current) clearTimeout(saveTimer.current);
              saveTimer.current = setTimeout(() => q.setSettings(s), 300);
            }}
          />
        )}
      </div>

      {logJob != null && <LogModal q={q} job={jobs.find((j) => j.id === logJob) as Job | undefined} onClose={() => setLogJob(null)} />}

      <div className="toasts">
        {toasts.map((t) => (
          <div key={t.id} className={`toast ${t.tone}`}>
            {t.text}
          </div>
        ))}
      </div>
    </div>
  );
}
