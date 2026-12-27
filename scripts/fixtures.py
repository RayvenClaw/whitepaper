#!/usr/bin/env python3
"""Draws the documents that e2e_ui.cjs and e2e_compare.py upload: nothing in them is real.

usage: scripts/fixtures.py DIRECTORY     (needs Pillow and the DejaVu fonts)
"""
import sys
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

FONTS = "/usr/share/fonts/truetype/dejavu/DejaVuSans"
BILL = [
    ("-Bold", 52, "Stadtwerke München"),
    ("", 26, "Emmy-Noether-Straße 2, 80992 München"),
    ("", 30, ""),
    ("", 32, "Herrn Max Mustermann, Beispielweg 7, 80331 München"),
    ("", 32, "München, 15.01.2025"),
    ("", 30, ""),
    ("-Bold", 40, "Rechnung Nr. {number}"),
    ("", 32, "Sehr geehrter Herr Mustermann,"),
    ("", 32, "für die Lieferung von Strom und Wasser im Jahr 2024 berechnen wir:"),
    ("", 32, "Strom, 2.845 kWh: {amount} €"),
    ("", 32, "Wasser, 88 m³: 201,40 €"),
    ("", 32, "Bitte überweisen Sie den Betrag in voller Höhe bis zum 31.01.2025."),
    ("", 32, "Vielen Dank für Ihr Vertrauen."),
    ("", 32, "Mit freundlichen Grüßen, Ihre Stadtwerke"),
]


def bill(number, amount):
    page = Image.new("RGB", (1654, 2339), "white")
    draw, y = ImageDraw.Draw(page), 160
    for weight, size, text in BILL:
        font = ImageFont.truetype(f"{FONTS}{weight}.ttf", size)
        draw.text((150, y), text.format(number=number, amount=amount), font=font, fill=(20, 20, 20))
        y += size * 2
    return page


def text_pdf(pages):
    """A PDF with real text, as an office program makes it."""
    objects = ["<< /Type /Catalog /Pages 2 0 R >>", "", "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>"]
    kids = []
    for lines in pages:
        body = "BT /F1 14 Tf 72 760 Td 22 TL " + " ".join(f"({line}) Tj T*" for line in lines) + " ET"
        objects.append(f"<< /Length {len(body)} >>\nstream\n{body}\nendstream")
        objects.append(
            f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents {len(objects)} 0 R"
            " /Resources << /Font << /F1 3 0 R >> >> >>"
        )
        kids.append(f"{len(objects)} 0 R")
    objects[1] = f"<< /Type /Pages /Count {len(kids)} /Kids [{' '.join(kids)}] >>"
    out, at = b"%PDF-1.4\n", []
    for n, o in enumerate(objects, 1):
        at.append(len(out))
        out += f"{n} 0 obj\n{o}\nendobj\n".encode("latin-1")
    table = "".join(f"{a:010} 00000 n \n" for a in at)
    end = f"xref\n0 {len(at) + 1}\n0000000000 65535 f \n{table}trailer\n<< /Size {len(at) + 1} /Root 1 0 R >>\nstartxref\n{len(out)}\n%%EOF\n"
    return out + end.encode()


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    to = Path(sys.argv[1])
    to.mkdir(parents=True, exist_ok=True)
    bill("2025-0815", "853,50").save(to / "rechnung_stadtwerke.png", dpi=(200, 200))
    bill("2025-0816", "417,25").rotate(180).save(to / "rechnung_gedreht.png", dpi=(200, 200))
    report = ["Quarterly report, October 1, 2024", "The third quarter was better than the second.", "Revenue rose by four percent; costs stayed the same."]
    (to / "quartalsbericht.pdf").write_bytes(text_pdf([report, ["Outlook", "We expect the fourth quarter to be like the third one."]]))


main()
