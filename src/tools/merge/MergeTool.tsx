import { QueueTool, type ListContext, type ToolProps } from "../../components/QueueTool";
import { INPUT_SIZE_COLUMN, type Column } from "../../components/JobTable";
import type { Job, MergeSettings } from "../../lib/types";
import { GroupEditor } from "./GroupEditor";
import { SettingsPanel } from "./SettingsPanel";

const FILES: Column = { id: "files", header: "Files", width: "56px", num: true, render: (j) => j.inputs.length };
const PAGES: Column = {
  id: "pages",
  header: "Pages",
  width: "60px",
  num: true,
  render: (j) => (typeof j.extra?.pageCount === "number" ? (j.extra.pageCount as number) : "—"),
};

/** 7.13: what to tell the user before Start. */
function startCheck(jobs: Job[]) {
  const queued = jobs.filter((j) => j.status === "queued");
  if (queued.some((j) => j.inputs.length === 0)) return { block: "A merge has no files. Add some or remove it." };
  const single = queued.filter((j) => j.inputs.length === 1);
  if (single.length)
    return {
      warn:
        single.length === 1 && queued.length === 1
          ? "Only one file — nothing to merge. Add more files."
          : `${single.length} merge${single.length === 1 ? " has" : "s have"} only one file and will just be copied.`,
    };
  return null;
}

/** Single merge (one list, no folder): show its files instead of the table. */
const replaceList = ({ jobs, toast }: ListContext) =>
  jobs.length === 1 && !jobs[0].groupDir ? <GroupEditor job={jobs[0]} full onError={(e) => toast(e, "error")} /> : null;

/** Bulk merge: the selected group's files beside the group table. */
const aside = ({ jobs, selected, toast }: ListContext) => {
  if (jobs.length === 0 || (jobs.length === 1 && !jobs[0].groupDir)) return null;
  return (
    <section className="island merge-aside">
      {selected.length === 1 ? (
        <GroupEditor job={selected[0]} onError={(e) => toast(e, "error")} />
      ) : (
        <div className="aside-hint muted">Select a merge to see and reorder its files.</div>
      )}
    </section>
  );
};

export function MergeTool(props: ToolProps) {
  return (
    <QueueTool<MergeSettings>
      {...props}
      tool="merge"
      title="Merge"
      subtitle="Combine PDFs into one"
      icon="merge"
      SettingsPanel={SettingsPanel}
      columns={[FILES, PAGES, INPUT_SIZE_COLUMN]}
      startCheck={startCheck}
      replaceList={replaceList}
      aside={aside}
      accept={{ name: "PDF", extensions: ["pdf", "PDF"] }}
      emptyState={{
        title: "Drop PDFs or folders here",
        text: "Files are merged in name order; drag to reorder. To make one merged PDF per folder, choose it in Settings.",
      }}
    />
  );
}
