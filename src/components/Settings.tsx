import { useState, type ReactNode } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import type { OutputMode, OutputSettings, RunSettings } from "../lib/types";
import { TRASH, tildify } from "../lib/format";
import { Icon } from "./Icon";
import { InfoTip } from "./InfoTip";

export function Section({ title, info, children }: { title: string; info?: ReactNode; children: ReactNode }) {
  return (
    <section>
      <div className="section-head">
        <h4>{title}</h4>
        {info && <InfoTip label={`About ${title}`}>{info}</InfoTip>}
      </div>
      {children}
    </section>
  );
}

export function Field({ label, info, children }: { label: string; info?: ReactNode; children: ReactNode }) {
  return (
    <label className="row-field">
      <span className="field-label">
        {label}
        {info && <InfoTip label={`About ${label}`}>{info}</InfoTip>}
      </span>
      {children}
    </label>
  );
}

const ADVANCED_KEY = "bpt.settings.advanced";

function loadAdvanced(): boolean {
  try {
    return localStorage.getItem(ADVANCED_KEY) === "1";
  } catch {
    return false;
  }
}

/** The settings island: header, "applies to next files" note, the tool's
 * main sections, and an "Advanced options" disclosure. */
export function SettingsShell({
  locked,
  onClose,
  children,
  advanced: advancedContent,
}: {
  locked: boolean;
  onClose: () => void;
  children: ReactNode;
  advanced?: ReactNode;
}) {
  const [advanced, setAdvanced] = useState(loadAdvanced);
  const toggleAdvanced = () => {
    const next = !advanced;
    setAdvanced(next);
    try {
      localStorage.setItem(ADVANCED_KEY, next ? "1" : "0");
    } catch {
      /* preference only */
    }
  };
  return (
    <aside className="island settings">
      <div className="island-head">
        <h3>Settings</h3>
        <button className="icon-btn" onClick={onClose} title="Hide settings">
          <Icon name="x" />
        </button>
      </div>
      <div className="settings-body">
        {locked && (
          <div className="note">
            <Icon name="clock" size={15} />
            Changes apply to files that start next.
          </div>
        )}
        {children}
        {advancedContent && (
          <>
            <button className={`advanced-toggle ${advanced ? "open" : ""}`} onClick={toggleAdvanced} aria-expanded={advanced}>
              <Icon name="chevron" size={15} />
              Advanced options
            </button>
            {advanced && advancedContent}
          </>
        )}
      </div>
    </aside>
  );
}

/** "Save to": next to the original with a suffix, another folder, or
 * replacing the original; plus the conflict policy. */
export function OutputSection<S extends OutputSettings>({
  settings: s,
  onChange,
  modes = ["suffix", "folder", "replace"],
  suffixPlaceholder,
  replaceInfo = `Each original goes to the ${TRASH} only after it was processed successfully, so you can still restore it.`,
  title = "Save to",
  children,
}: {
  settings: S;
  onChange: (s: S) => void;
  modes?: OutputMode[];
  /** Omit to hide the suffix field (outputs named another way). */
  suffixPlaceholder?: string;
  replaceInfo?: string;
  title?: string;
  children?: ReactNode;
}) {
  const set = <K extends keyof OutputSettings>(k: K, v: OutputSettings[K]) => onChange({ ...s, [k]: v });
  const pickOut = async () => {
    const d = await open({ directory: true });
    if (typeof d === "string") onChange({ ...s, outputDir: d, outputMode: "folder" });
  };
  return (
    <Section title={title}>
      <div className="radio-list">
        {modes.includes("suffix") && (
          <>
            <label>
              <input type="radio" checked={s.outputMode === "suffix"} onChange={() => set("outputMode", "suffix")} />
              Next to original
            </label>
            {s.outputMode === "suffix" && suffixPlaceholder !== undefined && (
              <div className="indent inline-field">
                <span className="muted">Name ends with</span>
                <input value={s.suffix} onChange={(e) => set("suffix", e.target.value)} placeholder={suffixPlaceholder} />
              </div>
            )}
          </>
        )}
        {modes.includes("folder") && (
          <>
            <label>
              <input type="radio" checked={s.outputMode === "folder"} onChange={() => (s.outputDir ? set("outputMode", "folder") : pickOut())} />
              Another folder
              <InfoTip>Subfolders of added folders are recreated inside the chosen folder.</InfoTip>
            </label>
            {s.outputMode === "folder" && (
              <button className="btn small indent path-btn" onClick={pickOut} title={s.outputDir ?? ""}>
                <Icon name="folder" size={14} />
                <span>{s.outputDir ? tildify(s.outputDir) : "Choose folder…"}</span>
              </button>
            )}
          </>
        )}
        {modes.includes("replace") && (
          <label>
            <input type="radio" checked={s.outputMode === "replace"} onChange={() => set("outputMode", "replace")} />
            Replace original
            <InfoTip>{replaceInfo}</InfoTip>
          </label>
        )}
      </div>
      {s.outputMode !== "replace" && (
        <Field label="If file exists">
          <select value={s.conflict} onChange={(e) => set("conflict", e.target.value as OutputSettings["conflict"])}>
            <option value="rename">Keep both</option>
            <option value="overwrite">Overwrite</option>
            <option value="skip">Skip file</option>
          </select>
        </Field>
      )}
      {children}
    </Section>
  );
}

/** Files at once, retries, stall timeout; `children` adds tool rows. */
export function RunSection<S extends RunSettings>({
  settings: s,
  onChange,
  children,
}: {
  settings: S;
  onChange: (s: S) => void;
  children?: ReactNode;
}) {
  const set = <K extends keyof RunSettings>(k: K, v: RunSettings[K]) => onChange({ ...s, [k]: v });
  return (
    <Section title="Performance">
      <Field label="Files at once" info="How many files are processed in parallel. All tools share the computer's CPU, so running tools may wait for each other.">
        <input type="number" min={1} max={64} value={s.parallelFiles} onChange={(e) => set("parallelFiles", Math.max(1, Number(e.target.value) || 1))} />
      </Field>
      {children}
      <Field label="Auto-retry" info="How many times a file is retried after a temporary failure, such as a crash or a stall.">
        <input type="number" min={0} max={10} value={s.maxRetries} onChange={(e) => set("maxRetries", Math.max(0, Number(e.target.value) || 0))} />
      </Field>
      <Field label="Stall timeout (min)" info="A file is stopped if it makes no progress for this many minutes. Paused time doesn't count. 0 turns this off.">
        <input type="number" min={0} max={600} value={s.stallTimeoutMin} onChange={(e) => set("stallTimeoutMin", Math.max(0, Number(e.target.value) || 0))} />
      </Field>
    </Section>
  );
}
