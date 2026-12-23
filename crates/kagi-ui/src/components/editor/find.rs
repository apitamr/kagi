//! The find and replace bar (Cmd/Ctrl+F, Cmd+Alt+F / Ctrl+H); works in Vim mode too, alongside `/`.

use std::ops::Range;

use gpui::{
    AnyElement, Context, Entity, Focusable, IntoElement, SharedString, Subscription, Window, div,
    prelude::*, px,
};
use regex::{Regex, RegexBuilder};

use super::{CloseFind, Editor, FindNext, FindPrev, ToggleReplace, doc::Selection};
use crate::{Button, InputEvent, Sizable, TextInput, icon::IconName, theme::ActiveTheme};

const MATCH_LIMIT: usize = 10_000;

#[allow(clippy::struct_excessive_bools)] // Independent toggles.
pub(super) struct FindBar {
    query: Entity<TextInput>,
    replacement: Entity<TextInput>,
    show_replace: bool,
    pub(super) case_sensitive: bool,
    pub(super) whole_word: bool,
    pub(super) regex: bool,
    /// The query compiled with the options; `None` when empty or invalid.
    compiled: Option<Regex>,
    invalid: bool,
    /// Every match, for the text version in `matches_version`.
    matches: Vec<Range<usize>>,
    matches_version: Option<usize>,
    /// What "Replace all" last did, shown until the query changes.
    replaced: Option<usize>,
    _subscriptions: Vec<Subscription>,
}

impl FindBar {
    #[cfg(test)]
    pub(super) fn query_input(&self) -> Entity<TextInput> {
        self.query.clone()
    }

    #[cfg(test)]
    pub(super) fn replacement_input(&self) -> Entity<TextInput> {
        self.replacement.clone()
    }

    fn compile(&mut self, query: &str) {
        self.replaced = None;
        self.matches_version = None;
        if query.is_empty() {
            self.compiled = None;
            self.invalid = false;
            return;
        }
        let pattern = if self.regex {
            query.to_owned()
        } else {
            regex::escape(query)
        };
        let pattern = if self.whole_word {
            format!(r"\b(?:{pattern})\b")
        } else {
            pattern
        };
        self.compiled = RegexBuilder::new(&pattern)
            .case_insensitive(!self.case_sensitive)
            .multi_line(true)
            .build()
            .ok();
        self.invalid = self.compiled.is_none();
    }
}

impl Editor {
    /// Opens the find bar (with replace when `replace`), seeded with a one-line selection, and focuses its query.
    pub(super) fn open_find(&mut self, replace: bool, window: &mut Window, cx: &mut Context<Self>) {
        let selected = self.doc.buffer.slice(self.doc.sel.range()).to_owned();
        let seed = (!selected.is_empty() && !selected.contains('\n')).then_some(selected);
        if self.find.is_none() {
            let query = cx.new(|cx| TextInput::new(window, cx).placeholder("Find").small());
            let replacement =
                cx.new(|cx| TextInput::new(window, cx).placeholder("Replace").small());
            let subscriptions = vec![
                cx.subscribe_in(&query, window, |this, _, event: &InputEvent, window, cx| {
                    match event {
                        InputEvent::Change(text) => {
                            let text = text.clone();
                            if let Some(find) = &mut this.find {
                                find.compile(&text);
                            }
                            this.find_from_cursor(cx);
                        }
                        InputEvent::Submit(_) => this.find_step(true, window, cx),
                        _ => {}
                    }
                }),
                cx.subscribe_in(
                    &replacement,
                    window,
                    |this, _, event: &InputEvent, window, cx| {
                        if let InputEvent::Submit(_) = event {
                            this.replace_one(window, cx);
                        }
                    },
                ),
            ];
            self.find = Some(FindBar {
                query,
                replacement,
                show_replace: replace,
                case_sensitive: false,
                whole_word: false,
                regex: false,
                compiled: None,
                invalid: false,
                matches: Vec::new(),
                matches_version: None,
                replaced: None,
                _subscriptions: subscriptions,
            });
        }
        let Some(find) = &mut self.find else {
            return;
        };
        find.show_replace |= replace;
        let query = find.query.clone();
        if let Some(seed) = seed {
            query.update(cx, |input, cx| input.set_text(seed, cx));
        }
        window.focus(&query.focus_handle(cx), cx);
        cx.notify();
    }

