import { useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { Icon } from "./components/Icon";
import { api } from "./lib/api";
import { RuntimeContext } from "./lib/runtime";
import type { RuntimeInfo, ToolId } from "./lib/types";
import type { ToolProps } from "./components/QueueTool";
import { OcrTool } from "./tools/ocr/OcrTool";

const TOOLS: { id: ToolId; name: string; icon: string; ready: boolean; Component?: (p: ToolProps) => React.ReactNode }[] = [
  { id: "ocr", name: "Bulk OCR", icon: "ocr", ready: true, Component: OcrTool },
  { id: "merge", name: "Merge", icon: "merge", ready: false },
  { id: "split", name: "Split", icon: "split", ready: false },
  { id: "compress", name: "Compress", icon: "compress", ready: false },
  { id: "extract", name: "Extract text", icon: "text", ready: false },
];

export default function App() {
  const [tool, setTool] = useState<ToolId>("ocr");
  const [runtime, setRuntime] = useState<RuntimeInfo | null>(null);
  const [confirmQuit, setConfirmQuit] = useState(false);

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
              disabled={!t.ready}
              onClick={() => setTool(t.id)}
              title={t.ready ? t.name : `${t.name} — coming soon`}
            >
              <Icon name={t.icon} />
              <span>{t.name}</span>
              {!t.ready && <span className="soon">Soon</span>}
            </button>
          ))}
        </nav>
        <main className="main">
          {/* Every tool stays mounted so background queues keep their state. */}
          {TOOLS.filter((t) => t.ready && t.Component).map(({ id, Component }) => (
            <div key={id} className="tool-slot" hidden={tool !== id}>
              {Component && <Component active={tool === id} />}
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
