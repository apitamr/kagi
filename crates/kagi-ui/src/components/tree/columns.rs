//! Extra columns of a [`Tree`](super::Tree), beside the tree itself.

use gpui::{Div, Pixels, SharedString, Styled, div, prelude::*};

/**
 * One column of a tree table. The first column is the tree itself; column
 * `n` shows an item's `n - 1`th cell ([`TreeItem::cells`](super::TreeItem::cells)).
 */
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeColumn {
    pub(super) title: SharedString,
    pub(super) width: Option<Pixels>,
    pub(super) end: bool,
}

impl TreeColumn {
    /// A column that shares the spare width with the other flexible ones.
    #[must_use]
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            width: None,
            end: false,
        }
    }

    /// A fixed width.
    #[must_use]
    pub fn width(mut self, width: Pixels) -> Self {
        self.width = Some(width);
        self
    }

    /// Aligns the cells to the right, e.g. for numbers.
    #[must_use]
    pub fn align_end(mut self) -> Self {
        self.end = true;
        self
    }

    /// The column's box, built here by the header and every row so they line up.
    pub(super) fn cell(&self) -> Div {
        div()
            .map(|this| match self.width {
                Some(width) => this.flex_none().w(width),
                None => this.flex_1(),
            })
            .min_w_0()
            .h_full()
            .flex()
            .items_center()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .when(self.end, Styled::justify_end)
    }
}