    /// Closes the find bar and returns focus to the text.
    pub(super) fn close_find(
        &mut self,
        _: &CloseFind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.find = None;
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    /// Whether one of the find bar's inputs has focus.
    pub(super) fn find_focused(&self, window: &Window, cx: &gpui::App) -> bool {
        self.find.as_ref().is_some_and(|find| {
            find.query.focus_handle(cx).is_focused(window)
                || find.replacement.focus_handle(cx).is_focused(window)
        })
    }

    /// The find bar's pattern, for highlighting matches.
    pub(super) fn find_regex(&self) -> Option<Regex> {
        self.find.as_ref()?.compiled.clone()
    }

    /// Every match of the find bar's query (recomputed after edits).
    pub(super) fn find_matches(&mut self) -> &[Range<usize>] {
        let version = self.doc.version;
        let Some(find) = &mut self.find else {
            return &[];
        };
        if find.matches_version != Some(version) {
            find.matches = find.compiled.as_ref().map_or_else(Vec::new, |regex| {
                regex
                    .find_iter(self.doc.buffer.text())
                    .map(|m| m.range())
                    .filter(|range| !range.is_empty())
                    .take(MATCH_LIMIT)
                    .collect()
            });
            find.matches_version = Some(version);
        }
        &find.matches
    }

    /// Index of the match the selection is on (in Vim mode, the one the cursor is at the start of).
    fn current_match(&mut self) -> Option<usize> {
        let sel = self.doc.sel.range();
        let caret = sel.is_empty().then_some(sel.start);
        self.find_matches()
            .iter()
            .position(|m| *m == sel || Some(m.start) == caret)
    }

    /// The current match's range, outlined while the bar is open.
    pub(super) fn current_find_range(&mut self) -> Option<Range<usize>> {
        let ix = self.current_match()?;
        self.find_matches().get(ix).cloned()
    }

    fn select_match(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        self.doc.others.clear();
        self.doc.reveal(range.start);
        if let Some(vim) = &mut self.vim {
            vim.click(&mut self.doc, range.start);
        } else {
            self.doc.sel = Selection {
                anchor: range.start,
                head: range.end,
            };
        }
        self.autoscroll = Some(super::Autoscroll::Fit);
        self.restart_blink(cx);
    }

    fn find_from_cursor(&mut self, cx: &mut Context<Self>) {
        let from = self.doc.sel.range().start;
        let found = {
            let matches = self.find_matches();
            matches
                .iter()
                .find(|m| m.start >= from)
                .or(matches.first())
                .cloned()
        };
        if let Some(range) = found {
            self.select_match(range, cx);
        }
        cx.notify();
    }

    /// Next (or previous) match from the selection, wrapping around.
    pub(super) fn find_step(&mut self, forward: bool, _: &mut Window, cx: &mut Context<Self>) {
        let at = self.doc.sel.range().start;
        let found = {
            let matches = self.find_matches();
            if forward {
                matches.iter().find(|m| m.start > at).or(matches.first())
            } else {
                matches
                    .iter()
                    .rev()
                    .find(|m| m.start < at)
                    .or(matches.last())
            }
            .cloned()
        };
        if let Some(range) = found {
            self.select_match(range, cx);
        }
        cx.notify();
    }

    pub(super) fn find_next(&mut self, _: &FindNext, window: &mut Window, cx: &mut Context<Self>) {
        if self.find.is_some() {
            self.find_step(true, window, cx);
        }
    }

    pub(super) fn find_prev(&mut self, _: &FindPrev, window: &mut Window, cx: &mut Context<Self>) {
        if self.find.is_some() {
            self.find_step(false, window, cx);
        }
    }

    pub(super) fn toggle_replace(
        &mut self,
        _: &ToggleReplace,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_find(true, window, cx);
    }

    /// In regex mode `$1` and `${name}` expand to the match's groups.
    fn replacement_for(&self, range: &Range<usize>, cx: &Context<Self>) -> Option<String> {
        let find = self.find.as_ref()?;
        let with = find.replacement.read(cx).text().to_string();
        if !find.regex {
            return Some(with);
        }
        let regex = find.compiled.as_ref()?;
        let text = self.doc.buffer.text();
        let caps = regex.captures_at(text, range.start)?;
        let mut out = String::new();
        caps.expand(&with, &mut out);
        Some(out)
    }

    /// Replaces the selected match, then moves to the next one.
    pub(super) fn replace_one(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self
            .current_match()
            .filter(|_| !self.doc.sel.is_empty() || self.vim.is_some())
        {
            let range = self.find_matches()[ix].clone();
            if let Some(with) = self.replacement_for(&range, cx) {
                self.edit(cx, |doc| {
                    doc.edit(range.clone(), &with);
                    doc.set_cursor(range.start + with.len());
                });
            }
        }
        self.find_step(true, window, cx);
    }

    /// Replaces every match as one undo step.
    pub(super) fn replace_all(&mut self, cx: &mut Context<Self>) {
        let matches = self.find_matches().to_vec();
        let replacements: Vec<Option<String>> = matches
            .iter()
            .map(|range| self.replacement_for(range, cx))
            .collect();
        self.edit(cx, |doc| {
            doc.begin();
            for (range, with) in matches.iter().zip(&replacements).rev() {
                if let Some(with) = with {
                    doc.edit(range.clone(), with);
                }
            }
            doc.end();
        });
        if let Some(find) = &mut self.find {
            find.replaced = Some(matches.len());
        }
        cx.notify();
    }

    pub(super) fn toggle_option(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut FindBar)) {
        let Some(find) = &mut self.find else {
            return;
        };
        f(find);
        let query = find.query.read(cx).text().to_string();
        find.compile(&query);
        self.find_from_cursor(cx);
    }

