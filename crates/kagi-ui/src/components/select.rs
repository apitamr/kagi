/*!
 * Select and combobox: pick one value (or several) from a list, optionally
 * grouped and searchable.
 */

use std::{rc::Rc, sync::Arc};

use gpui::{
    AnyElement, App, ClickEvent, ElementId, Entity, Focusable as _, FontWeight, IntoElement,
    KeyBinding, Pixels, SharedString, Subscription, Window, div, prelude::*, px,
};

use crate::{
    components::{InputEvent, TextInput},
    icon::{Icon, IconName},
    overlay::{
        Confirm, Dismiss, PopupAlign, PopupState, PopupTrigger, SelectNext, SelectPrev,
        render_layer, render_trigger, step, use_popup_state,
    },
    styled::{DISABLED_OPACITY, Disableable, FocusRingExt, ScrollContainExt, Sizable, StyledExt},
    theme::{ActiveTheme, Radius, Size, scaled},
};

/**
 * Key context of a searchable select's popup. The shared popup context
 * binds Space to confirm, which would stop spaces reaching the search field.
 */
pub(super) const COMBOBOX_CONTEXT: &str = "Combobox";

/// How wide a menu grows for its labels before it cuts them, at scale 1.
const MAX_WIDTH: f32 = 320.;

pub(crate) fn init(cx: &mut App) {
    /*
     * The search field binds up/down/enter itself. These bindings match at
     * the same depth and are registered after `input::init`, so they win.
     */
    for ctx in [COMBOBOX_CONTEXT, "Combobox > TextInput"] {
        cx.bind_keys([
            KeyBinding::new("escape", Dismiss, Some(ctx)),
            KeyBinding::new("down", SelectNext, Some(ctx)),
            KeyBinding::new("up", SelectPrev, Some(ctx)),
            KeyBinding::new("enter", Confirm, Some(ctx)),
        ]);
    }
}

type ChangeHandler = Rc<dyn Fn(&SharedString, &mut Window, &mut App)>;
type OpenHandler = Rc<dyn Fn(&mut Window, &mut App)>;
type ValuesHandler = Rc<dyn Fn(&[SharedString], &mut Window, &mut App)>;
type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// One option of a [`Select`].
#[derive(Debug, Clone)]
pub struct SelectItem {
    value: SharedString,
    label: SharedString,
    selected_label: Option<SharedString>,
    description: Option<SharedString>,
    group: Option<SharedString>,
    disabled: bool,
}

impl SelectItem {
    /**
     * Creates an option. `value` identifies it in `on_change`; `label` is
     * what the user sees.
     */
    #[must_use]
    pub fn new(value: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
            selected_label: None,
            description: None,
            group: None,
            disabled: false,
        }
    }

    /**
     * Heading the option is listed under. Options of one group are shown
     * together, groups in the order of their first option (or best match).
     */
    #[must_use]
    pub fn group(mut self, group: impl Into<SharedString>) -> Self {
        self.group = Some(group.into());
        self
    }

    /**
     * What the closed select shows once this option is picked, in place of
     * its label: for a label that only reads whole under its group's
     * heading (a schema, shown with its connection).
     */
    #[must_use]
    pub fn selected_label(mut self, label: impl Into<SharedString>) -> Self {
        self.selected_label = Some(label.into());
        self
    }

    /// A second, muted line under the label.
    #[must_use]
    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// Greys the option out and skips it in keyboard navigation.
    #[must_use]
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// The value passed to `on_change`.
    pub fn value(&self) -> &SharedString {
        &self.value
    }

    /// The visible label.
    pub fn label(&self) -> &SharedString {
        &self.label
    }

    /// What the closed select shows while this option is picked.
    pub fn shown_when_selected(&self) -> &SharedString {
        self.selected_label.as_ref().unwrap_or(&self.label)
    }

    /// The optional description.
    pub fn description_text(&self) -> Option<&SharedString> {
        self.description.as_ref()
    }

    /// The group heading, if any.
    pub fn group_name(&self) -> Option<&SharedString> {
        self.group.as_ref()
    }
}

