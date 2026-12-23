//! The first step of "New connection": every database type by shelf, under one box that takes a name or a connection URL.

use std::{cell::Cell, rc::Rc};

use gpui::{
    AnyElement, App, Context, Div, Entity, EventEmitter, FocusHandle, Focusable, IntoElement,
    KeyBinding, KeyDownEvent, Pixels, Render, ScrollHandle, Stateful, Subscription, Window,
    actions, canvas, div, point, prelude::*, px,
};
use kagi_core::{DatabaseCategory, DatabaseType, UrlDraft, search_database_types};
use ui::prelude::*;

use super::connection_form::wide;
use crate::assets::database_type_icon;

actions!(engine_picker, [SelectLeft, SelectRight]);

const KEY_CONTEXT: &str = "EnginePicker";
/// Before the box's own Left and Right, which move its caret.
const IN_BOX: &str = "EnginePicker > TextInput";
/// Types on a row of a shelf, and with shelves side by side.
const COLUMNS: usize = 4;
const PANEL_COLUMNS: usize = 2;
/// Shelves stand side by side as panels where two this wide fit, or `MAX_PANELS`: the eight fill rows of both.
const PANEL_MIN: f32 = 440.;
const MAX_PANELS: usize = 4;
const GAP: Pixels = px(6.);
const SHELF_GAP: Pixels = px(12.);
const SHELF_LABEL: Pixels = px(170.);
const PICKER_WIDTH: f32 = 860.;

/// Registers the picker's keybindings. Call after `ui::init`, whose Left and Right they go before.
pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("left", SelectLeft, Some(IN_BOX)),
        KeyBinding::new("right", SelectRight, Some(IN_BOX)),
    ]);
}

/// What the picker asks its owner to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EnginePickerEvent {
    /// Continue with this type.
    Chosen(&'static DatabaseType),
    /// Continue with the form filled in from a connection URL.
    FromUrl(Box<UrlDraft>),
}