    #[allow(clippy::too_many_lines)] // Two rows of controls.
    pub(super) fn render_find_bar(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let current = self.find.is_some().then(|| self.current_match()).flatten();
        let total = self.find_matches().len();
        let find = self.find.as_ref()?;
        let c = cx.theme().colors;
        let size = self.size;
        let status: SharedString = if find.invalid {
            "Invalid pattern".into()
        } else if let Some(count) = find.replaced {
            format!("Replaced {count}").into()
        } else if find.compiled.is_none() {
            SharedString::default()
        } else if total == 0 {
            "No results".into()
        } else {
            let limit = if total >= MATCH_LIMIT { "+" } else { "" };
            match current {
                Some(ix) => format!("{} of {total}{limit}", ix + 1).into(),
                None => format!("{total}{limit} matches").into(),
            }
        };
        let toggle = |id: &'static str, label: &'static str, on: bool, tip: &'static str| {
            let button = Button::new(id).label(label).small().tooltip(tip);
            if on {
                button.secondary()
            } else {
                button.ghost()
            }
        };
        let row = || div().flex().items_center().gap(size.gap());
        let find_row = row()
            .child(div().w(px(240.)).child(find.query.clone()))
            .child(
                toggle("find-case", "Aa", find.case_sensitive, "Match case").on_click(cx.listener(
                    |this, _, _, cx| {
                        this.toggle_option(cx, |f| f.case_sensitive = !f.case_sensitive);
                    },
                )),
            )
            .child(
                toggle("find-word", "ab", find.whole_word, "Whole word").on_click(cx.listener(
                    |this, _, _, cx| {
                        this.toggle_option(cx, |f| f.whole_word = !f.whole_word);
                    },
                )),
            )
            .child(
                toggle("find-regex", ".*", find.regex, "Regular expression").on_click(cx.listener(
                    |this, _, _, cx| {
                        this.toggle_option(cx, |f| f.regex = !f.regex);
                    },
                )),
            )
            .child(
                Button::new("find-prev")
                    .icon(IconName::ArrowUp)
                    .ghost()
                    .small()
                    .tooltip("Previous match")
                    .on_click(cx.listener(|this, _, window, cx| this.find_step(false, window, cx))),
            )
            .child(
                Button::new("find-next")
                    .icon(IconName::ArrowDown)
                    .ghost()
                    .small()
                    .tooltip("Next match")
                    .on_click(cx.listener(|this, _, window, cx| this.find_step(true, window, cx))),
            )
            .child(
                div()
                    .pl(size.gap())
                    .text_size(size.text_size() * 0.9)
                    .text_color(if find.invalid {
                        c.destructive
                    } else {
                        c.muted_foreground
                    })
                    .child(status),
            )
            .child(div().flex_1())
            .child(
                Button::new("find-close")
                    .icon(IconName::X)
                    .ghost()
                    .small()
                    .tooltip("Close")
                    .on_click(
                        cx.listener(|this, _, window, cx| this.close_find(&CloseFind, window, cx)),
                    ),
            );
        let replace_row = find.show_replace.then(|| {
            row()
                .child(div().w(px(240.)).child(find.replacement.clone()))
                .child(
                    Button::new("replace-one")
                        .label("Replace")
                        .ghost()
                        .small()
                        .on_click(cx.listener(|this, _, window, cx| this.replace_one(window, cx))),
                )
                .child(
                    Button::new("replace-all")
                        .label("All")
                        .ghost()
                        .small()
                        .on_click(cx.listener(|this, _, _, cx| this.replace_all(cx))),
                )
        });
        Some(
            div()
                .id("find-bar")
                .key_context("EditorFind")
                .flex()
                .flex_none()
                .flex_col()
                .gap(size.gap())
                .p(size.gap())
                .border_b_1()
                .border_color(c.border)
                .bg(c.muted)
                .on_action(
                    cx.listener(|this, _: &super::FindPrevFromInput, window, cx| {
                        this.find_step(false, window, cx);
                    }),
                )
                .child(find_row)
                .children(replace_row)
                .into_any_element(),
        )
    }
}
