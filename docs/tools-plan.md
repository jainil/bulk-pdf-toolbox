# Plan: Merge, Split, Compress and Extract text

Status: Phases 0–8 and 9.1 done on `all-tools` (2026-12-05). Waiting on user
action: 9.2 (secrets), 9.3 (manual pass), the tag and push in 9.4, and the
Windows CI run (1.20). Left for later: the v2 items 6.5, 6.6 and 7.8.

## Summary

The four remaining tools need **no new native dependencies**. The bundled runtime
already ships everything they need:

| Library (in `runtime/python`) | License | Used for |
|---|---|---|
| pikepdf 10.18 (qpdf) | MPL-2.0 | Merge, Split, Compress (structure rewrite) |
| pypdfium2 5.15 (pdfium) | BSD/Apache | Extract text, page analysis, blank-page detection |
| Pillow 13 | HPND | Compress (image recompress / downsample) |
| pngquant (binary) | GPL-3.0 | Compress (lossy PNG/Flate images) |
| img2pdf | LGPL-3.0 | Merge (images → PDF, optional v2) |
| pdfminer.six | MIT | Fallback text extraction (layout mode) |

So the work is almost all **generalizing what exists**: the Rust engine and the
React shell are OCR-specific today (`Engine` holds OCR `Settings`, the state file is
`ocr-queue.json`, events are `engine://*`, the worker calls `ocrmypdf.ocr()`). Once
they are generic, each tool is a Python op module, a Rust `Tool` impl and a settings
panel. Pause/resume, stall timeout, retries, crash-safe output, persistence and
keep-awake then come for free.

Order: **foundation → Extract text → Compress → Split → Merge**. Each tool is less
like OCR than the one before it. Extract is 1→1 and writes no PDF, Compress is 1→1,
Split is 1→N, and Merge is N→1 with a different UI. There is **one release at the
end** (Phase 9), not one per tool. Work lands behind the `ready` flag in
`App.tsx`, so unfinished tools stay hidden (removed in 8.2 once all five were
done).

---

## Phase 0: Prerequisites

- [x] **0.1** Close PR #1 (in-app updates) without merging. It will be redone
      after this work, on top of the multi-engine architecture (see 9.1), so this
      plan does not depend on it.
- [x] **0.2** Settle the open decisions at the end of this doc (D1–D6).

---

## Phase 1: Generic engine (Rust)

Goal: one `Engine` implementation, instantiated once per tool, with no behaviour
change for OCR. This is the largest and riskiest phase. It is done when OCR passes
its existing `tests/queue.rs` unchanged apart from the API rename.

### 1A. Split settings into common + tool-specific
- [x] **1.1** In `model.rs`, extract `OutputSettings { output_mode, suffix, output_dir, conflict }`
      and `RunSettings { parallel_files, max_retries, stall_timeout_min }`.
- [x] **1.2** Rename the OCR-only fields to `OcrSettings` (languages, mode,
      output_type, optimize, deskew, rotate_pages, sidecar, invalidate_signatures,
      jobs_per_file).
- [x] **1.3** Use `#[serde(flatten)]` so the persisted OCR JSON keeps **exactly**
      the same shape. Add a unit test that deserializes a v1 `ocr-queue.json`
      fixture (copy one from a real install) and round-trips it.
- [x] **1.4** Move `sanitized()` / `validate_for_start()` into a trait so each part
      validates itself. Per-tool rules: for example, Extract text forbids `Replace`.

### 1B. The `Tool` trait
- [x] **1.5** New `src-tauri/src/tool.rs`:
  ```rust
  pub trait Tool: Send + Sync + 'static {
      const ID: &'static str;                 // "ocr", "extract", …
      type Settings: Serialize + DeserializeOwned + Default + Clone + Send;
      fn accepts(path: &Path) -> bool;        // .pdf + magic; merge may take images
      fn plan(job: &Job, s: &Self::Settings, taken: &HashSet<PathBuf>) -> Result<OutputPlan, PlanError>;
      fn worker_spec(job: &Job, plan: &OutputPlan, s: &Self::Settings) -> Value;
      fn stage_span(desc: &str) -> (f64, f64); // progress weighting per stage
      fn map_exit(code: Option<i32>, plan: &OutputPlan, detail: &str) -> ExitOutcome;
      fn cpu_weight(s: &Self::Settings) -> u32 { 1 } // OCR: jobs_per_file
  }
  ```
