import { QueueTool, type ToolProps } from "../../components/QueueTool";
import { PAGES_COLUMN, INPUT_SIZE_COLUMN, type Column } from "../../components/JobTable";
import type { SplitSettings } from "../../lib/types";
import { SettingsPanel } from "./SettingsPanel";
import { Icon } from "../../components/Icon";

const PARTS: Column = {
  id: "parts",
  header: "Parts",
  width: "60px",
  num: true,
  render: (j) => (typeof j.extra?.partCount === "number" ? (j.extra.partCount as number) : "—"),
};

export function SplitTool(props: ToolProps) {
  const { sendTo } = props;
  return (
    <QueueTool<SplitSettings>
      {...props}
      rowActions={(j) =>
        sendTo &&
        j.status === "done" &&
        j.outputs.length > 1 && (
          <button className="icon-btn" title="Send the parts to Merge" onClick={() => sendTo("merge", j.outputs)}>
            <Icon name="merge" />
          </button>
        )
      }
      tool="split"
      title="Split"
      subtitle="Cut PDFs into smaller files"
      icon="split"
      SettingsPanel={SettingsPanel}
      columns={[PAGES_COLUMN, PARTS, INPUT_SIZE_COLUMN]}
      accept={{ name: "PDF", extensions: ["pdf", "PDF"] }}
      emptyState={{
        title: "Drop PDFs or folders here",
        text: "Split every few pages, by page ranges, page by page, or at each bookmark. Originals are never changed.",
      }}
    />
  );
}
