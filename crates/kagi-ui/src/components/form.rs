//! Form and Field: label, description and error layout around any control.

#[cfg(test)]
mod tests;
mod validate;

use std::rc::Rc;

use gpui::{
    AnyElement, App, Div, ElementId, FontWeight, IntoElement, Pixels, SharedString, Window, div,
    prelude::*, relative,
};

pub use self::validate::Rule;
use crate::{
    components::Button,
    icon::{Icon, IconName},
    styled::{DISABLED_OPACITY, Disableable, Sizable, StyledExt},
    theme::{ActiveTheme, Radius, Size},
};

/// A settings row's line height, tighter than running text's.
const ROW_LINE: f32 = 1.4;

type OnReset = Rc<dyn Fn(&mut Window, &mut App)>;

/// Where a [`Field`]'s label goes.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
enum Layout {
    /// Above the control.
    #[default]
    Stacked,
    /// In a column of this width to the left of the control.
    Beside(Pixels),
    /// A settings row; the reset icon goes before the control, so the controls line up.
    Row,
}

/**
 * One labelled control: the label (with a required marker), the control,
 * a line of help under it and, when something is wrong, the error with a
 * red outline around the control. It works around any element: a
 * `TextInput`, `Select`, `Switch`, or a row of several.
 *
 * Stateless: you decide when an error shows (on blur, on submit) and pass
 * it in; [`Rule::first_error`] turns rules into the message.
 *
 * ```ignore
 * Field::new(self.email.clone())
 *     .label("Email")
 *     .required(true)
 *     .description("We only use it to send receipts.")
 *     .error(self.email_error.clone())
 * ```
 */
#[derive(IntoElement)]
pub struct Field {
    control: AnyElement,
    label: Option<SharedString>,
    description: Option<SharedString>,
    error: Option<SharedString>,
    required: bool,
    disabled: bool,
    outline: bool,
    layout: Layout,
    reset: Option<(ElementId, OnReset)>,
}

impl Field {
    /// A field around `control`.
    #[must_use]
    pub fn new(control: impl IntoElement) -> Self {
        Self {
            control: control.into_any_element(),
            label: None,
            description: None,
            error: None,
            required: false,
            disabled: false,
            outline: true,
            layout: Layout::default(),
            reset: None,
        }
    }

    /// The label.
    #[must_use]
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Help under the control.
    #[must_use]
    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// The error to show, or `None` for none. It replaces the description.
    #[must_use]
    pub fn error(mut self, error: Option<impl Into<SharedString>>) -> Self {
        self.error = error.map(Into::into);
        self
    }

    /// Marks the field as required with a `*` after the label.
    #[must_use]
    pub fn required(mut self, required: bool) -> Self {
        self.required = required;
        self
    }

    /// Puts the label in a column `width` wide beside the control.
    #[must_use]
    pub fn label_width(mut self, width: Pixels) -> Self {
        self.layout = Layout::Beside(width);
        self
    }

    /**
     * A "Reset to default" icon right after the control, calling
     * `on_reset` when clicked. Give it only while the value differs from
     * its default; the control then takes its own width instead of the
     * row's.
     */
    #[must_use]
    pub fn reset(
        mut self,
        id: impl Into<ElementId>,
        on_reset: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.reset = Some((id.into(), Rc::new(on_reset)));
        self
    }

    /// Lays the field out as a settings row (see [`Form::rows`]).
    #[must_use]
    pub fn row(mut self) -> Self {
        self.layout = Layout::Row;
        self
    }

    /**
     * Skips the red outline an error draws around the control (for small
     * controls such as a checkbox, where it would surround the whole row).
     */
    #[must_use]
    pub fn no_outline(mut self) -> Self {
        self.outline = false;
        self
    }

    /// Whether every one of `words` (lowercase) is in the label or the description.
    fn matches(&self, words: &[String]) -> bool {
        holds(&[&self.label, &self.description], words)
    }
}

