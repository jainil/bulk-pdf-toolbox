import { QueueTool } from "../../components/QueueTool";
import type { Settings } from "../../lib/types";
import { SettingsPanel } from "./SettingsPanel";

export function OcrTool() {
  return (
    <QueueTool<Settings>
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
