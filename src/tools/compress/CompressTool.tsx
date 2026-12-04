import { QueueTool, type ToolProps } from "../../components/QueueTool";
import type { Column } from "../../components/JobTable";
import type { CompressSettings, Job } from "../../lib/types";
import { bytes } from "../../lib/format";
import { SettingsPanel } from "./SettingsPanel";

/** `Before → After (-43%)` once done; the input size before that. */
const SIZES: Column = {
  id: "sizes",
  header: "Size",
  width: "150px",
  num: true,
  render: (j) => {
    if (j.status !== "done" || j.outputSize == null || j.sizeBytes <= 0) return bytes(j.sizeBytes);
    const pct = Math.round(((j.outputSize - j.sizeBytes) / j.sizeBytes) * 100);
    return (
      <>
        {bytes(j.sizeBytes)} → {bytes(j.outputSize)}
        <div className={`delta ${pct <= 0 ? "smaller" : "larger"}`}>{pct}%</div>
      </>
    );
  },
};

function saved(jobs: Job[]) {
  let total = 0;
  let files = 0;
  for (const j of jobs) {
    if (j.status === "done" && j.outputSize != null) {
      total += Math.max(0, j.sizeBytes - j.outputSize);
      files++;
    }
  }
  if (!files) return null;
  return (
    <span className="muted">
      Saved <strong>{bytes(total)}</strong> across {files.toLocaleString()} file{files === 1 ? "" : "s"}
    </span>
  );
}

export function CompressTool(props: ToolProps) {
  return (
    <QueueTool<CompressSettings>
      {...props}
      tool="compress"
      title="Compress"
      subtitle="Make PDFs smaller"
      icon="compress"
      SettingsPanel={SettingsPanel}
      columns={[SIZES]}
      summary={saved}
      accept={{ name: "PDF", extensions: ["pdf", "PDF"] }}
      emptyState={{
        title: "Drop PDFs or folders here",
        text: "Scans and image-heavy PDFs shrink the most. A file is never replaced by a bigger one.",
      }}
    />
  );
}
