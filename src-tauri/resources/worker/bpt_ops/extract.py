"""Extract text: one PDF in, one UTF-8 ``.txt`` out.

Spec: ``{"input": pdf, "output": txt, "options": {...}}``.
"""

from __future__ import annotations

from .common import Done, Progress, dict_field


def run(spec: dict, _ev=None) -> Done:
    import pypdfium2 as pdfium

    pdf = pdfium.PdfDocument(spec["input"])
    progress = Progress()
    n = len(pdf)
    progress.stage("Extract", n, "page")
    pages: list[str] = []
    for i in range(n):
        page = pdf[i]
        tp = page.get_textpage()
        pages.append(tp.get_text_range())
        tp.close()
        page.close()
        progress.update(i + 1)
    pdf.close()

    text = "\f".join(pages)
    with open(spec["output"], "w", encoding="utf-8", newline="") as f:
        f.write(text)
    _ = dict_field(spec, "options")
    return Done(extra={"pageCount": n})
