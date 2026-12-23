//! Theme picker: the chosen theme's name, which opens a searchable list of them beside a preview.

use std::{collections::HashMap, rc::Rc, sync::LazyLock};

use gpui::{
    AnyElement, App, ElementId, Entity, Focusable, FontWeight, Hsla, IntoElement, SharedString,
    Window, div, prelude::*, px,
};

use super::select::{COMBOBOX_CONTEXT, SearchState, SelectTrigger, use_search_state};
use crate::{
    icon::{Icon, IconName},
    overlay::{
        Confirm, PopupAlign, PopupState, SelectNext, SelectPrev, render_layer, render_trigger,
        step, use_popup_state,
    },
    styled::{ScrollContainExt, Sizable, StyledExt},
    theme::{
        AccentColor, ActiveTheme, BaseColor, Radius, Size, SyntaxColors, TerminalTheme,
        ThemeColors, ThemeMode, scaled,
    },
};

// At scale 1, as the rest of the sizes here.
const TRIGGER_WIDTH: f32 = 240.;
const LIST_WIDTH: f32 = 230.;
const PREVIEW_WIDTH: f32 = 330.;
const PANEL_HEIGHT: f32 = 300.;
const ROW_HEIGHT: f32 = 28.;
const DOT: f32 = 6.;

/// A theme, or the library's own look.
type Choice = Option<&'static TerminalTheme>;