- [x] **1.6** Move the OCR specifics out of `engine.rs` into `tools/ocr.rs`:
      `ocrmypdf_options`, the exit-code `match` in `on_exit` (codes 0/10/6/20/8/2/1/9…),
      `stage_span`, and the PDF/A-unconverted check.
- [x] **1.7** Make `Engine<T: Tool>` generic. Keep the shared parts in the engine:
      queue state machine, dispatch, kill reasons, stall tick, flush, persistence,
      retry and requeue.
- [x] **1.8** Add an object-safe `trait QueueControl` (start/pause/stop/cancel/
      retry/remove/prioritize/clear/snapshot/job_log/add_paths/set_settings_json/
      is_busy/shutdown). `Engine<T>` implements it, so `lib.rs` can hold
      `HashMap<&'static str, Arc<dyn QueueControl>>`.

### 1C. Multi-input / multi-output jobs
- [x] **1.9** `Job`: add `inputs: Vec<PathBuf>` (`#[serde(default)]`, used by Merge
      groups; `input` stays the primary/representative file) and
      `outputs: Vec<PathBuf>` (used by Split). Keep `output`, set to the first
      output or the parts folder, so the current UI keeps working.
- [x] **1.10** Add `extra: Option<Value>` to `Job` for small tool-specific result
      stats, such as `{ "partCount": 7 }`, `{ "savedBytes": … }` or
      `{ "pagesWithoutText": 3 }`. Columns render it. This avoids a growing pile
      of optional fields.
- [x] **1.11** Generalize `OutputPlan` to `Vec<Artifact { final_path, partial_path }>`
      plus an optional `partial_dir`. Commit rules:
  - 1 artifact: today's atomic rename.
  - N artifacts (Split): the worker writes into a hidden
    `.name.<id>.bpt-partial/` dir. Commit renames each file into place. If
    commit fails halfway, roll back the files already moved, then report
    `OutputError`.
  - The conflict policy applies to the **set**. *Skip* skips if any target
    exists. *Rename* bumps the suffix for the whole set, so the parts keep
    matching names. *Overwrite* replaces them.
  - Unit tests in `output.rs` for each case, plus crash leftovers:
    `is_partial_file` must match the partial dir as well.
- [x] **1.12** `in_flight` persistence records the partial dir, so a crash cleans
      it up on the next launch.

### 1D. Shared resources across engines
- [x] **1.13** **Global worker budget (D1).** Add a `Scheduler` shared by all
      engines with `capacity = available_parallelism()`. Each launch acquires
      `T::cpu_weight()` units and releases them on exit. Without this, running
      OCR + Compress together oversubscribes the CPU badly.
- [x] **1.14** Turn keep-awake into a single ref-counted `KeepAwake` shared by all
      engines. Today it lives in `Inner` per engine and would flap when one queue
      finishes while another runs.
- [x] **1.15** `is_busy` / `shutdown` for quit confirmation iterate over every
      engine. Expose them as one `Engines::shutdown_all()` so the redone updater
      (9.1) can call it before installing.

### 1E. Wiring
- [x] **1.16** Each Tauri command takes `tool: String` and looks up the engine,
      returning an error for an unknown tool. `runtime_info` stays global.
- [x] **1.17** Namespace the events as `engine://{tool}/jobs`, `/meta` and
      `/finished`.
- [x] **1.18** State files: `{tool}-queue.json`. OCR keeps `ocr-queue.json`, so
      existing queues survive the update.
- [x] **1.19** Rename `OcrRuntime` to `Runtime`. `rt.worker` becomes the generic
      worker entry point (Phase 2).
- [ ] **1.20** Update `tests/queue.rs` to the new API. **All existing tests must
      pass on macOS and Windows CI before continuing.**
      *Status: tests updated and green locally on macOS (plus a new shared-budget
      test). Windows CI not run yet: the branch hasn't been pushed.*

---

## Phase 2: Generic worker (Python)

