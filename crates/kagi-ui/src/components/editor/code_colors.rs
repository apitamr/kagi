//! A piece of code colored as the editor colors it, for one shown elsewhere.

use std::ops::Range;

use gpui::{FontStyle, HighlightStyle};

use super::{Language, element::highlight_style, syntax::Syntax};
use crate::theme::Theme;

/// The syntax spans of one text: made once per text, as parsing isn't for every frame.
pub(crate) struct CodeColors {
    text: String,
    spans: Vec<super::syntax::Span>,
}

impl CodeColors {
    pub(crate) fn new(language: Language, text: &str) -> Self {
        Self {
            text: text.to_owned(),
            spans: Syntax::new(language, text).highlights(text, 0..text.len()),
        }
    }

    pub(crate) fn is_of(&self, text: &str) -> bool {
        self.text == text
    }

    pub(crate) fn styles(
        &self,
        theme: &Theme,
    ) -> impl Iterator<Item = (Range<usize>, HighlightStyle)> {
        self.spans.iter().map(|span| {
            let muted = theme.colors.muted_foreground;
            let (color, italic) = highlight_style(span.highlight, &theme.syntax, muted);
            let style = HighlightStyle {
                color: Some(color),
                font_style: italic.then_some(FontStyle::Italic),
                ..HighlightStyle::default()
            };
            (span.range.clone(), style)
        })
    }
}
