#!/usr/bin/env python3
"""Makes src/blank.ttf: the font of the invisible text layer in archive PDFs.

It has one letter that is half as wide as it is high; every character of the text stands for that one. Its outline is a line
there and back, which has no area to be filled: nothing is seen, but programs know how much room the letter takes. Some
leave out letters that take none.
Needs fontTools:  pip install fonttools && scripts/blank_font.py
"""
import pathlib

from fontTools.fontBuilder import FontBuilder
from fontTools.pens.ttGlyphPen import TTGlyphPen

nothing, blank = TTGlyphPen(None), TTGlyphPen(None)
blank.moveTo((0, -200))
blank.lineTo((500, 800))
blank.closePath()

fb = FontBuilder(1000, isTTF=True)
fb.setupGlyphOrder([".notdef", "blank"])
fb.setupCharacterMap({0x20: "blank"})
fb.setupGlyf({".notdef": nothing.glyph(), "blank": blank.glyph()})
fb.setupHorizontalMetrics({".notdef": (500, 0), "blank": (500, 0)})
fb.setupHorizontalHeader(ascent=800, descent=-200)
fb.setupNameTable({"familyName": "Blank", "styleName": "Regular", "psName": "Blank"})
fb.setupOS2(sTypoAscender=800, sTypoDescender=-200, usWinAscent=800, usWinDescent=200, fsType=0)
fb.setupPost(keepGlyphNames=False)
fb.font["head"].created = fb.font["head"].modified = 3786912000  # always the same file
fb.font.recalcTimestamp = False
fb.save(pathlib.Path(__file__).parent.parent / "src" / "blank.ttf")
