/**
 * Dev-only fake backend so the UI can be previewed in a plain browser
 * (`pnpm dev`, open http://localhost:1420). Never bundled into the app:
 * main.tsx only imports it when there is no real Tauri runtime.
 *
 * Every tool gets its own fake queue, routed by the `tool` argument, with
 * events on `engine://{tool}/…` like the real engines.
 */
import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { emit } from "@tauri-apps/api/event";
import type { Job, JobStatus, QueueState, ToolId } from "../lib/types";

const run = { parallelFiles: 3, maxRetries: 1, stallTimeoutMin: 15 };
const out = (suffix: string) => ({ outputMode: "suffix", suffix, outputDir: null, conflict: "rename" });

/** Default settings per tool (mirrors each Rust tool's defaults). */
const DEFAULTS: Record<ToolId, Record<string, unknown>> = {
  ocr: {
    languages: ["eng"], mode: "skip", outputType: "auto", optimize: 1, deskew: false, rotatePages: false,
    sidecar: false, invalidateSignatures: false, jobsPerFile: 3, ...out("_ocr"), ...run,
  },
  extract: { layout: "plain", pageSeparator: "formfeed", lineEndings: "lf", dehyphenate: false, ...out(""), ...run },
  compress: {
    preset: "balanced", targetDpi: 150, jpegQuality: 75, pngquant: true, pngquantQuality: [65, 80],
    removeMetadata: false, removeThumbnails: true, invalidateSignatures: false, ...out("_compressed"), ...run,
  },
  split: { mode: "every", every: 1, ranges: "", template: "{name}_{n}", folderPerFile: false, ...out(""), ...run },
  merge: {
    grouping: "single", leafFolders: false, order: "name", bookmarks: true, keepOutlines: true, blankAfterOdd: false,
    title: "first_file", ...out(""), ...run,
  },
};

interface Queue {
  settings: Record<string, unknown>;
  state: QueueState;
  jobs: Map<number, Job>;
}

let nextId = 1;
const queues = new Map<ToolId, Queue>();
const queue = (tool: ToolId): Queue => {
  let q = queues.get(tool);
  if (!q) {
    q = { settings: { ...DEFAULTS[tool] }, state: "idle", jobs: new Map() };
    queues.set(tool, q);
  }
  return q;
};

export function mk(name: string, status: JobStatus, extra: Partial<Job> = {}): Job {
  const id = nextId++;
  return {
    id, input: `/Users/demo/Scans/2024/${name}`, inputs: [], baseDir: "/Users/demo/Scans", sizeBytes: 400_000 + ((id * 7919) % 9_000_000),
    status, stage: null, stageCurrent: 0, stageTotal: null, pages: status === "queued" ? null : 1 + (id % 14),
    progress: status === "done" ? 1 : 0, output: null, outputs: [], outputSize: null, extra: null, message: null, errorKind: null,
    attempts: status === "queued" ? 0 : 1, warnings: 0, startedAt: null, finishedAt: null, activeMs: 0, ...extra,
  };
}

/** What a finished job looks like, per tool. */
function finish(tool: ToolId, j: Job) {
  j.status = "done";
  j.progress = 1;
  j.stage = null;
  j.pages ??= 3 + (j.id % 9);
  switch (tool) {
    case "compress":
      j.output = j.input.replace(/\.pdf$/, "_compressed.pdf");
      j.outputSize = Math.round(j.sizeBytes * (0.3 + (j.id % 5) * 0.12));
      break;
    case "split": {
      const dir = j.input.replace(/\.pdf$/, "");
      j.outputs = Array.from({ length: j.pages }, (_, i) => `${dir}/${dir.split("/").pop()}_${String(i + 1).padStart(2, "0")}.pdf`);
      j.output = dir;
      j.extra = { pageCount: j.pages, partCount: j.pages };
      j.message = `${j.pages} parts`;
      break;
    }
    case "merge":
      j.output = (j.groupDir ?? j.input.replace(/\/[^/]*$/, "/Merged")) + ".pdf";
      j.outputSize = j.sizeBytes;
      j.extra = { fileCount: j.inputs.length, pageCount: j.inputs.length * 4 };
      j.message = `${j.inputs.length} files, ${j.inputs.length * 4} pages`;
      break;
    case "extract":
      j.output = j.input.replace(/\.pdf$/, ".txt");
      j.outputSize = Math.round(j.sizeBytes * 0.02);
      j.extra = { pageCount: j.pages, pagesWithoutText: j.id % 4 === 0 ? 2 : 0 };
      break;
    default:
      j.output = j.input.replace(/\.pdf$/, "_ocr.pdf");
      j.outputSize = Math.round(j.sizeBytes * 0.9);
  }
}

