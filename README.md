# Epoch PDF Tools

A Tauri desktop app for macOS and Windows for batch PDF work, with five tools:

- **Bulk OCR**: makes hundreds of scanned PDFs searchable, using
  [ocrmypdf](https://ocrmypdf.readthedocs.io) and Tesseract.
- **Merge**: combines PDFs into one, or makes one merged PDF per folder.
- **Split**: cuts PDFs every N pages, by page ranges, page by page or at each
  bookmark.
- **Compress**: makes PDFs smaller by downsampling and recompressing images.
- **Extract text**: saves each PDF's text as a `.txt` file.

Everything they need ships inside the installer, so users don't need to install
Homebrew, Python or anything else. All tools share one queue engine: pause,
resume, retries, crash-safe output and a queue that survives restarts work the
same way everywhere. Several tools can run at once and share one CPU budget.

Ghostscript is **not** used. ocrmypdf 17 rasterizes pages with pdfium
(`--rasterizer pypdfium`) and builds PDF/A itself with pikepdf
(`--pdfa-backend internal`). This avoids shipping AGPL code. The trade-off:
with format **Auto**, a file whose PDF/A output can't be validated is saved as a
regular searchable PDF. With format **PDF/A**, that file is marked as failed.

## Features

### Every tool

- Add files or whole folders (scanned recursively), or drag and drop them. Duplicates and non-PDFs are skipped.
- **Pause / Resume** freezes each worker's whole process tree, so CPU use drops to zero right away and work continues from the same point on resume. **Stop** puts in-flight files back in the queue. **Cancel / Retry / Remove / Process next** work on single files or a multi-select (⌘/Shift-click).
- **Crash-safe output**: workers write to hidden `.bpt-partial` files (or, for Split, a hidden folder), which are renamed into place only after success, all or nothing.
- **The queue survives quitting and crashes**: each tool's queue is saved to `<tool>-queue.json` in the app data folder and comes back paused, with a Resume prompt.
- Output next to the original or into a folder (keeping subfolders), with a file-exists policy: keep both, overwrite, or skip. OCR and Compress can also replace the original (it goes to the Trash / Recycle Bin).
- **Send to…** on finished rows: OCR → Compress, Extract (no text) → OCR, Split parts → Merge.

### Bulk OCR

- Add files or whole folders (scanned recursively), or drag and drop them. Duplicates and non-PDFs are skipped.
- **Pause / Resume** freezes each worker's whole process tree (ocrmypdf + tesseract), so CPU use drops to zero right away and work continues from the same point on resume. On macOS this is SIGSTOP to the worker's process group. On Windows each worker runs in its own Job Object and every process in it is suspended (`NtSuspendProcess`).
- **Stop**: kills in-flight workers and puts those files back in the queue.
- **Cancel / Retry / Remove / Process next**, for single files or a multi-select (⌘/Shift-click).
- **Error handling**: ocrmypdf exit codes are mapped to clear states (encrypted, invalid PDF, already has text, missing input, output error, crashed, stalled). Temporary failures are retried automatically (configurable). If a language pack is missing, the whole queue pauses with a banner instead of failing every file.
- **Crash-safe output**: workers write to a hidden `.name.<id>.bpt-partial.pdf` file, which is renamed into place only after success. A file under the real output name is never truncated.
- **The queue survives quitting and crashes**: it is saved to `ocr-queue.json` in the app data folder (`~/Library/Application Support/com.eleventhepoch.pdftools/` or `%APPDATA%\com.eleventhepoch.pdftools\`). On the next launch it comes back paused, with a Resume prompt. Workers left over from a crash are cleaned up. On macOS a running worker kills itself when the app disappears, and a paused worker is reaped on the next launch. On Windows the Job Object is kill-on-close, so the OS ends the whole tree together with the app.
- **Stall timeout**: a file is killed if it makes no progress for N minutes of *unpaused* time. ocrmypdf's own tesseract timeout is wall-clock, so the worker sets it very high. Otherwise a long pause would silently drop the text layer from pages.
- Live per-file progress ("OCR · page 7/12") through a small ocrmypdf progress plugin, plus overall progress and an ETA.
- Output options: next to the original with a suffix, into a folder (keeping subfolders), or replace the original (the original goes to the Trash / Recycle Bin). File-exists policy: keep both, overwrite, or skip.
- Keeps the computer awake while processing (`caffeinate` / `SetThreadExecutionState`). Asks before quitting while work is running.

### Merge

- **Single merge**: everything added goes into one ordered list. Drag to reorder, move up/down, sort A→Z, reverse, remove; page counts per file and in total. Saves as `Merged.pdf` next to the first file, or wherever you choose with **Save as…**.
- **Bulk merge**: one merged PDF per added folder (or per subfolder), named after the folder. The groups run in parallel through the queue.
- Files are ordered naturally (`file2` before `file10`) or by date modified.
- A bookmark per file, with each file's own bookmarks nested under it. Optional blank page after odd-length files for duplex printing. Form fields with clashing names are renamed so both stay usable.
- An encrypted or broken source fails its merge and names the file.

### Split

- Every N pages, by page ranges (`1-3, 4-10, 11-`, `odd`, `even`, `last`; one range extracts pages), each page separately, or at each top-level bookmark.
- Ranges are checked as you type. Ranges past the end of a file are clamped or left out, with a warning.
- File names from a template: `{name}`, `{n}` (zero-padded), `{start}`, `{end}`, `{title}`, made safe on both Windows and macOS. Optionally, each file's parts go into a folder named after it.
- Parts keep the document info, form fields and working internal links. Signed PDFs are split with a warning: the original is never changed.

### Compress

- Presets: **Lossless** (structure only), **Balanced** (images to 150 dpi, JPEG 75), **Strong** (100 dpi, JPEG 60), or **Custom**.
- Images are downsampled based on how large they are drawn on the page. Photos are recompressed as JPEG and flat-colour images go through pngquant, and an image is replaced only if the result is smaller. Images with transparency, CMYK, JBIG2, CCITT or JPEG 2000 are left alone.
- Lossless clean-up on every preset: duplicate images merged, unused resources and thumbnails dropped, object streams, and JPEGs wrapped in Flate (often 10–30% on scans).
- **Never makes a file bigger**: if it can't save at least 2%, the file is skipped and the original stays exactly as it is.
- Shows `Before → After (−43%)` per file and the total saved. Signed PDFs are skipped unless you allow it.

### Extract text

- One UTF-8 `.txt` per PDF, next to it or in a folder. **Fast** reading order (pdfium) or **Keep layout** for columns and tables (pdfminer).
- Page separators (page break, `--- Page N ---`, blank line or none), LF or CRLF line endings, and joining words hyphenated across lines.
- Scanned PDFs without text are skipped with a **Send to Bulk OCR** button. Partly scanned files report how many pages had no text.

## Architecture

```
src/components/QueueTool.tsx       The shared queue screen (toolbar, virtualized list, settings panel)
src/tools/<tool>/                  Each tool's screen, columns and settings panel
src-tauri/src/tool.rs              The `Tool` trait: settings, output plan, worker spec, exit mapping
src-tauri/src/tools/*.rs           One `Tool` per tool (ocr, extract, compress, split, merge)
src-tauri/src/engine.rs            Generic queue state machine, worker supervision, persistence
src-tauri/src/engines.rs           The registry of tool engines that the Tauri commands route to
src-tauri/src/shared.rs            CPU budget shared by all engines, keep-awake
src-tauri/src/output.rs            Output planning + all-or-nothing commit (unit tested)
src-tauri/src/groups.rs            Merge groups (single list / per folder), natural sort
src-tauri/src/proc.rs              Process-tree suspend/resume/kill (process groups / Job Objects)
src-tauri/src/runtime.rs           Locates the bundled runtime and builds its environment
src-tauri/resources/worker/        Python worker: bpt_worker.py runs one job of bpt_ops/<tool>.py,
                                   emitting JSON-line events
src-tauri/resources/runtime/       (generated, per OS) Python + ocrmypdf, pikepdf, pypdfium2,
                                   Pillow, pdfminer.six; tesseract, pngquant
```

A tool is a Python op module, a Rust `Tool` impl and a settings panel. The
engine gives it pause/resume, stall timeout, retries, crash-safe output,
persistence and keep-awake. There is one worker process per file (or per merge),
so a crash, leak or hang only affects that file. For OCR, parallelism is "files
at once × threads per file". The defaults follow ocrmypdf's advice of about
√cores × √cores.

## Development

Prerequisites: Rust, Node + pnpm, and for building the runtime:

- macOS: `brew install tesseract pngquant dylibbundler uv`
- Windows: `winget install astral-sh.uv 7zip.7zip`, plus the MSVC build tools that Tauri needs

```bash
pnpm install
```

```bash
./scripts/bundle-runtime-macos.sh
```

On Windows, instead:

```powershell
powershell -ExecutionPolicy Bypass -File scripts\bundle-runtime-windows.ps1
```

```bash
pnpm tauri dev
```

`bundle-runtime-macos.sh` copies the Homebrew binaries and rewrites their dylib
paths to be relative to the app. It installs ocrmypdf into a standalone Python
(python-build-standalone via uv), prunes the result, ad-hoc signs everything,
and then runs `verify-runtime-macos.sh`. That script performs a real OCR inside a
sandbox that **blocks /opt/homebrew**, which proves nothing leaks in from the
build machine.

`bundle-runtime-windows.ps1` does the same with uv's standalone Python, the
UB Mannheim Tesseract build (extracted with 7-Zip, not installed) and pngquant.
`verify-runtime-windows.ps1` then OCRs a test file with PATH reduced to the
runtime and System32.

Extra OCR languages: set `TESS_LANGS="eng osd deu fra hin guj"` before running either script.

UI-only work: `pnpm dev`, then open http://localhost:1420 in a browser. A
dev-only mock backend (`src/dev/mockBackend.ts`) fakes the engine.

### Tests

```bash
cd src-tauri && cargo test
```

This runs the unit tests, then end-to-end tests that run real workers on the
bundled runtime:

- `tests/queue.rs`: the engine with OCR. Happy path, pause (every process in the group is stopped, and progress and time freeze), resume, stop → requeue, cancel, bad inputs, a missing language pausing the queue, persistence, reaping workers left by a crash, and two engines sharing the CPU budget.
- `tests/extract.rs`, `tests/compress.rs`, `tests/split.rs`, `tests/merge.rs`: each tool's modes and options, with edge cases such as encrypted, corrupt and signed inputs, Hindi/Gujarati text, SSIM checks on compressed pages, a 500-page per-page split, crash cleanup and persisted merge groups.
- `tests/migration.rs`: launching with a v0.1.1 queue file.

Test PDFs are generated as the tests run by `tests/fixtures/make_fixtures.py`.
`scripts/compress-bench.py` compares compression on a folder of your own PDFs (not run in CI).

## Building the installers

Each installer has to be built on its own OS, because the bundled runtime is
native code.

```bash
CI=true pnpm tauri build
```

- **macOS** produces `src-tauri/target/release/bundle/macos/Epoch PDF Tools.app` and
  `bundle/dmg/Epoch PDF Tools_<ver>_aarch64.dmg`. `CI=true` skips the Finder
  AppleScript that only arranges the DMG window. Without it, the step fails when the
  terminal lacks Automation permission for Finder.
- **Windows** produces `src-tauri/target/release/bundle/nsis/Epoch PDF Tools_<ver>_x64-setup.exe`
  (settings in `src-tauri/tauri.windows.conf.json`). It is a per-user install, so no
  admin is needed. The installer fetches the WebView2 runtime if the PC lacks it.

**CI**: `.github/workflows/build.yml` builds both installers on GitHub's Windows
and Apple Silicon runners. It runs the end-to-end tests on each OS first, then
uploads the installers as workflow artifacts. Pushing a `v*` tag also attaches
them to a GitHub release.

### Before distributing publicly

- **Signing/notarization**: the bundled binaries are only ad-hoc signed. For a notarized build, sign every Mach-O under `Contents/Resources/runtime` with your Developer ID and the hardened runtime before signing the app. Python extension modules may need `com.apple.security.cs.disable-library-validation`.
- **Windows signing**: the `.exe` is unsigned, so SmartScreen shows "Windows protected your PC" until it is signed with a code-signing certificate (`bundle.windows.certificateThumbprint` or `signCommand`).
- **Licenses**: include the notices of what ships in the runtime. No AGPL components are shipped.

  | Component | License | Used by |
  |---|---|---|
  | ocrmypdf | MPL-2.0 | Bulk OCR |
  | Tesseract | Apache-2.0 | Bulk OCR |
  | pikepdf (qpdf) | MPL-2.0 (qpdf: Apache-2.0) | Merge, Split, Compress, OCR |
  | pypdfium2 (pdfium) | BSD-3-Clause / Apache-2.0 | Extract text, page counts, OCR |
  | pdfminer.six | MIT | Extract text (Keep layout) |
  | Pillow | MIT-CMU (HPND) | Compress |
  | pngquant | GPL-3.0 | Compress |
- **Architecture**: the runtime is built for the build machine's architecture: arm64 on macOS, x64 on Windows. Intel Macs and Windows on ARM need their own builds.
- **Icons**: still the Tauri defaults (`src-tauri/icons`).
