import type { Settings } from "../../lib/types";
import { Icon } from "../../components/Icon";
import { InfoTip } from "../../components/InfoTip";
import type { SettingsPanelProps } from "../../components/QueueTool";
import { Field, OutputSection, RunSection, Section, SettingsShell } from "../../components/Settings";

const LANG_NAMES: Record<string, string> = {
  eng: "English", deu: "German", fra: "French", spa: "Spanish", ita: "Italian", por: "Portuguese",
  nld: "Dutch", hin: "Hindi", guj: "Gujarati", mar: "Marathi", ben: "Bengali", tam: "Tamil",
  chi_sim: "Chinese (Simplified)", chi_tra: "Chinese (Traditional)", jpn: "Japanese", kor: "Korean",
  rus: "Russian", ara: "Arabic", heb: "Hebrew", pol: "Polish", tur: "Turkish", ukr: "Ukrainian",
};

export function SettingsPanel({ settings: s, runtime, locked, onChange, onClose }: SettingsPanelProps<Settings>) {
  const languages = runtime?.languages ?? [];
  const set = <K extends keyof Settings>(k: K, v: Settings[K]) => onChange({ ...s, [k]: v });
  const langs = Array.from(new Set([...languages, ...s.languages]));

  const toggleLang = (l: string) => {
    const has = s.languages.includes(l);
    const next = has ? s.languages.filter((x) => x !== l) : [...s.languages, l];
    if (next.length) set("languages", next);
  };

  return (
    <SettingsShell
      locked={locked}
      onClose={onClose}
      advanced={
        <>
          <Section title="File format">
            <Field
              label="Format"
              info="Auto makes archival PDF/A when the result validates, otherwise a regular PDF. PDF/A marks files that can't be converted as failed. Plain PDF changes the file the least."
            >
              <select value={s.outputType} onChange={(e) => set("outputType", e.target.value as Settings["outputType"])}>
                <option value="auto">Auto</option>
                <option value="pdfa">PDF/A</option>
                <option value="pdf">Plain PDF</option>
              </select>
            </Field>
            <Field
              label="Optimize"
              info="Lossless shrinks files without touching image quality. Lossy and Aggressive recompress images for much smaller files at some quality cost."
            >
              <select value={s.optimize} onChange={(e) => set("optimize", Number(e.target.value))}>
                <option value={0}>Off</option>
                <option value={1}>Lossless</option>
                <option value={2}>Lossy</option>
                <option value={3}>Aggressive</option>
              </select>
            </Field>
            <label className="check">
              <input type="checkbox" checked={s.sidecar} onChange={(e) => set("sidecar", e.target.checked)} />
              Also save text as .txt
            </label>
            <label className="check">
              <input type="checkbox" checked={s.invalidateSignatures} onChange={(e) => set("invalidateSignatures", e.target.checked)} />
              Process signed PDFs
              <InfoTip>
                Digitally signed PDFs are skipped by default, because adding text changes the file and breaks the
                signature. Turn this on to OCR them anyway — the copy will no longer verify as signed. Your original
                is kept unless you chose “Replace original”.
              </InfoTip>
            </label>
          </Section>

          <RunSection settings={s} onChange={onChange}>
            <Field label="Threads per file" info="CPU threads each file may use. Files × threads should roughly match your CPU core count.">
              <input type="number" min={1} max={64} value={s.jobsPerFile} onChange={(e) => set("jobsPerFile", Math.max(1, Number(e.target.value) || 1))} />
            </Field>
          </RunSection>
        </>
      }
    >
      <Section
        title="Languages"
        info="Pick every language that appears in your documents. Fewer languages is faster and more accurate."
      >
        <div className="chips">
          {langs.map((l) => (
            <button
              key={l}
              className={`chip ${s.languages.includes(l) ? "on" : ""} ${!languages.includes(l) ? "missing" : ""}`}
              onClick={() => toggleLang(l)}
              title={!languages.includes(l) ? "Language data not installed" : undefined}
            >
              {s.languages.includes(l) && <Icon name="check" size={13} />}
              {LANG_NAMES[l] ?? l}
            </button>
          ))}
        </div>
      </Section>

      <Section
        title="Pages with text"
        info={
          <dl>
            <dt>Skip those pages</dt>
            <dd>Only scanned pages are OCR'd. Pages that already have text stay untouched.</dd>
            <dt>Redo existing OCR</dt>
            <dd>Replaces an old, poor OCR layer while keeping real (typed) text.</dd>
            <dt>Force OCR</dt>
            <dd>Turns every page into an image and OCRs it. Most thorough, but loses vector sharpness.</dd>
            <dt>Skip whole file</dt>
            <dd>Leaves any file that already contains text alone.</dd>
          </dl>
        }
      >
        <select value={s.mode} onChange={(e) => set("mode", e.target.value as Settings["mode"])}>
          <option value="skip">Skip those pages (recommended)</option>
          <option value="redo">Redo existing OCR</option>
          <option value="force">Force OCR on every page</option>
          <option value="default">Skip whole file</option>
        </select>
      </Section>

      <OutputSection settings={s} onChange={onChange} suffixPlaceholder="_ocr" />

      <Section title="Clean up scans">
        <label className="check">
          <input type="checkbox" checked={s.rotatePages} onChange={(e) => set("rotatePages", e.target.checked)} />
          Fix page rotation
          <InfoTip>Turns sideways or upside-down pages the right way up.</InfoTip>
        </label>
        <label className={`check ${s.mode === "redo" ? "disabled" : ""}`}>
          <input type="checkbox" disabled={s.mode === "redo"} checked={s.deskew && s.mode !== "redo"} onChange={(e) => set("deskew", e.target.checked)} />
          Straighten tilted pages
          <InfoTip>
            Rotates slightly crooked scans so lines are level.
            {s.mode === "redo" && " Not available with “Redo existing OCR”."}
          </InfoTip>
        </label>
      </Section>
    </SettingsShell>
  );
}
