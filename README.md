# paperust-fonts

Bitmap fonts in the `.epdfont` format, read in place without copying, and the built-in reader and UI
fonts of the [Paperust] e-reader firmware, exported from the C++ [PapyriX] firmware.

## Features

- The `.epdfont` reader: glyph lookup, bitmaps, text width and bounds; fonts are read in place from
  `&'static` data (built-in fonts stay in flash) or from shared buffers (fonts from the SD card).
- Font families with regular, bold and italic styles.
- The built-in fonts in `assets/` (Roboto, Ubuntu and Noto Sans as built into the C++ firmware).

The crate builds on `std` and has no `unsafe` code (`unsafe_code = "forbid"`).

## Dependencies

Other Paperust repositories, as git dependencies (a tag or rev is pinned when they are published):
[paperust-text](https://github.com/paperust/paperust-text).

## Checked against PapyriX code

| Golden | Produced by | Compared in |
|---|---|---|
| `assets/*.epdfont` | the built-in fonts of the C++ firmware (`tools/oracle/fonts`) | every layout and rendering test of the repositories above |

Goldens are generated, never edited by hand: `just oracle` builds the program in `tools/oracle`
against the C++ sources of [papyrix-reader][PapyriX] (next to this repository, or `PAPYRIX_CPP`) in
a Linux container (`docker/oracle.Dockerfile`) and rewrites them.

## Development

To build against local checkouts, place the Paperust repositories side by side and put the shared
Cargo configuration in their parent directory. Cargo loads every patch, so every library repository
must be checked out:

```text
<root>/.cargo/config.toml   [patch."https://github.com/paperust/<repo>"] -> <root>/<repo>, [env] test-data dirs
<root>/paperust-fonts/      this repository
<root>/paperust-*/          the other library repositories
<root>/papyrix-reader/      the C++ sources, for the oracle
```

The firmware repository ([paperust](https://github.com/paperust/paperust)) keeps that file in
`tools/siblings/config.toml` and installs it with `just siblings`; CI copies it from a checkout of
that repository. Until the repositories are published, `Cargo.lock` must hold the patched packages;
without it Cargo first tries to fetch the GitHub URLs.

```sh
nix develop -c just check   # fmt, clippy -D warnings, tests
just oracle                 # export the built-in fonts to assets/ (Docker)
```

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT)
at your option. It contains code derived from the PapyriX firmware (MIT, Copyright (c) 2026 Pavel
Liashkov); see [NOTICE](NOTICE).

[PapyriX]: https://github.com/bigbag/papyrix-reader
[Paperust]: https://github.com/paperust/paperust
