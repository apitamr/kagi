//! A table tab's filter bar: ui's `FilterBuilder` laid flat over the grid; closing it drops the filter.

use gpui::{App, Context, Entity, Focusable, IntoElement, Window, div, prelude::*};
use kagi_core::{Area, ColumnDef, CompareOp, Filter, FilterClass, filter_class};
use ui::prelude::*;

use super::TableTab;

impl TableTab {
    /// The Filter button: opens the bar, or closes it.
    pub(super) fn toggle_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.filter_open {
            self.hide_filter(window, cx);
        } else {
            self.open_filter(window, cx);
        }
    }

    fn in_filter_bar(&self, window: &Window, cx: &App) -> bool {
        self.filter_bar
            .as_ref()
            .is_some_and(|bar| bar.focus_handle(cx).contains_focused(window, cx))
    }

    /// Cmd+F: puts the cursor in the bar, opening it if need be; already in it, closes it.
    pub(super) fn find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.filter_open && self.in_filter_bar(window, cx) {
            self.hide_filter(window, cx);
        } else {
            self.open_filter(window, cx);
        }
    }

    /// Esc: closes the bar from it or the rows; from an editor, which it would reload under, or the structure it passes the key on.
    pub(super) fn close_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let in_rows = self.mode == super::Mode::Data
            && !self.json.shows_json()
            && (self.focus_handle.is_focused(window)
                || self
                    .grid
                    .as_ref()
                    .is_some_and(|grid| grid.focus_handle(cx).is_focused(window)));
        if self.filter_open && (in_rows || self.in_filter_bar(window, cx)) {
            self.hide_filter(window, cx);
        } else {
            cx.propagate();
        }
    }

    fn open_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.mode = super::Mode::Data;
        self.show_filter(None, window, cx);
    }

    /// Shows the bar, cursor in its first value; empty, it gets a condition (`column = …` when given).
    pub(super) fn show_filter(
        &mut self,
        column: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let bar = self.filter_bar(window, cx);
        bar.update(cx, |bar, cx| {
            if bar.model().root().children.is_empty() {
                match column {
                    Some(column) => {
                        bar.push_condition(column, FilterOp::Eq, "", window, cx);
                    }
                    None => {
                        bar.add_condition(cx);
                    }
                }
            }
            bar.focus_first_value(window, cx);
        });
        self.filter_open = true;
        cx.notify();
    }

    /// Hides the bar, dropping its filters; refused while edits wait and a filter is applied.
    fn hide_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.browse.filters.is_empty() {
            if self.refuse_while_pending(cx) {
                return;
            }
            self.set_filters(Vec::new(), window, cx);
        }
        if let Some(bar) = &self.filter_bar {
            bar.update(cx, FilterBuilder::clear);
        }
        self.filter_open = false;
        self.focus(window, cx);
        cx.notify();
    }

    /// Shows only the rows passing `filters`, as a followed link asks; refused while edits wait.
    pub fn show_matching(
        &mut self,
        filters: Vec<(String, Filter)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.refuse_while_pending(cx) {
            return;
        }
        let bar = self.filter_bar(window, cx);
        bar.update(cx, |bar, cx| {
            bar.clear(cx);
            for (column, filter) in &filters {
                let (op, value) = condition(filter);
                bar.push_condition(column, op, value, window, cx);
            }
        });
        // Only a place, and nothing more, goes unshown: the path bar shows it.
        let only_place = matches!(filters.as_slice(), [(column, _)] if column == "folder")
            && kagi_core::place_in_view(std::slice::from_ref(&filters)).is_some();
        self.filter_open = !(self.store.is_some() && only_place);
        self.set_filters(vec![filters], window, cx);
    }

    /// Puts `filters` (groups joined by OR) in the bar, as Back or Forward brought them back.
    pub(super) fn show_filters_in_bar(
        &mut self,
        filters: &[Vec<(String, Filter)>],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let bar = self.filter_bar(window, cx);
        bar.update(cx, |bar, cx| {
            bar.clear(cx);
            for (group_at, group) in filters.iter().enumerate() {
                for (at, (column, filter)) in group.iter().enumerate() {
                    let (op, value) = condition(filter);
                    let Some(id) = bar.push_condition(column, op, value, window, cx) else {
                        continue;
                    };
                    if let Filter::Between(_, upper) = filter {
                        bar.set_upper(id, upper.clone(), window, cx);
                    }
                    // Each group after the first starts with an OR.
                    if at == 0 && group_at > 0 {
                        bar.set_join(id, Combinator::Or, cx);
                    }
                }
            }
        });
        let only_place = matches!(filters, [group] if matches!(group.as_slice(), [(column, _)] if column == "folder"))
            && kagi_core::place_in_view(filters).is_some();
        let hidden = self.store.is_some() && only_place;
        self.filter_open = !filters.is_empty() && !hidden;
        cx.notify();
    }

    /// The bar's finished conditions as filters, shown or not.
    pub(super) fn bar_groups(&self, cx: &App) -> Option<Vec<Vec<(String, Filter)>>> {
        let bar = self.filter_bar.as_ref()?;
        Some(groups(&bar.read(cx).filter().conditions()))
    }

    /// The bar's finished conditions as filters, for tests.
    #[cfg(test)]
    pub fn bar_filters(&self, cx: &App) -> Vec<Vec<(String, Filter)>> {
        self.bar_groups(cx).unwrap_or_default()
    }

    /// Filters `column` by a box drawn on the map: one "is in area" condition, replacing its last.
    pub(super) fn filter_by_area(
        &mut self,
        column: &str,
        area: Area,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.refuse_while_pending(cx) {
            return;
        }
        let bar = self.filter_bar(window, cx);
        let filters = bar.update(cx, |bar, cx| {
            let earlier: Vec<_> = bar
                .model()
                .root()
                .conditions()
                .into_iter()
                .filter(|c| c.column.as_ref() == column && c.op == FilterOp::InArea)
                .map(FilterCondition::id)
                .collect();
            for id in earlier {
                bar.remove(id, cx);
            }
            bar.push_condition(column, FilterOp::InArea, area.to_string(), window, cx);
            groups(&bar.filter().conditions())
        });
        self.filter_open = true;
        self.set_filters(filters, window, cx);
        cx.notify();
    }

    /// The bar's conditions in the bar, when it is open.
    pub(super) fn render_filter_bar(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        let bar = self.filter_bar.clone().filter(|_| self.filter_open)?;
        let c = cx.theme().colors;
        Some(
            div()
                .key_context(super::FILTER_CONTEXT)
                .flex_none()
                // 24px controls in 4px of padding: a one-row bar is as tall as the toolbar over it.
                .px_2()
                .py_1()
                .border_b_1()
                .border_color(c.border)
                .child(bar),
        )
    }

    fn filter_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<FilterBuilder> {
        if let Some(bar) = &self.filter_bar {
            return bar.clone();
        }
        let columns = self
            .source
            .table
            .columns
            .iter()
            .map(|column| filter_column(column, self.by_area))
            .collect();
        let bar = cx.new(|cx| FilterBuilder::new(columns, cx).flat(true).xsmall());
        self.filter_events = Some(cx.subscribe_in(
            &bar,
            window,
            |this, bar, event: &FilterEvent, window, cx| {
                if *event == FilterEvent::Apply {
                    let filters = groups(&bar.read(cx).filter().conditions());
                    this.set_filters(filters, window, cx);
                }
            },
        ));
        self.filter_bar = Some(bar.clone());
        bar
    }

    fn set_filters(
        &mut self,
        filters: Vec<Vec<(String, Filter)>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if filters == self.browse.filters {
            return;
        }
        if self.refuse_while_pending(cx) {
            return;
        }
        self.leave_place();
        self.browse.filters = filters;
        self.browse.page = 0;
        self.forget_total();
        self.load(window, cx);
    }
}

