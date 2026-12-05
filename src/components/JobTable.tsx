import { memo, useRef, type ReactNode } from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import type { Job, QueueState } from "../lib/types";
import { api, type ToolApi } from "../lib/api";
import { FILE_MANAGER, bytes, dirName, duration, fileName, tildify } from "../lib/format";
import { Icon } from "./Icon";

const ROW = 62;

/** A tool-specific column between the file name and the status. */
export interface Column {
  id: string;
  header: string;
  /** CSS grid track, e.g. "52px" or "minmax(90px, 0.6fr)". */
  width: string;
  num?: boolean;
  render: (j: Job) => ReactNode;
}

export const PAGES_COLUMN: Column = {
  id: "pages",
  header: "Pages",
  width: "52px",
  num: true,
  render: (j) => j.pages ?? "—",
};

/** Input size, plus the output's change in size once done. */
export const SIZE_COLUMN: Column = {
  id: "size",
  header: "Size",
  width: "76px",
  num: true,
  render: (j) => {
    const delta =
      j.status === "done" && j.outputSize != null && j.sizeBytes > 0
        ? Math.round(((j.outputSize - j.sizeBytes) / j.sizeBytes) * 100)
        : null;
    return (
      <>
        {bytes(j.sizeBytes)}
        {delta != null && (
          <div className={`delta ${delta <= 0 ? "smaller" : "larger"}`}>
            {delta > 0 ? "+" : ""}
            {delta}%
          </div>
        )}
      </>
    );
  },
};

/** Input size only (the output isn't comparable, e.g. a .txt). */
export const INPUT_SIZE_COLUMN: Column = {
  id: "size",
  header: "Size",
  width: "76px",
  num: true,
  render: (j) => bytes(j.sizeBytes),
};

export const DEFAULT_COLUMNS = [PAGES_COLUMN, SIZE_COLUMN];

function gridOf(columns: Column[]) {
  return {
    gridTemplateColumns: `20px minmax(150px, 1.4fr) ${columns.map((c) => c.width).join(" ")} minmax(190px, 1.3fr) 128px`,
  };
}

interface Props {
  jobs: Job[];
  selected: Set<number>;
  setSelected: (s: Set<number>) => void;
  onShowLog: (id: number) => void;
  onError: (msg: string) => void;
  queueState: QueueState;
  q: ToolApi;
  columns?: Column[];
  /** Extra per-row buttons (e.g. "Send to Bulk OCR"). */
  rowActions?: (j: Job) => ReactNode;
}

