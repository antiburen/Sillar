# sillar-print

PDF 1.7 from the painted sheets of printing (`PrintedPage`), written in pieces as the sheets arrive.

## Allowed dependencies
`sillar-codec`, `sillar-compose`, `sillar-gfx`, `sillar-text`. Tests also use `sillar-css`, `sillar-image` and `sillar-pdf` (the reader that
opens what comes out). Never the network, the DOM, JavaScript, the protocol or the broker.

## Public interface
`Writer` (`new`, `original`, `page`, `finish`), `Settings`, `Limits`, `Date`, `Link`, `Report`, `Error`.

## What comes out as vectors and what as an image
Solid fills and strokes, solid borders, clips, transforms, images, text, layers with opacity or blend modes (as
transparency groups) and opaque linear and radial gradient fills (as shadings) are PDF operators. Conic, repeating and
translucent gradients, gradient strokes, box shadows, dashed and other patterned borders, filters (CSS and SVG),
masks, `backdrop-filter` and `plus-lighter` come out as an image of that area at two pixels per CSS pixel, with a lower
resolution if the area passes 16 MiB of pixels. Text inside a filtered or masked group is part of the image and cannot
be selected.

## Text
Glyphs are taken from the display list, which has no characters: each one is traced back to text through the font's
`cmap` and `GSUB` (ligatures and contextual forms included). Right-to-left text is written in visual order, as other
producers do. Two characters that share a glyph read as the first of them.

TrueType outlines are embedded as subsets with only the used glyphs. CFF, variable and color fonts go as Type 3. A font
whose `OS/2.fsType` forbids embedding a subset is drawn as outlines with invisible text on top, and is named in
`Report::outlined`.

## Security invariants
- It runs in the sandboxed renderer. Titles, link addresses, fonts and images are hostile input.
- Nothing about the user or the machine is written: no producer, author, time zone or path. The date is given by the
  caller, in UTC, and the same input gives the same bytes.
- Only `http`, `https` and `mailto` links, ASCII and length-capped; no other actions, scripts, forms or attachments.
- A JPEG is copied only after removing every metadata segment and whatever follows its end; rotated ones are not copied.
- Limits (`Limits`): sheets, bytes of the file and bytes of pixels; also 16 384 font subsets, 20 000 areas as images and
  4096 links per sheet.

## How to test
`cargo test -p sillar-print`. The tests use fonts of the system and say so when one is missing.

## Key files
`src/content.rs` (display list to operators), `src/shading.rs`, `src/raster.rs` (images of what PDF cannot say),
`src/font/` (codes, subsets, Type 3, text of each glyph), `src/image.rs` and `src/jpeg.rs`, `src/object.rs` (file
structure).
