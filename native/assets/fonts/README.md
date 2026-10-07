# Bundled fonts

## CodegEmoji.ttf

Colour emoji. It is Mozilla's build of Twemoji in COLRv0 format
(`Twemoji.Mozilla.ttf` from
<https://github.com/mozilla/twemoji-colr/releases/tag/v0.7.0>) with three
entries rewritten by `rename-emoji-font.py`; the glyphs are untouched.

Why it exists: on the target machine every emoji came out blank. gpui 0.3.8
on Linux draws a glyph in colour only when its font's PostScript name is
exactly `NotoColorEmoji`, and Fedora's font of that name is in COLRv1 format,
which the rasteriser cannot draw. So this font takes that name, in a format
that works. The script's header explains each of the three changes.

`native/src/ui.rs` registers it at startup, after making gpui drop the
system's face of the same name. Whenever `gpui-kit` is upgraded, check that
emoji still render: all of this leans on gpui internals.

Licences: the emoji artwork is Twemoji, © Twitter, Inc. and other
contributors, CC-BY 4.0 (<https://creativecommons.org/licenses/by/4.0/>);
this file is a modified copy (names and one character mapping changed). The
font build is Mozilla's twemoji-colr, Apache-2.0.
