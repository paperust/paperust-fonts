//! Bitmap fonts.
//!
//! [`EpdFont`] reads the `.epdfont` format (versions 1 and 2; README.md has the specification)
//! in place: fonts built into a binary stay in flash, and fonts in a file are read as their
//! glyphs are needed, through a [`GlyphCache`] of a fixed budget. [`FontFamily`] groups the
//! faces of a family. [`FontBuilder`] writes version 2. A [`Shaper`] places the glyphs of a run of
//! text for the layout to measure and the renderer to draw ([`TextShaper`]).

mod cache;
mod epdfont;
mod family;
mod format;
mod shape;
mod write;

pub use cache::{CacheStats, FontFile, GlyphCache, MAX_INTERVAL_BYTES, MIN_CACHE_BYTES};
pub use epdfont::{EpdFont, FontError, Glyph, Placed, Spacing};
pub use family::{FontFamily, Style};
pub use paperust_text::bidi::Dir;
pub use shape::{Extent, GlyphPos, Run, STACK_CODEPOINTS, Shaper, TextShaper};
pub use write::{FontBuilder, GlyphData, KerningClasses, names};
