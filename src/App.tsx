import { useCallback, useEffect, useMemo, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { Icon } from "./components/Icon";
import { api, toolApi } from "./lib/api";
import { RuntimeContext } from "./lib/runtime";
import type { RuntimeInfo, ToolId } from "./lib/types";
import type { ToolProps, ToolStatus } from "./components/QueueTool";
import { OcrTool } from "./tools/ocr/OcrTool";
import { ExtractTool } from "./tools/extract/ExtractTool";
import { CompressTool } from "./tools/compress/CompressTool";
import { SplitTool } from "./tools/split/SplitTool";
import { MergeTool } from "./tools/merge/MergeTool";

const TOOLS: { id: ToolId; name: string; icon: string; ready: boolean; Component?: (p: ToolProps) => React.ReactNode }[] = [
  { id: "ocr", name: "Bulk OCR", icon: "ocr", ready: true, Component: OcrTool },
  { id: "merge", name: "Merge", icon: "merge", ready: false, Component: MergeTool },
  { id: "split", name: "Split", icon: "split", ready: true, Component: SplitTool },
  { id: "compress", name: "Compress", icon: "compress", ready: true, Component: CompressTool },
  { id: "extract", name: "Extract text", icon: "text", ready: true, Component: ExtractTool },
];

// Unfinished tools are hidden in release builds; dev builds show them.
const isReady = (t: (typeof TOOLS)[number]) => t.ready || (import.meta.env.DEV && !!t.Component);

export default function App() {
  // `#extract` opens a tool directly (handy for previews).
  const [tool, setTool] = useState<ToolId>(() => {
    const h = window.location.hash.slice(1);
    return TOOLS.some((t) => t.id === h && isReady(t)) ? (h as ToolId) : "ocr";
  });
  const [runtime, setRuntime] = useState<RuntimeInfo | null>(null);
  const [confirmQuit, setConfirmQuit] = useState(false);
  const [status, setStatus] = useState<Partial<Record<ToolId, ToolStatus>>>({});
  // One stable callback per tool.
  const onStatus = useMemo(
    () =>
      Object.fromEntries(
        TOOLS.map((t) => [t.id, (s: ToolStatus) => setStatus((m) => ({ ...m, [t.id]: s }))]),
      ) as Record<ToolId, (s: ToolStatus) => void>,
    [],
  );

  useEffect(() => {
    api.runtimeInfo().then(setRuntime);
  }, []);

  // Quit (any window close / Cmd+Q) while any tool is processing files.
  useEffect(() => {
    const p = listen("app://confirm-quit", () => setConfirmQuit(true));
    return () => {
      p.then((u) => u());
    };
  }, []);

  // Cross-tool actions: queue the files in the other tool and switch to it.
  const sendTo = useCallback((target: ToolId, paths: string[]) => {
    toolApi(target)
      .addPaths(paths)
      .catch((e) => console.error(e));
    setTool(target);
  }, []);

  return (
    <RuntimeContext.Provider value={runtime}>
      <div className="app">
        <nav className="sidebar">
          <div className="brand">
            <div className="brand-mark">
              <Icon name="file" size={16} />
            </div>
            <span>PDF Toolbox</span>
          </div>
          <div className="nav-section">Tools</div>
          {TOOLS.map((t) => (
            <button
              key={t.id}
              className={`nav-item ${tool === t.id ? "active" : ""}`}
              disabled={!isReady(t)}
              onClick={() => setTool(t.id)}
              title={isReady(t) ? t.name : `${t.name} — coming soon`}
            >
              <Icon name={t.icon} />
              <span>{t.name}</span>
              {!isReady(t) && <span className="soon">Soon</span>}
              {isReady(t) && <NavStatus s={status[t.id]} />}
            </button>
          ))}
        </nav>
        <main className="main">
          {/* Every tool stays mounted so background queues keep their state. */}
          {TOOLS.filter((t) => isReady(t) && t.Component).map(({ id, Component }) => (
            <div key={id} className="tool-slot" hidden={tool !== id}>
              {Component && <Component active={tool === id} onStatus={onStatus[id]} sendTo={sendTo} />}
            </div>
          ))}
        </main>

        {confirmQuit && (
          <div className="modal-backdrop">
            <div className="modal small">
              <h3>Files are still being processed</h3>
              <p>Files in progress will be restarted next time you open the app. Queued files are kept.</p>
              <div className="modal-actions">
                <button className="btn" onClick={() => setConfirmQuit(false)}>
                  Keep working
                </button>
                <button className="btn danger-solid" onClick={() => api.quit()}>
                  Quit anyway
                </button>
              </div>
            </div>
          </div>
        )}
      </div>
    </RuntimeContext.Provider>
  );
}

/** Running: a progress ring; paused: an amber ring; failures: a red dot. */
function NavStatus({ s }: { s?: ToolStatus }) {
  if (!s) return null;
  const working = s.state !== "idle" && (s.busy > 0 || s.state === "paused");
  if (working) {
    const radius = 6;
    const c = 2 * Math.PI * radius;
    return (
      <span className={`nav-status ring ${s.state}`} title={`${s.state === "paused" ? "Paused" : "Running"} · ${Math.round(s.pct * 100)}%`}>
        <svg width="16" height="16" viewBox="0 0 16 16" aria-hidden>
          <circle cx="8" cy="8" r={radius} className="track" />
          <circle cx="8" cy="8" r={radius} className="fill" strokeDasharray={`${c * s.pct} ${c}`} transform="rotate(-90 8 8)" />
        </svg>
      </span>
    );
  }
  if (s.failed > 0) return <span className="nav-status dot failed" title={`${s.failed} failed`} />;
  return null;
}
