"""Compress: one PDF in, one smaller PDF out (pikepdf + Pillow + pngquant).

Spec: ``{"input": pdf, "output": pdf, "options": {
    "preset": "lossless" | "balanced" | "strong" | "custom",
    "targetDpi": 150, "jpegQuality": 75,
    "pngquant": true, "pngquantQuality": [65, 80],
    "removeMetadata": false, "removeThumbnails": true,
    "invalidateSignatures": false,
    "minSaving": 0.02}}``

Passes:
1. Images (lossy presets): downsample images placed above the target DPI,
   re-encode photos as JPEG, quantize flat-colour images with pngquant.
   An image is only replaced when the result is smaller. Images with masks,
   exotic colour spaces, CMYK, JBIG2, CCITT or JPEG 2000 are left alone:
   correctness beats size.
2. Structure (always, lossless): deduplicate identical images, drop
   unreferenced resources and thumbnails, recompress streams, object streams.

Never makes a file bigger: if the result doesn't save at least ``minSaving``
of the input, nothing is written and the op exits NOTHING_TO_DO.
"""

from __future__ import annotations

import hashlib
import io
import math
import os
import shutil
import subprocess
import tempfile
import zlib

from .common import NOTHING_TO_DO, Done, Progress, check_signature, dict_field, log, open_pdf

PRESETS = {
    "lossless": {"images": False},
    "balanced": {"images": True, "targetDpi": 150, "jpegQuality": 75, "pngquant": True, "pngquantQuality": [65, 80]},
    "strong": {"images": True, "targetDpi": 100, "jpegQuality": 60, "pngquant": True, "pngquantQuality": [40, 60]},
}

# Downsample only when clearly above the target (avoid 152 -> 150 dpi churn).
DPI_SLACK = 1.15
# Below this many distinct colours an image is "flat" (charts, logos,
# screenshots): JPEG would smear it, pngquant suits it.
FLAT_COLOURS = 256


def settings(o: dict) -> dict:
    preset = o.get("preset", "balanced")
    if preset == "custom":
        s = {"images": True, **PRESETS["balanced"]}
        for k in ("targetDpi", "jpegQuality", "pngquant", "pngquantQuality"):
            if k in o:
                s[k] = o[k]
        return s
    return dict(PRESETS.get(preset, PRESETS["balanced"]))


# ------------------------------------------------------------ image placement


def _mul(a, b):
    """2D affine matrix product (PDF order: a then b)."""
    return [
        a[0] * b[0] + a[1] * b[2],
        a[0] * b[1] + a[1] * b[3],
        a[2] * b[0] + a[3] * b[2],
        a[2] * b[1] + a[3] * b[3],
        a[4] * b[0] + a[5] * b[2] + b[4],
        a[4] * b[1] + a[5] * b[3] + b[5],
    ]


def placements(pdf):
    """Largest drawn size (points) of each image, keyed by objgen, from the
    pages' content streams (and form XObjects, 3 levels deep). Downsampling
    to the target DPI at the largest use keeps every use at or above it."""
    import pikepdf

    sizes: dict[tuple, tuple[float, float]] = {}

    def walk(content_owner, resources, ctm, depth):
        xobjs = resources.get("/XObject") if resources is not None else None
        if xobjs is None:
            return
        stack = []
        m = ctm
        try:
            ops = pikepdf.parse_content_stream(content_owner)
        except Exception:  # noqa: BLE001 - unparsable content: fall back
            return
        for operands, op in ops:
            op = str(op)
            if op == "q":
                stack.append(m)
            elif op == "Q":
                m = stack.pop() if stack else ctm
            elif op == "cm" and len(operands) == 6:
                m = _mul([float(x) for x in operands], m)
            elif op == "Do" and operands:
                x = xobjs.get(str(operands[0]))
                if x is None:
                    continue
                if x.get("/Subtype") == "/Image":
                    w = math.hypot(m[0], m[1])
                    h = math.hypot(m[2], m[3])
                    key = x.objgen
                    old = sizes.get(key)
                    if old is None or w * h > old[0] * old[1]:
                        sizes[key] = (w, h)
                elif x.get("/Subtype") == "/Form" and depth < 3:
                    fm = x.get("/Matrix")
                    fm = [float(v) for v in fm] if fm is not None else [1, 0, 0, 1, 0, 0]
                    walk(x, x.get("/Resources"), _mul(fm, m), depth + 1)

    for page in pdf.pages:
        walk(page, page.obj.get("/Resources"), [1, 0, 0, 1, 0, 0], 0)
    return sizes


# ------------------------------------------------------------ image recompression


def _colour_space(obj):
    """/DeviceRGB, /DeviceGray (ICC-based RGB/gray count as those), or a
    description of anything else."""
    import pikepdf

    cs = obj.get("/ColorSpace")
    if cs is None:
        return None
    if isinstance(cs, pikepdf.Array):
        if len(cs) == 2 and cs[0] == pikepdf.Name.ICCBased:
            n = int(cs[1].get("/N", 0))
            return {1: "/DeviceGray", 3: "/DeviceRGB"}.get(n, "ICC")
        return str(cs[0]) if len(cs) else "other"
    return str(cs)


