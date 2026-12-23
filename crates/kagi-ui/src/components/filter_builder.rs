/*!
 * `FilterBuilder`: edits a tree of conditions (column, operator, value)
 * joined by AND / OR groups, for filtering a result. The component only
 * edits; the app reads [`FilterBuilder::filter`] and turns it into SQL or
 * whatever its backend takes.
 */

use std::collections::HashMap;

use gpui::{
    AnyElement, App, Context, ElementId, Entity, EventEmitter, FocusHandle, Focusable, IntoElement,
    Rems, Render, SharedString, Subscription, Window, div, prelude::*, px,
};

use super::{Button, InputEvent, Select, SelectItem, TextInput};
use crate::{
    icon::IconName,
    styled::{Disableable, Sizable},
    theme::{ActiveTheme, Size},
};

mod model;

pub use self::model::{
    Combinator, FilterColumn, FilterCondition, FilterGroup, FilterId, FilterKind, FilterModel,
    FilterNode, FilterOp,
};

/// In rems (52px at the design scale) so it grows with the UI scale, like the text.
const JOIN_WIDTH: Rems = Rems(3.25);
/// Width of the bar's Clear and Apply, kept free on the other rows (116px at the design scale).
const BAR_ACTIONS_WIDTH: Rems = Rems(7.25);

/// Events a [`FilterBuilder`] emits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FilterEvent {
    /**
     * The tree changed (a row added or removed, a column, operator or
     * value edited). Read it with [`FilterBuilder::filter`].
     */
    Change,
    /// Apply was pressed, or Enter in a value box.
    Apply,
}

struct Boxes {
    value: Entity<TextInput>,
    upper: Entity<TextInput>,
    _subscriptions: [Subscription; 2],
}

/**
 * A tree of filter conditions being edited. Stateful: create with
 * `cx.new`, subscribe to [`FilterEvent`], and read the result with
 * [`Self::filter`].
 *
 * ```ignore
 * let builder = cx.new(|cx| {
 *     FilterBuilder::new(
 *         vec![
 *             FilterColumn::new("name", FilterKind::Text),
 *             FilterColumn::new("age", FilterKind::Number),
 *         ],
 *         cx,
 *     )
 * });
 * cx.subscribe(&builder, |this, builder, event: &FilterEvent, cx| {
 *     if *event == FilterEvent::Apply {
 *         this.run(builder.read(cx).filter());
 *     }
 * })
 * ```
 */
pub struct FilterBuilder {
    model: FilterModel,
    boxes: HashMap<FilterId, Boxes>,
    size: Size,
    flat: bool,
    focus_handle: FocusHandle,
}

impl FilterBuilder {
    /// An empty builder over `columns`.
    #[must_use]
    pub fn new(columns: Vec<FilterColumn>, cx: &mut Context<Self>) -> Self {
        Self {
            model: FilterModel::new(columns),
            boxes: HashMap::new(),
            size: Size::Small,
            flat: false,
            focus_handle: cx.focus_handle(),
        }
    }

    /**
     * Lays the builder out as a filter bar: one row per condition, each led by how it joins the
     * row before (AND binding tighter than OR, as in SQL), no groups. Clearing applies at once
     * and leaves one empty row to type in.
     */
    #[must_use]
    pub fn flat(mut self, flat: bool) -> Self {
        self.flat = flat;
        self
    }

