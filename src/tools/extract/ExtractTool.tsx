import { QueueTool, type ToolProps } from "../../components/QueueTool";
import { INPUT_SIZE_COLUMN, type Column } from "../../components/JobTable";
import type { ExtractSettings, Job } from "../../lib/types";
import { SettingsPanel } from "./SettingsPanel";

const num = (j: Job, k: string) => (typeof j.extra?.[k] === "number" ? (j.extra[k] as number) : null);

/** Pages with text / all pages, flagged when some have none. */
const TEXT_PAGES: Column = {
  id: "textPages",
  header: "Text pages",
  width: "84px",
  num: true,
  render: (j) => {
    const total = num(j, "pageCount");
    const without = num(j, "pagesWithoutText");
    if (total == null || without == null) return j.pages ?? "—";
    const label = `${total - without}/${total}`;
    return without > 0 ? (
      <span className="warn" title={`${without} page${without === 1 ? "" : "s"} without text — OCR them first`}>
        {label} ⚠
      </span>
    ) : (
      label
    );
  },
};

export function ExtractTool(props: ToolProps) {
  return (
    <QueueTool<ExtractSettings>
      {...props}
      tool="extract"
      title="Extract text"
      subtitle="Save the text of PDFs as .txt files"
      icon="text"
      SettingsPanel={SettingsPanel}
      columns={[TEXT_PAGES, INPUT_SIZE_COLUMN]}
      accept={{ name: "PDF", extensions: ["pdf", "PDF"] }}
      emptyState={{
        title: "Drop PDFs or folders here",
        text: "Each PDF's text is saved as a .txt file. Scanned PDFs need Bulk OCR first.",
      }}
    />
  );
}