/// A shape is found by area only where PostGIS finds it.
fn filter_column(column: &ColumnDef, postgis: bool) -> FilterColumn {
    let kind = match filter_class(&column.data_type) {
        FilterClass::Spatial if postgis => FilterKind::Spatial,
        FilterClass::Text | FilterClass::Spatial => FilterKind::Text,
        FilterClass::Number => FilterKind::Number,
        FilterClass::Date => FilterKind::Date,
        FilterClass::Boolean => FilterKind::Boolean,
    };
    FilterColumn::new(column.name.clone(), kind)
}

/// Each OR starts a group, so AND binds tighter than OR (`a AND b OR c` is `[[a, b], [c]]`).
fn groups(conditions: &[&FilterCondition]) -> Vec<Vec<(String, Filter)>> {
    let mut groups: Vec<Vec<(String, Filter)>> = Vec::new();
    for condition in conditions {
        match groups.last_mut() {
            Some(group) if condition.join == Combinator::And => group.push(to_filter(condition)),
            _ => groups.push(vec![to_filter(condition)]),
        }
    }
    groups
}

fn to_filter(condition: &FilterCondition) -> (String, Filter) {
    let filter = filter_of(
        condition.op,
        condition.value.to_string(),
        condition.upper.to_string(),
    );
    (condition.column.to_string(), filter)
}

