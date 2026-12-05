import { useEffect, useState } from "react";
import { save } from "@tauri-apps/plugin-dialog";
import type { Job } from "../../lib/types";
import { api } from "../../lib/api";
import { bytes, dirName, fileName, tildify } from "../../lib/format";
import { Icon } from "../../components/Icon";
import { usePageCounts } from "./pageCounts";

const collator = new Intl.Collator(undefined, { numeric: true, sensitivity: "base" });

/** The ordered files of one Merge group: drag to reorder, move, remove,
 * sort, reverse, and choose where the merged file goes. */
export function GroupEditor({ job, onError, full }: { job: Job; onError: (e: string) => void; full?: boolean }) {
  const [order, setOrder] = useState(job.inputs);
  useEffect(() => setOrder(job.inputs), [job.inputs]);
  const [drag, setDrag] = useState<number | null>(null);
  const [over, setOver] = useState<number | null>(null);
  const counts = usePageCounts(order);
  const locked = job.status === "running" || job.status === "paused";

  // Not memoized: the count cache fills in place.
  const totalPages = order.every((p) => counts.get(p) != null) ? order.reduce((n, p) => n + (counts.get(p) ?? 0), 0) : null;

  const apply = (next: string[]) => {
    const prev = order;
    setOrder(next);
    api.mergeReorder(job.id, next).catch((e) => {
      setOrder(prev);
      onError(String(e));
    });
  };
  const move = (from: number, to: number) => {
    if (to < 0 || to >= order.length || from === to) return;
    const next = [...order];
    const [x] = next.splice(from, 1);
    next.splice(to, 0, x);
    apply(next);
  };
  const saveAs = async () => {
    const path = await save({
      defaultPath: job.target ?? `${job.name ?? "Merged"}.pdf`,
      filters: [{ name: "PDF", extensions: ["pdf"] }],
    });
    if (path) api.mergeSetOutput(job.id, path).catch((e) => onError(String(e)));
  };

  return (
    <div className={`group-editor ${full ? "full" : ""}`}>
      <div className="group-head">
        <div className="group-title">
          <strong>{job.name ?? "Merged"}</strong>
          <span className="muted">
            {order.length} file{order.length === 1 ? "" : "s"} · {totalPages == null ? "… pages" : `${totalPages} pages`} · {bytes(job.sizeBytes)}
          </span>
        </div>
        <div className="group-actions">
          <button className="btn small ghost" disabled={locked} title="Sort by name" onClick={() => apply([...order].sort((a, b) => collator.compare(fileName(a), fileName(b))))}>
            <Icon name="sort" /> A→Z
          </button>
          <button className="btn small ghost" disabled={locked} title="Reverse the order" onClick={() => apply([...order].reverse())}>
            <Icon name="swap" /> Reverse
          </button>
          <button className="btn small" disabled={locked} onClick={saveAs} title="Choose where the merged PDF goes">
            <Icon name="save" /> Save as…
          </button>
        </div>
      </div>
      <div className="group-target muted" title={job.target ?? ""}>
        {job.target ? (
          <>
            Saves to {tildify(job.target)}{" "}
            <button className="link" disabled={locked} onClick={() => api.mergeSetOutput(job.id, null).catch((e) => onError(String(e)))}>
              use default
            </button>
          </>
        ) : job.groupDir ? (
          <>Saves as {job.name}.pdf next to the folder</>
        ) : (
          <>Saves as Merged.pdf next to the first file</>
        )}
      </div>
      <ol className="group-files">
        {order.map((p, i) => (
          <li
            key={p}
            className={`${drag === i ? "dragging" : ""} ${over === i && drag !== null && drag !== i ? (drag < i ? "over-after" : "over-before") : ""}`}
            draggable={!locked}
            onDragStart={(e) => {
              setDrag(i);
              e.dataTransfer.effectAllowed = "move";
            }}
            onDragOver={(e) => {
              if (drag === null) return;
              e.preventDefault();
              setOver(i);
            }}
            onDragEnd={() => {
              setDrag(null);
              setOver(null);
            }}
            onDrop={(e) => {
              e.preventDefault();
              if (drag !== null) move(drag, i);
              setDrag(null);
              setOver(null);
            }}
          >
            <span className="grip" aria-hidden>
              <Icon name="grip" size={14} />
            </span>
            <span className="idx">{i + 1}</span>
            <span className="file-cell">
              <span className="name" title={p}>
                {fileName(p)}
              </span>
              <span className="path">{tildify(dirName(p))}</span>
            </span>
            <span className="pages num">{counts.has(p) ? (counts.get(p) ?? "?") : "…"}</span>
            <span className="row-btns">
              <button className="icon-btn" disabled={locked || i === 0} title="Move up" onClick={() => move(i, i - 1)}>
                <Icon name="up" />
              </button>
              <button className="icon-btn" disabled={locked || i === order.length - 1} title="Move down" onClick={() => move(i, i + 1)}>
                <Icon name="down" />
              </button>
              <button className="icon-btn" disabled={locked} title="Remove from this merge" onClick={() => apply(order.filter((x) => x !== p))}>
                <Icon name="x" />
              </button>
            </span>
          </li>
        ))}
      </ol>
    </div>
  );
}