/**
 * A button that opens a list of options and shows the chosen one.
 * Controlled: pass the current `value` and update it in `on_change`.
 *
 * With [`Self::searchable`] it becomes a combobox: the popup starts with a
 * search field that filters options by their label.
 *
 * For several values, use [`Self::values`] and [`Self::on_values_change`]
 * instead of `value`/`on_change`: options then toggle and the popup stays
 * open.
 *
 * ```ignore
 * Select::new("framework")
 *     .placeholder("Select a framework")
 *     .items([SelectItem::new("next", "Next.js"), SelectItem::new("remix", "Remix")])
 *     .value(self.framework.clone())
 *     .on_change(cx.listener(|this, value, _, cx| {
 *         this.framework = Some(value.clone());
 *         cx.notify();
 *     }))
 *     .searchable(true)
 * ```
 */
#[derive(IntoElement)]
#[allow(clippy::struct_excessive_bools)] // Independent builder flags.
pub struct Select {
    id: ElementId,
    items: Vec<SelectItem>,
    value: Option<SharedString>,
    /// `Some` in multi-select mode.
    values: Option<Vec<SharedString>>,
    placeholder: SharedString,
    width: Pixels,
    size: Size,
    disabled: bool,
    searchable: bool,
    search_placeholder: SharedString,
    empty_text: SharedString,
    note: Option<SharedString>,
    accepts_typed: bool,
    on_open: Option<OpenHandler>,
    on_change: Option<ChangeHandler>,
    on_values_change: Option<ValuesHandler>,
}

impl Select {
    /// Creates an empty select. `id` must be unique among its siblings.
    #[must_use]
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            items: Vec::new(),
            value: None,
            values: None,
            placeholder: "Select…".into(),
            width: px(200.),
            size: Size::default(),
            disabled: false,
            searchable: false,
            search_placeholder: "Search…".into(),
            empty_text: "No results.".into(),
            note: None,
            accepts_typed: false,
            on_open: None,
            on_change: None,
            on_values_change: None,
        }
    }

    /// Adds options.
    #[must_use]
    pub fn items(mut self, items: impl IntoIterator<Item = SelectItem>) -> Self {
        self.items.extend(items);
        self
    }

    /// The selected value (`None` shows the placeholder).
    #[must_use]
    pub fn value(mut self, value: Option<impl Into<SharedString>>) -> Self {
        self.value = value.map(Into::into);
        self
    }

    /// The selected values; switches the select to multi-select mode.
    #[must_use]
    pub fn values(mut self, values: impl IntoIterator<Item = impl Into<SharedString>>) -> Self {
        self.values = Some(values.into_iter().map(Into::into).collect());
        self
    }

    /**
     * Multi-select: called with the new selected values (in option order)
     * each time one is toggled. The popup stays open.
     */
    #[must_use]
    pub fn on_values_change(
        mut self,
        handler: impl Fn(&[SharedString], &mut Window, &mut App) + 'static,
    ) -> Self {
        self.values.get_or_insert_with(Vec::new);
        self.on_values_change = Some(Rc::new(handler));
        self
    }

    /// Shown in the trigger while nothing is selected.
    #[must_use]
    pub fn placeholder(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    /// Width of the trigger; the popup is at least as wide (default 200px).
    #[must_use]
    pub fn width(mut self, width: Pixels) -> Self {
        self.width = width;
        self
    }

    /// Called with the chosen option's value. The popup closes first.
    #[must_use]
    pub fn on_change(
        mut self,
        handler: impl Fn(&SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_change = Some(Rc::new(handler));
        self
    }

    /// Adds a search field to the popup (a combobox).
    #[must_use]
    pub fn searchable(mut self, searchable: bool) -> Self {
        self.searchable = searchable;
        self
    }

    /**
     * Placeholder of the search field. Read when the field is first
     * created, so later changes don't apply.
     */
    #[must_use]
    pub fn search_placeholder(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.search_placeholder = placeholder.into();
        self
    }

    /// Shown when no option matches (default "No results.").
    #[must_use]
    pub fn empty_text(mut self, text: impl Into<SharedString>) -> Self {
        self.empty_text = text.into();
        self
    }

    /// A muted line under the options, whatever matches: that more are loading, or why there are none.
    #[must_use]
    pub fn note(mut self, note: Option<SharedString>) -> Self {
        self.note = note;
        self
    }

    /**
     * Offers what is typed in the search field as an option of its own, after the matches, when
     * no option has that value: for a list that may not be whole.
     */
    #[must_use]
    pub fn accepts_typed(mut self, accepts_typed: bool) -> Self {
        self.accepts_typed = accepts_typed;
        self
    }

    /// Called as the popup opens, for options that are only loaded once wanted.
    #[must_use]
    pub fn on_open(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_open = Some(Rc::new(handler));
        self
    }
}

impl Sizable for Select {
    fn with_size(mut self, size: Size) -> Self {
        self.size = size;
        self
    }
}

impl Disableable for Select {
    fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

/**
 * The combobox filter: indices of `items` matching `query`, best first.
 *
 * Order: label prefix, then a word prefix, then anywhere in the label, then
 * anywhere in the description or group name. Case-insensitive; an empty query matches
 * everything.
 */
fn select_matches(items: &[SelectItem], query: &str) -> Vec<usize> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return (0..items.len()).collect();
    }
    let mut ranked: Vec<(u8, usize)> = items
        .iter()
        .enumerate()
        .filter_map(|(ix, item)| {
            let label = item.label.to_lowercase();
            let tier = if label.starts_with(&query) {
                0
            } else if label
                .split(|c: char| !c.is_alphanumeric())
                .any(|word| word.starts_with(&query))
            {
                1
            } else if label.contains(&query) {
                2
            } else if [&item.description, &item.group]
                .into_iter()
                .flatten()
                .any(|text| text.to_lowercase().contains(&query))
            {
                3
            } else {
                return None;
            };
            Some((tier, ix))
        })
        .collect();
    // Stable: equal tiers keep the caller's order.
    ranked.sort_by_key(|&(tier, _)| tier);
    ranked.into_iter().map(|(_, ix)| ix).collect()
}