function seed() {
  const ocr = queue("ocr");
  const add = (q: Queue, j: Job) => q.jobs.set(j.id, j);
  for (let i = 0; i < 9; i++) {
    const j = mk(`invoice_${String(i).padStart(3, "0")}.pdf`, "done");
    finish("ocr", j);
    j.outputSize = Math.round(j.sizeBytes * 0.82);
    j.activeMs = 4000 + i * 900;
    j.warnings = i === 4 ? 2 : 0;
    add(ocr, j);
  }
  add(ocr, mk("contract_signed.pdf", "failed", { errorKind: "encrypted", message: "Encrypted or password-protected PDF" }));
  add(ocr, mk("statement_march.pdf", "skipped", { errorKind: "already_has_text", message: "Already has text (choose Skip/Redo/Force mode to process it)" }));
  add(ocr, mk("nda_signed.pdf", "skipped", { errorKind: "digitally_signed", message: "Digitally signed — turn on “Process signed PDFs” to OCR it (breaks the signature)" }));
  add(ocr, mk("scan_broken.pdf", "failed", { attempts: 2, errorKind: "invalid_input", message: "Invalid or unsupported PDF: unable to find trailer dictionary" }));
  for (let i = 0; i < 3; i++) add(ocr, mk(`board_minutes_${i + 1}.pdf`, "running", { stage: "OCR", stageTotal: 12, pages: 12 }));
  const mg = queue("merge");
  const files = ["cover.pdf", "chapter 1.pdf", "chapter 2.pdf", "chapter 10.pdf", "appendix.pdf"].map(
    (n) => `/Users/demo/Book/${n}`,
  );
  add(mg, mk("cover.pdf", "queued", { input: files[0], inputs: files, name: "Merged", sizeBytes: 8_400_000 }));
  const sp = queue("split");
  for (let i = 0; i < 4; i++) {
    const j = mk(`contract_${i}.pdf`, "queued");
    if (i < 2) finish("split", j);
    add(sp, j);
  }
  add(sp, mk("no_outline.pdf", "skipped", { errorKind: "no_bookmarks", message: "No bookmarks — choose another way to split" }));
  const cx = queue("compress");
  for (let i = 0; i < 5; i++) {
    const j = mk(`scan_${i}.pdf`, "queued");
    j.sizeBytes *= 12;
    if (i < 3) finish("compress", j);
    add(cx, j);
  }
  add(cx, mk("tiny.pdf", "skipped", { errorKind: "no_savings", message: "Already optimized — compressing wouldn't make it smaller" }));
  const ex = queue("extract");
  for (let i = 0; i < 6; i++) {
    const j = mk(`report_${i}.pdf`, "queued");
    if (i < 4) finish("extract", j);
    add(ex, j);
  }
  add(ex, mk("scan_only.pdf", "skipped", { errorKind: "no_text", message: "No text layer — run Bulk OCR first", extra: { pageCount: 5, pagesWithoutText: 5 } }));
  for (let i = 0; i < 160; i++) add(ocr, mk(`archive/box_${Math.floor(i / 20)}/page_scan_${String(i).padStart(4, "0")}.pdf`, "queued"));
}

const meta = (q: Queue) => ({ state: q.state, fatal: null, settings: q.settings });
const pushJobs = (tool: ToolId, list: Job[], removed: number[] = []) => emit(`engine://${tool}/jobs`, { upserts: list, removed });
const pushMeta = (tool: ToolId) => emit(`engine://${tool}/meta`, meta(queue(tool)));

const STAGE: Record<ToolId, string> = { ocr: "OCR", extract: "Extract", compress: "Images", split: "Writing parts", merge: "Merging" };

function tick() {
  for (const [tool, q] of queues) {
    if (q.state !== "running") continue;
    const changed: Job[] = [];
    const running = [...q.jobs.values()].filter((j) => j.status === "running");
    for (const j of running) {
      j.activeMs += 500;
      j.stageCurrent = Math.min(j.stageTotal ?? 1, j.stageCurrent + 0.35);
      j.progress = Math.min(1, 0.08 + 0.77 * (j.stageCurrent / (j.stageTotal ?? 1)));
      if (j.progress >= 0.85) finish(tool, j);
      changed.push(j);
    }
    const active = [...q.jobs.values()].filter((j) => j.status === "running").length;
    const parallel = Number(q.settings.parallelFiles) || 1;
    const next = [...q.jobs.values()].filter((j) => j.status === "queued").slice(0, parallel - active);
    for (const j of next) {
      Object.assign(j, { status: "running", stage: STAGE[tool], stageTotal: 3 + (j.id % 9), pages: 3 + (j.id % 9), stageCurrent: 0, attempts: 1 });
      changed.push(j);
    }
    if (!active && !next.length) {
      q.state = "idle";
      pushMeta(tool);
    }
    pushJobs(tool, changed);
  }
}

