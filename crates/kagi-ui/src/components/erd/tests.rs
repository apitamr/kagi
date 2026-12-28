#![allow(clippy::float_cmp)] // Whole or exactly representable values.

use std::{cell::RefCell, rc::Rc};

use gpui::{
    Entity, Modifiers, MouseButton, ScrollDelta, ScrollEvent, TestAppContext, VisualTestContext,
    point, px,
};

use super::*;

/// `posts.author_id` references `users.id`; `tags` stands alone.
fn tables() -> Vec<ErdTable> {
    vec![
        ErdTable::new("users", "users")
            .column(ErdColumn::new("id", "uuid").primary())
            .column(ErdColumn::new("email", "text"))
            .position(0., 0.),
        ErdTable::new("posts", "posts")
            .column(ErdColumn::new("id", "uuid").primary())
            .column(ErdColumn::new("author_id", "uuid").foreign())
            .position(400., 0.),
        ErdTable::new("tags", "tags")
            .column(ErdColumn::new("id", "int").primary())
            .position(0., 300.),
    ]
}

fn relations() -> Vec<ErdRelation> {
    vec![
        ErdRelation::new("posts", "author_id", "users", "id"),
        // Unknown column: left out.
        ErdRelation::new("posts", "nope", "users", "id"),
    ]
}

fn open(
    cx: &mut TestAppContext,
) -> (
    Entity<Erd>,
    &mut VisualTestContext,
    Rc<RefCell<Vec<ErdEvent>>>,
) {
    cx.update(crate::init);
    let (erd, cx) =
        cx.add_window_view(|_, cx| Erd::new(cx).tables(tables()).relations(relations()));
    cx.run_until_parked();
    erd.update(cx, |e, cx| {
        assert!(!e.fit_pending, "fitted once the size was known");
        e.zoom = 1.;
        e.pan = point(0., 0.);
        cx.notify();
    });
    cx.run_until_parked();
    let events = Rc::new(RefCell::new(Vec::new()));
    cx.update(|window, cx| {
        let events = events.clone();
        cx.subscribe(&erd, move |_, event: &ErdEvent, _| {
            events.borrow_mut().push(event.clone());
        })
        .detach();
        window.focus(&erd.focus_handle(cx), cx);
    });
    (erd, cx, events)
}

#[gpui::test]
fn table_bounds_follow_the_view(cx: &mut TestAppContext) {
    let (erd, cx, _) = open(cx);
    cx.run_until_parked();
    let at = |cx: &mut VisualTestContext| erd.read_with(cx, |e, _| e.table_bounds("posts"));
    let bounds = at(cx).expect("posts is drawn");
    assert_eq!(
        bounds.origin,
        point(px(401.), px(1.)),
        "inside the view's border"
    );
    erd.update(cx, |e, cx| e.set_zoom(0.5, cx));
    cx.run_until_parked();
    let half = at(cx).expect("posts is drawn");
    assert_eq!(half.size.width, (bounds.size.width - px(2.)) / 2. + px(2.));
    assert!(at(cx).is_some() && erd.read_with(cx, |e, _| e.table_bounds("nope")).is_none());
}

/// A point inside table `users` (the view has a 1px border).
fn in_users() -> gpui::Point<Pixels> {
    point(px(60.), px(20.))
}

#[gpui::test]
fn relations_resolve_by_name(cx: &mut TestAppContext) {
    let (erd, cx, _) = open(cx);
    erd.read_with(cx, |e, _| {
        assert_eq!(e.links.len(), 1);
        assert_eq!((e.links[0].from, e.links[0].to), ((1, 1), (0, 0)));
    });
}

#[gpui::test]
fn keys_step_zoom_and_confirm(cx: &mut TestAppContext) {
    let (erd, cx, events) = open(cx);
    cx.simulate_keystrokes("] ] [ enter escape");
    assert_eq!(
        *events.borrow(),
        [
            ErdEvent::Select(Some("users".into())),
            ErdEvent::Select(Some("posts".into())),
            ErdEvent::Select(Some("users".into())),
            ErdEvent::Confirm("users".into()),
            ErdEvent::Select(None),
        ]
    );
    cx.simulate_keystrokes("= =");
    erd.read_with(cx, |e, _| assert!((e.zoom() - 1.44).abs() < 1e-4));
    cx.simulate_keystrokes("0");
    erd.read_with(cx, |e, _| assert_eq!(e.zoom(), 1.));
    cx.simulate_keystrokes("f");
    erd.read_with(cx, |e, _| {
        assert_eq!(e.zoom(), 1.);
        assert!(e.pan.x > 0. && e.pan.y > 0.);
    });
}

