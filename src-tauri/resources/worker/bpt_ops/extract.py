"""Extract text: one PDF in, one UTF-8 ``.txt`` out.

Spec: ``{"input": pdf, "output": txt, "options": {
    "layout": "plain" | "layout",
    "pageSeparator": "formfeed" | "marker" | "blank" | "none",
    "lineEndings": "lf" | "crlf",
    "dehyphenate": bool}}``

Exit NOTHING_TO_DO (nothing written) when no page has text: the file is a
scan and needs OCR first.
"""

from __future__ import annotations

import io
import re

from .common import ENCRYPTED, INVALID_INPUT, NOTHING_TO_DO, Done, Progress, WorkerError, dict_field

# A page with fewer visible characters than this counts as "no text".
MIN_CHARS = 5

# pdfium marks a hyphen that ends a line (a word broken across lines) with
# this non-character, in place of "-\r\n".
PDFIUM_LINE_HYPHEN = "￾"

# Control characters other than tab, newline, form feed.
_CONTROL = re.compile(r"[\x00-\x08\x0b\x0d-\x1f\x7f]")
# "exam-\nple" -> "example" (only a lowercase continuation: keeps "A-\nB").
_HYPHEN_BREAK = re.compile(r"(\w)-\n(?=[a-zà-ɏ])")


def page_texts_plain(path: str, progress: Progress) -> list[str]:
    import pypdfium2 as pdfium

    try:
        pdf = pdfium.PdfDocument(path)
    except pdfium.PdfiumError as e:
        msg = str(e).lower()
        if "password" in msg:
            raise WorkerError(ENCRYPTED, "Encrypted or password-protected PDF") from e
        raise WorkerError(INVALID_INPUT, f"Invalid or unsupported PDF: {e}") from e
    try:
        n = len(pdf)
        progress.stage("Extract", n, "page")
        out = []
        for i in range(n):
            page = pdf[i]
            tp = page.get_textpage()
            out.append(tp.get_text_range())
            tp.close()
            page.close()
            progress.update(i + 1)
        return out
    finally:
        pdf.close()


def page_texts_layout(path: str, progress: Progress) -> list[str]:
    """pdfminer's layout analysis: keeps columns and tables in reading
    order better than pdfium's stream order, but is much slower."""
    from pdfminer.converter import TextConverter
    from pdfminer.layout import LAParams
    from pdfminer.pdfdocument import PDFDocument, PDFPasswordIncorrect
    from pdfminer.pdfinterp import PDFPageInterpreter, PDFResourceManager
    from pdfminer.pdfpage import PDFPage
    from pdfminer.pdfparser import PDFParser, PDFSyntaxError

    with open(path, "rb") as f:
        try:
            doc = PDFDocument(PDFParser(f), password="")
        except PDFPasswordIncorrect as e:
            raise WorkerError(ENCRYPTED, "Encrypted or password-protected PDF") from e
        except PDFSyntaxError as e:
            raise WorkerError(INVALID_INPUT, f"Invalid or unsupported PDF: {e}") from e
        pages = list(PDFPage.create_pages(doc))
        progress.stage("Extract", len(pages), "page")
        rm = PDFResourceManager()
        out = []
        for i, page in enumerate(pages):
            buf = io.StringIO()
            conv = TextConverter(rm, buf, laparams=LAParams())
            PDFPageInterpreter(rm, conv).process_page(page)
            conv.close()
            out.append(buf.getvalue().rstrip("\f"))
            progress.update(i + 1)
        return out


def normalize(text: str, dehyphenate: bool) -> str:
    # pdfium ends lines with \r\n; a lone \r is noise (dropped below).
    text = text.replace("\r\n", "\n")
    # Restore the hyphen; joining is decided below, by the same rule for
    # both readers.
    text = text.replace(PDFIUM_LINE_HYPHEN, "-\n")
    text = _CONTROL.sub("", text)
    text = text.replace("\f", "\n")
    if dehyphenate:
        text = _HYPHEN_BREAK.sub(r"\1", text)
    return text.strip("\n")


def separator(kind: str, page_no: int) -> str:
    if kind == "marker":
        return f"\n\n--- Page {page_no} ---\n\n"
    if kind == "blank":
        return "\n\n"
    if kind == "none":
        return "\n"
    return "\n\f"  # form feed, like pdftotext


def has_text(t: str) -> bool:
    return sum(1 for c in t if not c.isspace()) >= MIN_CHARS


def run(spec: dict, _ev=None) -> Done:
    o = dict_field(spec, "options")
    progress = Progress()
    reader = page_texts_layout if o.get("layout") == "layout" else page_texts_plain
    pages = [normalize(t, bool(o.get("dehyphenate"))) for t in reader(spec["input"], progress)]

    n = len(pages)
    without = sum(1 for t in pages if not has_text(t))
    extra = {"pageCount": n, "pagesWithoutText": without}
    if n == 0 or without == n:
        return Done(NOTHING_TO_DO, "no text layer", extra)

    sep = o.get("pageSeparator", "formfeed")
    parts = []
    for i, t in enumerate(pages):
        if i:
            parts.append(separator(sep, i + 1))
        elif sep == "marker":
            parts.append("--- Page 1 ---\n\n")
        parts.append(t)
    text = "".join(parts) + "\n"
    if o.get("lineEndings") == "crlf":
        text = text.replace("\n", "\r\n")

    progress.stage("Saving")
    with open(spec["output"], "w", encoding="utf-8", newline="") as f:
        f.write(text)
    return Done(extra=extra)