    /**
     * Adds a filled-in condition to the top group (a column, its operator
     * and the value, as if typed) and returns its id; `None` for a column
     * the builder doesn't have.
     */
    pub fn push_condition(
        &mut self,
        column: &str,
        op: FilterOp,
        value: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<FilterId> {
        self.model.column(column)?;
        let root = self.model.root().id();
        let id = self.model.add_condition(root)?;
        self.model.set_column(id, column);
        self.model.set_op(id, op);
        let value = value.into();
        let (input, _) = self.boxes_for(id, window, cx);
        // The box reports the text back, which sets the model's value.
        input.update(cx, |input, cx| input.set_text(value.clone(), cx));
        self.model.set_value(id, value);
        cx.emit(FilterEvent::Change);
        cx.notify();
        Some(id)
    }

    /**
     * Removes a condition (or a group, with what's in it); `false` when
     * there's none with that id.
     */
    pub fn remove(&mut self, id: FilterId, cx: &mut Context<Self>) -> bool {
        let removed = self.model.remove(id);
        if removed {
            self.boxes.remove(&id);
            cx.emit(FilterEvent::Change);
            cx.notify();
        }
        removed
    }

    /// The tree as edited, including rows still being filled in.
    #[must_use]
    pub fn model(&self) -> &FilterModel {
        &self.model
    }

    /// The tree to filter with: complete conditions only, empty groups gone.
    #[must_use]
    pub fn filter(&self) -> FilterGroup {
        self.model.root().pruned()
    }

    /// Empties the tree.
    pub fn clear(&mut self, cx: &mut Context<Self>) {
        if self.model.root().children.is_empty() {
            return;
        }
        self.model.clear();
        cx.emit(FilterEvent::Change);
        cx.notify();
    }

    /// Puts the cursor in the first condition's value box, if there is one.
    pub fn focus_first_value(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.model.root().conditions().first().map(|c| c.id()) else {
            return;
        };
        let (value, _) = self.boxes_for(id, window, cx);
        value.read(cx).focus_handle(cx).focus(window, cx);
    }

    /// Sets the upper bound of `Between` condition `id`, in its box too.
    pub fn set_upper(
        &mut self,
        id: FilterId,
        value: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let value = value.into();
        let (_, upper) = self.boxes_for(id, window, cx);
        upper.update(cx, |input, cx| input.set_text(value.clone(), cx));
        self.edit(cx, |m| m.set_upper(id, value));
    }

    /// Sets how condition `id` joins the one before it in a filter bar.
    pub fn set_join(&mut self, id: FilterId, join: Combinator, cx: &mut Context<Self>) {
        self.edit(cx, |m| m.set_join(id, join));
    }

    /// Adds a condition to the top group and returns its id.
    pub fn add_condition(&mut self, cx: &mut Context<Self>) -> Option<FilterId> {
        let root = self.model.root().id();
        let id = self.model.add_condition(root)?;
        cx.emit(FilterEvent::Change);
        cx.notify();
        Some(id)
    }

    /// Runs `change` on the model; a `true` result is reported as a change.
    fn edit(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut FilterModel) -> bool) {
        if change(&mut self.model) {
            cx.emit(FilterEvent::Change);
            cx.notify();
        }
    }

