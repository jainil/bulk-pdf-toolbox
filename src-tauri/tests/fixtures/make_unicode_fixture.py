"""One-off: build tests/fixtures/unicode.pdf (Hindi + Gujarati with conjunct
ligatures) using fpdf2 text shaping. Fonts come from macOS."""
import sys
from fontTools.ttLib import TTCollection
from fpdf import FPDF

out = sys.argv[1]
tmp = sys.argv[2]
fonts = {
    "deva": "/System/Library/Fonts/Kohinoor.ttc",
    "guj": "/System/Library/Fonts/KohinoorGujarati.ttc",
}
paths = {}
for k, ttc in fonts.items():
    c = TTCollection(ttc)
    p = f"{tmp}/{k}.ttf"
    c.fonts[0].save(p)
    paths[k] = p

pdf = FPDF()
pdf.add_font("deva", fname=paths["deva"])
pdf.add_font("guj", fname=paths["guj"])
pdf.add_page()
pdf.set_text_shaping(True)
pdf.set_font("deva", size=18)
pdf.cell(0, 14, "नमस्ते क्षत्र स्वागत", new_x="LMARGIN", new_y="NEXT")
pdf.set_font("guj", size=18)
pdf.cell(0, 14, "નમસ્તે શ્રેષ્ઠ ભારત", new_x="LMARGIN", new_y="NEXT")
pdf.output(out)
