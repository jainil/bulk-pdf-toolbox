import { useCallback, useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { api } from "../lib/api";
import type { UpdateInfo } from "../lib/types";
import { Icon } from "./Icon";

const RECHECK_MS = 6 * 60 * 60 * 1000;

type Phase =
  | { kind: "available" }
  | { kind: "confirm" }
  | { kind: "downloading"; downloaded: number; total: number | null }
  | { kind: "installing" }
  | { kind: "error"; message: string; needsRestart: boolean };

/**
 * Sidebar card announcing a new version. It checks on launch and every few
 * hours. Dev builds skip the check because they'd offer to "update" to the
 * latest release.
 */
export function UpdateCard() {
  const [update, setUpdate] = useState<UpdateInfo | null>(null);
  const [phase, setPhase] = useState<Phase>({ kind: "available" });
  const [dismissed, setDismissed] = useState(false);

  useEffect(() => {
    if (import.meta.env.DEV) return;
    const check = () =>
      api
        .checkUpdate()
        .then((u) => {
          setUpdate((prev) => {
            // A newer version showed up since the card was dismissed: show it again.
            if (u && u.version !== prev?.version) setDismissed(false);
            return u;
          });
        })
        .catch((e) => console.warn("update check failed:", e));
    check();
    const t = setInterval(check, RECHECK_MS);
    return () => clearInterval(t);
  }, []);

  useEffect(() => {
    const p = listen<{ downloaded: number; total: number | null }>("app://update-progress", (e) => {
      const { downloaded, total } = e.payload;
      setPhase(total != null && downloaded >= total ? { kind: "installing" } : { kind: "downloading", downloaded, total });
    });
    return () => {
      p.then((u) => u());
    };
  }, []);

  const install = useCallback(async () => {
    setPhase({ kind: "downloading", downloaded: 0, total: null });
    try {
      await api.installUpdate(); // restarts the app on success
    } catch (e) {
      const message = String(e);
      // Once the download finished, the engine has already been shut down.
      setPhase({ kind: "error", message, needsRestart: message.startsWith("Install failed") });
    }
  }, []);

  const start = useCallback(async () => {
    const busy = await api.isBusy().catch(() => false);
    if (busy) setPhase({ kind: "confirm" });
    else install();
  }, [install]);

  if (!update || dismissed) return null;

  const busy = phase.kind === "downloading" || phase.kind === "installing";
  const pct =
    phase.kind === "downloading" && phase.total ? Math.min(100, Math.round((phase.downloaded / phase.total) * 100)) : null;

  return (
    <>
      <div className="update-card">
        <div className="update-title">
          <Icon name="up" size={14} />
          <span>Version {update.version} is available</span>
        </div>
        {phase.kind === "error" ? (
          <p className="update-error">{phase.message}</p>
        ) : busy ? (
          <>
            <div className="update-bar">
              <div style={{ width: `${phase.kind === "installing" ? 100 : (pct ?? 0)}%` }} />
            </div>
            <p className="update-sub">{phase.kind === "installing" ? "Installing…" : pct != null ? `Downloading… ${pct}%` : "Downloading…"}</p>
          </>
        ) : (
          <p className="update-sub">You have {update.currentVersion}.</p>
        )}
        <div className="update-actions">
          {phase.kind === "error" && phase.needsRestart ? (
            <button className="btn small primary" onClick={() => api.restart()}>
              Restart app
            </button>
          ) : (
            <>
              <button className="btn small primary" disabled={busy} onClick={start}>
                {phase.kind === "error" ? "Try again" : "Update & restart"}
              </button>
              {!busy && (
                <button className="btn small ghost" onClick={() => setDismissed(true)}>
                  Later
                </button>
              )}
            </>
          )}
        </div>
      </div>

      {phase.kind === "confirm" && (
        <div className="modal-backdrop">
          <div className="modal small">
            <h3>OCR is still running</h3>
            <p>
              Updating restarts the app. Files in progress start over after the update, and queued files
              are kept.
            </p>
            <div className="modal-actions">
              <button className="btn" onClick={() => setPhase({ kind: "available" })}>
                Not now
              </button>
              <button className="btn primary" onClick={install}>
                Update anyway
              </button>
            </div>
          </div>
        </div>
      )}
    </>
  );
}
