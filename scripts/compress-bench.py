"""Compress benchmark: size, time and visual similarity on a corpus of PDFs.

Run with the bundled Python, from the repo root:

    src-tauri/resources/runtime/python/bin/python3 scripts/compress-bench.py \
        <pdf dir or files...> [--preset balanced] [--ocrmypdf] [--limit 20]

For each PDF, runs the compress op (bpt_ops.compress) and, with --ocrmypdf,
ocrmypdf as an optimizer only (no OCR, optimize=3). Prints one row per file
and totals. SSIM compares the first pages rendered with pdfium at 72 dpi
(grayscale, 8x8 windows); 1.0 means identical. Not run in CI.
"""

from __future__ import annotations

import argparse
import os
import shutil
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "src-tauri/resources/worker"))
# Only the tools the app ships (a Homebrew jbig2 would flatter ocrmypdf).
os.environ["PATH"] = os.pathsep.join([str(ROOT / "src-tauri/resources/runtime/bin"), "/usr/bin", "/bin"])

SSIM_PAGES = 3
SSIM_DPI = 72


def render(pdf_path: str, pages: int):
    import pypdfium2 as pdfium

    doc = pdfium.PdfDocument(pdf_path)
    out = []
    for i in range(min(pages, len(doc))):
        out.append(doc[i].render(scale=SSIM_DPI / 72).to_pil().convert("L"))
    doc.close()
    return out


def ssim(a, b) -> float:
    """Mean SSIM over 8x8 windows (pure Python; images are small)."""
    if a.size != b.size:
        b = b.resize(a.size)
    w, h = a.size
    pa, pb = a.tobytes(), b.tobytes()
    c1, c2 = (0.01 * 255) ** 2, (0.03 * 255) ** 2
    total, n = 0.0, 0
    for y0 in range(0, h - 7, 8):
        for x0 in range(0, w - 7, 8):
            xs, ys = [], []
            for y in range(y0, y0 + 8):
                r = y * w + x0
                xs.extend(pa[r : r + 8])
                ys.extend(pb[r : r + 8])
            mx, my = sum(xs) / 64, sum(ys) / 64
            vx = sum((v - mx) ** 2 for v in xs) / 63
            vy = sum((v - my) ** 2 for v in ys) / 63
            cov = sum((p - mx) * (q - my) for p, q in zip(xs, ys)) / 63
            total += ((2 * mx * my + c1) * (2 * cov + c2)) / ((mx * mx + my * my + c1) * (vx + vy + c2))
            n += 1
    return total / n if n else 1.0


def similarity(src: str, out: str) -> float:
    pairs = list(zip(render(src, SSIM_PAGES), render(out, SSIM_PAGES)))
    return min((ssim(a, b) for a, b in pairs), default=1.0)


def run_custom(src: str, dst: str, preset: str):
    from bpt_ops import compress
    from bpt_ops.common import WorkerError

    try:
        done = compress.run({"input": src, "output": dst, "options": {"preset": preset, "minSaving": 0}})
    except WorkerError as e:
        return None, f"error {e.code}"
    return (dst if os.path.exists(dst) else None), ("" if done.code == 0 else f"exit {done.code}")


def run_ocrmypdf(src: str, dst: str):
    import ocrmypdf

    try:
        ocrmypdf.ocr(
            src, dst, mode="skip", tesseract_timeout=0, optimize=3,
            output_type="pdf", progress_bar=False, jobs=1,
        )
    except Exception as e:  # noqa: BLE001 - report and go on
        return None, type(e).__name__
    return dst, ""


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("paths", nargs="+")
    ap.add_argument("--preset", default="balanced")
    ap.add_argument("--ocrmypdf", action="store_true")
    ap.add_argument("--limit", type=int, default=0)
    a = ap.parse_args()

    # Keep the op's progress lines off the table.
    import bpt_ops.common as common
    common.emit = lambda *_, **__: None

    files = []
    for p in map(Path, a.paths):
        files += sorted(p.rglob("*.pdf")) if p.is_dir() else [p]
    if a.limit:
        files = files[: a.limit]

    cols = [("custom", lambda s, d: run_custom(s, d, a.preset))]
    if a.ocrmypdf:
        cols.append(("ocrmypdf", run_ocrmypdf))
    totals = {name: [0, 0, 0.0, []] for name, _ in cols}  # in, out, secs, ssims
    tmp = tempfile.mkdtemp(prefix="bench-")
    print(f"{'file':40} {'size':>9}  " + "  ".join(f"{n + ' size':>14} {'time':>6} {'ssim':>5}" for n, _ in cols))
    try:
        for f in files:
            size = f.stat().st_size
            row = f"{f.name[:40]:40} {size / 1e6:8.2f}M  "
            for name, fn in cols:
                dst = os.path.join(tmp, f"{name}.pdf")
                if os.path.exists(dst):
                    os.remove(dst)
                t = time.monotonic()
                out, note = fn(str(f), dst)
                secs = time.monotonic() - t
                if out is None:
                    row += f"{note or 'none':>14} {secs:5.1f}s {'':>5}  "
                    totals[name][0] += size
                    totals[name][1] += size
                    continue
                osz = os.path.getsize(out)
                sim = similarity(str(f), out)
                pct = (osz - size) * 100 / size
                row += f"{osz / 1e6:7.2f}M{pct:+5.0f}% {secs:5.1f}s {sim:5.3f}  "
                tot = totals[name]
                tot[0] += size
                tot[1] += min(osz, size)  # the app never keeps a bigger file
                tot[2] += secs
                tot[3].append(sim)
            print(row, flush=True)
    finally:
        shutil.rmtree(tmp, ignore_errors=True)
    print()
    for name, (i, o, secs, sims) in totals.items():
        if i:
            print(
                f"{name:9} {i / 1e6:8.1f}M -> {o / 1e6:8.1f}M ({(o - i) * 100 / i:+.0f}%), "
                f"{secs:.0f}s, SSIM min {min(sims, default=1):.3f} mean {sum(sims) / max(1, len(sims)):.3f}"
            )


if __name__ == "__main__":
    main()
