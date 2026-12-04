import type { ExtractSettings } from "../../lib/types";
import { InfoTip } from "../../components/InfoTip";
import type { SettingsPanelProps } from "../../components/QueueTool";
import { Field, OutputSection, RunSection, Section, SettingsShell } from "../../components/Settings";

export function SettingsPanel({ settings: s, locked, onChange, onClose }: SettingsPanelProps<ExtractSettings>) {
  const set = <K extends keyof ExtractSettings>(k: K, v: ExtractSettings[K]) => onChange({ ...s, [k]: v });
  return (
    <SettingsShell
      locked={locked}
      onClose={onClose}
      advanced={
        <>
          <Section title="Text file">
            <Field label="Line endings" info="Windows Notepad before 2018 needs Windows (CRLF) line endings; everything else reads both.">
              <select value={s.lineEndings} onChange={(e) => set("lineEndings", e.target.value as ExtractSettings["lineEndings"])}>
                <option value="lf">Mac / Linux (LF)</option>
                <option value="crlf">Windows (CRLF)</option>
              </select>
            </Field>
          </Section>
          <RunSection settings={s} onChange={onChange} />
        </>
      }
    >
      <Section
        title="Reading order"
        info={
          <dl>
            <dt>Fast</dt>
            <dd>The text in the order it is stored in the PDF. Right for most documents.</dd>
            <dt>Keep layout</dt>
            <dd>Analyses the page layout so columns and tables come out in reading order. Much slower.</dd>
          </dl>
        }
      >
        <select value={s.layout} onChange={(e) => set("layout", e.target.value as ExtractSettings["layout"])}>
          <option value="plain">Fast</option>
          <option value="layout">Keep layout (columns, tables)</option>
        </select>
      </Section>

      <Section title="Between pages">
        <select value={s.pageSeparator} onChange={(e) => set("pageSeparator", e.target.value as ExtractSettings["pageSeparator"])}>
          <option value="formfeed">Page break character</option>
          <option value="marker">“--- Page N ---” line</option>
          <option value="blank">Blank line</option>
          <option value="none">Nothing</option>
        </select>
        <label className="check">
          <input type="checkbox" checked={s.dehyphenate} onChange={(e) => set("dehyphenate", e.target.checked)} />
          Join words split across lines
          <InfoTip>Turns “exam-” at the end of a line followed by “ple” into “example”.</InfoTip>
        </label>
      </Section>

      <OutputSection
        settings={s}
        onChange={onChange}
        modes={["suffix", "folder"]}
        suffixPlaceholder="(none)"
      />
    </SettingsShell>
  );
}