- [x] **2.1** Split `bpt_ocr_worker.py` into:
  - `bpt_worker.py`: argv/JSON parsing, `emit()`, the parent watchdog, logging
    setup, and a top-level exception → exit-code mapping. It dispatches on
    `spec["tool"]`.
  - `bpt_ops/ocr.py`: today's `ocrmypdf.ocr()` call, unchanged.
  - `bpt_ops/{extract,compress,split,merge}.py`: one `run(spec, ev) -> int` each.
  - `bpt_ops/common.py`: `open_pdf()` (encrypted → code 8, broken → 2), the
    signature check (→ 20), and a `Progress` helper that emits `stage` / `progress`.
- [x] **2.2** **One exit-code table**, used by every op:
  0 ok · 2 invalid input · 3 runtime missing · 4 output error · 6 nothing to do
  (tool-defined: "already has text" / "no text" / "no savings") · 8 encrypted ·
  15 crashed · 20 signed. Mirror it in a Rust `enum WorkerCode` with a comment
  pointing at the Python constants, and add a test that parses both files to
  catch drift.
- [x] **2.3** Import lazily per op, so Extract doesn't pay ocrmypdf's import cost.
- [x] **2.4** Extend `verify-runtime-macos.sh` / `verify-runtime-windows.ps1` to
      run each op once on a fixture inside the sandbox, which proves that pikepdf
      and pypdfium2 load without Homebrew or the system PATH. Check that the
      pruning in `bundle-runtime-*.sh` doesn't delete anything they need.

---

## Phase 3: Generic UI shell (React)

- [x] **3.1** `lib/api.ts`: every call takes `tool`. `useEngine(tool)` listens on
      the namespaced events.
- [x] **3.2** Extract `components/QueueTool.tsx` from `OcrTool.tsx`: toolbar
      (Add files / folder / Start / Pause / Stop), filters, search, selection,
      drag-and-drop, toasts and log modal. Props: `tool`, `title`,
      `SettingsPanel`, `columns`, `emptyState`, `accept`.
- [x] **3.3** `JobTable` takes a column config. Common columns: name, status,
      progress, size. Tool columns read `job.extra`.
- [x] **3.4** Split `SettingsPanel.tsx` into reusable `<OutputSection>` and
      `<RunSection>`, plus a tool-specific section. `OutputSection` takes the
      allowed modes and the default suffix and extension.
- [x] **3.5** Lift quit confirmation (`app://confirm-quit`) and the runtime check
      to `App.tsx`. Both are global, not per tool.
- [x] **3.6** Keep every tool mounted and hide the inactive ones, or resync on
      mount. Drag-and-drop goes only to the visible tool.
- [x] **3.7** Sidebar: a small running/paused dot and a progress ring per tool, so
      background queues stay visible.
- [x] **3.8** `dev/mockBackend.ts`: mock per tool, so UI work runs in a browser.
- [x] **3.9** `OcrTool` becomes a thin wrapper around `QueueTool`. Do a visual
      check that it looks and behaves the same.

**Milestone A:** OCR runs on the new architecture, and CI is green on
both OSes.

---

## Phase 4: Extract text

1 PDF in → 1 `.txt` out. This is the simplest tool, and it proves the
architecture.

**Worker (`bpt_ops/extract.py`)**
- [x] **4.1** Open the PDF with pypdfium2. Per page:
      `page.get_textpage().get_text_range()`. Emit progress per page
      (stage "Extract", unit page).
- [x] **4.2** Option `layout`: `"plain"` (pdfium, default) or `"layout"`
      (pdfminer `LAParams`, which keeps columns and tables better but is slower).
- [x] **4.3** Option `pageSeparator`: form feed (`\f`, the default, the same as
      pdftotext) · `--- Page N ---` · blank line · none.
- [x] **4.4** Normalize to UTF-8 and `\n` line endings, with optional CRLF on
      Windows. Strip NULs and control characters, and repair hyphenation at line
      ends when an option is on.
- [x] **4.5** Count the pages with no text, threshold < 5 chars, and report it in
      `extra.pagesWithoutText`. If **all** pages lack text, write nothing and exit
      6 → Skipped `NoText`: "No text layer — run Bulk OCR first".
- [x] **4.6** An owner-password-only PDF opens fine with pdfium (empty user
      password). A user password → 8.

**Rust (`tools/extract.rs`)**
- [x] **4.7** Settings: `layout`, `pageSeparator`, `lineEndings`, `dehyphenate`,
      plus output (default suffix `""`, extension `.txt`, no Replace mode).
