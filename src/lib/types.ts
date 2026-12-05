export type JobStatus =
  | "queued"
  | "running"
  | "paused"
  | "done"
  | "skipped"
  | "failed"
  | "cancelled";

export type ErrorKind =
  | "encrypted"
  | "invalid_input"
  | "missing_input"
  | "already_has_text"
  | "no_text"
  | "no_savings"
  | "no_bookmarks"
  | "digitally_signed"
  | "output_exists"
  | "output_error"
  | "missing_dependency"
  | "timeout"
  | "crashed"
  | "other";

export interface Job {
  id: number;
  /** For a Merge group, the first source; all sources are in `inputs`. */
  /** Merge group: its name, the folder it came from, a chosen output path. */
  name?: string | null;
  groupDir?: string | null;
  target?: string | null;
  input: string;
  /** Merge only: every source in order. Empty for one-file jobs. */
  inputs: string[];
  baseDir: string;
  sizeBytes: number;
  status: JobStatus;
  stage: string | null;
  stageCurrent: number;
  stageTotal: number | null;
  pages: number | null;
  progress: number;
  output: string | null;
  /** Split only: every file written. */
  outputs: string[];
  outputSize: number | null;
  /** Tool-specific result stats, e.g. { partCount }, { savedBytes }, { pagesWithoutText }. */
  extra: Record<string, unknown> | null;
  message: string | null;
  errorKind: ErrorKind | null;
  attempts: number;
  warnings: number;
  startedAt: number | null;
  finishedAt: number | null;
  activeMs: number;
}

export type ToolId = "ocr" | "extract" | "compress" | "split" | "merge";

export type QueueState = "idle" | "running" | "paused";
export type OcrMode = "default" | "skip" | "redo" | "force";
export type OutputMode = "suffix" | "folder" | "replace";
export type ConflictPolicy = "rename" | "overwrite" | "skip";

/** Output options every tool has (each tool keeps its own copy). */
export interface OutputSettings {
  outputMode: OutputMode;
  suffix: string;
  outputDir: string | null;
  conflict: ConflictPolicy;
}

/** Queue options every tool has. */
export interface RunSettings {
  parallelFiles: number;
  maxRetries: number;
  stallTimeoutMin: number;
}

/** Bulk OCR's settings (flat: OCR options + output + run). */
export interface Settings extends OutputSettings, RunSettings {
  languages: string[];
  mode: OcrMode;
  outputType: "auto" | "pdfa" | "pdf";
  optimize: number;
  deskew: boolean;
  rotatePages: boolean;
  sidecar: boolean;
  invalidateSignatures: boolean;
  jobsPerFile: number;
}

export interface ExtractSettings extends OutputSettings, RunSettings {
  layout: "plain" | "layout";
  pageSeparator: "formfeed" | "marker" | "blank" | "none";
  lineEndings: "lf" | "crlf";
  dehyphenate: boolean;
}

export interface CompressSettings extends OutputSettings, RunSettings {
  preset: "lossless" | "balanced" | "strong" | "custom";
  targetDpi: number;
  jpegQuality: number;
  pngquant: boolean;
  pngquantQuality: [number, number];
  removeMetadata: boolean;
  removeThumbnails: boolean;
  invalidateSignatures: boolean;
}

export interface SplitSettings extends OutputSettings, RunSettings {
  mode: "every" | "ranges" | "pages" | "bookmarks";
  every: number;
  ranges: string;
  template: string;
  folderPerFile: boolean;
}

export interface MergeSettings extends OutputSettings, RunSettings {
  grouping: "single" | "per_folder";
  leafFolders: boolean;
  order: "name" | "modified";
  bookmarks: boolean;
  keepOutlines: boolean;
  blankAfterOdd: boolean;
  title: "first_file" | "output_name";
}

export interface Meta<S = Settings> {
  state: QueueState;
  fatal: string | null;
  settings: S;
}

export interface Snapshot<S = Settings> extends Meta<S> {
  jobs: Job[];
}

export interface RuntimeInfo {
  ok: boolean;
  root: string | null;
  error: string | null;
  ocrmypdf: string | null;
  tesseract: string | null;
  languages: string[];
  supportsSuspend: boolean;
}

export interface AddResult {
  added: number;
  duplicates: number;
  ignored: number;
}

export interface UpdateInfo {
  version: string;
  currentVersion: string;
  notes: string | null;
}
