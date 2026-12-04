import type { CompressSettings } from "../../lib/types";
import { InfoTip } from "../../components/InfoTip";
import type { SettingsPanelProps } from "../../components/QueueTool";
import { Field, OutputSection, RunSection, Section, SettingsShell } from "../../components/Settings";

const PRESETS: { id: CompressSettings["preset"]; name: string; text: string }[] = [
  { id: "lossless", name: "Lossless", text: "Images untouched; only the file's structure is tidied. Smallest savings." },
  { id: "balanced", name: "Balanced", text: "Images reduced to 150 dpi. Looks the same on screen and in print." },
  { id: "strong", name: "Strong", text: "Images reduced to 100 dpi, higher compression. Fine on screen; small print may blur." },
  { id: "custom", name: "Custom", text: "Choose the resolution and quality yourself." },
];

const num = (v: string, lo: number, hi: number, d: number) => Math.min(hi, Math.max(lo, Math.round(Number(v)) || d));

export function SettingsPanel({ settings: s, locked, onChange, onClose }: SettingsPanelProps<CompressSettings>) {
  const set = <K extends keyof CompressSettings>(k: K, v: CompressSettings[K]) => onChange({ ...s, [k]: v });
  return (
    <SettingsShell
      locked={locked}
      onClose={onClose}
      advanced={
        <>
          <Section title="Clean-up">
            <label className="check">
              <input type="checkbox" checked={s.removeThumbnails} onChange={(e) => set("removeThumbnails", e.target.checked)} />
              Remove embedded page thumbnails
            </label>
            <label className="check">
              <input type="checkbox" checked={s.removeMetadata} onChange={(e) => set("removeMetadata", e.target.checked)} />
              Remove metadata (title, author, …)
              <InfoTip>Kept anyway for PDF/A files, which require it.</InfoTip>
            </label>
            <label className="check">
              <input type="checkbox" checked={s.invalidateSignatures} onChange={(e) => set("invalidateSignatures", e.target.checked)} />
              Process signed PDFs
              <InfoTip>
                Digitally signed PDFs are skipped by default, because compressing changes the file and breaks the
                signature. Turn this on to compress them anyway — the copy will no longer verify as signed.
              </InfoTip>
            </label>
          </Section>
          <RunSection settings={s} onChange={onChange} />
        </>
      }
    >
      <Section title="Compression">
        <div className="radio-list">
          {PRESETS.map((p) => (
            <label key={p.id} className="radio">
              <input type="radio" name="preset" checked={s.preset === p.id} onChange={() => set("preset", p.id)} />
              <span>
                {p.name}
                <small className="muted"> — {p.text}</small>
              </span>
            </label>
          ))}
        </div>
        {s.preset === "custom" && (
          <>
            <Field label="Image resolution (dpi)" info="Images shown at a higher resolution than this are scaled down. 150 suits print; 100 suits screens.">
              <input type="number" min={36} max={600} value={s.targetDpi} onChange={(e) => set("targetDpi", num(e.target.value, 36, 600, 150))} />
            </Field>
            <Field label="JPEG quality" info="For photos and scans. 75 is visually lossless for most; below 50 shows artefacts.">
              <input type="number" min={10} max={95} value={s.jpegQuality} onChange={(e) => set("jpegQuality", num(e.target.value, 10, 95, 75))} />
            </Field>
            <label className="check">
              <input type="checkbox" checked={s.pngquant} onChange={(e) => set("pngquant", e.target.checked)} />
              Reduce colours of charts and screenshots
              <InfoTip>Uses pngquant on flat-colour images. Keeps edges sharp, unlike JPEG.</InfoTip>
            </label>
          </>
        )}
      </Section>

      <OutputSection
        settings={s}
        onChange={onChange}
        suffixPlaceholder="_compressed"
      />
    </SettingsShell>
  );
}
