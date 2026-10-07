#!/usr/bin/env python3
"""Derive CodegEmoji.ttf from Mozilla's Twemoji.Mozilla.ttf (COLRv0).

    uv run --with fonttools python rename-emoji-font.py Twemoji.Mozilla.ttf CodegEmoji.ttf

Three changes, each forced by how gpui 0.3.8 handles fonts on Linux
(`gpui-pre-wgpu/src/cosmic_text_system.rs`):

* PostScript name -> "NotoColorEmoji". A glyph is drawn in colour only if its
  font's PostScript name is exactly that (`check_is_known_emoji_font`); any
  other font is drawn from its outlines, and a COLR font's base outlines are
  empty.
* Family name -> "Noto Color Emoji", the name the text shaper's built-in
  emoji fallback asks for. So every piece of text in the app gets this font
  for emoji, with no per-element fallback list.
* A glyph for the letter "m" (it reuses the space glyph). `load_family`
  deletes from the font database any face that has no glyph for "m".
  The mapping is never used for text: letters are covered by the UI font
  long before the emoji fallback is consulted.

The app also has to drop the system's own "Noto Color Emoji" face first, or
that one would be picked. See `native/src/ui.rs`.
"""
import sys

from fontTools.ttLib import TTFont

source, target = sys.argv[1], sys.argv[2]
font = TTFont(source)

names = font["name"]
for record in list(names.names):
    where = (record.platformID, record.platEncID, record.langID)
    if record.nameID in (1, 4, 16):
        names.setName("Noto Color Emoji", record.nameID, *where)
    elif record.nameID == 6:
        names.setName("NotoColorEmoji", record.nameID, *where)

best = font.getBestCmap()
stand_in = best.get(0x20) or next(iter(best.values()))
for table in font["cmap"].tables:
    if table.isUnicode():
        table.cmap[ord("m")] = stand_in

font.save(target)
check = TTFont(target)
print({record.nameID: str(record) for record in check["name"].names if record.nameID in (1, 6)},
      "m ->", check.getBestCmap().get(ord("m")), "| glyphs:", check["maxp"].numGlyphs)