/// A shelf with the types on it that show.
type Shelf = (DatabaseCategory, Vec<&'static DatabaseType>);

/// The database types to pick from, or a URL to read.
pub struct EnginePicker {
    selected: &'static DatabaseType,
    scroll: ScrollHandle,
    /// The keys moved the highlight: its type is to be scrolled to once laid out.
    reveal: Rc<Cell<bool>>,
    /// Shelves on a row.
    panels: usize,
    search: Entity<TextInput>,
    url_error: Option<&'static str>,
    _subscription: Subscription,
}

impl EnginePicker {
    /// A picker showing every type, with `selected`'s highlighted.
    pub fn new(
        selected: &'static DatabaseType,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| {
            TextInput::new(window, cx)
                .placeholder("Type a name, or paste a URL")
                .prefix_icon(IconName::Search)
                .small()
        });
        let subscription = cx.subscribe(&search, |this, _, event: &InputEvent, cx| match event {
            InputEvent::Change(_) => {
                this.url_error = None;
                this.keep_selection_shown(cx);
            }
            InputEvent::Submit(_) => this.submit(cx),
            InputEvent::Focus | InputEvent::Blur => {}
        });
        Self {
            selected,
            scroll: ScrollHandle::new(),
            reveal: Rc::default(),
            panels: 1,
            search,
            url_error: None,
            _subscription: subscription,
        }
    }

    fn holds_url(&self, cx: &App) -> bool {
        self.search.read(cx).text().contains("://")
    }

    fn shelves(&self, cx: &App) -> Vec<Shelf> {
        // A URL narrows nothing.
        let query = if self.holds_url(cx) {
            ""
        } else {
            self.search.read(cx).text()
        };
        let found: Vec<_> = search_database_types(query).collect();
        DatabaseCategory::ALL
            .into_iter()
            .map(|shelf| {
                let types = found.iter().filter(|t| t.category == shelf);
                (shelf, types.copied().collect::<Vec<_>>())
            })
            .filter(|(_, types)| !types.is_empty())
            .collect()
    }

    fn keep_selection_shown(&mut self, cx: &mut Context<Self>) {
        let shelves = self.shelves(cx);
        self.scroll.set_offset(point(px(0.), px(0.)));
        let shown = |t: &DatabaseType| shelves.iter().any(|(_, types)| types.contains(&t));
        if !shown(self.selected)
            && let Some(first) = shelves.first().and_then(|(_, types)| types.first())
        {
            self.selected = first;
        }
        cx.notify();
    }

    /// Lays the shelves out for a page `page` wide; the width they keep to, or none where they fill it.
    pub fn fit(&mut self, page: Pixels) -> Option<Pixels> {
        let fits = |panels: &usize| page >= wide(PANEL_MIN) * *panels;
        self.panels = [MAX_PANELS, 2].into_iter().find(fits).unwrap_or(1);
        (self.panels == 1).then_some(px(PICKER_WIDTH))
    }

    const fn columns(&self) -> usize {
        if self.panels == 1 {
            COLUMNS
        } else {
            PANEL_COLUMNS
        }
    }

    /// Moves to the type that `to` names, given the shelves shown, the selected type's shelf and its place there.
    fn step(
        &mut self,
        to: impl FnOnce(&[Shelf], usize, usize) -> Option<&'static DatabaseType>,
        cx: &mut Context<Self>,
    ) {
        let shelves = self.shelves(cx);
        let Some((from, at)) = place(&shelves, self.selected) else {
            return;
        };
        if let Some(next) = to(&shelves, from, at) {
            self.selected = next;
            self.reveal.set(true);
            cx.notify();
        }
    }

    /// The type a row up or down, in the shelf over or under at a shelf's edge, keeping the column where the row is as long.
    fn step_row(&mut self, down: bool, cx: &mut Context<Self>) {
        let (columns, panels) = (self.columns(), self.panels);
        self.step(
            |shelves, shelf, at| {
                let (row, column) = (at / columns, at % columns);
                let (_, types) = shelves.get(shelf)?;
                let (types, row) = if down && (row + 1) * columns < types.len() {
                    (types, row + 1)
                } else if down {
                    // With none under it, on to the next, or a search's matches beside it are out of reach.
                    let next = shelves.get(shelf + panels).or(shelves.get(shelf + 1))?;
                    (&next.1, 0)
                } else if row > 0 {
                    (types, row - 1)
                } else {
                    let before = shelf.checked_sub(panels).or(shelf.checked_sub(1))?;
                    let types = &shelves.get(before)?.1;
                    (types, types.len().saturating_sub(1) / columns)
                };
                let row = types.chunks(columns).nth(row)?;
                row.get(column).or(row.last()).copied()
            },
            cx,
        );
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        if !self.holds_url(cx) {
            self.choose(self.selected, cx);
            return;
        }
        let text = self.search.read(cx).text().to_string();
        match UrlDraft::parse(text.trim()) {
            Ok(url) => cx.emit(EnginePickerEvent::FromUrl(Box::new(url))),
            Err(reason) => {
                self.url_error = Some(reason);
                cx.notify();
            }
        }
    }

    fn choose(&mut self, database: &'static DatabaseType, cx: &mut Context<Self>) {
        if available(database) && !self.shelves(cx).is_empty() {
            cx.emit(EnginePickerEvent::Chosen(database));
        }
    }

    /// While the box is empty; with text in it, the keys move its caret.
    fn step_across(&mut self, by: isize, cx: &mut Context<Self>) {
        if self.search.read(cx).text().is_empty() {
            self.step(
                |shelves, shelf, at| {
                    let all: Vec<_> = shelves.iter().flat_map(|(_, types)| types).collect();
                    let before = shelves.iter().take(shelf).map(|(_, types)| types.len());
                    let at = before.sum::<usize>() + at;
                    all.get(at.checked_add_signed(by)?).map(|t| **t)
                },
                cx,
            );
        } else {
            cx.propagate();
        }
    }

    fn on_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        if event.keystroke.modifiers.modified() {
            return;
        }
        match event.keystroke.key.as_str() {
            "up" => self.step_row(false, cx),
            "down" => self.step_row(true, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    /// The highlighted type.
    #[cfg(test)]
    pub fn selected(&self) -> &'static DatabaseType {
        self.selected
    }

    /// Highlights the type named `name`.
    #[cfg(test)]
    pub fn select(&mut self, name: &str, cx: &mut Context<Self>) {
        if let Some(database) = kagi_core::DATABASE_TYPES.iter().find(|t| t.name == name) {
            self.selected = database;
            cx.notify();
        }
    }

    fn render_shelves(&self, shelves: &[Shelf], cx: &mut Context<Self>) -> AnyElement {
        if shelves.is_empty() {
            return div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    EmptyState::new()
                        .icon(IconName::Search)
                        .title("No database type matches")
                        .description("Try another name, or paste a connection URL."),
                )
                .into_any_element();
        }
        div()
            .id("database-types")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .grid()
            .grid_cols(grid_columns(self.panels))
            .content_start()
            .gap(SHELF_GAP)
            .children(
                shelves
                    .iter()
                    .map(|(shelf, types)| self.render_shelf(*shelf, types, cx)),
            )
            .into_any_element()
    }

    /// A shelf's name over its types in a panel, or beside them where the shelves are stacked.
    fn render_shelf(
        &self,
        category: DatabaseCategory,
        types: &[&'static DatabaseType],
        cx: &mut Context<Self>,
    ) -> Div {
        let c = cx.theme().colors;
        let types = div()
            .flex_1()
            .min_w_0()
            .grid()
            .grid_cols(grid_columns(self.columns()))
            .content_start()
            .gap(GAP)
            .children(types.iter().map(|t| self.render_type(t, cx)));
        if self.panels == 1 {
            let label = div()
                .w(SHELF_LABEL)
                .flex_none()
                .h(Size::Small.control_height())
                .flex()
                .items_center()
                .text_xs()
                .font_weight(gpui::FontWeight::MEDIUM)
                .child(category.label());
            return div().flex().items_start().child(label).child(types);
        }
        div()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .radius(Radius::Xl, cx)
            .border_1()
            .border_color(c.border)
            .bg(c.card)
            .child(
                div()
                    .text_sm()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(category.label()),
            )
            .child(types)
    }

    fn render_type(
        &self,
        database: &'static DatabaseType,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let size = if self.panels == 1 {
            Size::Small
        } else {
            Size::Large
        };
        let selected = database == self.selected;
        type_tile(database, selected, size, cx)
            .when(available(database), |this| {
                this.on_click(cx.listener(move |this, _, _, cx| this.choose(database, cx)))
            })
            .when(selected && self.reveal.get(), |this| {
                this.child(self.scroll_here())
            })
    }

    /// Scrolls to the tile it is put in, where that is out of view.
    fn scroll_here(&self) -> impl IntoElement + use<> {
        let (scroll, reveal) = (self.scroll.clone(), self.reveal.clone());
        canvas(
            move |tile, window, _| {
                reveal.set(false);
                let view = scroll.bounds();
                let over = (view.top() - tile.top()).max(px(0.));
                let under = (tile.bottom() - view.bottom()).max(px(0.));
                if over + under > px(0.) {
                    scroll.set_offset(scroll.offset() + point(px(0.), over - under));
                    window.request_animation_frame();
                }
            },
            |_, (), _, _| {},
        )
        .absolute()
        // Over the tile's border too.
        .inset(px(-1.))
    }
}