impl Disableable for Field {
    fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl RenderOnce for Field {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let c = theme.colors;
        let font_size = theme.metrics.font_size;
        let label = self.label.map(|text| {
            div()
                .debug_selector(|| "field-label".into())
                .flex()
                .gap_0p5()
                .text_size(font_size)
                .font_weight(FontWeight::MEDIUM)
                .text_color(c.foreground)
                .child(text)
                .when(self.required, |this| {
                    this.child(div().text_color(c.destructive).child("*"))
                })
        });
        let invalid = self.error.is_some();
        let own_width = self.reset.is_some() || self.layout == Layout::Row;
        let beside = matches!(self.layout, Layout::Beside(_));
        let control = div()
            .relative()
            // One lower than its label's line (a checkbox, swatches) is centred on it.
            .when(beside, |this| {
                this.flex()
                    .flex_col()
                    .justify_center()
                    .min_h(Size::Small.control_height())
            })
            .map(|this| {
                if own_width {
                    this.min_w_0()
                } else {
                    this.w_full()
                }
            })
            .child(self.control)
            .when(invalid && self.outline, |this| {
                // Over the control's own border; plain divs let clicks through.
                this.child(
                    div()
                        .debug_selector(|| "field-outline".into())
                        .absolute()
                        .inset_0()
                        .border_1()
                        .border_color(c.destructive)
                        .radius(Radius::Md, cx),
                )
            });
        let note = note(self.error, self.description, cx);
        if self.layout == Layout::Row {
            return row(label, control, note, self.reset, self.disabled);
        }
        let body = div()
            .flex()
            .flex_col()
            .gap_1p5()
            .flex_1()
            .min_w_0()
            .child(match self.reset {
                Some((id, on_reset)) => with_reset(control, id, on_reset),
                None => control.into_any_element(),
            })
            .children(note);
        div()
            .debug_selector(|| "field".into())
            .flex()
            .w_full()
            .when(self.disabled, |this| this.opacity(DISABLED_OPACITY))
            .map(|this| match self.layout {
                Layout::Stacked | Layout::Row => {
                    this.flex_col().gap_1p5().children(label).child(body)
                }
                Layout::Beside(width) => this
                    .gap_4()
                    .child(
                        // Level with the control's first line, however tall the control is.
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .w(width)
                            .h(Size::Small.control_height())
                            .children(label),
                    )
                    .child(body),
            })
            .into_any_element()
    }
}

/// Whether every one of `words` (lowercase) is somewhere in `texts`.
fn holds(texts: &[&Option<SharedString>], words: &[String]) -> bool {
    let texts: Vec<String> = texts
        .iter()
        .filter_map(|text| text.as_ref().map(|text| text.to_lowercase()))
        .collect();
    words
        .iter()
        .all(|word| texts.iter().any(|text| text.contains(word)))
}

/// The line under a control: what is wrong with it, else its help.
fn note(error: Option<SharedString>, description: Option<SharedString>, cx: &App) -> Option<Div> {
    let theme = cx.theme();
    let (c, small) = (theme.colors, theme.metrics.font_size_sm);
    match (error, description) {
        (Some(error), _) => Some(
            div()
                .debug_selector(|| "field-error".into())
                .flex()
                .items_start()
                .gap_1()
                .text_size(small)
                .text_color(c.destructive)
                .child(
                    Icon::new(IconName::CircleAlert)
                        .xsmall()
                        .color(c.destructive),
                )
                .child(error),
        ),
        (None, Some(text)) => Some(
            div()
                .debug_selector(|| "field-description".into())
                .text_size(small)
                .text_color(c.muted_foreground)
                .child(text),
        ),
        (None, None) => None,
    }
}

fn row(
    label: Option<impl IntoElement>,
    control: impl IntoElement,
    note: Option<impl IntoElement>,
    reset: Option<(ElementId, OnReset)>,
    disabled: bool,
) -> AnyElement {
    div()
        .debug_selector(|| "field".into())
        .flex()
        .items_center()
        .gap_4()
        .w_full()
        .px_3()
        .py_1p5()
        .when(disabled, |this| this.opacity(DISABLED_OPACITY))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .line_height(relative(ROW_LINE))
                .children(label)
                .children(note),
        )
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap_1()
                .children(reset.map(|(id, on_reset)| reset_button(id, on_reset)))
                .child(control),
        )
        .into_any_element()
}

fn reset_button(id: ElementId, on_reset: OnReset) -> impl IntoElement {
    div().debug_selector(|| "field-reset".into()).child(
        Button::new(id)
            .icon(IconName::Undo)
            .ghost()
            .xsmall()
            .tooltip("Reset to default")
            .on_click(move |_, window, cx| on_reset(window, cx)),
    )
}

fn with_reset(control: impl IntoElement, id: ElementId, on_reset: OnReset) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap_1()
        .w_full()
        .child(control)
        .child(reset_button(id, on_reset))
        .into_any_element()
}

enum Entry {
    Field(Field),
    Other(AnyElement),
}

enum Item {
    Entry(Entry),
    Group(FormGroup),
}

