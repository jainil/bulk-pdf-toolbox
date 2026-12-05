import { useEffect, useState } from "react";
import type { SplitSettings } from "../../lib/types";
import { api } from "../../lib/api";
import { InfoTip } from "../../components/InfoTip";
import type { SettingsPanelProps } from "../../components/QueueTool";
import { Field, OutputSection, RunSection, Section, SettingsShell } from "../../components/Settings";
import { partName } from "./naming";

const MODES: { id: SplitSettings["mode"]; name: string }[] = [
  { id: "every", name: "Every few pages" },
  { id: "ranges", name: "By page ranges" },
  { id: "pages", name: "Each page separately" },
  { id: "bookmarks", name: "At each bookmark" },
];

const stemOf = (path: string) => (path.split(/[\\/]/).pop() ?? "document").replace(/\.pdf$/i, "");

export function SettingsPanel({ settings: s, locked, onChange, onClose, sample }: SettingsPanelProps<SplitSettings>) {
  const set = <K extends keyof SplitSettings>(k: K, v: SplitSettings[K]) => onChange({ ...s, [k]: v });

  // Live range check, through the same parser the app uses.
  const [rangeCheck, setRangeCheck] = useState<{ parts?: number; error?: string }>({});
  useEffect(() => {
    if (s.mode !== "ranges") return;
    let live = true;
    api
      .validateRanges(s.ranges)
      .then((parts) => live && setRangeCheck({ parts }))
      .catch((e) => live && setRangeCheck({ error: String(e) }));
    return () => {
      live = false;
    };
  }, [s.mode, s.ranges]);

  const stem = sample ? stemOf(sample.input) : "invoice";
  const pages = sample?.pages ?? 7;
  const count =
    s.mode === "every" ? Math.ceil(pages / Math.max(1, s.every)) : s.mode === "ranges" ? rangeCheck.parts ?? 1 : s.mode === "pages" ? pages : 3;
  const first = partName(s.template, stem, 1, count, 1, s.mode === "every" ? Math.min(s.every, pages) : 1, s.mode === "bookmarks" ? "Introduction" : "");
  const last = partName(s.template, stem, count, count, s.mode === "pages" ? pages : count, pages, s.mode === "bookmarks" ? "Appendix" : "");
  const preview = (s.folderPerFile ? `${stem}/` : "") + (count > 1 ? `${first} … ${last}` : first);

  return (
    <SettingsShell locked={locked} onClose={onClose} advanced={<RunSection settings={s} onChange={onChange} />}>
      <Section title="Split">
        <div className="radio-list">
          {MODES.map((m) => (
            <label key={m.id}>
              <input type="radio" name="split-mode" checked={s.mode === m.id} onChange={() => set("mode", m.id)} />
              {m.name}
            </label>
          ))}
        </div>
        {s.mode === "every" && (
          <Field label="Pages per file">
            <input type="number" min={1} value={s.every} onChange={(e) => set("every", Math.max(1, Math.round(Number(e.target.value)) || 1))} />
          </Field>
        )}
        {s.mode === "ranges" && (
          <div className="field-block">
            <input
              className={rangeCheck.error ? "invalid" : ""}
              value={s.ranges}
              placeholder="1-3, 4-10, 11-"
              onChange={(e) => set("ranges", e.target.value)}
              aria-invalid={!!rangeCheck.error}
            />
            <small className={rangeCheck.error ? "error-text" : "muted"}>
              {rangeCheck.error ??
                `${rangeCheck.parts ?? 0} file${rangeCheck.parts === 1 ? "" : "s"} per PDF. Also: odd, even, last. One range extracts those pages.`}
            </small>
          </div>
        )}
        {s.mode === "bookmarks" && (
          <small className="muted">Each top-level bookmark starts a new file. Files without bookmarks are skipped.</small>
        )}
      </Section>

      <Section
        title="File names"
        info={
          <dl>
            <dt>{"{name}"}</dt>
            <dd>The original's name</dd>
            <dt>{"{n}"}</dt>
            <dd>Part number (01, 02, …)</dd>
            <dt>{"{start}, {end}"}</dt>
            <dd>First and last page</dd>
            <dt>{"{title}"}</dt>
            <dd>Bookmark title</dd>
          </dl>
        }
      >
        <input value={s.template} onChange={(e) => set("template", e.target.value)} placeholder="{name}_{n}" />
        <small className="muted preview" title={preview}>
          {preview}
        </small>
        <label className="check">
          <input type="checkbox" checked={s.folderPerFile} onChange={(e) => set("folderPerFile", e.target.checked)} />
          Put each file's parts in a folder
          <InfoTip>invoice.pdf → invoice/invoice_01.pdf, invoice/invoice_02.pdf, …</InfoTip>
        </label>
      </Section>

      <OutputSection settings={s} onChange={onChange} modes={["suffix", "folder"]} />
    </SettingsShell>
  );
}