// A reference, as `cx.listener` hands its handler `&E`.
#[allow(clippy::ref_option_ref)]
type ChangeHandler = Rc<dyn Fn(&Option<&'static TerminalTheme>, &mut Window, &mut App)>;

/// Picks the theme of one mode: Default (the library's own look) or one of
/// the [`TerminalTheme`]s of that mode. It shows the chosen one's
/// name, and opens a searchable list of them all beside a preview of the one under the pointer or
/// the arrow keys. Enter or a click picks, Escape closes.
///
/// Stateless and controlled: it shows [`Self::value`] and reports a pick
/// (`None` for Default). Rows have `debug_selector`s `<id>-theme-<ix>`,
/// Default first.
///
/// ```ignore
/// ThemePicker::new("dark-theme", ThemeMode::Dark)
///     .value(TerminalTheme::find("tokyo-night-storm"))
///     .on_change(|theme, window, cx| { /* save it */ })
/// ```
#[derive(IntoElement)]
pub struct ThemePicker {
    id: SharedString,
    mode: ThemeMode,
    value: Option<&'static TerminalTheme>,
    on_change: Option<ChangeHandler>,
}

impl ThemePicker {
    /// A picker of `mode`'s themes, on Default. `id` must be unique among siblings.
    #[must_use]
    pub fn new(id: impl Into<SharedString>, mode: ThemeMode) -> Self {
        Self {
            id: id.into(),
            mode,
            value: None,
            on_change: None,
        }
    }

    /// The chosen theme; `None` is Default.
    #[must_use]
    pub fn value(mut self, value: Option<&'static TerminalTheme>) -> Self {
        self.value = value;
        self
    }

    /// Called with the theme picked (`None` for Default).
    #[must_use]
    #[allow(clippy::ref_option_ref)] // As `cx.listener` hands it: `&E`.
    pub fn on_change(
        mut self,
        handler: impl Fn(&Option<&'static TerminalTheme>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_change = Some(Rc::new(handler));
        self
    }
}

#[derive(Clone, Copy)]
struct Preview {
    colors: ThemeColors,
    syntax: SyntaxColors,
}

impl Preview {
    fn of(choice: Choice, mode: ThemeMode) -> Self {
        /*
         * Worked out once: every row would otherwise redo the contrast math of
         * its whole theme on each frame the picker is open.
         */
        static ALL: LazyLock<HashMap<&'static str, Preview>> = LazyLock::new(|| {
            TerminalTheme::all()
                .iter()
                .map(|theme| (theme.id, Preview::terminal(theme)))
                .collect()
        });
        match choice {
            Some(theme) => ALL
                .get(theme.id)
                .copied()
                .unwrap_or_else(|| Self::terminal(theme)),
            None => Self {
                colors: ThemeColors::new(mode, BaseColor::default(), AccentColor::default()),
                syntax: match mode {
                    ThemeMode::Light => SyntaxColors::light(),
                    ThemeMode::Dark => SyntaxColors::dark(),
                },
            },
        }
    }

    fn terminal(theme: &TerminalTheme) -> Self {
        Self {
            colors: theme.theme_colors(),
            syntax: theme.syntax(),
        }
    }

    /// The theme in a chip: its background with four of its hues on it.
    fn chip(&self, cx: &App) -> gpui::Div {
        let hues = [
            self.syntax.keyword,
            self.syntax.function,
            self.syntax.string,
            self.syntax.number,
        ];
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(scaled(2.))
            .px(scaled(5.))
            .h(scaled(16.))
            .radius(Radius::Sm, cx)
            .border_1()
            .border_color(cx.theme().colors.border)
            .bg(self.colors.background)
            .children(hues.map(|hue| div().size(scaled(DOT)).radius(Radius::Full, cx).bg(hue)))
    }

    /// A query over its rows as the theme `name` draws them.
    fn sample(&self, name: &'static str, cx: &App) -> gpui::Div {
        let (c, s) = (self.colors, self.syntax);
        let line = |words: &[(&'static str, Hsla)]| {
            div().flex().whitespace_nowrap().children(
                words
                    .iter()
                    .map(|(word, color)| div().text_color(*color).child(*word)),
            )
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .radius(Radius::Md, cx)
            .border_1()
            .border_color(c.border)
            .bg(c.background)
            .text_color(c.foreground)
            .text_size(Size::XSmall.text_size())
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_between()
                    .h(scaled(34.))
                    .px_3()
                    // Inside the frame's rounded corners, which clip nothing.
                    .rounded_t(cx.theme().radius(Radius::Md) - px(1.))
                    .border_b_1()
                    .border_color(c.border)
                    .bg(c.chrome)
                    .child(div().font_weight(FontWeight::MEDIUM).child(name))
                    .child(
                        div()
                            .px_2()
                            .py_0p5()
                            .radius(Radius::Md, cx)
                            .bg(c.primary)
                            .text_color(c.primary_foreground)
                            .child("Run"),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .gap_1()
                    .px_3()
                    .font_mono(cx)
                    .child(line(&[("-- This week's big orders", s.comment)]))
                    .child(line(&[
                        ("SELECT ", s.keyword),
                        ("city, ", c.foreground),
                        ("sum", s.function),
                        ("(total)", c.foreground),
                    ]))
                    .child(line(&[("FROM ", s.keyword), ("orders", c.foreground)]))
                    .child(line(&[
                        ("WHERE ", s.keyword),
                        ("total > ", c.foreground),
                        ("100", s.number),
                        (" AND ", s.keyword),
                        ("paid = ", c.foreground),
                        ("'yes'", s.string),
                    ]))
                    .child(line(&[("GROUP BY ", s.keyword), ("city;", c.foreground)])),
            )
            .child(self.sample_rows(cx))
    }

    /// The query's answer, its first row picked.
    fn sample_rows(&self, cx: &App) -> gpui::Div {
        let c = self.colors;
        let row = |cells: [(&'static str, Hsla); 3]| {
            let widths = [40., 130., 110.];
            div()
                .flex()
                .items_center()
                .h(scaled(22.))
                .px_3()
                .border_b_1()
                .border_color(c.border)
                .children(cells.into_iter().zip(widths).map(|((text, color), width)| {
                    div().w(scaled(width)).text_color(color).child(text)
                }))
        };
        div()
            .flex_none()
            .font_mono(cx)
            .border_t_1()
            .border_color(c.border)
            .child(
                row([
                    ("#", c.muted_foreground),
                    ("city", c.foreground),
                    ("sum", c.foreground),
                ])
                .bg(c.panel),
            )
            .child(
                row([
                    ("1", c.accent_foreground),
                    ("Oslo", c.accent_foreground),
                    ("1,840.50", c.accent_foreground),
                ])
                .bg(c.accent),
            )
            .child(
                row([
                    ("2", c.muted_foreground),
                    ("Jakarta", c.foreground),
                    ("962.00", c.foreground),
                ])
                .border_b_0(),
            )
    }
}

fn name_of(choice: Choice) -> &'static str {
    choice.map_or("Default", |theme| theme.name)
}

impl RenderOnce for ThemePicker {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let element_id = ElementId::from(self.id.clone());
        let popup = use_popup_state(&element_id, window, cx);
        let search = use_search_state(
            &element_id,
            &popup,
            "Search themes".into(),
            Size::Small,
            window,
            cx,
        );
        let focus = search.read(cx).input.focus_handle(cx);
        popup.update(cx, |p, _| p.initial_focus = Some(focus));
        let trigger = SelectTrigger {
            id: ElementId::NamedChild(element_id.into(), "button".into()),
            label: Some(name_of(self.value).into()),
            placeholder: SharedString::default(),
            width: scaled(TRIGGER_WIDTH),
            size: Size::Small,
            disabled: false,
            leading: Some(
                Preview::of(self.value, self.mode)
                    .chip(cx)
                    .into_any_element(),
            ),
            icon: IconName::ChevronsUpDown,
            on_click: None,
        };
        let panel = popup
            .read(cx)
            .open
            .then(|| self.render_panel(&popup, &search, cx));
        div().child(render_trigger(trigger, &popup)).children(panel)
    }
}

impl ThemePicker {
    /// The mode's themes whose name has `query` in it, Default first.
    fn choices(&self, query: &str) -> Rc<[Choice]> {
        let query = query.to_lowercase();
        let themes = TerminalTheme::all()
            .iter()
            .filter(|theme| theme.mode == self.mode);
        std::iter::once(None)
            .chain(themes.map(Some))
            .filter(|choice| name_of(*choice).to_lowercase().contains(&query))
            .collect()
    }

    fn render_panel(
        &self,
        popup: &Entity<PopupState>,
        search: &Entity<SearchState>,
        cx: &mut App,
    ) -> AnyElement {
        let input = search.read(cx).input.clone();
        let choices = self.choices(input.read(cx).text());
        let chosen = choices.iter().position(|choice| *choice == self.value);
        let at = popup.read(cx).highlighted.or(chosen).unwrap_or(0);
        let scroll = popup.read(cx).scroll.clone();
        if search.read(cx).reveal {
            scroll.scroll_to_item(at);
            search.update(cx, |search, _| search.reveal = false);
        }
        let shown = choices.get(at).copied();
        let pick = {
            let (popup, choices, on_change) =
                (popup.clone(), choices.clone(), self.on_change.clone());
            Rc::new(move |ix: usize, window: &mut Window, cx: &mut App| {
                let Some(choice) = choices.get(ix) else {
                    return;
                };
                popup.update(cx, |p, cx| p.close(window, cx));
                if let Some(on_change) = &on_change {
                    on_change(choice, window, cx);
                }
            })
        };
        let rows: Vec<_> = choices
            .iter()
            .enumerate()
            .map(|(ix, choice)| self.row(ix, *choice, ix == at, popup, pick.clone(), cx))
            .collect();
        let steps = |forward: bool| {
            let (popup, scroll, count) = (popup.clone(), scroll.clone(), choices.len());
            move |cx: &mut App| {
                let all: Vec<usize> = (0..count).collect();
                popup.update(cx, |p, cx| {
                    p.highlighted = step(Some(at), &all, forward);
                    if let Some(ix) = p.highlighted {
                        scroll.scroll_to_item(ix);
                    }
                    cx.notify();
                });
            }
        };
        let (next, previous) = (steps(true), steps(false));
        let c = cx.theme().colors;
        let list = div()
            .flex_none()
            .w(scaled(LIST_WIDTH))
            .flex()
            .flex_col()
            .border_r_1()
            .border_color(c.border)
            .child(div().p_2().child(input))
            .child(
                div()
                    .id("themes")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .contain_scroll(&scroll)
                    .px_2()
                    .pb_2()
                    .children(rows),
            );
        let preview = div()
            .w(scaled(PREVIEW_WIDTH))
            .p_3()
            .map(|this| match shown {
                Some(choice) => {
                    this.child(Preview::of(choice, self.mode).sample(name_of(choice), cx))
                }
                None => this.child(
                    div()
                        .text_xs()
                        .text_color(c.muted_foreground)
                        .child("No theme has that name"),
                ),
            });
        render_layer(
            popup,
            PopupAlign::Start,
            move |panel| {
                panel
                    .key_context(COMBOBOX_CONTEXT)
                    .h(scaled(PANEL_HEIGHT))
                    .flex()
                    .on_action(move |_: &SelectNext, _, cx| next(cx))
                    .on_action(move |_: &SelectPrev, _, cx| previous(cx))
                    .on_action(move |_: &Confirm, window, cx| pick(at, window, cx))
                    .child(list)
                    .child(preview)
            },
            cx,
        )
        .into_any_element()
    }

    /// One theme of the list: the pointer over it previews it, a click picks it.
    fn row(
        &self,
        ix: usize,
        choice: Choice,
        highlighted: bool,
        popup: &Entity<PopupState>,
        pick: Rc<impl Fn(usize, &mut Window, &mut App) + 'static>,
        cx: &App,
    ) -> AnyElement {
        let c = cx.theme().colors;
        let selector = format!("{}-theme-{ix}", self.id);
        let popup = popup.clone();
        div()
            .id(ix)
            .debug_selector(move || selector)
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .h(scaled(ROW_HEIGHT))
            .px_2()
            .radius(Radius::Md, cx)
            .text_size(Size::Small.text_size())
            .cursor_pointer()
            .when(highlighted, |this| this.bg(c.element_selected))
            // Not on hover: rows scrolling under a still pointer would take the arrow keys' place.
            .on_mouse_move(move |_, _, cx| {
                if !highlighted {
                    popup.update(cx, |p, cx| {
                        p.highlighted = Some(ix);
                        cx.notify();
                    });
                }
            })
            .on_click(move |_, window, cx| pick(ix, window, cx))
            .child(Preview::of(choice, self.mode).chip(cx))
            .child(div().flex_1().min_w_0().truncate().child(name_of(choice)))
            .when(choice == self.value, |this| {
                this.child(Icon::new(IconName::Check).xsmall().color(c.foreground))
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc};

    use gpui::{Context, Modifiers, Render, TestAppContext, VisualTestContext};

    use super::*;

    struct Host {
        value: Option<&'static TerminalTheme>,
        picks: Rc<RefCell<Vec<Option<&'static str>>>>,
    }

    #[allow(clippy::ref_option_ref)] // As `cx.listener` hands the pick: `&E`.
    impl Render for Host {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let picks = self.picks.clone();
            div().size_full().child(
                ThemePicker::new("dark", ThemeMode::Dark)
                    .value(self.value)
                    .on_change(cx.listener(
                        move |this, theme: &Option<&'static TerminalTheme>, _, cx| {
                            picks.borrow_mut().push(theme.map(|t| t.id));
                            this.value = *theme;
                            cx.notify();
                        },
                    )),
            )
        }
    }

    fn open_picker(cx: &mut VisualTestContext) {
        cx.simulate_click(gpui::point(px(20.), px(10.)), Modifiers::none());
        cx.run_until_parked();
        assert!(cx.debug_bounds("ui-popup").is_some(), "the list opened");
    }

    fn click(selector: &'static str, cx: &mut VisualTestContext) {
        let bounds = cx.debug_bounds(selector).expect(selector);
        cx.simulate_click(bounds.center(), Modifiers::none());
    }

    #[gpui::test]
    fn a_row_picks_its_theme_and_default_clears_it(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let picks = Rc::new(RefCell::new(Vec::new()));
        let (host, cx) = cx.add_window_view({
            let picks = picks.clone();
            move |_, _| Host { value: None, picks }
        });
        cx.run_until_parked();
        let open = |cx: &mut VisualTestContext| open_picker(cx);
        open(cx);
        let first_dark = TerminalTheme::all()
            .iter()
            .find(|theme| theme.mode == ThemeMode::Dark)
            .map(|theme| theme.id);
        click("dark-theme-1", cx);
        open(cx);
        click("dark-theme-0", cx);
        assert_eq!(*picks.borrow(), [first_dark, None]);
        host.read_with(cx, |host, _| assert_eq!(host.value, None));
    }

    #[gpui::test]
    fn typing_narrows_the_list_and_enter_picks(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let picks = Rc::new(RefCell::new(Vec::new()));
        let (_, cx) = cx.add_window_view({
            let picks = picks.clone();
            move |_, _| Host { value: None, picks }
        });
        cx.run_until_parked();
        open_picker(cx);
        cx.simulate_input("tokyo night storm");
        cx.run_until_parked();
        assert!(cx.debug_bounds("dark-theme-1").is_none(), "narrowed");
        cx.simulate_keystrokes("enter");
        assert_eq!(*picks.borrow(), [Some("tokyo-night-storm")]);
    }

    #[gpui::test]
    fn the_arrows_walk_the_themes_from_the_chosen_one(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let picks = Rc::new(RefCell::new(Vec::new()));
        let dark: Vec<_> = TerminalTheme::all()
            .iter()
            .filter(|theme| theme.mode == ThemeMode::Dark)
            .collect();
        let value = Some(dark[2]);
        let (_, cx) = cx.add_window_view({
            let picks = picks.clone();
            move |_, _| Host { value, picks }
        });
        cx.run_until_parked();
        open_picker(cx);
        cx.simulate_keystrokes("down down up enter");
        assert_eq!(*picks.borrow(), [Some(dark[3].id)]);
    }

    struct Pair;

    impl Render for Pair {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let picker = |id: &'static str, mode| {
                div()
                    .debug_selector(move || format!("{id}-picker"))
                    .child(ThemePicker::new(id, mode))
            };
            div()
                .flex()
                .items_start()
                .child(picker("light", ThemeMode::Light))
                .child(picker("dark", ThemeMode::Dark))
        }
    }

    #[gpui::test]
    fn each_of_two_side_by_side_opens(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let (_, cx) = cx.add_window_view(|_, _| Pair);
        cx.run_until_parked();
        for (picker, card) in [
            ("light-picker", "light-theme-0"),
            ("dark-picker", "dark-theme-0"),
        ] {
            click(picker, cx);
            cx.run_until_parked();
            assert!(cx.debug_bounds(card).is_some(), "{picker} opened");
            cx.simulate_keystrokes("escape");
            cx.run_until_parked();
        }
    }
}