/**
 * A titled group of a [`Form`]'s fields, with a note under them. In a
 * [`Form::rows`] form its rows sit in a card under the title, as a
 * preference screen's groups do.
 *
 * ```ignore
 * Form::new()
 *     .rows()
 *     .group(
 *         FormGroup::new()
 *             .title("Theme")
 *             .field(Field::new(mode).label("Mode"))
 *             .field(Field::new(light).label("Light theme"))
 *             .description("Match the system follows macOS."),
 *     )
 * ```
 */
#[derive(Default)]
pub struct FormGroup {
    title: Option<SharedString>,
    description: Option<SharedString>,
    entries: Vec<Entry>,
}

impl FormGroup {
    /// An empty group.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The heading above the group.
    #[must_use]
    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// A note under the group, about all of its fields.
    #[must_use]
    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// Adds a field.
    #[must_use]
    pub fn field(mut self, field: Field) -> Self {
        self.entries.push(Entry::Field(field));
        self
    }

    /**
     * Adds anything else among the fields (in a rows form, a row of its
     * own in the card).
     */
    #[must_use]
    pub fn child(mut self, child: impl IntoElement) -> Self {
        self.entries.push(Entry::Other(child.into_any_element()));
        self
    }

    /// Only the fields holding `words`, or all of them where the title does; `None` with none left.
    fn matching(mut self, words: &[String]) -> Option<Self> {
        if !holds(&[&self.title], words) {
            self.entries
                .retain(|entry| matches!(entry, Entry::Field(field) if field.matches(words)));
        }
        (!self.entries.is_empty()).then_some(self)
    }

    fn render(self, lay_out: impl FnOnce(Vec<Entry>) -> AnyElement, cx: &App) -> AnyElement {
        let theme = cx.theme();
        let c = theme.colors;
        let small = |text: SharedString| {
            div()
                .px_3()
                .text_size(theme.metrics.font_size_sm)
                .text_color(c.muted_foreground)
                .child(text)
        };
        div()
            .debug_selector(|| "form-group".into())
            .flex()
            .flex_col()
            .gap_1p5()
            .children(self.title.map(|title| {
                small(title)
                    .debug_selector(|| "form-group-title".into())
                    .font_weight(FontWeight::MEDIUM)
            }))
            .child(lay_out(self.entries))
            .children(
                self.description
                    .map(|text| small(text).debug_selector(|| "form-group-description".into())),
            )
            .into_any_element()
    }
}

fn card(entries: Vec<Entry>, cx: &App) -> AnyElement {
    let c = cx.theme().colors;
    div()
        .debug_selector(|| "form-card".into())
        .flex()
        .flex_col()
        .overflow_hidden()
        .border_1()
        // A card's fill is close to `border`: the stronger line shows on it.
        .border_color(c.input)
        .radius(Radius::Xl, cx)
        .bg(c.card)
        .children(entries.into_iter().enumerate().map(|(ix, entry)| {
            div()
                .when(ix > 0, |this| this.border_t_1().border_color(c.input))
                .child(match entry {
                    Entry::Field(field) => field.row().into_any_element(),
                    Entry::Other(element) => element,
                })
        }))
        .into_any_element()
}

/// Fields in a row together share a card, each group gets its own, anything else stands alone.
fn cards(items: Vec<Item>, cx: &App) -> Vec<AnyElement> {
    let mut blocks = Vec::new();
    let mut fields = Vec::new();
    for item in items {
        let block = match item {
            Item::Entry(Entry::Field(field)) => {
                fields.push(Entry::Field(field));
                continue;
            }
            Item::Entry(Entry::Other(element)) => element,
            Item::Group(group) => group.render(|entries| card(entries, cx), cx),
        };
        if !fields.is_empty() {
            blocks.push(card(std::mem::take(&mut fields), cx));
        }
        blocks.push(block);
    }
    if !fields.is_empty() {
        blocks.push(card(fields, cx));
    }
    blocks
}

fn stacked(items: Vec<Item>, label_width: Option<Pixels>, cx: &App) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap_5()
        .children(items.into_iter().map(|item| match item {
            Item::Entry(Entry::Field(field)) => match label_width {
                Some(width) => field.label_width(width).into_any_element(),
                None => field.into_any_element(),
            },
            Item::Entry(Entry::Other(element)) => element,
            Item::Group(group) => group.render(
                |entries| {
                    stacked(
                        entries.into_iter().map(Item::Entry).collect(),
                        label_width,
                        cx,
                    )
                },
                cx,
            ),
        }))
        .into_any_element()
}