    fn boxes_for(
        &mut self,
        id: FilterId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Entity<TextInput>, Entity<TextInput>) {
        if let Some(boxes) = self.boxes.get(&id) {
            return (boxes.value.clone(), boxes.upper.clone());
        }
        let size = self.size;
        let make = |placeholder: &'static str, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| {
                TextInput::new(window, cx)
                    .placeholder(placeholder)
                    .with_size(size)
            })
        };
        let value = make("Value", window, cx);
        let upper = make("Upper bound", window, cx);
        let listen = |input: &Entity<TextInput>, upper: bool, cx: &mut Context<Self>| {
            cx.subscribe(input, move |this, _, event: &InputEvent, cx| match event {
                InputEvent::Change(text) => this.edit(cx, |m| {
                    if upper {
                        m.set_upper(id, text.clone())
                    } else {
                        m.set_value(id, text.clone())
                    }
                }),
                InputEvent::Submit(_) => cx.emit(FilterEvent::Apply),
                InputEvent::Focus | InputEvent::Blur => {}
            })
        };
        let subscriptions = [listen(&value, false, cx), listen(&upper, true, cx)];
        self.boxes.insert(
            id,
            Boxes {
                value: value.clone(),
                upper: upper.clone(),
                _subscriptions: subscriptions,
            },
        );
        (value, upper)
    }

    fn render_group(
        &mut self,
        group: &FilterGroup,
        root: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = cx.theme().colors;
        let size = self.size;
        let gid = group.id();
        let key = u64::from(gid.index());
        let combine =
            |label: &'static str, which: Combinator, name: &'static str, cx: &mut Context<Self>| {
                let mut button = Button::new(ElementId::NamedInteger(name.into(), key))
                    .label(label)
                    .with_size(size);
                button = if group.combinator == which {
                    button.secondary()
                } else {
                    button.ghost()
                };
                div()
                    .debug_selector(move || format!("{name}-{key}"))
                    .child(button.on_click(cx.listener(move |this, _, _, cx| {
                        this.edit(cx, |m| m.set_combinator(gid, which));
                    })))
            };
        let and = combine("AND", Combinator::And, "filter-and", cx);
        let or = combine("OR", Combinator::Or, "filter-or", cx);
        let add = div()
            .debug_selector(move || format!("filter-add-{key}"))
            .child(
                Button::new(ElementId::NamedInteger("filter-add".into(), key))
                    .icon(IconName::Plus)
                    .label("Condition")
                    .outline()
                    .with_size(size)
                    .disabled(self.model.columns().is_empty())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.edit(cx, |m| m.add_condition(gid).is_some());
                    })),
            );
        let add_group = div()
            .debug_selector(move || format!("filter-add-group-{key}"))
            .child(
                Button::new(ElementId::NamedInteger("filter-add-group".into(), key))
                    .icon(IconName::Plus)
                    .label("Group")
                    .outline()
                    .with_size(size)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.edit(cx, |m| m.add_group(gid).is_some());
                    })),
            );
        let header = div()
            .flex()
            .items_center()
            .gap(size.gap())
            .child(and)
            .child(or)
            .child(div().flex_1())
            .child(add)
            .child(add_group)
            .when(!root, |this| this.child(self.remove_button(gid, cx)));
        let rows: Vec<AnyElement> = group
            .children
            .iter()
            .map(|child| match child {
                FilterNode::Condition(condition) => self.render_condition(condition, window, cx),
                FilterNode::Group(inner) => self.render_group(inner, false, window, cx),
            })
            .collect();
        let empty = group.children.is_empty().then(|| {
            div()
                .text_size(size.text_size())
                .text_color(c.muted_foreground)
                .child(if root {
                    "No conditions: every row passes."
                } else {
                    "Empty group."
                })
        });
        div()
            .flex()
            .flex_col()
            .gap(size.gap())
            .child(header)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(size.gap())
                    .pl(size.padding_x())
                    .ml(px(2.))
                    .border_l_1()
                    .border_color(c.border)
                    .children(empty)
                    .children(rows),
            )
            .into_any_element()
    }

    fn remove_button(&self, id: FilterId, cx: &mut Context<Self>) -> impl IntoElement {
        let key = u64::from(id.index());
        div()
            .debug_selector(move || format!("filter-remove-{key}"))
            .child(
                Button::new(ElementId::NamedInteger("filter-remove".into(), key))
                    .icon(IconName::Trash)
                    .ghost()
                    .with_size(self.size)
                    .tooltip("Remove")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.edit(cx, |m| m.remove(id));
                        // The row may have had the cursor: a bar keeps it.
                        if this.flat {
                            this.focus_first_value(window, cx);
                        }
                    })),
            )
    }

    fn add_after_button(&self, key: u64, cx: &mut Context<Self>) -> impl IntoElement {
        let root = self.model.root().id();
        div()
            .debug_selector(move || format!("filter-add-after-{key}"))
            .child(
                Button::new(ElementId::NamedInteger("filter-add-after".into(), key))
                    .icon(IconName::Plus)
                    .ghost()
                    .with_size(self.size)
                    .tooltip("Add a condition")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.edit(cx, |m| m.add_condition(root).is_some());
                    })),
            )
    }

    fn render_condition(
        &mut self,
        condition: &FilterCondition,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let size = self.size;
        let id = condition.id();
        let key = u64::from(id.index());
        let kind = self
            .model
            .column(&condition.column)
            .map_or(FilterKind::Text, |c| c.kind);
        let (value, upper) = self.boxes_for(id, window, cx);
        let this = cx.entity();
        let column_select = {
            let this = this.clone();
            Select::new(ElementId::NamedInteger("filter-column".into(), key))
                .items(
                    self.model
                        .columns()
                        .iter()
                        .map(|c| SelectItem::new(c.name.clone(), c.label.clone())),
                )
                .value(Some(condition.column.clone()))
                // Tables can have many columns: typing finds one.
                .searchable(true)
                .width(px(150.))
                .with_size(size)
                .on_change(move |name: &SharedString, _: &mut Window, cx: &mut App| {
                    let name = name.clone();
                    this.update(cx, |this, cx| this.edit(cx, |m| m.set_column(id, &name)));
                })
        };
        let op_select = Select::new(ElementId::NamedInteger("filter-op".into(), key))
            .items(
                kind.operators()
                    .iter()
                    .map(|op| SelectItem::new(op.key(), op.label())),
            )
            .value(Some(SharedString::from(condition.op.key())))
            .searchable(true)
            .width(px(160.))
            .with_size(size)
            .on_change(move |value: &SharedString, _: &mut Window, cx: &mut App| {
                if let Some(op) = FilterOp::from_key(value) {
                    this.update(cx, |this, cx| this.edit(cx, |m| m.set_op(id, op)));
                }
            });
        let operands = condition.op.operands();
        let c = cx.theme().colors;
        div()
            .flex()
            .items_center()
            .gap(size.gap())
            .child(
                div()
                    .debug_selector(move || format!("filter-column-{key}"))
                    .child(column_select),
            )
            .child(
                div()
                    .debug_selector(move || format!("filter-op-{key}"))
                    .child(op_select),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(size.gap())
                    .when(operands >= 1, |this| {
                        this.child(
                            div()
                                .debug_selector(move || format!("filter-value-{key}"))
                                .flex_1()
                                .min_w_0()
                                .child(value),
                        )
                    })
                    .when(operands == 2, |this| {
                        this.child(
                            div()
                                .text_size(size.text_size())
                                .text_color(c.muted_foreground)
                                .child("and"),
                        )
                        .child(
                            div()
                                .debug_selector(move || format!("filter-upper-{key}"))
                                .flex_1()
                                .min_w_0()
                                .child(upper),
                        )
                    }),
            )
            .child(self.remove_button(id, cx))
            .when(self.flat, |this| this.child(self.add_after_button(key, cx)))
            .into_any_element()
    }

    fn bar_actions(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let size = self.size;
        div()
            .w(BAR_ACTIONS_WIDTH)
            .flex()
            .flex_none()
            .justify_end()
            .items_center()
            .gap(size.gap())
            .child(
                div().debug_selector(|| "filter-clear".to_owned()).child(
                    Button::new("filter-clear")
                        .label("Clear")
                        .ghost()
                        .with_size(size)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.clear(cx);
                            this.add_condition(cx);
                            this.focus_first_value(window, cx);
                            cx.emit(FilterEvent::Apply);
                        })),
                ),
            )
            .child(
                div().debug_selector(|| "filter-apply".to_owned()).child(
                    Button::new("filter-apply")
                        .label("Apply")
                        .with_size(size)
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(FilterEvent::Apply))),
                ),
            )
    }

    fn render_flat(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let size = self.size;
        let root = self.model.root().clone();
        let gid = root.id();
        // A bar has no groups; one made elsewhere isn't shown.
        let conditions: Vec<FilterCondition> = root
            .children
            .iter()
            .filter_map(|child| match child {
                FilterNode::Condition(condition) => Some(condition.clone()),
                FilterNode::Group(_) => None,
            })
            .collect();
        let mut rows: Vec<AnyElement> = Vec::new();
        for (ix, condition) in conditions.iter().enumerate() {
            let join = self.join_cell(ix, condition, cx).into_any_element();
            let body = self.render_condition(condition, window, cx);
            // Clear and Apply end the first row; the others keep their width free, so rows line up.
            let end = if ix == 0 {
                self.bar_actions(cx).into_any_element()
            } else {
                div().w(BAR_ACTIONS_WIDTH).flex_none().into_any_element()
            };
            rows.push(
                div()
                    .flex()
                    .items_center()
                    .gap(size.gap())
                    .child(join)
                    .child(div().flex_1().min_w_0().child(body))
                    .child(end)
                    .into_any_element(),
            );
        }
        if rows.is_empty() {
            rows.push(
                div()
                    .flex()
                    .items_center()
                    .gap(size.gap())
                    .child(
                        div()
                            .flex_1()
                            .debug_selector(|| "filter-add-first".to_owned())
                            .child(
                                Button::new("filter-add-first")
                                    .icon(IconName::Plus)
                                    .label("Condition")
                                    .outline()
                                    .with_size(size)
                                    .disabled(self.model.columns().is_empty())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.edit(cx, |m| m.add_condition(gid).is_some());
                                    })),
                            ),
                    )
                    .child(self.bar_actions(cx))
                    .into_any_element(),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap(size.gap())
            .children(rows)
            .into_any_element()
    }

    fn join_cell(
        &self,
        ix: usize,
        condition: &FilterCondition,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let size = self.size;
        let cell = div().w(JOIN_WIDTH).flex_none();
        if ix == 0 {
            return cell
                .px(size.padding_x())
                .text_size(size.text_size())
                .text_color(cx.theme().colors.muted_foreground)
                .child("Where");
        }
        let (id, key) = (condition.id(), u64::from(condition.id().index()));
        let (label, other) = match condition.join {
            Combinator::And => ("AND", Combinator::Or),
            Combinator::Or => ("OR", Combinator::And),
        };
        cell.debug_selector(move || format!("filter-join-{key}"))
            .child(
                Button::new(ElementId::NamedInteger("filter-join".into(), key))
                    .label(label)
                    .ghost()
                    .with_size(size)
                    .full_width()
                    .tooltip("AND binds tighter than OR; click to switch")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.edit(cx, |m| m.set_join(id, other));
                    })),
            )
    }
}