export function JobTable({
  jobs,
  selected,
  setSelected,
  onShowLog,
  onError,
  queueState,
  q,
  columns = DEFAULT_COLUMNS,
  rowActions,
}: Props) {
  const grid = gridOf(columns);
  const parent = useRef<HTMLDivElement>(null);
  const anchor = useRef<number | null>(null);
  const v = useVirtualizer({
    count: jobs.length,
    getScrollElement: () => parent.current,
    estimateSize: () => ROW,
    overscan: 12,
    getItemKey: (i) => jobs[i].id,
  });

  // Checkbox semantics: a click toggles one row and keeps the rest; Shift-click
  // sets the whole range from the last clicked row to match that row's state.
  const onRowClick = (e: React.MouseEvent, index: number) => {
    const id = jobs[index].id;
    const a = anchor.current == null ? -1 : jobs.findIndex((j) => j.id === anchor.current);
    const next = new Set(selected);
    if (e.shiftKey && a >= 0) {
      const on = selected.has(jobs[a].id);
      const [lo, hi] = a < index ? [a, index] : [index, a];
      for (let i = lo; i <= hi; i++) {
        if (on) next.add(jobs[i].id);
        else next.delete(jobs[i].id);
      }
    } else {
      if (next.has(id)) next.delete(id);
      else next.add(id);
      anchor.current = id;
    }
    setSelected(next);
  };

  const visibleSelected = jobs.reduce((n, j) => n + (selected.has(j.id) ? 1 : 0), 0);
  const allState = visibleSelected === 0 ? "off" : visibleSelected === jobs.length ? "on" : "mixed";
  const toggleAll = () => {
    const next = new Set(selected);
    if (allState === "on") jobs.forEach((j) => next.delete(j.id));
    else jobs.forEach((j) => next.add(j.id));
    setSelected(next);
  };

  const safe = (p: Promise<unknown>) => p.catch((e) => onError(String(e)));

  return (
    <div className="table">
      <div className="thead" style={grid}>
        <Checkbox
          state={jobs.length ? allState : "off"}
          disabled={!jobs.length}
          label={allState === "on" ? "Deselect all" : "Select all"}
          onToggle={toggleAll}
        />
        <div>File</div>
        {columns.map((c) => (
          <div key={c.id} className={c.num ? "num" : undefined}>
            {c.header}
          </div>
        ))}
        <div>Status</div>
        <div />
      </div>
      <div className={`tbody ${selected.size ? "selecting" : ""}`} ref={parent}>
        {jobs.length === 0 && <div className="table-empty">No files match this filter.</div>}
        <div style={{ height: v.getTotalSize(), position: "relative" }}>
          {v.getVirtualItems().map((item) => {
            const j = jobs[item.index];
            return (
              <div
                key={item.key}
                className="row-wrap"
                style={{ transform: `translateY(${item.start}px)`, height: ROW }}
                onClick={(e) => onRowClick(e, item.index)}
                onDoubleClick={() => j.output && safe(api.openPath(j.output))}
              >
                <Row
                  job={j}
                  selected={selected.has(j.id)}
                  onShowLog={onShowLog}
                  safe={safe}
                  queueState={queueState}
                  q={q}
                  columns={columns}
                  grid={grid}
                  rowActions={rowActions}
                />
              </div>
            );
          })}
        </div>
      </div>
    </div>
  );
}

function Checkbox({
  state,
  label,
  disabled,
  onToggle,
}: {
  state: "on" | "off" | "mixed";
  label: string;
  disabled?: boolean;
  onToggle?: () => void;
}) {
  return (
    <button
      type="button"
      role="checkbox"
      aria-checked={state === "mixed" ? "mixed" : state === "on"}
      aria-label={label}
      title={label}
      disabled={disabled}
      className={`checkbox ${state}`}
      onClick={onToggle}
      onDoubleClick={(e) => e.stopPropagation()}
    >
      {state === "on" && <Icon name="check" size={13} />}
      {state === "mixed" && <Icon name="minus" size={13} />}
    </button>
  );
}

const STATUS_LABEL: Record<Job["status"], string> = {
  queued: "Queued",
  running: "Processing",
  paused: "Paused",
  done: "Done",
  skipped: "Skipped",
  failed: "Failed",
  cancelled: "Cancelled",
};

const STATUS_ICON: Record<Job["status"], string> = {
  queued: "clock",
  running: "ocr",
  paused: "pause",
  done: "check",
  skipped: "skip",
  failed: "alert",
  cancelled: "x",
};

function stageText(j: Job): string {
  if (!j.stage) return "Starting…";
  if (j.stageTotal && j.stageTotal > 1) {
    return `${j.stage} · ${Math.min(Math.floor(j.stageCurrent) + (j.stageCurrent < j.stageTotal ? 1 : 0), j.stageTotal)}/${j.stageTotal}`;
  }
  return j.stage;
}

