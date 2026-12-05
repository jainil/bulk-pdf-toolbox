"""Merge: N PDFs in, one PDF out.

Spec: ``{"inputs": [pdf, ...], "output": pdf, "options": {
    "bookmarks": true, "keepOutlines": true, "blankAfterOdd": false,
    "title": null | "Output name"}}``

A source that can't be opened fails the whole group, naming the file.
"""

from __future__ import annotations

import os

from .common import Done, Progress, WorkerError, is_signed, log, open_pdf
from .split import _dest_page


def _name(path: str) -> str:
    return os.path.splitext(os.path.basename(path))[0]


def _copy_outline(pdf, items, offset: int, page_index: dict, n: int):
    """Source outline items as new OutlineItems pointing into the output."""
    import pikepdf

    out = []
    for item in items:
        dest = item.destination
        if dest is None and item.action is not None and item.action.get("/S") == "/GoTo":
            dest = item.action.get("/D")
        page = _dest_page(pdf, dest, page_index) if dest is not None else None
        new = pikepdf.OutlineItem(item.title or "", offset + page if page is not None and 0 <= page < n else offset)
        new.children.extend(_copy_outline(pdf, item.children, offset, page_index, n))
        out.append(new)
    return out


def run(spec: dict, _ev=None) -> Done:
    import pikepdf

    inputs = spec["inputs"]
    o = spec.get("options") or {}
    progress = Progress()
    progress.stage("Merging", len(inputs), "file")

    dst = pikepdf.new()
    sources = []  # kept open until saved
    outline_plan = []  # (title, start page, source pdf, its outline items, page_index, n)
    renamed = 0
    signed = 0

    for i, path in enumerate(inputs):
        try:
            src = open_pdf(path)
        except WorkerError as e:
            raise WorkerError(e.code, f"{os.path.basename(path)}: {e}") from e
        sources.append(src)
        signed += is_signed(src)
        start = len(dst.pages)
        n = len(src.pages)
        try:
            # Carries form fields (renaming clashing names), named
            # destinations and layers; outlines are handled below.
            res = dst.add_pages_from(src, forms="preserve", outlines="ignore")
        except Exception as e:  # noqa: BLE001 - name the file
            raise WorkerError(2, f"{os.path.basename(path)}: can't copy its pages ({e})") from e
        renamed += len(res.renamed_fields)
        if o.get("blankAfterOdd") and n % 2 == 1 and i < len(inputs) - 1:
            box = src.pages[-1].mediabox
            dst.add_blank_page(page_size=(float(box[2]) - float(box[0]), float(box[3]) - float(box[1])))

        if o.get("bookmarks", True) or o.get("keepOutlines", True):
            items = []
            if o.get("keepOutlines", True):
                with src.open_outline() as so:
                    page_index = {p.obj.objgen: k for k, p in enumerate(src.pages)}
                    items = _copy_outline(src, so.root, start, page_index, n)
            outline_plan.append((_name(path), start, items))
        progress.update(i + 1)

    if renamed:
        log("WARNING", f"{renamed} form fields had the same name as another file's and were renamed")

    with dst.open_outline() as outline:
        for title, start, items in outline_plan:
            if o.get("bookmarks", True):
                top = pikepdf.OutlineItem(title, start)
                top.children.extend(items)
                outline.root.append(top)
            else:
                outline.root.extend(items)

    first = sources[0]
    title = o.get("title")
    if "/Info" in first.trailer:
        dst.docinfo = dst.copy_foreign(first.trailer.Info)
    if title:
        with dst.open_metadata(set_pikepdf_as_editor=False) as m:
            m["dc:title"] = title
        dst.docinfo.Title = title
    if signed:
        log("WARNING", f"{signed} signed file(s): the merged PDF doesn't carry their signatures")

    progress.stage("Saving")
    dst.save(spec["output"], object_stream_mode=pikepdf.ObjectStreamMode.generate)
    pages = len(dst.pages)
    dst.close()
    for s in sources:
        s.close()
    return Done(extra={"fileCount": len(inputs), "pageCount": pages, "fieldsRenamed": renamed})