- [x] **4.8** Add `ErrorKind::NoText`, both in Rust and in `types.ts`.

**UI**
- [x] **4.9** Settings panel and a "Text pages" column (`12/12`, or `9/12 ⚠`).
- [x] **4.10** Action on NoText / partial rows: **"Send to Bulk OCR"**. It calls
      `add_paths("ocr", …)` and switches tabs. This is the first cross-tool action.

**Tests**
- [x] **4.11** e2e: text PDF, scanned (image-only) PDF → NoText, mixed → warning
      count, encrypted, corrupt, Unicode (Hindi/Gujarati fixture, checking that
      ligatures come out right), and pause/resume on a 300-page file.

---

## Phase 5: Compress

1 PDF in → 1 smaller PDF out. The biggest risk is *quality*, not plumbing.

**Spike first (½–1 day).**
- [x] **5.0** Compare on a corpus of 20 real PDFs (scans, digital, mixed, already
      optimized):
  (a) ocrmypdf as an optimizer only (`mode="skip"`, `tesseract_timeout=0`,
      `optimize=3`, `output_type="pdf"`), against
  (b) a custom pikepdf + Pillow + pngquant pass.
  Record size, time, and visual diffs (render both with pdfium, then compare
  SSIM). Expected outcome: (b). ocrmypdf doesn't downsample, it rasterizes
  text-less pages needlessly, and its `optimize` module isn't public API. Write
  the result in this doc.

  **Result (2026-12-05), `scripts/compress-bench.py --ocrmypdf`, Balanced.**
  The corpus had 20 PDFs: 18 real legal documents from 0.1 to 9 MB (digital,
  scanned and mixed), plus the photo and scan fixtures. Only the shipped tools
  were on PATH, so there was no `jbig2`.

  | | Total size | Time | SSIM (min / mean) |
  |---|---|---|---|
  | (a) ocrmypdf optimize=3 | 43.3 → 34.4 MB (−21%) | 28 s | 0.982 / 0.998 |
  | (b) custom | 43.3 → 28.2 MB (−35%) | 16 s | 0.987 / 0.999 |

  (b) won most where downsampling matters: 300-dpi scans dropped 49–61%, where
  (a) managed 0–17%. (a) did better on two files of JPEG scans (−30% vs −15%),
  because it re-encodes them harder. Two things came out of the spike and are
  now in (b):
  - **Flate-wrapping JPEG streams.** This is lossless and gives 10–30% on
    mostly white scans.
  - **Accepting the scanners' `[/FlateDecode /DCTDecode]` chain.**

  (a)'s other edge was JBIG2 for bilevel scans (−41% on a CCITT file), but only
  with a `jbig2` binary that we don't ship. Without one, both leave CCITT
  images alone. **Decision: (b).**

**Worker (`bpt_ops/compress.py`), assuming (b)**
- [x] **5.1** Structure pass, which is lossless: `save(compress_streams=True,
      object_stream_mode=generate, recompress_flate=True)`, remove unreferenced
      resources, and deduplicate identical image XObjects (hash the raw stream).
- [x] **5.2** Image pass. For each image XObject, work out its effective DPI from
      how it's placed on the page; the simple version is the largest use across
      pages.
  - Above the target DPI: downsample with Pillow (Lanczos) to the target.
  - DCT (JPEG): re-encode at quality *q* only if the result is smaller.
  - Flate RGB/gray photos: convert to JPEG when lossy is allowed.
  - Flate / palette / bilevel: pngquant (lossy presets only), or keep as is.
  - Skip images with masks or SMask, or in exotic colorspaces (ICC-based Lab,
    DeviceN, Indexed with a non-RGB base) unless they are handled explicitly.
    Correctness beats size.
  - JBIG2 and CCITT images: leave as they are. jbig2enc isn't shipped; see
    "Future".
- [x] **5.3** Presets:
  | Preset | Images | Target DPI | JPEG q | pngquant |
  |---|---|---|---|---|
  | Lossless | untouched | — | — | off |
  | Balanced (default) | recompress | 150 | 75 | 65–80 |
  | Strong | recompress | 100 | 60 | 40–60 |
  | Custom | … | user | user | user |
  Plus toggles for removing metadata/XMP and removing embedded thumbnails.
