//! Fonts built into the firmware, exported from the C++ firmware by `just oracle gfx`.
//!
//! Reader text: Roboto with 2 bits per pixel in four sizes. UI: Ubuntu, 1 bit per pixel.
//! Small UI text: Noto Sans.

use std::sync::OnceLock;

use crate::{EpdFont, FontFamily};

/// Font identifiers of the C++ firmware. Page caches and themes refer to fonts by these numbers.
pub const READER_XSMALL: i32 = 1_482_658_666;
pub const READER_SMALL: i32 = -1_039_698_260;
pub const READER_MEDIUM: i32 = 55_684_430;
pub const READER_LARGE: i32 = 871_335_967;
pub const UI: i32 = 124_520_636;
pub const SMALL: i32 = 347_147_518;

macro_rules! font_bytes {
    ($name:literal) => {
        include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/fonts/", $name, ".epdfont")).as_slice()
    };
}

fn face(bytes: &'static [u8]) -> EpdFont<'static> {
    EpdFont::parse(bytes).expect("built-in fonts are valid")
}

fn reader(regular: &'static [u8], bold: &'static [u8], italic: &'static [u8]) -> FontFamily<'static> {
    // The built-in set has no bold-italic face; bold stands in, as in the C++ firmware.
    FontFamily {
        regular: face(regular),
        bold: Some(face(bold)),
        italic: Some(face(italic)),
        bold_italic: Some(face(bold)),
    }
}

/// The built-in families with their identifiers, parsed once.
pub fn families() -> &'static [(i32, FontFamily<'static>)] {
    static FAMILIES: OnceLock<Vec<(i32, FontFamily<'static>)>> = OnceLock::new();
    FAMILIES.get_or_init(|| {
        vec![
            (SMALL, FontFamily::new(face(font_bytes!("small")))),
            (UI, FontFamily { bold: Some(face(font_bytes!("ui_bold"))), ..FontFamily::new(face(font_bytes!("ui"))) }),
            (
                READER_XSMALL,
                reader(
                    font_bytes!("reader_xsmall"),
                    font_bytes!("reader_xsmall_bold"),
                    font_bytes!("reader_xsmall_italic"),
                ),
            ),
            (
                READER_SMALL,
                reader(
                    font_bytes!("reader_small"),
                    font_bytes!("reader_small_bold"),
                    font_bytes!("reader_small_italic"),
                ),
            ),
            (
                READER_MEDIUM,
                reader(
                    font_bytes!("reader_medium"),
                    font_bytes!("reader_medium_bold"),
                    font_bytes!("reader_medium_italic"),
                ),
            ),
            (
                READER_LARGE,
                reader(
                    font_bytes!("reader_large"),
                    font_bytes!("reader_large_bold"),
                    font_bytes!("reader_large_italic"),
                ),
            ),
        ]
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Style;

    #[test]
    fn all_builtin_fonts_parse() {
        let families = families();
        assert_eq!(families.len(), 6);
        for (id, family) in families {
            for style in [Style::Regular, Style::Bold, Style::Italic, Style::BoldItalic] {
                let font = family.font(style);
                assert!(font.glyph(u32::from(b'A')).is_some(), "font {id} {style:?} has no 'A'");
                assert!(font.glyph(0x416).is_some(), "font {id} {style:?} has no Cyrillic");
            }
        }
    }

    #[test]
    fn reader_fonts_are_antialiased_and_ui_fonts_are_not() {
        for (id, family) in families() {
            let expected = !matches!(*id, UI | SMALL);
            assert_eq!(family.regular.is_two_bit(), expected, "font {id}");
        }
    }
}