/**
 * Reorders `order` so each group's options are adjacent. Groups appear in
 * the order of their first option in `order`; order within a group is kept.
 */
fn group_together(items: &[SelectItem], order: &[usize]) -> Vec<usize> {
    let mut groups: Vec<Option<&SharedString>> = Vec::new();
    for &ix in order {
        let group = items[ix].group.as_ref();
        if !groups.contains(&group) {
            groups.push(group);
        }
    }
    groups
        .into_iter()
        .flat_map(|group| {
            order
                .iter()
                .copied()
                .filter(move |&ix| items[ix].group.as_ref() == group)
        })
        .collect()
}

fn toggled(
    items: &[SelectItem],
    current: &[SharedString],
    value: &SharedString,
) -> Vec<SharedString> {
    items
        .iter()
        .filter(|item| current.contains(&item.value) != (&item.value == value))
        .map(|item| item.value.clone())
        .collect()
}

#[derive(Clone)]
enum Pick {
    Single(Option<ChangeHandler>),
    Multi(
        Rc<Vec<SelectItem>>,
        Rc<Vec<SharedString>>,
        Option<ValuesHandler>,
    ),
}

impl Pick {
    fn pick(
        &self,
        popup: &Entity<PopupState>,
        value: &SharedString,
        window: &mut Window,
        cx: &mut App,
    ) {
        match self {
            Self::Single(on_change) => choose(popup, value, on_change.as_ref(), window, cx),
            Self::Multi(items, current, on_change) => {
                if let Some(handler) = on_change {
                    handler(&toggled(items, current, value), window, cx);
                }
            }
        }
    }
}

pub(super) struct SearchState {
    pub(super) input: Entity<TextInput>,
    was_open: bool,
    /// Just opened: for a list that starts at the chosen row to scroll to it.
    pub(super) reveal: bool,
    _subscriptions: [Subscription; 2],
}