- [x] **5.4** **Never make it bigger.** If output ≥ input × 0.98, exit 6 →
      Skipped "Already optimized" and write nothing. In Replace mode the original
      stays untouched.
- [x] **5.5** Signed input: the same check and the same opt-in as OCR (rewriting
      invalidates signatures). PDF/A input: keep the XMP and OutputIntent, and
      warn that conformance isn't re-validated.
- [x] **5.6** Progress: stage "Images" (per image), then stage "Saving".

**Rust / UI**
- [x] **5.7** `tools/compress.rs`: settings, map `6` → Skipped
      `NoSavings`, and `extra.savedBytes`.
- [x] **5.8** Columns: `Before → After (-43%)`. Header total: "Saved 1.2 GB
      across 340 files".
- [x] **5.9** Default output: suffix `_compressed`.

**Tests**
- [x] **5.10** e2e: a scanned 300-dpi PDF comes out smaller, and its pages render
      with SSIM > 0.9 at Balanced. A digital text PDF must not grow, and its text
      must still extract the same. Also: an already-compressed file → Skipped,
      SMask transparency preserved, CMYK JPEG preserved, signed → Skipped,
      encrypted → Failed.
- [x] **5.11** Corpus regression script, `scripts/compress-bench.py`, not in CI.
      It prints size and SSIM per preset, to tune the defaults.

---

## Phase 6: Split

1 PDF in → N PDFs out. It uses the multi-artifact commit from 1.11.

**Modes**
- [x] **6.1** Every *N* pages.
- [x] **6.2** Page ranges: `1-3, 4-10, 11-`. Each range becomes one file, and
      `odd` / `even` / `last` are accepted. An *Extract pages* preset is a single
      range → 1 file.
- [x] **6.3** Each page into its own file.
- [x] **6.4** By top-level bookmarks. Each outline entry starts a part, and the
      title becomes the file name.
- [ ] **6.5** *(v2)* By blank separator pages. Render at low DPI with pdfium and
      call a page blank when the dark-pixel ratio is under a threshold. Useful
      for batch-scanned stacks.
- [ ] **6.6** *(v2)* By maximum file size.

**Range parser, in Rust, unit-tested**
- [x] **6.7** `split::parse_ranges(&str, page_count) -> Result<Vec<Range>, RangeError>`.
      Handle whitespace, `-` open ends, overlap (allowed, warn), out-of-bounds
      (clamp and warn; if every range is out of bounds → Failed with a clear
      message), and `0` / reversed ranges (error). The UI validates live by
      calling the same parser through a `validate_ranges` command. Page count
      isn't known at that point, so it checks syntax only.

**Naming**
- [x] **6.8** Template with tokens `{name}`, `{n}` (zero-padded to the part
      count), `{start}`, `{end}` and `{title}` (bookmark mode; sanitized for both
      OS rule sets: reserved names `CON`/`PRN`…, trailing dots, `<>:"/\|?*`,
      max 120 chars). Default: `{name}_{n}`.
- [x] **6.9** Option: "Put parts in a folder named after the file", which gives
      `invoice/invoice_01.pdf`. The plan step must know the part count before
      launch only for Every-N and Ranges. Bookmark mode learns it in the worker,
      so the worker reports the final names, and commit validates them against
      the conflict policy. Put this in `ExitOutcome` with the names from the
      `done` event.

**Worker (`bpt_ops/split.py`)**
- [x] **6.10** pikepdf: for each part, `Pdf.new()`, then
      `dst.pages.extend(src.pages[a:b])`. Copy the document info and XMP. Drop
      outlines, or (v2) copy the subtree that falls inside the range. Remove link
      annotations whose destinations fall outside the part. Keep page labels
      relative.
- [x] **6.11** Write each part into the partial dir and emit
      `{"t":"artifact","path":…}` per part, so the UI can show "part 3/7".
- [x] **6.12** Signed: splitting doesn't modify the source, but each part loses
      the signature. Warn and don't block (D5).

**UI**
- [x] **6.13** Mode picker, a range input with live validation, the naming
      template with a preview from the first selected file
      (`invoice_01.pdf … invoice_07.pdf`), and a "Parts" column.