def _filters(obj) -> list[str]:
    import pikepdf

    f = obj.get("/Filter")
    if f is None:
        return []
    if isinstance(f, pikepdf.Array):
        return [str(x) for x in f]
    return [str(f)]


def eligible(obj) -> str | None:
    """Why an image is left alone, or None if it may be recompressed."""
    if obj.get("/ImageMask") is True:
        return "stencil mask"
    if "/SMask" in obj or "/Mask" in obj:
        return "has transparency"
    if int(obj.get("/BitsPerComponent", 8)) != 8:
        return "not 8-bit"
    names = _filters(obj)
    # Scanners often wrap the JPEG in Flate as well.
    if names == ["/FlateDecode", "/DCTDecode"]:
        names = ["/DCTDecode"]
    if len(names) > 1:
        return "chained filters"
    if names and names[0] not in ("/DCTDecode", "/FlateDecode"):
        return f"{names[0][1:]} image"
    if "/Decode" in obj:
        return "custom decode"
    cs = _colour_space(obj)
    if cs not in ("/DeviceRGB", "/DeviceGray"):
        return "colour space"
    return None


def _pngquant(img, quality, pngquant_bin):
    """Quantize with pngquant. Returns a palette ('P') image or None."""
    with tempfile.TemporaryDirectory() as d:
        src, dst = os.path.join(d, "in.png"), os.path.join(d, "out.png")
        img.save(src, optimize=False)
        r = subprocess.run(
            [pngquant_bin, "--force", "--skip-if-larger", "--speed", "3",
             f"--quality={quality[0]}-{quality[1]}", "--output", dst, "--", src],
            capture_output=True,
        )
        if r.returncode != 0 or not os.path.exists(dst):
            return None  # 98: larger, 99: quality not reachable
        from PIL import Image

        out = Image.open(dst)
        out.load()
        return out if out.mode == "P" else None