#[gpui::test]
fn shift_arrows_move_the_selected_table(cx: &mut TestAppContext) {
    let (erd, cx, events) = open(cx);
    cx.simulate_keystrokes("] shift-right shift-down");
    erd.read_with(cx, |e, _| {
        assert_eq!(e.table_position("users"), Some(point(10., 10.)));
    });
    assert_eq!(
        events.borrow().last(),
        Some(&ErdEvent::Move {
            id: "users".into(),
            position: point(10., 10.)
        })
    );
}

#[gpui::test]
fn dragging_a_table_moves_it(cx: &mut TestAppContext) {
    let (erd, cx, events) = open(cx);
    cx.simulate_mouse_down(in_users(), MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(
        point(px(90.), px(60.)),
        MouseButton::Left,
        Modifiers::default(),
    );
    cx.simulate_mouse_move(
        point(px(110.), px(70.)),
        MouseButton::Left,
        Modifiers::default(),
    );
    cx.simulate_mouse_up(
        point(px(110.), px(70.)),
        MouseButton::Left,
        Modifiers::default(),
    );
    erd.read_with(cx, |e, _| {
        assert_eq!(e.table_position("users"), Some(point(50., 50.)));
        assert_eq!(e.selected_table().map(|t| t.id().as_ref()), Some("users"));
    });
    assert_eq!(
        events.borrow().last(),
        Some(&ErdEvent::Move {
            id: "users".into(),
            position: point(50., 50.)
        })
    );
    let before = events.borrow().len();
    cx.simulate_click(point(px(110.), px(70.)), Modifiers::default());
    assert_eq!(events.borrow().len(), before);
}

#[gpui::test]
fn dragging_the_background_pans_and_deselects(cx: &mut TestAppContext) {
    let (erd, cx, events) = open(cx);
    cx.simulate_keystrokes("]");
    let start = erd.read_with(cx, |e, _| e.pan);
    assert_eq!(start, point(32., 32.));
    let empty = point(px(300.), px(250.));
    cx.simulate_mouse_down(empty, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(
        point(px(340.), px(230.)),
        MouseButton::Left,
        Modifiers::default(),
    );
    cx.simulate_mouse_up(
        point(px(340.), px(230.)),
        MouseButton::Left,
        Modifiers::default(),
    );
    erd.read_with(cx, |e, _| {
        assert_eq!(e.pan, point(start.x + 40., start.y - 20.));
        assert!(e.selected_table().is_none());
    });
    assert_eq!(events.borrow().last(), Some(&ErdEvent::Select(None)));
}

#[gpui::test]
fn secondary_wheel_zooms_around_the_pointer(cx: &mut TestAppContext) {
    let (erd, cx, _) = open(cx);
    let at = point(px(201.), px(101.));
    let world = erd.read_with(cx, |e, _| e.to_world(at));
    let modifiers = cx.update(|_, cx| Modifiers::secondary_key(cx));
    cx.simulate_event(ScrollEvent {
        position: at,
        delta: ScrollDelta::Pixels(point(px(0.), px(100.))),
        modifiers,
        ..ScrollEvent::default()
    });
    erd.read_with(cx, |e, _| {
        assert!(e.zoom() > 1.5);
        let after = e.to_world(at);
        assert!((after.x - world.x).abs() < 0.01 && (after.y - world.y).abs() < 0.01);
    });
    cx.simulate_event(ScrollEvent {
        position: at,
        delta: ScrollDelta::Pixels(point(px(-30.), px(0.))),
        ..ScrollEvent::default()
    });
    erd.read_with(cx, |e, _| assert!(e.zoom() > 1.5));
}

#[gpui::test]
fn set_tables_keeps_dragged_positions(cx: &mut TestAppContext) {
    let (erd, cx, _) = open(cx);
    erd.update(cx, |e, cx| {
        e.set_table_position("posts", point(500., 40.), cx);
        assert!(e.select(Some("posts"), cx));
        let mut more = tables();
        more[1] = ErdTable::new("posts", "posts").column(ErdColumn::new("id", "uuid"));
        more.push(ErdTable::new("likes", "likes"));
        e.set_tables(more, cx);
        assert_eq!(e.table_position("posts"), Some(point(500., 40.)));
        assert_eq!(e.selected_table().map(|t| t.id().as_ref()), Some("posts"));
        assert!(e.table_position("likes").is_some());
        assert!(e.links.is_empty());
    });
}

#[gpui::test]
fn clicking_a_column_selects_only_its_relations(cx: &mut TestAppContext) {
    let (erd, cx, events) = open(cx);
    /*
     * `posts` sits at (400, 0); rows start under the title, inside the
     * view's 1px border.
     */
    let row = |column: f32| {
        point(
            px(451.),
            px(1. + layout::HEADER + layout::ROW * (column + 0.5)),
        )
    };
    cx.simulate_click(row(1.), Modifiers::default());
    erd.read_with(cx, |e, _| {
        let (t, c) = e.selected_column().unwrap();
        assert_eq!((t.id().as_ref(), c.name().as_ref()), ("posts", "author_id"));
        assert!(e.lit_link(&e.links[0]));
    });
    assert_eq!(
        events.borrow()[..],
        [
            ErdEvent::Select(Some("posts".into())),
            ErdEvent::SelectColumn(Some(("posts".into(), "author_id".into()))),
        ]
    );
    cx.simulate_click(row(0.), Modifiers::default());
    erd.read_with(cx, |e, _| assert!(!e.lit_link(&e.links[0])));
    cx.simulate_keystrokes("alt-down");
    erd.read_with(cx, |e, _| assert!(e.lit_link(&e.links[0])));
    cx.simulate_keystrokes("escape");
    erd.read_with(cx, |e, _| {
        assert!(e.selected_column().is_none());
        assert_eq!(e.selected_table().map(|t| t.id().as_ref()), Some("posts"));
        assert!(e.lit_link(&e.links[0]));
    });
    cx.simulate_keystrokes("escape");
    assert_eq!(events.borrow().last(), Some(&ErdEvent::Select(None)));
    cx.simulate_click(point(px(451.), px(10.)), Modifiers::default());
    erd.read_with(cx, |e, _| assert!(e.selected_column().is_none()));
}

#[gpui::test]
fn hover_adds_to_the_pinned_selection(cx: &mut TestAppContext) {
    let (erd, cx, _) = open(cx);
    let users_row = |column: f32| {
        point(
            px(60.),
            px(1. + layout::HEADER + layout::ROW * (column + 0.5)),
        )
    };
    let tags_title = point(px(60.), px(310.));
    let posts_title = point(px(451.), px(10.));
    cx.simulate_mouse_move(point(px(60.), px(10.)), None, Modifiers::default());
    erd.read_with(cx, |e, _| {
        assert_eq!(e.hover_focus(), Some((0, None)));
        assert!(e.lit_link(&e.links[0]));
    });
    cx.simulate_mouse_move(users_row(1.), None, Modifiers::default());
    erd.read_with(cx, |e, _| {
        assert_eq!(e.hover_focus(), Some((0, Some(1))));
        assert!(!e.lit_link(&e.links[0]));
    });
    cx.simulate_click(users_row(0.), Modifiers::default());
    cx.simulate_mouse_move(tags_title, None, Modifiers::default());
    erd.read_with(cx, |e, _| {
        assert_eq!(e.select_focus(), Some((0, Some(0))));
        assert_eq!(e.hover_focus(), Some((2, None)));
        assert!(e.is_focused(0) && e.is_focused(2) && !e.is_focused(1));
        assert!(e.lit_link(&e.links[0]));
    });
    cx.simulate_click(users_row(1.), Modifiers::default());
    cx.simulate_mouse_move(tags_title, None, Modifiers::default());
    erd.read_with(cx, |e, _| assert!(!e.lit_link(&e.links[0])));
    cx.simulate_mouse_move(posts_title, None, Modifiers::default());
    erd.read_with(cx, |e, _| {
        assert_eq!(e.select_focus(), Some((0, Some(1))));
        assert!(e.lit_link(&e.links[0]));
    });
}

#[gpui::test]
fn loading_ignores_input_then_fits(cx: &mut TestAppContext) {
    let (erd, cx, events) = open(cx);
    erd.update(cx, |e, cx| {
        e.set_loading(true, cx);
        e.zoom = 3.;
    });
    cx.run_until_parked();
    cx.simulate_click(in_users(), Modifiers::default());
    cx.simulate_keystrokes("]");
    erd.read_with(cx, |e, _| {
        assert!(e.is_loading());
        assert!(e.selected_table().is_none());
    });
    assert!(events.borrow().is_empty());
    erd.update(cx, |e, cx| e.set_loading(false, cx));
    cx.run_until_parked();
    erd.read_with(cx, |e, _| {
        assert!(!e.fit_pending);
        assert!(e.zoom <= 1.);
    });
}

#[gpui::test]
fn first_tables_after_opening_empty_are_fitted(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let (erd, cx) = cx.add_window_view(|_, cx| Erd::new(cx).relations(relations()));
    cx.run_until_parked();
    erd.update(cx, |e, cx| {
        assert!(!e.fit_pending);
        e.set_tables(tables(), cx);
        assert!(e.fit_pending, "the first tables wait for a fit");
    });
    cx.run_until_parked();
    erd.read_with(cx, |e, _| assert!(!e.fit_pending));
}

#[gpui::test]
fn moving_a_table_reroutes_its_relations(cx: &mut TestAppContext) {
    let (erd, cx, _) = open(cx);
    let start = |e: &Erd| e.routes.as_ref().unwrap().routes[0].start;
    let before = erd.read_with(cx, |e, _| start(e));
    erd.update(cx, |e, cx| {
        e.set_table_position("posts", point(400., 100.), cx);
    });
    cx.run_until_parked();
    erd.read_with(cx, |e, _| assert_eq!(start(e).y, before.y + 100.));
    erd.update(cx, |e, cx| e.set_line_style(ErdLineStyle::Step, cx));
    cx.run_until_parked();
    erd.read_with(cx, |e, _| {
        let route = &e.routes.as_ref().unwrap().routes[0];
        assert!(
            route
                .line
                .windows(2)
                .all(|w| w[0].x == w[1].x || w[0].y == w[1].y)
        );
    });
}

#[gpui::test]
fn minimap_moves_the_view(cx: &mut TestAppContext) {
    let (erd, cx, _) = open(cx);
    erd.update(cx, |e, cx| e.set_minimap(true, cx));
    cx.run_until_parked();
    let bounds = erd.read_with(cx, |e, _| e.minimap_bounds.get().unwrap());
    let map = erd.read_with(cx, |e, _| e.minimap_map().unwrap());
    let target = bounds.origin + point(px(MINIMAP_W / 2.), px(MINIMAP_H / 2.));
    let world = map.to_world(point(MINIMAP_W / 2., MINIMAP_H / 2.));
    cx.simulate_click(target, Modifiers::default());
    erd.read_with(cx, |e, _| {
        let (w, h) = e.view_size().unwrap();
        let center = e.to_world(e.viewport.get().unwrap().origin + point(px(w / 2.), px(h / 2.)));
        assert!((center.x - world.x).abs() < 0.5 && (center.y - world.y).abs() < 0.5);
        assert!(e.drag.is_none());
    });
}

#[gpui::test]
fn exports_svg_and_png(cx: &mut TestAppContext) {
    let (erd, cx, _) = open(cx);
    erd.update(cx, |e, cx| {
        let mut relations = relations();
        relations[0] = relations[0].clone().label("fk_posts_author");
        e.set_relations(relations, cx);
    });
    let (svg, png) = cx.update(|_, cx| {
        let e = erd.read(cx);
        (e.to_svg(cx), e.to_png(1., cx).unwrap())
    });
    assert!(svg.starts_with("<svg") && svg.ends_with("</svg>"));
    for text in ["users", "author_id", "uuid", "fk_posts_author", "<polyline"] {
        assert!(svg.contains(text), "{text}");
    }
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
}

#[gpui::test]
fn relations_set_after_the_tables_still_shape_the_layout(cx: &mut TestAppContext) {
    let (erd, cx, _) = open(cx);
    erd.update(cx, |e, cx| {
        let mut listed = tables();
        listed.swap(0, 1);
        let unplaced: Vec<ErdTable> = listed
            .into_iter()
            .map(|t| {
                ErdTable::new(t.id().clone(), t.name().clone())
                    .columns(t.columns_ref().iter().cloned())
            })
            .collect();
        e.set_relations(Vec::new(), cx);
        e.set_tables(unplaced, cx);
        let x = |e: &Erd, id: &str| e.table_position(id).map(|p| p.x);
        let reading = |e: &Erd, id: &str| e.table_position(id).map(|p| (p.y, p.x));
        assert!(
            reading(e, "posts") < reading(e, "users"),
            "unrelated: in list order"
        );

        e.set_relations(relations(), cx);
        assert!(
            x(e, "posts") > x(e, "users"),
            "posts now sits right of users"
        );

        let auto = e.table_position("tags");
        e.set_table_position("tags", point(900., 900.), cx);
        e.set_relations(relations(), cx);
        assert_eq!(e.table_position("tags"), Some(point(900., 900.)));
        e.relayout(cx);
        assert_eq!(e.table_position("tags"), auto);
    });
}
