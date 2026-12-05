"""Split: one PDF in, N PDFs out.

Spec: ``{"input": pdf, "outputDir": partial folder, "options": {
    "mode": "every" | "ranges" | "pages" | "bookmarks",
    "every": 5,
    "ranges": [{"start": 1, "end": 3}, {"start": 11, "end": "last"},
               {"parity": "odd"}]}}``  (ranges come parsed from Rust)

Writes ``0001.part``, ``0002.part``, … into ``outputDir`` and reports each
part's pages (and bookmark title) in ``done.extra.parts``; the app names
the files and commits them. Exit NOTHING_TO_DO when bookmark mode finds no
bookmarks.
"""

from __future__ import annotations

import os

from .common import (
    INVALID_INPUT,
    NOTHING_TO_DO,
    Done,
    Progress,
    WorkerError,
    artifact,
    dict_field,
    is_signed,
    log,
    open_pdf,
)


class Part:
    def __init__(self, pages: list[int], title: str = ""):
        self.pages = pages  # 0-based page indices, in order
        self.title = title

    def info(self) -> dict:
        return {"start": self.pages[0] + 1, "end": self.pages[-1] + 1, "title": self.title}


# ------------------------------------------------------------ modes


def every(n: int, k: int) -> list[Part]:
    k = max(1, int(k))
    return [Part(list(range(i, min(i + k, n)))) for i in range(0, n, k)]


def _page(bound, n: int) -> int:
    return n if bound == "last" else int(bound)


def ranges(specs: list, n: int) -> list[Part]:
    """Resolve parsed ranges against the page count: clamp what overhangs,
    drop what lies wholly outside, warn about both and about overlaps."""
    parts: list[Part] = []
    seen: set[int] = set()
    overlap = False
    for spec in specs or []:
        if "parity" in spec:
            first = 0 if spec["parity"] == "odd" else 1
            pages = list(range(first, n, 2))
            label = spec["parity"]
        else:
            a, b = _page(spec["start"], n), _page(spec["end"], n)
            label = f"{spec['start']}-{spec['end']}"
            if a > n:
                log("WARNING", f"Pages {label}: past the last page ({n}), left out")
                continue
            if b > n:
                log("WARNING", f"Pages {label}: the file has {n} pages, so this part ends at {n}")
                b = n
            pages = list(range(a - 1, b))
        if not pages:
            log("WARNING", f"Pages {label}: no such pages, left out")
            continue
        overlap |= bool(seen.intersection(pages))
        seen.update(pages)
        parts.append(Part(pages))
    if overlap:
        log("WARNING", "Some ranges overlap: those pages are in more than one part")
    if not parts:
        raise WorkerError(INVALID_INPUT, f"None of the page ranges fit this file's {n} pages")
    return parts


def _dest_page(pdf, dest, page_index: dict) -> int | None:
    """Page index an outline destination points at, or None."""
    import pikepdf

    try:
        if isinstance(dest, (pikepdf.String, pikepdf.Name, str)):
            key = str(dest).lstrip("/")
            target = None
            names = pdf.Root.get("/Names")
            if names is not None and "/Dests" in names:
                tree = pikepdf.NameTree(names.Dests)
                if key in tree:
                    target = tree[key]
            if target is None and "/Dests" in pdf.Root:
                target = pdf.Root.Dests.get("/" + key)
            if target is None:
                return None
            if isinstance(target, pikepdf.Dictionary):
                target = target.get("/D")
            dest = target
        if isinstance(dest, pikepdf.Array) and len(dest):
            first = dest[0]
            if isinstance(first, pikepdf.Dictionary):
                return page_index.get(first.objgen)
            if isinstance(first, int):
                return int(first)
    except Exception:  # noqa: BLE001 - a broken bookmark just doesn't count
        return None
    return None


