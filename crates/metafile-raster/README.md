# craft-metafile-raster

Draws a Windows metafile (WMF, EMF, EMF+) to an RGBA bitmap, for apps that show a metafile picture
through the same texture path as PNG and JPEG.

```rust
let image = craft_metafile_raster::rasterize(&bytes, 1024, &my_fonts); // Option<RgbaImage>
```

- [`craft-metafile`](../metafile/README.md) parses the file; this crate paints what it placed: filled
  and stroked paths (pen caps, joins, dashes), bitmaps, clips and text. Pattern fills are drawn as
  the pattern's average colour. Painting is `vello_cpu`.
- **Text** is drawn as glyph outlines. The crate knows no fonts: implement `FontSource` (family,
  bold, italic → `FontFace`) with the app's own font lookup, or pass `NoFonts` to leave text out.
  Characters use the file's advances (the dx array) or the font's own. There is no shaping, so
  complex scripts and ligatures are drawn character by character, and symbol fonts (Wingdings) are
  not drawn.
- The longer side is at most `MAX_SIDE` (4096). A file that does not parse or has no size gives
  `None`. Damaged files never panic (truncation and bit-flip tests).

Written for GridCraft's floating pictures; DeckCraft and WordCraft each draw metafiles with their own
renderer, which has more (symbol mapping, per-character font fallback, shaping) and has not moved
here yet.
