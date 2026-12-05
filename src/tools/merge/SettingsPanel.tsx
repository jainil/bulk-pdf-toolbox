import type { MergeSettings } from "../../lib/types";
import { InfoTip } from "../../components/InfoTip";
import type { SettingsPanelProps } from "../../components/QueueTool";
import { Field, OutputSection, RunSection, Section, SettingsShell } from "../../components/Settings";

export function SettingsPanel({ settings: s, locked, onChange, onClose }: SettingsPanelProps<MergeSettings>) {
  const set = <K extends keyof MergeSettings>(k: K, v: MergeSettings[K]) => onChange({ ...s, [k]: v });
  return (
    <SettingsShell
      locked={locked}
      onClose={onClose}
      advanced={
        <>
          <Section title="Document">
            <Field label="Title" info="The merged PDF's document title, shown by PDF readers.">
              <select value={s.title} onChange={(e) => set("title", e.target.value as MergeSettings["title"])}>
                <option value="first_file">From the first file</option>
                <option value="output_name">The merged file's name</option>
              </select>
            </Field>
          </Section>
          <RunSection settings={s} onChange={onChange} />
        </>
      }
    >
      <Section title="Merge">
        <div className="radio-list">
          <label>
            <input type="radio" name="grouping" checked={s.grouping === "single"} onChange={() => set("grouping", "single")} />
            Everything into one PDF
          </label>
          <label>
            <input type="radio" name="grouping" checked={s.grouping === "per_folder"} onChange={() => set("grouping", "per_folder")} />
            One PDF per added folder
            <InfoTip>Add several folders at once to merge each into its own PDF, named after the folder.</InfoTip>
          </label>
          {s.grouping === "per_folder" && (
            <label className="check indent">
              <input type="checkbox" checked={s.leafFolders} onChange={(e) => set("leafFolders", e.target.checked)} />
              Each subfolder separately
            </label>
          )}
        </div>
        <Field label="Order" info="How files are ordered when added (file2 before file10). You can reorder them afterwards.">
          <select value={s.order} onChange={(e) => set("order", e.target.value as MergeSettings["order"])}>
            <option value="name">By name</option>
            <option value="modified">By date modified</option>
          </select>
        </Field>
      </Section>

      <Section title="Contents">
        <label className="check">
          <input type="checkbox" checked={s.bookmarks} onChange={(e) => set("bookmarks", e.target.checked)} />
          Bookmark for each file
        </label>
        <label className="check">
          <input type="checkbox" checked={s.keepOutlines} onChange={(e) => set("keepOutlines", e.target.checked)} />
          Keep the files' own bookmarks
        </label>
        <label className="check">
          <input type="checkbox" checked={s.blankAfterOdd} onChange={(e) => set("blankAfterOdd", e.target.checked)} />
          Blank page after odd-length files
          <InfoTip>For double-sided printing: each file then starts on a new sheet.</InfoTip>
        </label>
      </Section>

      <OutputSection settings={s} onChange={onChange} modes={["suffix", "folder"]} />
    </SettingsShell>
  );
}