pub(super) fn use_search_state(
    id: &ElementId,
    popup: &Entity<PopupState>,
    placeholder: SharedString,
    size: Size,
    window: &mut Window,
    cx: &mut App,
) -> Entity<SearchState> {
    let key = ElementId::NamedChild(Arc::new(id.clone()), "search".into());
    let popup = popup.clone();
    window.use_keyed_state(key, cx, move |window, cx| {
        let input = cx.new(|cx| {
            TextInput::new(window, cx)
                .placeholder(placeholder)
                .with_size(size)
                .prefix_icon(IconName::Search)
        });
        let typed = cx.subscribe_in(&input, window, {
            let popup = popup.clone();
            move |_: &mut SearchState, _, event: &InputEvent, _, cx| {
                if let InputEvent::Change(_) = event {
                    // A new query means a new list: highlight its first row.
                    popup.update(cx, |p, cx| {
                        p.highlighted = None;
                        cx.notify();
                    });
                    cx.notify();
                }
            }
        });
        // Each opening starts with an empty search.
        let closed = cx.observe_in(&popup, window, |this: &mut SearchState, popup, _, cx| {
            let open = popup.read(cx).open;
            if this.was_open && !open && !this.input.read(cx).text().is_empty() {
                this.input.update(cx, |input, cx| input.set_text("", cx));
            }
            this.reveal |= open && !this.was_open;
            this.was_open = open;
        });
        SearchState {
            input,
            was_open: false,
            reveal: false,
            _subscriptions: [typed, closed],
        }
    })
}

/// Closes the popup, then reports the chosen value.
fn choose(
    popup: &Entity<PopupState>,
    value: &SharedString,
    on_change: Option<&ChangeHandler>,
    window: &mut Window,
    cx: &mut App,
) {
    popup.update(cx, |p, cx| p.close(window, cx));
    if let Some(handler) = on_change {
        handler(value, window, cx);
    }
}

impl RenderOnce for Select {
    #[allow(clippy::too_many_lines)] // One popup: rows, status line and key handlers.
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let popup = use_popup_state(&self.id, window, cx);
        let search = self.searchable.then(|| {
            let search = use_search_state(
                &self.id,
                &popup,
                self.search_placeholder.clone(),
                self.size,
                window,
                cx,
            );
            let focus = search.read(cx).input.focus_handle(cx);
            popup.update(cx, |p, _| p.initial_focus = Some(focus));
            search
        });

        let is_selected = |item: &SelectItem| match &self.values {
            Some(values) => values.contains(&item.value),
            None => self.value.as_ref() == Some(&item.value),
        };
        let labels: Vec<&str> = self
            .items
            .iter()
            .filter(|item| is_selected(item))
            .map(|item| item.shown_when_selected().as_ref())
            .collect();
        let label = (!labels.is_empty()).then(|| SharedString::from(labels.join(", ")));
        let trigger = render_trigger(
            SelectTrigger {
                id: ElementId::NamedChild(Arc::new(self.id.clone()), "trigger".into()),
                label,
                placeholder: self.placeholder.clone(),
                width: self.width,
                size: self.size,
                disabled: self.disabled,
                leading: None,
                icon: IconName::ChevronsUpDown,
                on_click: self.on_open.take().map(|on_open| -> ClickHandler {
                    let popup = popup.clone();
                    Rc::new(move |_, window, cx| {
                        if !popup.read(cx).open {
                            on_open(window, cx);
                        }
                    })
                }),
            },
            &popup,
        );
        let (open, highlighted) = {
            let p = popup.read(cx);
            (p.open, p.highlighted)
        };
        if !open {
            return div().child(trigger);
        }

        let query = search
            .as_ref()
            .map_or_default(|s| s.read(cx).input.read(cx).text().clone());
        let mut visible = group_together(&self.items, &select_matches(&self.items, &query));
        let typed = query.trim();
        if self.accepts_typed
            && !typed.is_empty()
            && !self.items.iter().any(|item| item.value == typed)
        {
            visible.push(self.items.len());
            let label = format!("Use “{typed}”");
            self.items.push(SelectItem::new(typed.to_owned(), label));
        }
        // Positions (into `visible`) that keyboard navigation may land on.
        let selectable: Rc<Vec<usize>> = Rc::new(
            visible
                .iter()
                .enumerate()
                .filter(|&(_, &ix)| !self.items[ix].disabled)
                .map(|(pos, _)| pos)
                .collect(),
        );
        // A combobox keeps its best match highlighted, so Enter picks it.
        let highlighted = highlighted.or_else(|| {
            self.searchable
                .then(|| selectable.first().copied())
                .flatten()
        });

        let theme = cx.theme();
        let c = theme.colors;
        let font_size_sm = theme.metrics.font_size_sm;
        let item_radius = theme.radius(Radius::Sm);
        let icon_size = self.size.icon_size();
        let values: Rc<Vec<SharedString>> = Rc::new(
            visible
                .iter()
                .map(|&ix| self.items[ix].value.clone())
                .collect(),
        );
        let pick = match &self.values {
            Some(values) => Pick::Multi(
                Rc::new(self.items.clone()),
                Rc::new(values.clone()),
                self.on_values_change.clone(),
            ),
            None => Pick::Single(self.on_change.clone()),
        };