- [x] **6.14** The row's "Reveal" opens the parts folder, or the first part when
      there's no folder.

**Tests**
- [x] **6.15** Rust: parser, naming and sanitization, multi-artifact commit,
      rollback and conflict policies.
- [x] **6.16** e2e: every-N with a remainder, ranges, per-page on 500 pages
      (time it), bookmarks with Unicode titles, a document without bookmarks in
      bookmark mode (→ Skipped "No bookmarks"), and a crash mid-split, which must
      leave no visible parts and clean up the partial dir on the next launch.

---

## Phase 7: Merge

N PDFs in → 1 PDF out. The UI model differs most here: order matters, and a job
is a **group**.

**Model (D2)**
- [x] **7.1** A merge job = an ordered group (`job.inputs`). Two ways to make
      groups:
  - **Single merge** (the common case): everything added goes into one group in
    an editable list. Output via a Save dialog.
  - **Bulk merge** (the "bulk" in the app's name): "One merged file per folder".
    Each added folder, or optionally each leaf subfolder, becomes a group named
    after the folder. Many groups run in parallel through the normal queue.
- [x] **7.2** Ordering: natural sort by name (`file2` < `file10`), which is the
      default, and needs a Rust `natord`-style compare with unit tests. Also by
      modified date, and manual drag-to-reorder in single-merge mode. Move
      up/down, and Reverse.

**Worker (`bpt_ops/merge.py`)**
- [x] **7.3** pikepdf: `dst = Pdf.new()`. For each source: open it (an encrypted
      or corrupt source fails the group *and names the file*), then
      `dst.pages.extend(src.pages)`. Progress counts per source file.
- [x] **7.4** Option: bookmark per source file, titled with the file name without
      its extension. Option: keep the sources' own outlines nested under it.
- [x] **7.5** Option: insert a blank page after odd-length documents, for duplex
      printing.
- [x] **7.6** AcroForm: merging forms with clashing field names corrupts them.
      Detect duplicate fully-qualified names, rename them with a `_N` suffix, and
      merge `/AcroForm /Fields`. If that proves fragile, offer "Flatten forms"
      and warn by default.
      *Done with pikepdf 10.18's `Pdf.add_pages_from(forms="preserve")`, which
      renames by fully qualified name (`name+1`) and also carries named
      destinations and layers. Split uses it too.*
- [x] **7.7** Metadata: take the first file's info, or set a Title of the output
      name.
- [ ] **7.8** *(v2)* Accept JPG/PNG/TIFF inputs via img2pdf, which is already
      bundled. That gives "images → PDF" for free. `Tool::accepts` widens
      accordingly.

**Rust**
- [x] **7.9** `add_paths` for Merge builds groups instead of one job per file.
      New commands `merge_reorder(groupId, ids)`, `merge_move(fromGroup, toGroup,
      ids)` and `merge_set_output(groupId, path)`.
- [x] **7.10** Output: single merge → an explicit path, or by default
      `Merged.pdf` next to the first file. Bulk → `<folder name>.pdf` next to the
      folder, or into the output folder. The conflict policy is unchanged.
- [x] **7.11** Persisted groups must survive a restart, including manual order.

**UI**
- [x] **7.12** `MergeTool.tsx` is **not** just `QueueTool`. On the left, the
      group list (one row per group, using QueueTool's table). On the right, the
      ordered file list of the selected group, with drag handles, page counts
      (fetched lazily through a `page_count` command), total pages and size.
      Single-merge mode hides the group list.
- [x] **7.13** Validation before Start: an empty group, a group with 1 file (warn,
      "nothing to merge"), or a missing source.

**Tests**
- [x] **7.14** Rust: natural sort, grouping by folder and leaf folder, reorder
      persistence.
- [x] **7.15** e2e: 3 files → page count is the sum and the bookmarks are right;
      200 files × 5 pages; a duplicate form field rename; an encrypted source
      names the file in its error; odd-page padding; bulk mode with 3 folders →
      3 outputs.

---

## Phase 8: Cross-cutting and finishing

- [x] **8.1** README: a feature section per tool, an architecture update
      (`tool.rs`, `tools/*`, `bpt_ops/*`), and the license table (add img2pdf
      LGPL and pdfminer MIT if they are used directly).
- [x] **8.2** Set `ready: true` for each tool in `App.tsx` once its phase is done
      and its tests pass. Remove the flag and the "Soon" badge before the release.
- [x] **8.3** Cross-tool "Send to…" on finished rows: OCR → Compress, Extract
      (no text) → OCR, Split parts → Merge. This needs only `add_paths(tool, …)`.
- [x] **8.4** CI: the per-tool e2e tests run in the existing `build.yml` test
      step on both OSes. Fixtures go in `src-tauri/tests/fixtures/`, as small
      generated PDFs (< 200 KB total), plus a `make_fixtures.py` that rebuilds
      them with the bundled Python.
      *Status: committed fixtures total about 12 KB (`unicode.pdf`,
      `v1-ocr-queue.json`); everything else is generated per test. Passing on
      macOS. The Windows run waits for a push (see 1.20).*
- [x] **8.5** Persisted-state migration test: launch with a v0.1.1
      `ocr-queue.json`, then check that the queue, the settings and the paused
      state are intact.

---

## Phase 9: Release (once, at the end)

- [x] **9.1** Redo in-app updates (the PR #1 work) on the new architecture.
      `install_update` calls `Engines::shutdown_all()`, so every tool's workers are
      killed and every queue is saved before installing. Reuse PR #1's CI release
      job and `make-update-manifest.py`.
- [ ] **9.2** Add the `TAURI_SIGNING_PRIVATE_KEY` /
      `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` repo secrets.
- [ ] **9.3** Full manual pass on both OSes with the built installers: each tool
      on a real-world batch, running two tools at once, quitting mid-run and
      relaunching, and upgrading over an installed v0.1.1.
- [ ] **9.4** Bump the version to **v0.2.0** in `tauri.conf.json`, `Cargo.toml`
      and `package.json`. Tag `v0.2.0` and push.
      *Status: version bumped to 0.2.0 (commit on `all-tools`). Still to do:
      tag `v0.2.0` and push, after 9.2 and 9.3.*

---

## Open decisions

Settled 2026-12-05 (0.2): every recommendation below is adopted as the decision.

| # | Question | Recommendation | Decision |
|---|---|---|---|
| D1 | Can several tools run at once? | Yes, with a **shared CPU budget** (1.13). Running one tool at a time is simpler but feels broken when a 2-hour OCR blocks a 10-second merge. | Adopted |
| D2 | Merge: single list, per-folder groups, or both? | Both, on the same group model. Single merge first, then per-folder; per-folder can slip to a follow-up release if needed. | Adopted |
| D3 | Compress: ocrmypdf optimizer vs custom pikepdf? | Decide after spike 5.0. Custom pikepdf is expected to win. | Custom pikepdf + Pillow + pngquant: −35% vs −21%, faster, same quality (see 5.0) |
| D4 | Extract: `.txt` only, or also Markdown / JSON-per-page? | `.txt` only for the first release. JSON per page is cheap to add later. | Adopted |
| D5 | Signed PDFs in Split/Merge | Warn, don't block: the source is never modified. Compress follows OCR's opt-in, because it rewrites the file (and may replace it). | Adopted |
| D6 | One settings object per tool, or shared output settings? | Per tool. Users want `_ocr` vs `_compressed` suffixes and different folders per tool. | Adopted |

## Future (not planned)

- JBIG2 for bilevel scans (would need jbig2enc, Apache-2.0, built per OS). Large
  savings on B/W scans.
- Combined text extraction (all files → one `.txt` or CSV).
- Split by blank page / by size (6.5, 6.6) and outline-preserving split.
- Images → PDF as its own tool (cheap after 7.8).
- Rotate / reorder / delete pages, watermark, and encrypt/decrypt with pikepdf.
  Every one is a ~1-day tool once the framework exists.

## Rough effort (one developer)

| Phase | Days |
|---|---|
| 1 Generic engine | 4–5 |
| 2 Generic worker | 1 |
| 3 Generic UI shell | 2–3 |
| 4 Extract text | 2 |
| 5 Compress (incl. spike + tuning) | 4–5 |
| 6 Split | 3 |
| 7 Merge | 4–5 |
| 8 Finishing | 1–2 |
| 9 Release (incl. redoing updates) | 2–3 |
| **Total** | **~23–29** |
