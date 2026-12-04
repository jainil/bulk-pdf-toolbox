"""Runs every worker op once on a small PDF, through bpt_worker.py, exactly
as the app does. Called by verify-runtime-macos.sh / -windows.ps1 inside
their scrubbed environment, so it proves pikepdf, pypdfium2, Pillow, ...
load from the bundle alone (no Homebrew, no system PATH).

Usage: python verify-ops.py <worker dir> <work dir> <pdf with text>
Ops whose module doesn't exist yet are skipped.
"""

import json
import os
import subprocess
import sys

worker_dir, work, pdf = sys.argv[1:4]
worker = os.path.join(worker_dir, "bpt_worker.py")

# Native libraries load from the bundle.
import pikepdf  # noqa: E402
import pypdfium2  # noqa: E402

doc = pypdfium2.PdfDocument(pdf)
doc[0].render(scale=0.5).to_pil()
print("pikepdf", pikepdf.__version__, "/ pdfium", pypdfium2.PDFIUM_INFO)

out = lambda name: os.path.join(work, name)  # noqa: E731
SPECS = {
    "ocr": (
        {"input": pdf, "output": out("o.pdf"), "options": {
            "language": ["eng"], "mode": "skip", "output_type": "pdf", "optimize": 0,
            "rasterizer": "pypdfium", "pdfa_backend": "internal"}},
        [out("o.pdf")],
    ),
    "extract": ({"input": pdf, "output": out("x.txt"), "options": {}}, [out("x.txt")]),
    "compress": ({"input": pdf, "output": out("c.pdf"), "options": {"preset": "balanced", "minSaving": 0}}, []),
    "split": (
        {"input": pdf, "outputDir": out("parts"), "options": {"mode": "every", "every": 1, "names": ["p1.pdf"]}},
        [os.path.join(out("parts"), "p1.pdf")],
    ),
    "merge": ({"inputs": [pdf, pdf], "output": out("m.pdf"), "options": {}}, [out("m.pdf")]),
}

failed = False
for tool, (spec, expect) in SPECS.items():
    if not os.path.exists(os.path.join(worker_dir, "bpt_ops", f"{tool}.py")):
        print(f"-- {tool}: not implemented yet, skipped")
        continue
    if tool == "split":
        os.makedirs(out("parts"), exist_ok=True)
    spec = dict(spec, tool=tool)
    p = subprocess.run([sys.executable, worker, json.dumps(spec)], capture_output=True, text=True)
    done = [json.loads(l) for l in p.stdout.splitlines() if l.startswith("{") and '"done"' in l]
    code = done[-1]["code"] if done else p.returncode
    # Compress may legitimately find nothing to save on a tiny file (6).
    ok = code == 0 or (tool == "compress" and code == 6)
    ok = ok and all(os.path.getsize(f) > 0 for f in expect)
    print(f"-- {tool}: exit {code}", "OK" if ok else "FAILED")
    if not ok:
        failed = True
        print(p.stdout[-2000:], p.stderr[-2000:])
sys.exit(1 if failed else 0)
