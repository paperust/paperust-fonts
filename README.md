# paperust-fonts

The `.epdfont` font format, font families and the built-in fonts.

The font layer of [Paperust](https://github.com/paperust/paperust), an independent firmware for
Xteink e-paper readers. It reads bitmap fonts in the `.epdfont` format in place, without copying:
the built-in fonts stay in flash as `&'static` data, and fonts loaded from the SD card share one
buffer. [paperust-layout](https://github.com/paperust/paperust-layout) and
[paperust-formats](https://github.com/paperust/paperust-formats) measure words with it,
[paperust-gfx](https://github.com/paperust/paperust/tree/main/crates/paperust-gfx) draws glyphs from it,
[paperust-ui](https://github.com/paperust/paperust/tree/main/crates/paperust-ui) and
[paperust-app](https://github.com/paperust/paperust/tree/main/crates/paperust-app) choose fonts and styles and load the
families from the card, and the firmware and the simulator use the built-in families.

## Features

- `EpdFont`: a reader for `.epdfont` version 1 (magic `EPDF`, 1 or 2 bits per pixel; the layout is
  documented at the top of `src/epdfont.rs`). `EpdFont::parse` borrows the bytes;
  `EpdFont::from_shared` keeps an `Arc<Vec<u8>>` read from a file.
- Glyph lookup by binary search over sorted code point intervals (`glyph`), glyph bitmaps
  (`bitmap`), and the metrics `advance_y`, `ascender`, `descender`, `is_two_bit` and
  `glyph_count`.
- Text measurement: `text_bounds` and `text_width` measure the bounding box of a text, with
  combining marks centred over the previous glyph and missing glyphs measured as `?`.
  `render_width` measures as the renderer draws: Arabic text shaped and Thai text in clusters by
  the sum of advances (through [paperust-text](https://github.com/paperust/paperust-text)), any
  other text by its bounding box.
- `FontFamily`: a regular face with optional bold, italic and bold-italic faces. A missing face
  falls back: bold-italic to bold, then italic; any other face to regular.
- `builtin`: the 15 faces in `assets/`, parsed once into six families by `builtin::families()`,
  with the font identifiers that page caches and themes use (`READER_XSMALL`, `READER_SMALL`,
  `READER_MEDIUM`, `READER_LARGE`, `UI`, `SMALL`). Reader text is Roboto with 2 bits per pixel in
  four sizes, each with bold and italic (bold stands in for bold-italic); UI text is Ubuntu
  regular and bold with 1 bit per pixel; small UI text is Noto Sans.

## Limits and security

- `EpdFont::parse` and `EpdFont::from_shared` validate a font before any lookup: the header size,
  magic and version; the table sizes with checked arithmetic against the file length; intervals
  sorted and pointing inside the glyph table; every glyph bitmap inside the bitmap table. A
  damaged file is a `FontError` (`TooShort`, `BadMagic`, `UnsupportedVersion`, `Corrupt`), not a
  panic; after validation every lookup stays inside the tables.
- Text is `&[u8]` decoded leniently by `paperust_text::Codepoints`, so broken UTF-8 is measured as
  U+FFFD.
- The crate sets no size limit on a font file; the caller does (paperust-app refuses fonts on the
  card larger than 4 MiB).
- Font files from the card are fuzzed by the `epdfont` target of
  [paperust-gfx](https://github.com/paperust/paperust/tree/main/crates/paperust-gfx): parsing, lookups, measuring and
  drawing through the renderer.
- `unsafe_code = "forbid"` for the whole workspace (`[workspace.lints]` in `Cargo.toml`). The only
  `expect` is on the built-in fonts, which the tests parse.

## Usage

```rust,ignore
use std::sync::Arc;

use paperust_fonts::{EpdFont, FontFamily, Style, builtin};

// A built-in family by its identifier.
let (_, family) = builtin::families().iter().find(|(id, _)| *id == builtin::READER_MEDIUM).unwrap();
let font = family.font(Style::Bold);
let glyph = font.glyph(u32::from('A')).unwrap();
let bitmap: &[u8] = font.bitmap(&glyph); // width * height pixels, most significant bits first
let width: i32 = font.render_width(b"Lorem ipsum");

// A family from the SD card.
let regular = EpdFont::from_shared(Arc::new(std::fs::read("regular.epdfont")?))?;
let bold = EpdFont::from_shared(Arc::new(std::fs::read("bold.epdfont")?))?;
let family = FontFamily { bold: Some(bold), ..FontFamily::new(regular) };
```

## Building and testing

All tools come from the Nix dev shell (`flake.nix`); the C++ oracle runs in Docker.

```sh
nix develop -c just check   # cargo fmt --check, clippy -D warnings, tests
nix develop -c just test    # tests only
just oracle                 # export the built-in fonts to assets/ (Docker)
```

The other Paperust libraries are git dependencies on `github.com/paperust/*`. To build this
crate, check out every library repository next to this one (Cargo loads every patch, so all of
them must be present) and run `nix develop -c just siblings` once in the
[paperust](https://github.com/paperust/paperust) checkout. It installs the shared Cargo
configuration as `.cargo/config.toml` in the parent directory, which patches the git
dependencies to the sibling checkouts and sets the test-data directories that tests read from
other repositories. See [Development setup](https://github.com/paperust/paperust#development-setup)
and [Library repositories](https://paperust-site.paperust.workers.dev/developers/building/#library-repositories).

The tests of this crate read no other repository's data. In the other direction,
`PAPERUST_FONTS_DIR` points the tests of paperust-app at the `assets/` of this checkout.

CI (`.github/workflows/check.yaml`) checks out every library repository and `tools/siblings` of
the firmware repository next to this one (with the `SIBLINGS_TOKEN` secret), installs the shared
configuration and runs `nix develop -c just check`.

## Test data and oracles

The fonts in `assets/*.epdfont` are the goldens of this repository: the built-in fonts of PapyriX,
exported unchanged. They are generated, never edited by hand: `just oracle` (command `fonts`, the
default) builds `tools/oracle/fonts` with CMake against the sources of
[papyrix-reader](https://github.com/bigbag/papyrix-reader) in a Linux container
(`docker/oracle.Dockerfile`) and writes every built-in font as `assets/<name>.epdfont`. The C++
sources are a papyrix-reader checkout next to this repository, or `PAPYRIX_CPP`.

The unit tests parse every built-in face, check that each style has Latin and Cyrillic glyphs and
that only the reader fonts have 2 bits per pixel, and parse, measure and reject damaged copies of
a small font built in the test. The text metrics are compared with the C++ renderer in the tests of
[paperust-gfx](https://github.com/paperust/paperust/tree/main/crates/paperust-gfx), and the page layout of the test books,
which depends on them, in [paperust-formats](https://github.com/paperust/paperust-formats).

## Paperust dependencies

- [paperust-text](https://github.com/paperust/paperust-text) (normal dependency): UTF-8 decoding,
  combining marks, Arabic and Thai shaping for measuring.

Used by [paperust-layout](https://github.com/paperust/paperust-layout),
[paperust-formats](https://github.com/paperust/paperust-formats),
[paperust-gfx](https://github.com/paperust/paperust/tree/main/crates/paperust-gfx),
[paperust-ui](https://github.com/paperust/paperust/tree/main/crates/paperust-ui),
[paperust-app](https://github.com/paperust/paperust/tree/main/crates/paperust-app), and the firmware
(`firmware/paperust-fw`) and simulator (`bins/paperust-sim`) of
[paperust](https://github.com/paperust/paperust).

## Documentation

- [Architecture: repositories](https://paperust-site.paperust.workers.dev/developers/architecture/#repositories)
- [Features: reading](https://paperust-site.paperust.workers.dev/features/#reading)
- [Settings: books and fonts](https://paperust-site.paperust.workers.dev/guides/settings/#books-and-fonts)
- [Verification: oracles](https://paperust-site.paperust.workers.dev/developers/verification/#oracles)
- [Verification: fuzzing](https://paperust-site.paperust.workers.dev/developers/verification/#fuzzing)
- [Building: library repositories](https://paperust-site.paperust.workers.dev/developers/building/#library-repositories)

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option. It contains code derived from PapyriX
(https://github.com/bigbag/papyrix-reader, MIT, Copyright (c) 2026 Pavel Liashkov); see
[NOTICE](NOTICE).
