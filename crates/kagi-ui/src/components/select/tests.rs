use std::{cell::RefCell, rc::Rc};

use gpui::{
    Context, IntoElement, Modifiers, Render, SharedString, TestAppContext, VisualTestContext,
    Window, div, point, px,
};

use super::{SelectItem, group_together, select_matches};
use crate::prelude::*;

fn fruit() -> Vec<SelectItem> {
    vec![
        SelectItem::new("apple", "Apple"),
        SelectItem::new("banana", "Banana").description("Yellow and curved"),
        SelectItem::new("blood-orange", "Blood orange"),
        SelectItem::new("cherry", "Cherry").disabled(true),
        SelectItem::new("ibuprofen", "Ibuprofen"),
    ]
}

#[test]
fn select_matches_ranks_prefix_then_word_then_substring() {
    let items = fruit();
    let labels = |query| {
        select_matches(&items, query)
            .into_iter()
            .map(|ix| items[ix].value.as_ref())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        labels(""),
        ["apple", "banana", "blood-orange", "cherry", "ibuprofen"]
    );
    assert_eq!(labels("an"), ["banana", "blood-orange"]);
    assert_eq!(labels("OR"), ["blood-orange"], "word prefix, any case");
    assert_eq!(
        labels("curved"),
        ["banana"],
        "description matches rank last"
    );
    assert!(labels("kiwi").is_empty());
}

#[derive(Default)]
struct Log {
    changes: Vec<SharedString>,
}

struct SelectView {
    searchable: bool,
    value: Option<SharedString>,
    log: Rc<RefCell<Log>>,
}

impl Render for SelectView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let changes = self.log.clone();
        div().size_full().child(
            Select::new("fruit")
                .items(fruit())
                .value(self.value.clone())
                .searchable(self.searchable)
                .on_change(cx.listener(move |this, value: &SharedString, _, cx| {
                    changes.borrow_mut().changes.push(value.clone());
                    this.value = Some(value.clone());
                    cx.notify();
                })),
        )
    }
}

fn open(searchable: bool, cx: &mut TestAppContext) -> (Rc<RefCell<Log>>, &mut VisualTestContext) {
    cx.update(crate::init);
    let log = Rc::new(RefCell::new(Log::default()));
    let view_log = log.clone();
    let (_, cx) = cx.add_window_view(move |_, _| SelectView {
        searchable,
        value: None,
        log: view_log,
    });
    cx.run_until_parked();
    // The trigger sits at the top-left corner.
    cx.simulate_click(point(px(20.), px(10.)), Modifiers::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("ui-popup").is_some(), "popup opened");
    (log, cx)
}

fn changes(log: &Rc<RefCell<Log>>) -> Vec<SharedString> {
    log.borrow().changes.clone()
}

#[gpui::test]
fn arrow_keys_and_enter_pick_an_option(cx: &mut TestAppContext) {
    let (log, cx) = open(false, cx);
    cx.simulate_keystrokes("down down enter");
    assert_eq!(changes(&log), ["banana"]);
    assert!(
        cx.debug_bounds("ui-popup").is_none(),
        "closes after picking"
    );

    cx.simulate_click(point(px(20.), px(10.)), Modifiers::default());
    cx.simulate_keystrokes("down down down down enter");
    assert_eq!(changes(&log), ["banana", "ibuprofen"]);
}

#[gpui::test]
fn typing_filters_and_enter_picks_the_best_match(cx: &mut TestAppContext) {
    let (log, cx) = open(true, cx);
    cx.simulate_input("or");
    cx.simulate_keystrokes("enter");
    assert_eq!(changes(&log), ["blood-orange"]);
}

#[gpui::test]
fn space_types_into_the_search_and_reopening_clears_it(cx: &mut TestAppContext) {
    let (log, cx) = open(true, cx);
    cx.simulate_input("blood");
    cx.simulate_keystrokes("space");
    cx.simulate_input("o");
    assert!(changes(&log).is_empty(), "space must not pick an option");
    cx.simulate_keystrokes("enter");
    assert_eq!(changes(&log), ["blood-orange"], "space reached the search");

    cx.simulate_click(point(px(20.), px(10.)), Modifiers::default());
    cx.simulate_keystrokes("enter");
    assert_eq!(changes(&log), ["blood-orange", "apple"]);
}

fn grouped() -> Vec<SelectItem> {
    vec![
        SelectItem::new("apple", "Apple").group("Fruit"),
        SelectItem::new("carrot", "Carrot").group("Vegetables"),
        SelectItem::new("cherry", "Cherry").group("Fruit"),
        SelectItem::new("leek", "Leek").group("Vegetables"),
    ]
}

#[test]
fn group_together_keeps_groups_adjacent() {
    let items = grouped();
    let order = group_together(&items, &[0, 1, 2, 3]);
    let values: Vec<_> = order.iter().map(|&ix| items[ix].value.as_ref()).collect();
    assert_eq!(values, ["apple", "cherry", "carrot", "leek"]);
    assert_eq!(select_matches(&items, "veg"), [1, 3]);
}

#[test]
fn a_picked_option_shows_its_selected_label_else_its_label() {
    let plain = SelectItem::new("public", "public").group("shop");
    assert_eq!(plain.shown_when_selected().as_ref(), "public");
    let whole = plain.selected_label("shop \u{b7} public");
    assert_eq!(whole.shown_when_selected().as_ref(), "shop \u{b7} public");
    assert_eq!(whole.label().as_ref(), "public");
}

struct MultiView {
    values: Vec<SharedString>,
    log: Rc<RefCell<Vec<Vec<SharedString>>>>,
}