fn filter_of(op: FilterOp, value: String, upper: String) -> Filter {
    match op {
        FilterOp::Contains => Filter::Contains(value),
        FilterOp::NotContains => Filter::NotContains(value),
        FilterOp::StartsWith => Filter::StartsWith(value),
        FilterOp::EndsWith => Filter::EndsWith(value),
        FilterOp::Eq => Filter::Compare(CompareOp::Eq, value),
        FilterOp::NotEq => Filter::Compare(CompareOp::Ne, value),
        FilterOp::Lt => Filter::Compare(CompareOp::Lt, value),
        FilterOp::Le => Filter::Compare(CompareOp::Le, value),
        FilterOp::Gt => Filter::Compare(CompareOp::Gt, value),
        FilterOp::Ge => Filter::Compare(CompareOp::Ge, value),
        FilterOp::Between => Filter::Between(value, upper),
        FilterOp::IsNull => Filter::IsNull,
        FilterOp::NotNull => Filter::NotNull,
        FilterOp::IsTrue => Filter::IsTrue,
        FilterOp::IsFalse => Filter::IsFalse,
        FilterOp::InArea => Filter::InArea(value),
    }
}

/// A range's upper bound isn't carried: links only ask for equality.
fn condition(filter: &Filter) -> (FilterOp, String) {
    match filter {
        Filter::Contains(text) => (FilterOp::Contains, text.clone()),
        Filter::NotContains(text) => (FilterOp::NotContains, text.clone()),
        Filter::StartsWith(text) => (FilterOp::StartsWith, text.clone()),
        Filter::EndsWith(text) => (FilterOp::EndsWith, text.clone()),
        Filter::Compare(op, value) => {
            let op = match op {
                CompareOp::Eq => FilterOp::Eq,
                CompareOp::Ne => FilterOp::NotEq,
                CompareOp::Lt => FilterOp::Lt,
                CompareOp::Le => FilterOp::Le,
                CompareOp::Gt => FilterOp::Gt,
                CompareOp::Ge => FilterOp::Ge,
            };
            (op, value.clone())
        }
        Filter::Between(low, _) => (FilterOp::Between, low.clone()),
        Filter::IsNull => (FilterOp::IsNull, String::new()),
        Filter::NotNull => (FilterOp::NotNull, String::new()),
        Filter::IsTrue => (FilterOp::IsTrue, String::new()),
        Filter::IsFalse => (FilterOp::IsFalse, String::new()),
        Filter::InArea(area) => (FilterOp::InArea, area.clone()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_followed_links_filters_come_back_from_the_bar_unchanged() {
        for filter in [
            Filter::Compare(CompareOp::Eq, "7".into()),
            Filter::Compare(CompareOp::Ge, "1".into()),
            Filter::Contains("a".into()),
            Filter::NotContains("a".into()),
            Filter::StartsWith("a".into()),
            Filter::EndsWith("a".into()),
            Filter::IsNull,
            Filter::NotNull,
            Filter::IsTrue,
            Filter::IsFalse,
            Filter::InArea("1 2, 3 4".into()),
        ] {
            let (op, value) = condition(&filter);
            assert_eq!(filter_of(op, value, String::new()), filter);
        }
    }
}
