/*!
 * JSON drawn as coloured lines, whole: a small value (a document in a
 * card) shown inline where a [`super::ValueView`] would be a pane.
 */

use std::ops::Range;

use gpui::{
    App, Entity, HighlightStyle, IntoElement, RenderOnce, SharedString, StyledText, Window, div, px,
};

use super::{LINE_HEIGHT, json, select::TextSelection};
use crate::{prelude::*, theme::ActiveTheme};

/**
 * Lines of pretty-printed JSON (as [`super::pretty_json`] writes it) in
 * the theme's syntax colours. They are a [`TextSelection`]'s, drawn inside
 * its [`TextSelection::area`], so a selection runs from one text to the next.
 */
#[derive(IntoElement)]
pub struct JsonText {
    selection: Entity<TextSelection>,
    lines: Range<usize>,
}

impl JsonText {
    /// `lines` of what `selection` selects from.
    #[must_use]
    pub fn new(selection: &Entity<TextSelection>, lines: Range<usize>) -> Self {
        Self {
            selection: selection.clone(),
            lines,
        }
    }
}

/// A JSON token's colour, `None` for spaces.
fn token_color(token: json::Token, cx: &App) -> Option<gpui::Hsla> {
    let syntax = cx.theme().syntax;
    match token {
        json::Token::Key => Some(syntax.property),
        json::Token::String => Some(syntax.string),
        json::Token::Number => Some(syntax.number),
        json::Token::Literal => Some(syntax.constant),
        json::Token::Punctuation => Some(syntax.punctuation),
        json::Token::Space => None,
    }
}

/// `text` in its `tokens`' colours.
pub(super) fn styled(
    text: SharedString,
    tokens: &[(Range<usize>, json::Token)],
    cx: &App,
) -> StyledText {
    let highlights = tokens.iter().filter_map(|(range, token)| {
        let style = HighlightStyle {
            color: Some(token_color(*token, cx)?),
            ..HighlightStyle::default()
        };
        Some((range.clone(), style))
    });
    StyledText::new(text).with_highlights(highlights)
}

impl RenderOnce for JsonText {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self { selection, lines } = self;
        div()
            .flex()
            .flex_col()
            .min_w_0()
            .children(lines.filter_map(|ix| {
                let text = selection.read(cx).line_text(ix)?;
                let tokens = json::tokens(&text);
                let text = styled(text, &tokens, cx);
                let line = div()
                    .min_h(px(LINE_HEIGHT))
                    .flex()
                    .items_center()
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .child(TextSelection::line(&selection, ix, text, window, cx));
                Some(line)
            }))
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Context, Modifiers, MouseButton, Render, point};

    use super::*;

    #[gpui::test]
    fn a_selection_runs_over_several_texts(cx: &mut gpui::TestAppContext) {
        struct Cards(Entity<TextSelection>, Vec<Range<usize>>);
        impl Render for Cards {
            fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                TextSelection::area(&self.0, |_, _| {}, cx)
                    .size_full()
                    .text_size(px(12.))
                    .children(
                        self.1
                            .iter()
                            .map(|lines| JsonText::new(&self.0, lines.clone())),
                    )
            }
        }
        cx.update(crate::init);
        let (_, cx) = cx.add_window_view(|_, cx| {
            let selection = cx.new(TextSelection::new);
            let texts = ["{\n  \"a\": 1\n}", "{\n  \"b\": 2\n}"];
            let spans = selection.update(cx, |selection, _| selection.set_texts(texts));
            assert_eq!(spans, [0..3, 3..6]);
            Cards(selection, spans)
        });
        cx.run_until_parked();
        let (from, to) = (point(px(0.), px(25.)), point(px(400.), px(85.)));
        cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
        cx.simulate_keystrokes("secondary-c");
        let copied = cx.read_from_clipboard().and_then(|item| item.text());
        assert_eq!(copied.as_deref(), Some("  \"a\": 1\n}\n{\n  \"b\": 2"));
    }
}
