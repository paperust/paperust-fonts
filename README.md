# paperust-fonts

The `.epdfont` font format, font families and a shaper.

The font layer of [Paperust](https://github.com/paperust/paperust), an independent firmware for
Xteink e-paper readers. It reads bitmap fonts in the `.epdfont` format in place: fonts built into
a binary stay in flash as `&'static` data, and fonts in a file on the SD card are read glyph by
glyph as they are needed, through a glyph cache of a fixed budget.
[paperust-layout](https://github.com/paperust/paperust-layout) measures words with it,
[paperust-gfx](https://github.com/paperust/paperust/tree/main/crates/paperust-gfx) draws glyphs from it,
[paperust-ui](https://github.com/paperust/paperust/tree/main/crates/paperust-ui) and
[paperust-app](https://github.com/paperust/paperust/tree/main/crates/paperust-app) choose fonts and styles and load the
families from the card, and
[paperust-builtin-fonts](https://github.com/paperust/paperust/tree/main/crates/paperust-builtin-fonts)
holds the faces built into the firmware. The converter `tools/epdfont` writes version 2.

## Features

- `EpdFont`: a reader for `.epdfont` versions 1 and 2 (magic `EPDF`, 1 or 2 bits per pixel;
  [the format](#the-epdfont-format) below). `EpdFont::parse` borrows the bytes;
  `EpdFont::from_shared` keeps an `Arc<Vec<u8>>`; `EpdFont::open` reads a file in place
  (any `Read + Seek + Send`, through the `FontFile` trait) with a `GlyphCache`.
- Glyph lookup by binary search over sorted code point intervals (`glyph`), glyph identifiers
  (`Glyph::id`, `glyph_by_id`, `char_map`), glyph bitmaps (`with_bitmap`, which runs a closure
  with the bitmap, as a font in a file has no bytes to borrow), the metrics `advance_y`,
  `ascender`, `descender`, `is_two_bit` and `glyph_count`, and the strings of version 2 (`name`,
  with the identifiers of `names`).
- Advances in whole pixels (`Glyph::advance_x`, as the rasterizer rounded them) and in sixteenths
  of a pixel (`Glyph::advance`), and kerning by classes (`Glyph::kern_left`, `kern_right`,
  `kerning(left, right)` in sixteenths of a pixel); a font of version 1 has whole advances only
  and no kerning.
- Text measurement: `text_bounds` and `text_width` measure the bounding box of a text, with
  combining marks centred over the previous glyph and missing glyphs measured as `?`.
  `render_width` measures as the renderer draws: Arabic text shaped and Thai text in clusters by
  the sum of advances (through [paperust-text](https://github.com/paperust/paperust-text)), any
  other text by its bounding box. The `_spaced` variants and `place` take a `Spacing`:
  `Spacing::WHOLE` is the spacing above, which every font has; with `fractional` the pen moves by
  the advances in sixteenths and each glyph goes to the pixel nearest the pen, with `kerning`
  the pen moves by the kerning of each pair of glyphs in a word. `place` gives each glyph with
  its position (and bitmap), for the renderer to draw what was measured.
- Shaping: a `Shaper` places the glyphs of a `Run` (text in one direction) in drawing order,
  left to right, each a `GlyphPos` (code point, glyph, origin `x`, `y` down from the baseline)
  handed to a closure with its bitmap, and returns its `Extent` (where the pen ends, the box of
  the ink); `width` is what the layout gives the run. The layout measures and the renderer
  draws with the same shaper, so they cannot drift. `TextShaper` is the reader's: with `runs`
  off, the shaping of layout version 3 (as `render_width` and `place` above: Arabic text in its
  own visual order, Thai in clusters, the width the ink box), which the screens keep; with
  `runs` on, a run of one direction the caller resolved
  ([paperust-text](https://github.com/paperust/paperust-text) `bidi`): Arabic letters joined in
  logical order with the presentation forms the font has (a letter whose forms it lacks is
  drawn as itself, unjoined), a right-to-left run drawn from its end with its brackets mirrored
  and its marks (combining marks, harakat, Hebrew points) over their letters, Thai in clusters, every glyph at the pixel nearest a pen
  moved by the advances and the kerning of the `Spacing`; `advance_widths` measures a run by
  its advance rather than its ink. Nothing is allocated per glyph: a run is placed as it is
  read, and one to reorder or join is decoded on the stack (up to `STACK_CODEPOINTS`, 64 code
  points; a longer one on the heap).
- `GlyphCache`: the cache of the faces of a family read from files, of a budget of bytes its
  owner gives (the firmware: 16 KiB on the C3, 32 KiB on the S3): the metrics of the glyphs in
  use in least-recently-used slots of 32 bytes (half the budget: 227 slots in 16 KiB), their
  bitmaps in a ring, kerning cells in a table (a sixteenth), and the
  intervals of each face (up to `MAX_INTERVAL_BYTES`, 4 KiB; a face with more is searched in its
  file). `stats` counts hits, misses and reads. A read that fails (the card removed) marks the
  face (`read_failed`, `FontFamily::read_failed`): the glyphs not in the cache are missing from
  then on, and the file is not read again.
- `FontBuilder`: the contents of a font, written as version 2 (`to_bytes`), or taken from a font
  of any version (`from_font`).
- `FontFamily`: a regular face with optional bold, italic and bold-italic faces. A missing face
  falls back: bold-italic to bold, then italic; any other face to regular.

## The .epdfont format

Little-endian. Both versions begin with the same 8 bytes: the magic `EPDF`, a `u16` version and
a `u16` of flags (bit 0: 2 bits per pixel, else 1; the other bits are 0). A glyph's bitmap is
`width * height` pixels of 1 or 2 bits, row by row with rows not byte-aligned, most significant
bits first; in 2-bit bitmaps 3 is the background and 0 the darkest ink.

### Version 1

| Part | Size | Content |
| --- | --- | --- |
| Header | 16 | magic, u16 version 1, u16 flags, 8 reserved |
| Metrics | 18 | u8 line height, u8 pad, i16 ascender, i16 descender, u32 interval count, u32 glyph count, u32 bitmap size |
| Intervals | 12 each | u32 first code point, u32 last, u32 index of the first glyph; sorted, disjoint |
| Glyphs | 14 each | u8 width, u8 height, u8 advance (px), u8 pad, i16 left, i16 top, u16 data length, u32 data offset |
| Bitmaps | bitmap size | the glyph bitmaps |

### Version 2

A header, a directory of tagged sections, and the sections. Offsets are from the start of the
file; the writer aligns sections to 4 bytes.

| Part | Size | Content |
| --- | --- | --- |
| Header | 16 | magic, u16 version 2, u16 flags, u16 section count (1 to 64), 6 reserved |
| Directory | 12 per section | 4-byte tag, u32 offset, u32 length |

| Section | Content |
| --- | --- |
| `METR` (required) | u16 line height (px, 1 to 1024), i16 ascender, i16 descender, u16 units per pixel of the advances and the kerning (16), 4 reserved |
| `CMAP` (required) | u16 record size (12 to 255), u16 reserved, u32 count; records: u32 first code point, u32 last, u32 identifier of the first glyph; sorted, disjoint |
| `GLYF` (required) | u16 record size (16 to 255), u16 reserved, u32 count; records, the glyph identifier being the index: u8 width, u8 height, u8 advance in whole pixels, u8 flags (0), i16 left, i16 top (from the baseline up to the first row), u16 advance in sixteenths of a pixel, u8 left kerning class, u8 right kerning class, u32 offset of the bitmap in `BITS` |
| `BITS` (required) | the glyph bitmaps, each `ceil(width * height * bits / 8)` bytes at its offset |
| `KERN` (optional) | u16 cell size (1 or 2), u16 format (0 or 1), u16 left class count L, u16 right class count R. Format 0: L × R signed cells, row by row: the kerning in sixteenths of a pixel of a glyph of left class l before one of right class r is cell `(l - 1) * R + (r - 1)`; class 0 has no kerning. Format 1 (sparse rows, L and R at most 255): L + 1 u16 starts of the rows, the first 0, then the pairs, a u8 right class and a signed cell each, sorted by the right class in each row; the pairs of row l are those from start l - 1 to start l, and a pair not there has no kerning. The writer picks the smaller |
| `NAME` (optional) | u16 count, u16 reserved; entries: u16 string identifier, u16 length, u32 offset from the start of the section; UTF-8 strings. Identifiers: 1 family, 2 style, 3 source (the outline font and the pixel size), 4 copyright and license, 5 the program that wrote the file |

The whole-pixel advance is the advance of version 1, kept so that text spaced as before measures
the same; the advance in sixteenths is the outline's at the size the bitmaps were made at.

Forward compatibility: a reader skips sections of tags it does not know and reads the known
prefix of `METR` and of each record (the record size says how long a record is), so a later
writer can add sections, fields at the end of `METR` and fields at the end of records (up to a
record of 255 bytes, which this reader requires) without a new version. A `KERN` of another
cell size or format is ignored (the font has no kerning); format 1 came after format 0, so an
older reader draws a font of sparse rows without kerning. A change that older readers would misread changes the version in the header; readers refuse
versions they do not know.

## The converter

`tools/epdfont` (a binary of this workspace, not published) converts a font of version 1 or 2
to version 2 and shows what a file holds:

```sh
cargo run --release -p epdfont -- info regular.epdfont
cargo run --release -p epdfont -- convert old.epdfont new.epdfont
cargo run --release -p epdfont -- convert old.epdfont new.epdfont --outline Roboto-Regular.ttf
```

Without `--outline` the glyphs, bitmaps and whole advances stay as they are and there is no
kerning, so text measures exactly as with the old file. With the outline font (TrueType or
OpenType) the bitmaps were made from, each glyph the outlines have gets its advance in
sixteenths of a pixel and the kerning of the font's `kern` feature (GPOS pair adjustments, or the
legacy `kern` table; the lookups of every script and language system are merged, as a face has
one kerning for all scripts), at the pixel size of the bitmaps: `--size PX`, or by default the
roundest size, in steps of 1/64 px, of the longest run of sizes at which the most rounded
outline advances equal the whole advances of the bitmaps (the built-in
reader faces match at 25, 29, 33 and 38 px in 917 to 923 of their 926 Latin, Greek and Cyrillic
glyphs). The kerning pairs become left and right classes (the distinct rows and columns of the
pair matrix, at most 255 of each); `--no-kerning` leaves them out. The family, style and source
are taken from the outline font, and as the license (name 4) its copyright, license description
and license URL, which licenses such as the SIL Open Font License ask to keep with the font
(`--family`, `--style` and `--license` replace them). The written
file is read back before it is saved.

## Limits and security

- `EpdFont::parse` and `EpdFont::from_shared` validate a font before any lookup: the header size,
  magic and version; the directory and the section headers of version 2; the table sizes with
  checked arithmetic against the file length; intervals sorted and pointing inside the glyph
  table; every glyph bitmap inside the bitmap table. A damaged file is a `FontError`
  (`TooShort`, `BadMagic`, `UnsupportedVersion`, `Corrupt`), not a panic; after validation every
  lookup stays inside the tables.
- A line height of 0 or more than 1024 pixels is refused (`Corrupt`), so a layout always moves
  down the page.
- `EpdFont::open` checks the header, the directory and the section sizes against the file's
  length, and all intervals (sorted, disjoint, inside the glyph table; read in pieces of 768
  bytes, kept when they take at most 4 KiB); a glyph is checked when it is read (a glyph whose bitmap
  lies outside the bitmaps is missing), and a bitmap is given only for a glyph of the font as it
  was read, so every slice has the bytes its width and height need. A failed read is
  `FontError::Read` when the font opens, and a missing glyph after.
- Text is `&[u8]` decoded leniently by `paperust_text::Codepoints`, so broken UTF-8 is measured as
  U+FFFD.
- The crate sets no size limit on a font file; a font in memory is as large as its file, a font
  read in place takes its cache's budget and its intervals. Only a glyph bitmap larger than the
  ring (at most 16 KiB for a 255 × 255 glyph) is read into a buffer of its own.
- The cache's lock is taken once per text measured or drawn and per lookup; the closures of
  `with_bitmap` and `place` run with it held and must not use the font.
- Font files from the card are fuzzed by the `epdfont` target of
  [paperust-gfx](https://github.com/paperust/paperust/tree/main/crates/paperust-gfx): parsing
  in memory and in place through a 4 KiB cache, lookups, kerning, measuring and drawing through
  the renderer with whole and fine spacing.
- `unsafe_code = "forbid"` for the whole workspace (`[workspace.lints]` in `Cargo.toml`).

## Usage

```rust,ignore
use std::fs::File;

use paperust_fonts::{EpdFont, FontFamily, GlyphCache, Spacing, Style};

// A face built into the binary.
static REGULAR: &[u8] = include_bytes!("regular.epdfont");
let font = EpdFont::parse(REGULAR)?;
let glyph = font.glyph(u32::from('A')).unwrap();
let first = font.with_bitmap(&glyph, |bitmap| bitmap[0]); // width * height pixels, most significant bits first
let width: i32 = font.render_width(b"Lorem ipsum");
let kerned: i32 = font.render_width_spaced(b"AVATAR", Spacing::FINE);

// A family from the SD card, read in place through one cache of 16 KiB.
let cache = GlyphCache::new(16 * 1024);
let regular = EpdFont::open(File::open("regular.epdfont")?, &cache)?;
let bold = EpdFont::open(File::open("bold.epdfont")?, &cache)?;
let family = FontFamily { bold: Some(bold), ..FontFamily::new(regular) };
let width = family.font(Style::Bold).text_width(b"Lorem ipsum");
if family.read_failed() {
    // The card went away: draw with a built-in font instead.
}
```

## Building and testing

All tools come from the Nix dev shell (`flake.nix`).

```sh
nix develop -c just check   # cargo fmt --check, clippy -D warnings, tests (the library and the converter)
nix develop -c just test    # tests only
```

The other Paperust libraries are git dependencies on `github.com/paperust/*`. To build this
crate, check out every library repository next to this one (Cargo loads every patch, so all of
them must be present) and run `nix develop -c just siblings` once in the
[paperust](https://github.com/paperust/paperust) checkout. It installs the shared Cargo
configuration as `.cargo/config.toml` in the parent directory, which patches the git
dependencies to the sibling checkouts and sets the test-data directories that tests read from
other repositories. See [Development setup](https://github.com/paperust/paperust#development-setup)
and [Library repositories](https://paperust-site.paperust.workers.dev/developers/building/#library-repositories).

The tests of this crate read no other repository's data, and no other repository reads data
of this one.

CI (`.github/workflows/check.yaml`) checks out every library repository and `tools/siblings` of
the firmware repository next to this one (with the `SIBLINGS_TOKEN` secret), installs the shared
configuration and runs `nix develop -c just check`.

## Test data

The tests build small fonts in memory (a font of version 1 by hand, and generated fonts of
version 2 with `FontBuilder`) and parse, convert, measure, place and reject damaged copies of
them, read them from memory and in place through caches of several budgets with the same
results, check that the cache keeps the glyphs of a page drawn again and again, and remove the
"card" under a font read in place; the converter's tests check its kerning classes. There are no
files of test data. The metrics of real faces are checked where the faces live: the
built-in fonts in
[paperust-builtin-fonts](https://github.com/paperust/paperust/tree/main/crates/paperust-builtin-fonts),
the text metrics against frozen renderer snapshots in
[paperust-gfx](https://github.com/paperust/paperust/tree/main/crates/paperust-gfx), and the page
layout of the test books of [paperust-formats](https://github.com/paperust/paperust-formats) in
[paperust-app](https://github.com/paperust/paperust/tree/main/crates/paperust-app).

The 15 built-in faces that this repository held until December 2026, and the program that
exported them from PapyriX, are in its history.

## Paperust dependencies

- [paperust-text](https://github.com/paperust/paperust-text) (normal dependency): UTF-8 decoding,
  combining marks, Arabic and Thai shaping for measuring.

The converter depends on [ttf-parser](https://crates.io/crates/ttf-parser) for the outline
fonts; the library depends on nothing else.

Used by [paperust-layout](https://github.com/paperust/paperust-layout),
[paperust-gfx](https://github.com/paperust/paperust/tree/main/crates/paperust-gfx),
[paperust-ui](https://github.com/paperust/paperust/tree/main/crates/paperust-ui),
[paperust-app](https://github.com/paperust/paperust/tree/main/crates/paperust-app),
[paperust-builtin-fonts](https://github.com/paperust/paperust/tree/main/crates/paperust-builtin-fonts),
and the firmware (`firmware/paperust-fw`) and simulator (`bins/paperust-sim`) of
[paperust](https://github.com/paperust/paperust).

## Documentation

- [Architecture: repositories](https://paperust-site.paperust.workers.dev/developers/architecture/#repositories)
- [Features: reading](https://paperust-site.paperust.workers.dev/features/#reading)
- [Settings: books and fonts](https://paperust-site.paperust.workers.dev/guides/settings/#books-and-fonts)
- [Verification: fuzzing](https://paperust-site.paperust.workers.dev/developers/verification/#fuzzing)
- [Building: library repositories](https://paperust-site.paperust.workers.dev/developers/building/#library-repositories)

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option. It contains code derived from PapyriX
(https://github.com/bigbag/papyrix-reader, MIT, Copyright (c) 2026 Pavel Liashkov); see
[NOTICE](NOTICE).
