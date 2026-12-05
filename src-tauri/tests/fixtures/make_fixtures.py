"""Builds the test PDFs with the bundled Python (fpdf2, Pillow, pikepdf).

    python make_fixtures.py <out dir> [name ...]

With no names, builds them all. The e2e tests call this into a temp dir, so
the repo only stores what can't be generated here (unicode.pdf, which needs
text shaping: see make_unicode_fixture.py).

text.pdf      3 pages of text, then 1 blank page
scan.pdf      1 image-only page (no text layer)
mixed.pdf     text.pdf + scan.pdf (5 pages, 2 without text)
owner.pdf     text.pdf with only an owner password (opens without one)
user.pdf      text.pdf with a user password
corrupt.pdf   a PDF header and garbage
long.pdf      300 pages of text
long500.pdf   500 pages of text
five.pdf      5 pages of text
photo.pdf     2 pages with a 300-dpi photo-like RGB image each
bookmarks.pdf 6 pages with 3 top-level bookmarks (Unicode titles)
form.pdf      1 page with a text form field named "name"
signed.pdf    text.pdf marked as signed (AcroForm /SigFlags 3)
smask.pdf     a 300-dpi RGBA image (soft mask transparency) over text, then
              a page with a 300-dpi photo
cmyk.pdf      a 300-dpi CMYK JPEG
"""

import os
import sys

import pikepdf
from fpdf import FPDF
from PIL import Image, ImageDraw


def text_pdf(path, pages=3, blank=True, prefix="Page"):
    p = FPDF()
    p.set_font("helvetica", size=12)
    for i in range(pages):
        p.add_page()
        for line in range(5):
            p.cell(0, 10, f"{prefix} {i + 1} line {line} the quick brown fox exam-", new_x="LMARGIN", new_y="NEXT")
        p.cell(0, 10, "ple continues", new_x="LMARGIN", new_y="NEXT")
    if blank:
        p.add_page()
    p.output(path)


def scan_pdf(path):
    img = Image.new("L", (850, 1100), 255)
    img.save(path, resolution=100)