        /*
         * Child index of each visible option, counting group headings, for
         * scrolling the highlighted one into view.
         */
        let mut child_ix: Vec<usize> = Vec::with_capacity(visible.len());
        let mut rows: Vec<AnyElement> = Vec::with_capacity(visible.len() + 4);
        let mut group: Option<&SharedString> = None;
        for (pos, &ix) in visible.iter().enumerate() {
            let item = &self.items[ix];
            if item.group.is_some() && (pos == 0 || item.group.as_ref() != group) {
                rows.push(
                    div()
                        .px_2()
                        .pt_2()
                        .pb_1()
                        .text_size(font_size_sm)
                        .text_color(c.muted_foreground)
                        .children(item.group.clone())
                        .into_any_element(),
                );
            }
            group = item.group.as_ref();
            child_ix.push(rows.len());
            rows.push({
                let is_highlighted = highlighted == Some(pos);
                let is_selected = is_selected(item);
                let fg = if is_highlighted {
                    c.accent_foreground
                } else {
                    c.popover_foreground
                };
                let hover_popup = popup.clone();
                let click_popup = popup.clone();
                let value = item.value.clone();
                let pick = pick.clone();
                div()
                    .id(pos)
                    .flex()
                    .items_center()
                    .gap_2()
                    .min_h(px(28.))
                    .px_2()
                    .py_1()
                    .rounded(item_radius)
                    .text_color(fg)
                    .when(is_highlighted, |this| this.bg(c.element_selected))
                    .when(item.disabled, |this| this.opacity(DISABLED_OPACITY))
                    .when(!item.disabled, |this| {
                        this.cursor_pointer()
                            .on_hover(move |hovered, _, cx| {
                                if *hovered {
                                    hover_popup.update(cx, |p, cx| {
                                        p.highlighted = Some(pos);
                                        cx.notify();
                                    });
                                }
                            })
                            .on_click(move |_, window, cx| {
                                pick.pick(&click_popup, &value, window, cx);
                            })
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .debug_selector(|| format!("option-{ix}"))
                                    .truncate()
                                    .child(item.label.clone()),
                            )
                            .children(item.description.clone().map(|description| {
                                div()
                                    .text_size(font_size_sm)
                                    .text_color(if is_highlighted {
                                        c.accent_foreground
                                    } else {
                                        c.muted_foreground
                                    })
                                    .child(description)
                            })),
                    )
                    .child(div().flex_none().size(icon_size).when(is_selected, |this| {
                        this.child(Icon::new(IconName::Check).color(fg))
                    }))
                    .into_any_element()
            });
        }
        let child_ix = Rc::new(child_ix);

        let status = self
            .note
            .clone()
            .or_else(|| visible.is_empty().then(|| self.empty_text.clone()));
        let status = status.map(|status| {
            div()
                .px_2()
                .py_1p5()
                .text_size(font_size_sm)
                .text_color(c.muted_foreground)
                .child(status)
        });

        let scroll = popup.read(cx).scroll.clone();
        let input = search.as_ref().map(|s| s.read(cx).input.clone());
        let min_width = popup.read(cx).trigger_bounds.size.width.max(self.width);
        let max_width = min_width.max(scaled(MAX_WIDTH));
        // As wide as its longest label from the start, so searching doesn't resize it.
        let longest = self
            .items
            .iter()
            .map(|item| &item.label)
            .max_by_key(|label| label.chars().count())
            .cloned();
        let sizer = div()
            .h_0()
            .overflow_hidden()
            .flex()
            .gap_2()
            .px_3()
            .whitespace_nowrap()
            .children(longest)
            .child(div().flex_none().size(icon_size));
        let (next_popup, prev_popup, confirm_popup) = (popup.clone(), popup.clone(), popup.clone());
        let (next_scroll, prev_scroll) = (scroll.clone(), scroll.clone());
        let next_selectable = selectable.clone();
        let (next_child, prev_child) = (child_ix.clone(), child_ix.clone());
        let confirm_selectable = selectable.clone();
        let searchable = self.searchable;