impl Render for MultiView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let log = self.log.clone();
        div().size_full().child(
            Select::new("food")
                .items(grouped())
                .values(self.values.clone())
                .on_values_change(cx.listener(move |this, values: &[SharedString], _, cx| {
                    log.borrow_mut().push(values.to_vec());
                    this.values = values.to_vec();
                    cx.notify();
                })),
        )
    }
}

#[gpui::test]
fn multi_select_toggles_in_group_order_and_stays_open(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let log = Rc::new(RefCell::new(Vec::new()));
    let view_log = log.clone();
    let (_, cx) = cx.add_window_view(move |_, _| MultiView {
        values: Vec::new(),
        log: view_log,
    });
    cx.run_until_parked();
    cx.simulate_click(point(px(20.), px(10.)), Modifiers::default());
    cx.run_until_parked();

    // Rows are grouped: Apple, Cherry | Carrot, Leek. Pick Carrot, then Apple.
    cx.simulate_keystrokes("down down down enter");
    cx.simulate_keystrokes("up up enter");
    assert!(
        cx.debug_bounds("ui-popup").is_some(),
        "stays open while toggling"
    );
    cx.simulate_keystrokes("enter");
    assert_eq!(
        *log.borrow(),
        [
            vec![SharedString::from("carrot")],
            vec!["apple".into(), "carrot".into()],
            vec!["carrot".into()],
        ]
    );
}

struct LongView {
    picked: Rc<RefCell<Option<SharedString>>>,
}

impl Render for LongView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let picked = self.picked.clone();
        div().size_full().child(
            Select::new("long")
                .items((0..60).map(|n| SelectItem::new(format!("item-{n}"), format!("Item {n}"))))
                .on_change(move |value: &SharedString, _, _| {
                    *picked.borrow_mut() = Some(value.clone());
                }),
        )
    }
}

#[gpui::test]
fn a_long_list_stays_scrolled_while_the_pointer_moves_over_it(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let picked = Rc::new(RefCell::new(None));
    let view_picked = picked.clone();
    let (_, cx) = cx.add_window_view(move |_, _| LongView {
        picked: view_picked,
    });
    cx.run_until_parked();
    cx.simulate_click(point(px(20.), px(10.)), Modifiers::default());
    cx.run_until_parked();
    let popup = cx.debug_bounds("ui-popup").expect("popup opened");
    let inside = popup.center();
    cx.simulate_event(gpui::ScrollEvent {
        position: inside,
        delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-2000.))),
        modifiers: Modifiers::default(),
        touch_phase: gpui::TouchPhase::Moved,
        ..gpui::ScrollEvent::default()
    });
    // Hovering rows redraws the select; the list must keep its scroll.
    for step in 0..4 {
        cx.run_until_parked();
        let y = inside.y + px(step as f32 * 6.);
        cx.simulate_mouse_move(point(inside.x, y), None, Modifiers::default());
    }
    cx.run_until_parked();
    cx.simulate_click(inside, Modifiers::default());
    cx.run_until_parked();
    let picked = picked.borrow().clone().expect("a row was picked");
    let n: usize = picked
        .strip_prefix("item-")
        .and_then(|n| n.parse().ok())
        .expect("an item");
    assert!(
        n > 40,
        "picked {picked} from the scrolled list, not its top"
    );
}

struct NamesView;

impl Render for NamesView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(
            Select::new("names")
                .items([
                    SelectItem::new("name", "name"),
                    SelectItem::new("date", "departure_flight_date_string"),
                    SelectItem::new("note", "a_very_long_name_".repeat(20)),
                ])
                .width(px(80.))
                .searchable(true),
        )
    }
}

#[gpui::test]
fn the_menu_grows_past_its_button_and_keeps_labels_on_one_line(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let (_, cx) = cx.add_window_view(|_, _| NamesView);
    cx.run_until_parked();
    cx.simulate_click(point(px(20.), px(10.)), Modifiers::default());
    cx.run_until_parked();
    let width = |cx: &mut VisualTestContext| {
        cx.debug_bounds("ui-popup")
            .expect("popup opened")
            .size
            .width
    };
    let open = width(cx);
    assert!(open > px(200.) && open < px(400.), "{open:?}");
    let short = cx.debug_bounds("option-0").expect("name").size.height;
    for option in ["option-1", "option-2"] {
        let bounds = cx.debug_bounds(option).expect(option);
        assert_eq!(bounds.size.height, short, "{option} wrapped");
    }
    cx.simulate_input("nam");
    cx.run_until_parked();
    assert_eq!(width(cx), open, "searching keeps the width");
}

struct Loading {
    opened: usize,
    value: SharedString,
}

impl Render for Loading {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.weak_entity();
        div().size_full().child(
            Select::new("late")
                .items(fruit())
                .searchable(true)
                .accepts_typed(true)
                .note(Some("Loading".into()))
                .on_open(move |_, cx| {
                    view.update(cx, |this, _| this.opened += 1).ok();
                })
                .on_change(cx.listener(|this, value: &SharedString, _, _| {
                    this.value = value.clone();
                })),
        )
    }
}

#[gpui::test]
fn a_value_not_listed_can_be_typed_and_opening_is_told(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let (view, cx) = cx.add_window_view(|_, _| Loading {
        opened: 0,
        value: SharedString::default(),
    });
    let mut pick = |typed: &str| {
        cx.simulate_click(point(px(20.), px(10.)), Modifiers::default());
        cx.simulate_input(typed);
        cx.simulate_keystrokes("enter");
        view.read_with(cx, |view, _| (view.opened, view.value.clone()))
    };
    assert_eq!(pick(" kiwi "), (1, "kiwi".into()));
    assert_eq!(pick("ban"), (2, "banana".into()), "a match comes first");
    assert_eq!(pick("apple"), (3, "apple".into()));
}