impl Sizable for FilterBuilder {
    fn with_size(mut self, size: Size) -> Self {
        self.size = size;
        self
    }
}

impl EventEmitter<FilterEvent> for FilterBuilder {}

impl Focusable for FilterBuilder {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for FilterBuilder {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let live = self.model.ids();
        self.boxes.retain(|id, _| live.contains(id));
        let root = self.model.root().clone();
        let size = self.size;
        if self.flat {
            let bar = self.render_flat(window, cx);
            return div()
                .id("filter-builder")
                .debug_selector(|| "filter-builder".to_owned())
                .track_focus(&self.focus_handle)
                .text_size(size.text_size())
                .text_color(cx.theme().colors.foreground)
                .child(bar);
        }
        let tree = self.render_group(&root, true, window, cx);
        let footer = div()
            .flex()
            .items_center()
            .gap(size.gap())
            .child(
                div().debug_selector(|| "filter-apply".to_owned()).child(
                    Button::new("filter-apply")
                        .label("Apply")
                        .with_size(size)
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(FilterEvent::Apply))),
                ),
            )
            .child(
                div().debug_selector(|| "filter-clear".to_owned()).child(
                    Button::new("filter-clear")
                        .label("Clear")
                        .ghost()
                        .with_size(size)
                        .on_click(cx.listener(|this, _, _, cx| this.clear(cx))),
                ),
            );
        div()
            .id("filter-builder")
            .debug_selector(|| "filter-builder".to_owned())
            .track_focus(&self.focus_handle)
            .flex()
            .flex_col()
            .gap(size.gap())
            .text_size(size.text_size())
            .text_color(cx.theme().colors.foreground)
            .child(tree)
            .child(footer)
    }
}

#[cfg(test)]
mod tests;