/// The shelf `database` is on, and its place there.
fn place(shelves: &[Shelf], database: &DatabaseType) -> Option<(usize, usize)> {
    shelves.iter().enumerate().find_map(|(shelf, (_, types))| {
        let at = types.iter().position(|t| *t == database)?;
        Some((shelf, at))
    })
}

fn grid_columns(columns: usize) -> u16 {
    u16::try_from(columns).unwrap_or(1)
}

/// A database type to click, dimmed with the reason where this build leaves its driver out.
pub fn type_tile(
    database: &'static DatabaseType,
    selected: bool,
    size: Size,
    cx: &App,
) -> Stateful<Div> {
    let c = cx.theme().colors;
    let built = available(database);
    div()
        .id(database.name)
        .debug_selector(move || format!("database-type-{}", database.name))
        .relative()
        .min_w_0()
        .flex()
        .items_center()
        .gap(size.gap())
        .h(size.control_height())
        .px(size.padding_x())
        .text_size(size.text_size())
        .radius(Radius::Md, cx)
        .border_1()
        .map(|this| {
            if selected {
                this.bg(c.element_selected).border_color(c.ring)
            } else {
                this.border_color(c.input).hover(|s| s.bg(c.element_hover))
            }
        })
        .map(|this| {
            if built {
                this.cursor_pointer()
            } else {
                this.text_color(c.muted_foreground)
                    .tooltip(Tooltip::text("Not built into this copy of Kagi"))
            }
        })
        .child(
            SvgImage::new(database_type_icon(database, cx), size.icon_size())
                .flex_none()
                .when(!built, |this| this.opacity(0.5)),
        )
        .child(div().min_w_0().truncate().child(database.name))
}