        let list = move |panel: gpui::Stateful<gpui::Div>| {
            panel
                .when(searchable, |this| this.key_context(COMBOBOX_CONTEXT))
                .min_w(min_width)
                .max_w(max_width)
                .flex()
                .flex_col()
                .on_action(move |_: &SelectNext, _, cx| {
                    next_popup.update(cx, |p, cx| {
                        let current = p.highlighted.or(highlighted);
                        p.highlighted = step(current, &next_selectable, true);
                        if let Some(pos) = p.highlighted {
                            next_scroll.scroll_to_item(next_child[pos]);
                        }
                        cx.notify();
                    });
                })
                .on_action(move |_: &SelectPrev, _, cx| {
                    prev_popup.update(cx, |p, cx| {
                        let current = p.highlighted.or(highlighted);
                        p.highlighted = step(current, &selectable, false);
                        if let Some(pos) = p.highlighted {
                            prev_scroll.scroll_to_item(prev_child[pos]);
                        }
                        cx.notify();
                    });
                })
                .on_action(move |_: &Confirm, window, cx| {
                    let pos = confirm_popup.read(cx).highlighted.or(highlighted);
                    if let Some(pos) = pos.filter(|pos| confirm_selectable.contains(pos)) {
                        pick.pick(&confirm_popup, &values[pos], window, cx);
                    }
                })
                .children(
                    input.map(|input| div().p_1().border_b_1().border_color(c.border).child(input)),
                )
                .child(
                    div()
                        .id("options")
                        .max_h(px(280.))
                        .overflow_y_scroll()
                        .contain_scroll(&scroll)
                        .p_1()
                        .children(rows),
                )
                .children(status)
                .child(sizer)
        };

        div()
            .child(trigger)
            .child(render_layer(&popup, PopupAlign::Start, list, cx))
    }
}

/**
 * The closed select: current label (or placeholder) and a chevron. Also
 * the trigger of the date and color pickers, with their own icon.
 */
#[derive(IntoElement)]
pub(crate) struct SelectTrigger {
    pub id: ElementId,
    pub label: Option<SharedString>,
    pub placeholder: SharedString,
    pub width: Pixels,
    pub size: Size,
    pub disabled: bool,
    /// Drawn before the label (e.g. a color swatch).
    pub leading: Option<AnyElement>,
    /// Drawn after the label.
    pub icon: IconName,
    pub on_click: Option<ClickHandler>,
}

impl PopupTrigger for SelectTrigger {
    fn on_trigger(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        let previous = self.on_click.take();
        self.on_click = Some(Rc::new(move |event, window, cx| {
            if let Some(previous) = &previous {
                previous(event, window, cx);
            }
            handler(event, window, cx);
        }));
        self
    }
}

impl RenderOnce for SelectTrigger {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let focus_handle = window
            .use_keyed_state(self.id.clone(), cx, |_, cx| cx.focus_handle())
            .read(cx)
            .clone();
        let c = cx.theme().colors;
        let has_value = self.label.is_some();
        let size = self.size;

        div()
            .id(self.id)
            .track_focus(&focus_handle.tab_stop(!self.disabled))
            .flex()
            .items_center()
            .justify_between()
            .gap(size.gap())
            .w(self.width)
            .control_size(size)
            .border_1()
            .border_color(c.input)
            .radius(Radius::Md, cx)
            .whitespace_nowrap()
            .focus_ring(cx)
            .when(self.disabled, |this| this.opacity(DISABLED_OPACITY))
            .when(!self.disabled, |this| {
                this.cursor_pointer()
                    .hover(move |s| s.bg(c.element_hover))
                    .when_some(self.on_click, |this, on_click| {
                        this.on_click(move |event, window, cx| on_click(event, window, cx))
                    })
            })
            .children(self.leading)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .when(has_value, |this| this.font_weight(FontWeight::MEDIUM))
                    .text_color(if has_value {
                        c.foreground
                    } else {
                        c.muted_foreground
                    })
                    .child(self.label.unwrap_or(self.placeholder)),
            )
            .child(
                Icon::new(self.icon)
                    .with_size(size)
                    .color(c.muted_foreground),
            )
    }
}

#[cfg(test)]
mod tests;
