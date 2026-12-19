//! A font family: a regular face and optional bold, italic and bold-italic faces.

use crate::epdfont::{EpdFont, Glyph};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Style {
    Regular,
    Bold,
    Italic,
    BoldItalic,
}

#[derive(Debug, Clone)]
pub struct FontFamily<'a> {
    pub regular: EpdFont<'a>,
    pub bold: Option<EpdFont<'a>>,
    pub italic: Option<EpdFont<'a>>,
    pub bold_italic: Option<EpdFont<'a>>,
}

impl<'a> FontFamily<'a> {
    pub fn new(regular: EpdFont<'a>) -> Self {
        Self { regular, bold: None, italic: None, bold_italic: None }
    }

    /// The face for a style. A missing face falls back: bold-italic to bold, then italic; any
    /// other missing face to regular.
    pub fn font(&self, style: Style) -> &EpdFont<'a> {
        let face = match style {
            Style::Regular => None,
            Style::Bold => self.bold.as_ref(),
            Style::Italic => self.italic.as_ref(),
            Style::BoldItalic => self.bold_italic.as_ref().or(self.bold.as_ref()).or(self.italic.as_ref()),
        };
        face.unwrap_or(&self.regular)
    }

    pub fn glyph(&self, cp: u32, style: Style) -> Option<Glyph> {
        self.font(style).glyph(cp)
    }

    /// Whether a read of the file of any face failed ([`EpdFont::read_failed`]): text drawn
    /// or measured with the family since may lack glyphs.
    pub fn read_failed(&self) -> bool {
        [Some(&self.regular), self.bold.as_ref(), self.italic.as_ref(), self.bold_italic.as_ref()]
            .into_iter()
            .flatten()
            .any(EpdFont::read_failed)
    }
}
