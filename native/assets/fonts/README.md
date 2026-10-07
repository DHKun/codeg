# Bundled fonts

## Twemoji.Mozilla.ttf

Colour emoji in COLRv0 format, from
<https://github.com/mozilla/twemoji-colr/releases/tag/v0.7.0>.

Why it is here: the system emoji font on the target machine (Fedora's
`Noto-COLRv1.ttf`) is COLRv1, which the rasteriser gpui uses on Linux cannot
draw, so emoji came out blank. This one is registered at startup and put
first in the fallback chain.

Licences: the emoji artwork is Twemoji, © Twitter and contributors,
CC-BY 4.0 (<https://creativecommons.org/licenses/by/4.0/>). The font build is
Mozilla's twemoji-colr, Apache-2.0.