/// Whether this build has `database`'s driver (DuckDB's is a build feature).
pub fn available(database: &DatabaseType) -> bool {
    kagi_drivers::has_driver(database.engine)
}

impl EventEmitter<EnginePickerEvent> for EnginePicker {}

impl Focusable for EnginePicker {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.search.focus_handle(cx)
    }
}

impl Render for EnginePicker {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let shelves = self.shelves(cx);
        div()
            .id("engine-picker")
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(|this, _: &SelectLeft, _, cx| this.step_across(-1, cx)))
            .on_action(cx.listener(|this, _: &SelectRight, _, cx| this.step_across(1, cx)))
            .size_full()
            .flex()
            .flex_col()
            .gap_4()
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                this.on_key(event, cx);
            }))
            .child(Field::new(self.search.clone()).error(self.url_error))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(self.render_shelves(&shelves, cx)),
            )
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc};

    use gpui::{TestAppContext, VisualTestContext};

    use super::*;

    type Events = Rc<RefCell<Vec<EnginePickerEvent>>>;

    fn open(cx: &mut TestAppContext) -> (Entity<EnginePicker>, Events, &mut VisualTestContext) {
        cx.update(|cx| {
            ui::init(cx);
            init(cx);
        });
        let (picker, cx) = cx.add_window_view(|window, cx| {
            EnginePicker::new(&kagi_core::DATABASE_TYPES[0], window, cx)
        });
        let events = Events::default();
        cx.update(|window, cx| {
            window.focus(&picker.focus_handle(cx), cx);
            let events = events.clone();
            cx.subscribe(&picker, move |_, event: &EnginePickerEvent, _| {
                events.borrow_mut().push(event.clone());
            })
            .detach();
        });
        (picker, events, cx)
    }

    fn selected(picker: &Entity<EnginePicker>, cx: &mut VisualTestContext) -> &'static str {
        picker.read_with(cx, |p, _| p.selected().name)
    }

    fn type_in(picker: &Entity<EnginePicker>, text: &str, cx: &mut VisualTestContext) {
        let search = picker.read_with(cx, |p, _| p.search.clone());
        search.update(cx, |input, cx| input.set_text(text.to_owned(), cx));
        picker.update(cx, EnginePicker::keep_selection_shown);
    }

    #[gpui::test]
    fn arrows_move_by_one_and_by_a_row_within_the_shown_types(cx: &mut TestAppContext) {
        let (picker, _, cx) = open(cx);
        assert_eq!(selected(&picker, cx), "PostgreSQL");
        cx.simulate_keystrokes("left up");
        assert_eq!(selected(&picker, cx), "PostgreSQL", "stays at the start");
        cx.simulate_keystrokes("right down");
        let relational: Vec<_> = DatabaseCategory::Relational.types().collect();
        assert_eq!(
            selected(&picker, cx),
            relational[COLUMNS + 1].name,
            "one, then a row down"
        );
        for _ in 0..kagi_core::DATABASE_TYPES.len() {
            cx.simulate_keystrokes("right");
        }
        let last = DatabaseCategory::Messaging.types().last().map(|t| t.name);
        assert_eq!(Some(selected(&picker, cx)), last, "stays at the end");
    }

    #[gpui::test]
    fn up_and_down_move_between_the_shelves_over_each_other(cx: &mut TestAppContext) {
        let (picker, _, cx) = open(cx);
        picker.update(cx, |p, _| {
            assert!(p.fit(wide(PANEL_MIN) * 1.9).is_some(), "stacked");
            assert_eq!(p.fit(wide(PANEL_MIN) * 9.), None, "fills the page");
            assert_eq!(p.panels, MAX_PANELS);
        });
        let shelves = picker.read_with(cx, EnginePicker::shelves);
        let rows = shelves[0].1.len().div_ceil(PANEL_COLUMNS);
        for _ in 0..rows {
            cx.simulate_keystrokes("down");
        }
        let under = shelves[MAX_PANELS].1[0].name;
        assert_eq!(selected(&picker, cx), under, "the shelf under it");
        cx.simulate_keystrokes("up");
        let last_row = shelves[0].1.chunks(PANEL_COLUMNS).next_back().unwrap();
        assert_eq!(selected(&picker, cx), last_row[0].name, "and back up");
        picker.update(cx, |p, cx| p.select(under, cx));
        cx.simulate_keystrokes("left");
        let before = shelves[MAX_PANELS - 1].1.last().unwrap().name;
        assert_eq!(selected(&picker, cx), before, "reading order");

        type_in(&picker, "am", cx);
        let shelves = picker.read_with(cx, EnginePicker::shelves);
        assert!((2..=MAX_PANELS).contains(&shelves.len()), "one row of them");
        for (_, types) in &shelves {
            picker.read_with(cx, |p, _| assert!(types.contains(&p.selected())));
            for _ in 0..types.len().div_ceil(PANEL_COLUMNS) {
                cx.simulate_keystrokes("down");
            }
        }
    }

    #[gpui::test]
    fn the_arrows_keep_the_selected_type_in_view(cx: &mut TestAppContext) {
        let (picker, _, cx) = open(cx);
        cx.simulate_resize(gpui::size(wide(PANEL_MIN) * 2.5, px(260.)));
        picker.update(cx, |p, _| p.fit(wide(PANEL_MIN) * 2.));
        for key in ["down", "up"] {
            for _ in 0..12 {
                cx.simulate_keystrokes(key);
                cx.run_until_parked();
                picker.update(cx, |_, cx| cx.notify());
                cx.run_until_parked();
                let selector: &'static str =
                    format!("database-type-{}", selected(&picker, cx)).leak();
                let tile = cx.debug_bounds(selector).expect("drawn");
                let view = picker.read_with(cx, |p, _| p.scroll.bounds());
                assert!(
                    tile.top() >= view.top() && tile.bottom() <= view.bottom(),
                    "{selector} at {tile:?} in {view:?}"
                );
            }
        }
    }

    #[gpui::test]
    fn enter_continues_with_the_selected_type(cx: &mut TestAppContext) {
        let (picker, events, cx) = open(cx);
        picker.update(cx, |p, cx| p.select("TimescaleDB", cx));
        cx.simulate_keystrokes("enter");
        let timescale = kagi_core::DATABASE_TYPES
            .iter()
            .find(|t| t.name == "TimescaleDB")
            .expect("listed");
        assert_eq!(*events.borrow(), [EnginePickerEvent::Chosen(timescale)]);
    }

    #[gpui::test]
    fn a_name_narrows_the_types_and_keeps_a_match_selected(cx: &mut TestAppContext) {
        let (picker, events, cx) = open(cx);
        type_in(&picker, "mongo", cx);
        assert_eq!(selected(&picker, cx), "MongoDB");
        type_in(&picker, "nothing like it", cx);
        cx.simulate_keystrokes("enter");
        assert!(events.borrow().is_empty(), "nothing shown, nothing chosen");
    }

    #[gpui::test]
    fn enter_reads_a_pasted_url_or_shows_why_not(cx: &mut TestAppContext) {
        let (picker, events, cx) = open(cx);
        type_in(&picker, "oracle://h", cx);
        cx.simulate_keystrokes("enter");
        picker.read_with(cx, |p, _| assert!(p.url_error.is_some()));
        assert!(events.borrow().is_empty());

        type_in(&picker, "redis://cache:6380/2", cx);
        cx.simulate_keystrokes("enter");
        let url = UrlDraft::parse("redis://cache:6380/2").unwrap();
        assert_eq!(
            *events.borrow(),
            vec![EnginePickerEvent::FromUrl(Box::new(url))]
        );
    }
}