const Row = memo(function Row({
  job: j,
  selected,
  onShowLog,
  safe,
  queueState,
  q,
  columns,
  grid,
  rowActions,
}: {
  q: ToolApi;
  columns: Column[];
  grid: React.CSSProperties;
  rowActions?: (j: Job) => ReactNode;
  job: Job;
  selected: boolean;
  onShowLog: (id: number) => void;
  safe: (p: Promise<unknown>) => void;
  queueState: QueueState;
}) {
  const active = j.status === "running" || j.status === "paused";
  const stop = (e: React.MouseEvent) => e.stopPropagation();

  return (
    <div className={`row ${selected ? "selected" : ""} status-${j.status}`} style={grid}>
      {/* The click bubbles to the row wrapper, which does the toggling. */}
      <Checkbox state={selected ? "on" : "off"} label={`Select ${j.name ?? fileName(j.input)}`} />
      <div className="cell file">
        {/* A Merge group shows its name and file count. */}
        <div className="name" title={j.name ? j.inputs.join("\n") : j.input}>
          {j.name ?? fileName(j.input)}
        </div>
        <div className="path" title={j.output ?? j.input}>
          {/* LRM marks keep the path left-to-right while .path truncates from the left. */}
          {"\u200E" +
            (j.status === "done" && j.output
              ? `→ ${tildify(j.output)}`
              : j.name
                ? `${j.inputs.length} file${j.inputs.length === 1 ? "" : "s"} · ${tildify(dirName(j.groupDir ?? j.input))}`
                : tildify(dirName(j.input))) +
            "\u200E"}
        </div>
      </div>
      {columns.map((c) => (
        <div key={c.id} className={`cell${c.num ? " num" : ""}`}>
          {c.render(j)}
        </div>
      ))}
      <div className="cell status">
        <div className="status-line">
          <span className={`status-chip ${j.status}`}>
            <Icon name={STATUS_ICON[j.status]} size={12} />
            {STATUS_LABEL[j.status]}
          </span>
          {active && <span className="stage">{stageText(j)}</span>}
          {(j.status === "done" || active) && j.activeMs > 0 && <span className="muted small">{duration(j.activeMs)}</span>}
          {j.attempts > 1 && <span className="muted small">try {j.attempts}</span>}
          {j.warnings > 0 && j.status === "done" && (
            <span className="warn small" title="See log for warnings">
              {j.warnings} warning{j.warnings === 1 ? "" : "s"}
            </span>
          )}
        </div>
        {active ? (
          <div className="bar">
            <div
              className={`bar-fill ${j.status === "paused" || queueState === "paused" ? "paused" : ""}`}
              style={{ width: `${Math.max(2, j.progress * 100).toFixed(1)}%` }}
            />
          </div>
        ) : (
          j.message && (
            <div className={`message ${j.status}`} title={j.message}>
              {j.message}
            </div>
          )
        )}
      </div>
      <div className="cell actions" onClick={stop}>
        {rowActions?.(j)}
        {j.status === "done" && j.output && (
          <>
            <button className="icon-btn" title="Open" onClick={() => safe(api.openPath(j.output!))}>
              <Icon name="open" />
            </button>
            <button
              className="icon-btn"
              title={`Show in ${FILE_MANAGER}`}
              // A set in its own folder (Split): open that folder.
              onClick={() => safe(j.outputs.length > 0 && j.output !== j.outputs[0] ? api.openPath(j.output!) : api.revealPath(j.output!))}
            >
              <Icon name="reveal" />
            </button>
          </>
        )}
        {(j.status === "failed" || j.status === "cancelled" || j.status === "skipped") && (
          <button className="icon-btn" title="Retry" onClick={() => safe(q.retry([j.id]))}>
            <Icon name="retry" />
          </button>
        )}
        {(j.attempts > 0 || active) && (
          <button className="icon-btn" title="Log" onClick={() => onShowLog(j.id)}>
            <Icon name="log" />
          </button>
        )}
        {(active || j.status === "queued") && (
          <button className="icon-btn" title="Cancel" onClick={() => safe(q.cancel([j.id]))}>
            <Icon name="x" />
          </button>
        )}
        {!active && (
          <button className="icon-btn" title="Remove from list" onClick={() => safe(q.remove([j.id]))}>
            <Icon name="trash" />
          </button>
        )}
      </div>
    </div>
  );
});