def recompress(pdf, obj, size_pt, s, pngquant_bin):
    """Return (changed, downsampled)."""
    import pikepdf
    from PIL import Image

    old_len = len(obj.read_raw_bytes())
    pim = pikepdf.PdfImage(obj)
    img = pim.as_pil_image()
    if img.mode not in ("RGB", "L"):
        return False, False
    was_jpeg = _filters(obj)[-1:] == ["/DCTDecode"]

    downsampled = False
    if size_pt and size_pt[0] > 0 and size_pt[1] > 0:
        dpi = max(img.width / (size_pt[0] / 72), img.height / (size_pt[1] / 72))
        target = float(s["targetDpi"])
        if dpi > target * DPI_SLACK:
            k = target / dpi
            nw, nh = max(1, round(img.width * k)), max(1, round(img.height * k))
            img = img.resize((nw, nh), Image.LANCZOS)
            downsampled = True

    flat = not was_jpeg and img.getcolors(FLAT_COLOURS) is not None
    best = None  # (bytes, filter, extra dict entries, image)
    if flat:
        if s.get("pngquant") and pngquant_bin:
            q = _pngquant(img.convert("RGB"), s.get("pngquantQuality", [65, 80]), pngquant_bin)
            if q is not None:
                pal = q.getpalette()[: 3 * (max(q.getdata()) + 1)]
                data = zlib.compress(q.tobytes(), 9)
                cs = pikepdf.Array([pikepdf.Name.Indexed, pikepdf.Name.DeviceRGB, len(pal) // 3 - 1, pikepdf.String(bytes(pal))])
                best = (data, pikepdf.Name.FlateDecode, {"/ColorSpace": cs}, q)
        if best is None and downsampled:
            data = zlib.compress(img.tobytes(), 9)
            best = (data, pikepdf.Name.FlateDecode, {}, img)
    else:
        buf = io.BytesIO()
        img.save(buf, "JPEG", quality=int(s["jpegQuality"]), optimize=True, progressive=False)
        jpeg = buf.getvalue()
        wrapped = zlib.compress(jpeg, 9)
        if len(wrapped) < len(jpeg):
            best = (wrapped, pikepdf.Array([pikepdf.Name.FlateDecode, pikepdf.Name.DCTDecode]), {}, img)
        else:
            best = (jpeg, pikepdf.Name.DCTDecode, {}, img)

    if best is None or len(best[0]) >= old_len * 0.95:
        return False, False
    data, filt, extra, out_img = best
    obj.write(data, filter=filt)
    obj.Width = out_img.width
    obj.Height = out_img.height
    obj.BitsPerComponent = 8
    if "/DecodeParms" in obj:
        del obj["/DecodeParms"]
    if "/ColorSpace" in extra:
        obj.ColorSpace = extra["/ColorSpace"]
    # Otherwise the pixels are still in the original (RGB/gray, possibly
    # ICC-based) colour space, which stays as it is.
    return True, downsampled


# ------------------------------------------------------------ structure


def dedupe_images(pdf) -> int:
    """Point every use of an identical image at one copy."""
    import pikepdf

    seen: dict[str, pikepdf.Object] = {}
    merged = 0

    def visit(resources):
        nonlocal merged
        xobjs = resources.get("/XObject") if resources is not None else None
        if xobjs is None:
            return
        for name in list(xobjs.keys()):
            x = xobjs[name]
            if not isinstance(x, pikepdf.Stream):
                continue
            if x.get("/Subtype") == "/Form":
                visit(x.get("/Resources"))
                continue
            if x.get("/Subtype") != "/Image":
                continue
            h = hashlib.sha256()
            h.update(x.read_raw_bytes())
            for k in sorted(x.keys()):
                if k != "/Length":
                    h.update(k.encode())
                    h.update(repr(x[k]).encode())
            key = h.hexdigest()
            first = seen.get(key)
            if first is None:
                seen[key] = x
            elif first.objgen != x.objgen:
                xobjs[name] = first
                merged += 1

    for page in pdf.pages:
        visit(page.obj.get("/Resources"))
    return merged


def wrap_jpegs(pdf) -> int:
    """Flate-compress bare JPEG streams where that helps (lossless; mostly
    white scans shrink 10-30%). Readers have handled this since PDF 1.2."""

    import pikepdf

    wrapped = 0
    for obj in pdf.objects:
        if not isinstance(obj, pikepdf.Stream) or obj.get("/Subtype") != "/Image":
            continue
        if _filters(obj) != ["/DCTDecode"]:
            continue
        raw = obj.read_raw_bytes()
        z = zlib.compress(raw, 9)
        if len(z) > len(raw) * 0.97:
            continue
        parms = obj.get("/DecodeParms")
        obj.write(z, filter=pikepdf.Array([pikepdf.Name.FlateDecode, pikepdf.Name.DCTDecode]))
        if parms is not None:
            obj.DecodeParms = pikepdf.Array([None, parms])
        wrapped += 1
    return wrapped


def is_pdfa(pdf) -> bool:
    try:
        with pdf.open_metadata(set_pikepdf_as_editor=False) as m:
            return m.get("pdfaid:part") is not None
    except Exception:  # noqa: BLE001
        return False


def run(spec: dict, _ev=None) -> Done:
    import pikepdf

    o = dict_field(spec, "options")
    s = settings(o)
    progress = Progress()
    in_size = os.path.getsize(spec["input"])
    pdf = open_pdf(spec["input"])
    check_signature(pdf, bool(o.get("invalidateSignatures")), "compressing")
    pdfa = is_pdfa(pdf)
    if pdfa:
        log("WARNING", "PDF/A input: XMP and output intents are kept, but conformance isn't re-validated")

    merged = dedupe_images(pdf)
    changed = downsampled = 0
    if s["images"]:
        sizes = placements(pdf)
        images = {}
        for page in pdf.pages:
            for _, x in page.images.items():
                images.setdefault(x.objgen, x)
        pngquant_bin = shutil.which("pngquant")
        progress.stage("Images", len(images), "image")
        for i, (key, x) in enumerate(images.items()):
            why = eligible(x)
            if why is None:
                try:
                    c, d = recompress(pdf, x, sizes.get(key), s, pngquant_bin)
                    changed += c
                    downsampled += d
                except Exception as e:  # noqa: BLE001 - keep the original image
                    log("WARNING", f"image {key[0]}: left as is ({type(e).__name__}: {e})")
            progress.update(i + 1)

    if o.get("removeThumbnails", True):
        for page in pdf.pages:
            if "/Thumb" in page.obj:
                del page.obj["/Thumb"]
    if o.get("removeMetadata"):
        if pdfa:
            log("WARNING", "Metadata kept: the file is PDF/A, which requires it")
        else:
            if "/Metadata" in pdf.Root:
                del pdf.Root["/Metadata"]
            for k in list(pdf.docinfo.keys()):
                del pdf.docinfo[k]
    pdf.remove_unreferenced_resources()
    wrap_jpegs(pdf)

    progress.stage("Saving")
    pdf.save(
        spec["output"],
        compress_streams=True,
        recompress_flate=True,
        object_stream_mode=pikepdf.ObjectStreamMode.generate,
    )
    pdf.close()
    out_size = os.path.getsize(spec["output"])
    saved = in_size - out_size
    extra = {"savedBytes": max(0, saved), "imagesRecompressed": changed, "imagesDownsampled": downsampled, "duplicatesMerged": merged}
    min_saving = float(o.get("minSaving", 0.02))
    if out_size >= in_size * (1 - min_saving):
        os.remove(spec["output"])
        extra["savedBytes"] = 0
        return Done(NOTHING_TO_DO, "already optimized", extra)
    return Done(extra=extra)
