//! Bitmap fonts.
//!
//! [`EpdFont`] reads the `.epdfont` format of the C++ firmware without copying, so built-in
//! fonts stay in flash. [`builtin`] holds the fonts shipped in the firmware.

pub mod builtin;
mod epdfont;
mod family;

pub use epdfont::{EpdFont, FontError, Glyph};
pub use family::{FontFamily, Style};