def bookmarks(pdf, n: int) -> list[Part]:
    page_index = {p.obj.objgen: i for i, p in enumerate(pdf.pages)}
    starts: dict[int, str] = {}
    with pdf.open_outline() as outline:
        for item in outline.root:
            dest = item.destination
            if dest is None and item.action is not None and item.action.get("/S") == "/GoTo":
                dest = item.action.get("/D")
            page = _dest_page(pdf, dest, page_index) if dest is not None else None
            if page is not None and 0 <= page < n:
                starts.setdefault(page, item.title or "")
    if not starts:
        return []
    points = sorted(starts)
    if points[0] != 0:
        points.insert(0, 0)  # pages before the first bookmark
        starts[0] = ""
    bounds = points[1:] + [n]
    return [Part(list(range(a, b)), starts[a]) for a, b in zip(points, bounds)]


# ------------------------------------------------------------ writing


def _drop_dead_links(dst) -> int:
    """Remove link annotations whose target page isn't in this part (and
    links to named destinations, which a part doesn't carry)."""
    import pikepdf

    pages = {p.obj.objgen for p in dst.pages}
    dropped = 0
    for page in dst.pages:
        annots = page.obj.get("/Annots")
        if annots is None:
            continue
        kept = []
        for a in annots:
            dest = None
            if a.get("/Subtype") == "/Link":
                dest = a.get("/Dest")
                act = a.get("/A")
                if dest is None and act is not None and act.get("/S") == "/GoTo":
                    dest = act.get("/D")
            if dest is not None:
                ok = (
                    isinstance(dest, pikepdf.Array)
                    and len(dest) > 0
                    and isinstance(dest[0], pikepdf.Dictionary)
                    and dest[0].objgen in pages
                )
                if not ok:
                    dropped += 1
                    continue
            kept.append(a)
        if len(kept) != len(annots):
            page.obj.Annots = pikepdf.Array(kept)
    return dropped


def write_part(src, part: Part, path: str) -> None:
    import pikepdf

    dst = pikepdf.new()
    # Carries the part's form fields and named destinations; outlines aren't
    # copied (v2), and links to pages outside the part are dropped below.
    dst.add_pages_from(src, pages=part.pages, outlines="ignore")
    if "/Info" in src.trailer:
        dst.docinfo = dst.copy_foreign(src.trailer.Info)
    if "/Metadata" in src.Root:
        dst.Root.Metadata = dst.copy_foreign(src.Root.Metadata)
    _drop_dead_links(dst)
    # Outlines and page labels aren't copied: each part numbers from 1.
    dst.save(path, object_stream_mode=pikepdf.ObjectStreamMode.generate)
    dst.close()


def run(spec: dict, _ev=None) -> Done:
    o = dict_field(spec, "options")
    out_dir = spec["outputDir"]
    progress = Progress()
    src = open_pdf(spec["input"])
    n = len(src.pages)
    progress.stage("Reading", n, "page")
    if is_signed(src):
        log("WARNING", "Signed PDF: the original is untouched, but the parts don't carry its signature")

    mode = o.get("mode", "every")
    if mode == "ranges":
        parts = ranges(o.get("ranges") or [], n)
    elif mode == "bookmarks":
        parts = bookmarks(src, n)
        if not parts:
            return Done(NOTHING_TO_DO, "no bookmarks", {"pageCount": n})
    elif mode == "pages":
        parts = every(n, 1)
    else:
        parts = every(n, o.get("every", 1))
    if not parts:
        raise WorkerError(INVALID_INPUT, "The file has no pages")

    os.makedirs(out_dir, exist_ok=True)
    progress.stage("Writing parts", len(parts), "part")
    for i, part in enumerate(parts):
        path = os.path.join(out_dir, f"{i + 1:04d}.part")
        write_part(src, part, path)
        artifact(path)
        progress.update(i + 1)
    src.close()
    return Done(extra={"pageCount": n, "partCount": len(parts), "parts": [p.info() for p in parts]})