export function installMockBackend() {
  mockWindows("main");
  seed();
  setInterval(tick, 500);
  mockIPC(
    (cmd, args) => {
      const a = (args ?? {}) as Record<string, unknown>;
      const tool = (a.tool as ToolId) ?? "ocr";
      const q = queue(tool);
      const ids = (a.ids as number[]) ?? [];
      const all = () => [...q.jobs.values()];
      switch (cmd) {
        case "get_snapshot":
          return { ...meta(q), jobs: all() };
        case "merge_reorder": {
          const j = q.jobs.get(a.groupId as number);
          if (j) {
            j.inputs = a.inputs as string[];
            j.input = j.inputs[0] ?? j.input;
            if (!j.inputs.length) q.jobs.delete(j.id);
            pushJobs(tool, [j]);
          }
          return null;
        }
        case "merge_set_output": {
          const j = q.jobs.get(a.groupId as number);
          if (j) {
            j.target = (a.path as string | null) ?? null;
            pushJobs(tool, [j]);
          }
          return null;
        }
        case "merge_move":
          return null;
        case "page_counts":
          return (a.paths as string[]).map((p) => 1 + (p.length % 12));
        case "validate_ranges": {
          const r = String(a.ranges ?? "").split(/[,;]/).map((x) => x.trim()).filter(Boolean);
          if (!r.length) throw "Enter at least one page range, e.g. 1-3, 4-";
          const bad = r.find((x) => !/^(odd|even|last|\d*\s*-?\s*(\d+|last)?)$/i.test(x) || /^0/.test(x));
          if (bad) throw `“${bad}” isn't a page range`;
          return r.length;
        }
        case "runtime_info":
          return { ok: true, root: "/Applications/Bulk PDF Toolbox.app/Contents/Resources/runtime", error: null, ocrmypdf: "17.14.2", tesseract: "5.5.4", languages: ["deu", "eng", "fra", "hin", "spa"], supportsSuspend: true };
        case "start":
          q.state = "running";
          all().filter((j) => j.status === "paused").forEach((j) => (j.status = "running"));
          pushMeta(tool);
          return;
        case "pause": {
          q.state = "paused";
          const r = all().filter((j) => j.status === "running");
          r.forEach((j) => (j.status = "paused"));
          pushJobs(tool, r);
          pushMeta(tool);
          return;
        }
        case "stop": {
          q.state = "idle";
          const r = all().filter((j) => j.status === "running" || j.status === "paused");
          r.forEach((j) => Object.assign(j, { status: "queued", progress: 0, stage: null, activeMs: 0 }));
          pushJobs(tool, r);
          pushMeta(tool);
          return;
        }
        case "set_settings":
          Object.assign(q.settings, a.settings);
          return;
        case "retry_jobs":
        case "retry_failed": {
          const r = all().filter((j) => (cmd === "retry_failed" ? j.status === "failed" : ids.includes(j.id)));
          r.forEach((j) => Object.assign(j, { status: "queued", message: null, errorKind: null, attempts: 0, progress: 0 }));
          pushJobs(tool, r);
          return;
        }
        case "cancel_jobs": {
          const r = ids.map((id) => q.jobs.get(id)!).filter(Boolean);
          r.forEach((j) => Object.assign(j, { status: "cancelled", message: "Cancelled", stage: null }));
          pushJobs(tool, r);
          return;
        }
        case "remove_jobs":
        case "clear_jobs": {
          const st = (a.statuses as JobStatus[]) ?? [];
          const gone = all().filter((j) => (cmd === "clear_jobs" ? st.includes(j.status) : ids.includes(j.id))).map((j) => j.id);
          gone.forEach((id) => q.jobs.delete(id));
          pushJobs(tool, [], gone);
          return;
        }
        case "add_paths": {
          const paths = (a.paths as string[]) ?? [];
          if (tool === "merge") {
            const open = all().find((j) => j.status === "queued" && !j.groupDir);
            if (open) {
              open.inputs = [...open.inputs, ...paths];
              pushJobs(tool, [open]);
              return { added: paths.length, duplicates: 0, ignored: 0 };
            }
            const g = mk(paths[0].replace(/^.*[\\/]/, ""), "queued", { inputs: paths, name: "Merged" });
            q.jobs.set(g.id, g);
            pushJobs(tool, [g]);
            return { added: paths.length, duplicates: 0, ignored: 0 };
          }
          const added = paths.map((p) => mk(p.replace(/^.*[\\/]/, ""), "queued"));
          added.forEach((j) => q.jobs.set(j.id, j));
          pushJobs(tool, added);
          return { added: added.length, duplicates: 0, ignored: 0 };
        }
        case "job_log":
          return ["── attempt 1: /Users/demo/Scans/2024/scan_broken.pdf", "[INFO] Scanning contents", "[WARNING] page 3: image DPI is very low", "[ERROR] unable to find trailer dictionary", "[FAILED] Invalid or unsupported PDF"];
        default:
          return null;
      }
    },
    { shouldMockEvents: true },
  );
}
