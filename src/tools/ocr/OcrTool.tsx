import { QueueTool, type ToolProps } from "../../components/QueueTool";
import { Icon } from "../../components/Icon";
import type { Settings } from "../../lib/types";
import { SettingsPanel } from "./SettingsPanel";

export function OcrTool(props: ToolProps) {
  const { sendTo } = props;
  return (
    <QueueTool<Settings>
      {...props}
      rowActions={(j) =>
        sendTo &&
        j.status === "done" &&
        j.output?.toLowerCase().endsWith(".pdf") && (
          <button className="icon-btn" title="Send to Compress" onClick={() => sendTo("compress", [j.output!])}>
            <Icon name="compress" />
          </button>
        )
      }
      tool="ocr"
      title="Bulk OCR"
      subtitle="Make scanned PDFs searchable"
      icon="ocr"
      SettingsPanel={SettingsPanel}
      accept={{ name: "PDF", extensions: ["pdf", "PDF"] }}
      emptyState={{
        title: "Drop PDFs or folders here",
        text: "Folders are scanned recursively. Hundreds of files are fine — the queue survives pauses, errors and restarts.",
      }}
    />
  );
}