/**
 * A column of [`Field`]s with an optional title and description above and
 * a row of actions (Cancel, Save) at the bottom right. It lays things out;
 * the values and the validation stay with you.
 *
 * ```ignore
 * Form::new()
 *     .title("Profile")
 *     .description("Shown on your public page.")
 *     .label_width(px(120.))
 *     .field(Field::new(name_input).label("Name").required(true))
 *     .field(Field::new(bio_input).label("Bio"))
 *     .action(Button::new("cancel").label("Cancel").outline())
 *     .action(Button::new("save").label("Save"))
 * ```
 */
#[derive(IntoElement)]
pub struct Form {
    title: Option<SharedString>,
    description: Option<SharedString>,
    items: Vec<Item>,
    actions: Vec<AnyElement>,
    label_width: Option<Pixels>,
    rows: bool,
}

impl Default for Form {
    fn default() -> Self {
        Self::new()
    }
}

impl Form {
    /// An empty form.
    #[must_use]
    pub fn new() -> Self {
        Self {
            title: None,
            description: None,
            items: Vec::new(),
            actions: Vec::new(),
            label_width: None,
            rows: false,
        }
    }

    /// A heading above the fields.
    #[must_use]
    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// Text under the heading.
    #[must_use]
    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    /**
     * Puts every field's label in a column `width` wide beside its
     * control, so the controls line up. By default labels sit above.
     */
    #[must_use]
    pub fn label_width(mut self, width: Pixels) -> Self {
        self.label_width = Some(width);
        self
    }

    /**
     * Lays every field out as a settings row (label and description left, control at the right
     * end, its reset icon before it), the rows in cards: one per [`FormGroup`], and one
     * for fields added in a row outside a group. For preference screens.
     */
    #[must_use]
    pub fn rows(mut self) -> Self {
        self.rows = true;
        self
    }

    /// Adds a field.
    #[must_use]
    pub fn field(mut self, field: Field) -> Self {
        self.items.push(Item::Entry(Entry::Field(field)));
        self
    }

    /// Adds a titled group of fields.
    #[must_use]
    pub fn group(mut self, group: FormGroup) -> Self {
        self.items.push(Item::Group(group));
        self
    }

    /// Adds anything else between fields (a separator, a note).
    #[must_use]
    pub fn child(mut self, child: impl IntoElement) -> Self {
        self.items
            .push(Item::Entry(Entry::Other(child.into_any_element())));
        self
    }

    /**
     * Only the fields whose label or description holds every word of `query`, whatever its case,
     * and whole groups (or the whole form) whose title does; `None` with none left. For searching preferences.
     */
    #[must_use]
    pub fn matching(mut self, query: &str) -> Option<Self> {
        let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
        if holds(&[&self.title], &words) {
            return Some(self);
        }
        self.items = self
            .items
            .into_iter()
            .filter_map(|item| match item {
                Item::Group(group) => group.matching(&words).map(Item::Group),
                Item::Entry(Entry::Field(field)) => field
                    .matches(&words)
                    .then_some(Item::Entry(Entry::Field(field))),
                Item::Entry(Entry::Other(_)) => None,
            })
            .collect();
        (!self.items.is_empty()).then_some(self)
    }

    /// Adds a button to the row under the fields, after those before it.
    #[must_use]
    pub fn action(mut self, action: impl IntoElement) -> Self {
        self.actions.push(action.into_any_element());
        self
    }
}

impl RenderOnce for Form {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let c = theme.colors;
        let header = (self.title.is_some() || self.description.is_some()).then(|| {
            div()
                .flex()
                .flex_col()
                .gap_1()
                .children(self.title.map(|title| {
                    div()
                        .text_size(theme.metrics.font_size)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(c.foreground)
                        .child(title)
                }))
                .children(self.description.map(|text| {
                    div()
                        .text_size(theme.metrics.font_size_sm)
                        .text_color(c.muted_foreground)
                        .child(text)
                }))
        });
        let body = if self.rows {
            div()
                .flex()
                .flex_col()
                .gap_5()
                .children(cards(self.items, cx))
                .into_any_element()
        } else {
            stacked(self.items, self.label_width, cx)
        };
        div()
            .debug_selector(|| "form".into())
            .flex()
            .flex_col()
            .gap_5()
            .w_full()
            .children(header)
            .child(body)
            .when(!self.actions.is_empty(), |this| {
                this.child(div().flex().justify_end().gap_2().children(self.actions))
            })
    }
}
