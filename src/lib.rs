//! Bitmap fonts.
//!
//! [`EpdFont`] reads the `.epdfont` format of the C++ firmware without copying, so fonts built
//! into a binary stay in flash; [`FontFamily`] groups the faces of a family.

mod epdfont;
mod family;

pub use epdfont::{EpdFont, FontError, Glyph};
pub use family::{FontFamily, Style};