def photo_pdf(path, pages=2):
    imgs = []
    for k in range(pages):
        w, h = 2550, 3300  # Letter at 300 dpi
        img = Image.new("RGB", (w, h))
        d = ImageDraw.Draw(img)
        for y in range(0, h, 6):  # smooth gradients + shapes: photo-like
            d.rectangle([(0, y), (w, y + 6)], fill=((y * 255) // h, (k * 90 + y // 20) % 255, 200 - (y * 150) // h))
        for i in range(30):
            d.ellipse([i * 80, i * 100, i * 80 + 400, i * 100 + 300], outline=(255, 255, 255), width=8)
        imgs.append(img)
    imgs[0].save(path, save_all=True, append_images=imgs[1:], resolution=300, quality=95)


def bookmarks_pdf(path):
    text_pdf(path, pages=6, blank=False)
    with pikepdf.open(path, allow_overwriting_input=True) as pdf:
        with pdf.open_outline() as o:
            for title, page in [("Introduction", 0), ("Résumé / CV: “2024”", 2), ("नमस्ते", 4)]:
                o.root.append(pikepdf.OutlineItem(title, page))
        pdf.save(path)


def form_pdf(path):
    text_pdf(path, pages=1, blank=False)
    with pikepdf.open(path, allow_overwriting_input=True) as pdf:
        field = pdf.make_indirect(pikepdf.Dictionary(
            Type=pikepdf.Name.Annot, Subtype=pikepdf.Name.Widget, FT=pikepdf.Name.Tx,
            T=pikepdf.String("name"), V=pikepdf.String("x"), Rect=[50, 700, 250, 720],
            P=pdf.pages[0].obj,
        ))
        pdf.pages[0].obj.Annots = pdf.make_indirect(pikepdf.Array([field]))
        pdf.Root.AcroForm = pdf.make_indirect(pikepdf.Dictionary(Fields=pikepdf.Array([field])))
        pdf.save(path)


def smask_pdf(path, tmp):
    img = Image.new("RGBA", (1500, 1500), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)
    for i in range(0, 1500, 10):
        d.ellipse([i // 2, i // 3, 1500 - i // 2, 1500 - i // 4], outline=(i % 255, 80, 200, 128 + i % 127), width=6)
    png = os.path.join(tmp, "smask.png")
    img.save(png)
    p = FPDF()
    p.set_font("helvetica", size=14)
    p.add_page()
    p.cell(0, 10, "Text under a transparent image")
    p.image(png, x=10, y=10, w=127)  # 1500 px over 5 in: 300 dpi
    # Page 2: an opaque 300-dpi photo, so the file has something to shrink.
    photo = Image.new("RGB", (1500, 1500))
    d = ImageDraw.Draw(photo)
    for y in range(0, 1500, 5):
        d.rectangle([(0, y), (1500, y + 5)], fill=(y % 255, 120, 255 - y % 255))
    jpg = os.path.join(tmp, "smask.jpg")
    photo.save(jpg, quality=95)
    p.add_page()
    p.image(jpg, x=10, y=10, w=127)
    p.output(path)
    os.remove(jpg)


def cmyk_pdf(path, tmp):
    import img2pdf

    img = Image.new("CMYK", (1500, 1500))
    d = ImageDraw.Draw(img)
    for y in range(0, 1500, 5):
        d.rectangle([(0, y), (1500, y + 5)], fill=(y % 255, 255 - y % 255, 60, 20))
    jpg = os.path.join(tmp, "cmyk.jpg")
    img.save(jpg, quality=95, dpi=(300, 300))
    with open(path, "wb") as f:
        f.write(img2pdf.convert(jpg))


def build(out, names):
    os.makedirs(out, exist_ok=True)
    j = lambda n: os.path.join(out, n)  # noqa: E731
    if "text" in names or {"mixed", "owner", "user", "signed"} & names:
        text_pdf(j("text.pdf"))
    if "scan" in names or "mixed" in names:
        scan_pdf(j("scan.pdf"))
    if "mixed" in names:
        with pikepdf.open(j("text.pdf")) as a, pikepdf.open(j("scan.pdf")) as b:
            a.pages.extend(b.pages)
            a.save(j("mixed.pdf"))
    if "owner" in names:
        with pikepdf.open(j("text.pdf")) as a:
            a.save(j("owner.pdf"), encryption=pikepdf.Encryption(owner="o", user=""))
    if "user" in names:
        with pikepdf.open(j("text.pdf")) as a:
            a.save(j("user.pdf"), encryption=pikepdf.Encryption(owner="o", user="u"))
    if "signed" in names:
        with pikepdf.open(j("text.pdf")) as a:
            a.Root.AcroForm = pikepdf.Dictionary(Fields=pikepdf.Array(), SigFlags=3)
            a.save(j("signed.pdf"))
    if "corrupt" in names:
        with open(j("corrupt.pdf"), "wb") as f:
            f.write(b"%PDF-1.7\n garbage garbage \n%%EOF")
    if "long" in names:
        text_pdf(j("long.pdf"), pages=300, blank=False)
    if "five" in names:
        text_pdf(j("five.pdf"), pages=5, blank=False)
    if "long500" in names:
        text_pdf(j("long500.pdf"), pages=500, blank=False)
    if "photo" in names:
        photo_pdf(j("photo.pdf"))
    if "bookmarks" in names:
        bookmarks_pdf(j("bookmarks.pdf"))
    if "form" in names:
        form_pdf(j("form.pdf"))
    if "smask" in names:
        smask_pdf(j("smask.pdf"), out)
        os.remove(j("smask.png"))
    if "cmyk" in names:
        cmyk_pdf(j("cmyk.pdf"), out)
        os.remove(j("cmyk.jpg"))


ALL = {"text", "scan", "mixed", "owner", "user", "signed", "corrupt", "long", "long500", "five", "photo", "bookmarks", "form", "smask", "cmyk"}

if __name__ == "__main__":
    build(sys.argv[1], set(sys.argv[2:]) or ALL)
