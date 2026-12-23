use std::{cell::RefCell, rc::Rc};

use gpui::{
    Entity, Modifiers, MouseButton, TestAppContext, VisualTestContext, point, prelude::*, px,
};

use super::*;

/**
 * A 400×300 map of three features: a square from 0 to 10, a point at
 * (20, 5) and a line from (0, 20) to (20, 20).
 */
fn open(
    cx: &mut TestAppContext,
) -> (
    Entity<ShapeMap>,
    Rc<RefCell<Vec<ShapeMapEvent>>>,
    &mut VisualTestContext,
) {
    cx.update(crate::init);
    let events = Rc::new(RefCell::new(Vec::new()));
    let log = events.clone();
    let slot = Rc::new(RefCell::new(None));
    let view_slot = slot.clone();
    let (_, cx) = cx.add_window_view(move |_, cx| {
        let map = cx.new(|cx| {
            let mut map = ShapeMap::new(cx);
            map.set_features(
                vec![
                    ShapeFeature {
                        id: 10,
                        parts: Arc::from([ShapeViewPart::Polygon(vec![vec![
                            (0., 0.),
                            (10., 0.),
                            (10., 10.),
                            (0., 10.),
                            (0., 0.),
                        ]])]),
                    },
                    ShapeFeature {
                        id: 11,
                        parts: Arc::from([ShapeViewPart::Point(20., 5.)]),
                    },
                    ShapeFeature {
                        id: 12,
                        parts: Arc::from([ShapeViewPart::Line(vec![(0., 20.), (20., 20.)])]),
                    },
                ],
                cx,
            );
            map
        });
        cx.subscribe(&map, move |_, _, event: &ShapeMapEvent, _| {
            log.borrow_mut().push(*event);
        })
        .detach();
        *view_slot.borrow_mut() = Some(map.clone());
        Host(map)
    });
    cx.run_until_parked();
    let map = slot.borrow_mut().take().expect("made");
    (map, events, cx)
}

struct Host(Entity<ShapeMap>);

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().w(px(400.)).h(px(300.)).child(self.0.clone())
    }
}

fn screen(map: &Entity<ShapeMap>, at: (f64, f64), cx: &mut VisualTestContext) -> Point<Pixels> {
    map.read_with(cx, |map, _| {
        let (w, h) = map.size().expect("painted");
        let bounds = map.viewport.get().expect("painted");
        let p = ShapeMap::fit_at(map.view_now(w, h).expect("a view"), w, h).place(at);
        point(bounds.origin.x + px(p.x), bounds.origin.y + px(p.y))
    })
}

fn click(at: Point<Pixels>, modifiers: Modifiers, cx: &mut VisualTestContext) {
    cx.simulate_mouse_down(at, MouseButton::Left, modifiers);
    cx.simulate_mouse_up(at, MouseButton::Left, modifiers);
    cx.run_until_parked();
}

#[gpui::test]
fn a_press_picks_the_feature_under_it(cx: &mut TestAppContext) {
    let (map, events, cx) = open(cx);
    click(screen(&map, (5., 5.), cx), Modifiers::none(), cx);
    click(screen(&map, (20., 5.), cx), Modifiers::shift(), cx);
    click(screen(&map, (10., 20.), cx), Modifiers::none(), cx);
    click(screen(&map, (15., 12.), cx), Modifiers::none(), cx);
    assert_eq!(
        *events.borrow(),
        [
            ShapeMapEvent::Picked {
                id: Some(10),
                extend: false
            },
            ShapeMapEvent::Picked {
                id: Some(11),
                extend: true
            },
            ShapeMapEvent::Picked {
                id: Some(12),
                extend: false
            },
            ShapeMapEvent::Picked {
                id: None,
                extend: false
            },
        ]
    );
}

#[gpui::test]
fn a_drag_pans_and_picks_nothing(cx: &mut TestAppContext) {
    let (map, events, cx) = open(cx);
    let start = screen(&map, (5., 5.), cx);
    cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(
        start + point(px(40.), px(0.)),
        MouseButton::Left,
        Modifiers::none(),
    );
    cx.simulate_mouse_up(
        start + point(px(40.), px(0.)),
        MouseButton::Left,
        Modifiers::none(),
    );
    cx.run_until_parked();
    assert!(events.borrow().is_empty(), "no pick");
    let moved = screen(&map, (5., 5.), cx);
    assert!(
        (moved.x - start.x - px(40.)).abs() < px(1.),
        "{start:?} → {moved:?}"
    );
}

#[gpui::test]
fn zooming_fitting_and_zooming_to_the_selection(cx: &mut TestAppContext) {
    let (map, _, cx) = open(cx);
    let scale = |cx: &mut VisualTestContext| {
        map.read_with(cx, |map, _| {
            let (w, h) = map.size().unwrap();
            map.view_now(w, h).unwrap().scale
        })
    };
    let fitted = scale(cx);
    map.update(cx, |map, cx| map.zoom_by(ZOOM_STEP, cx));
    assert!((scale(cx) - fitted * ZOOM_STEP).abs() < 1e-9);
    map.update(cx, |map, cx| map.zoom_by(1e-9, cx));
    assert!(
        (scale(cx) - fitted * ZOOM_RANGE.0).abs() < 1e-9,
        "held at the limit"
    );
    map.update(cx, ShapeMap::fit);
    assert!((scale(cx) - fitted).abs() < 1e-9);

    map.update(cx, |map, cx| {
        map.set_selected([10], cx);
        map.zoom_to_selected(cx);
    });
    assert!(scale(cx) > fitted * 1.5);
    let middle = map.read_with(cx, |map, _| map.view.unwrap().center);
    assert_eq!(middle, (5., 5.));

    let before = scale(cx);
    map.update(cx, |map, cx| {
        map.set_selected([11], cx);
        map.zoom_to_selected(cx);
    });
    assert!((scale(cx) - before).abs() < 1e-9);
    assert_eq!(
        map.read_with(cx, |map, _| map.view.unwrap().center),
        (20., 5.)
    );
}

#[gpui::test]
fn zooming_keeps_what_is_under_the_pointer_still(cx: &mut TestAppContext) {
    let (map, _, cx) = open(cx);
    let anchor = screen(&map, (10., 10.), cx);
    map.update(cx, |map, _| {
        let (w, h) = map.size().unwrap();
        let local = map.local(anchor);
        map.zoom_at(2., local, w, h);
    });
    cx.run_until_parked();
    let after = screen(&map, (10., 10.), cx);
    assert!((after.x - anchor.x).abs() < px(0.5) && (after.y - anchor.y).abs() < px(0.5));
}

#[gpui::test]
fn the_area_tool_draws_a_box_once_then_pans_again(cx: &mut TestAppContext) {
    let (map, events, cx) = open(cx);
    map.update(cx, |map, cx| map.set_drawing(true, cx));
    assert!(
        !map.read_with(cx, |map, _| map.drawing),
        "not offered, not armed"
    );
    map.update(cx, |map, cx| {
        map.set_area_tool(Some("Filter by area".into()), cx);
        map.set_drawing(true, cx);
    });
    let (from, to) = (screen(&map, (0., 10.), cx), screen(&map, (10., 0.), cx));
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    assert!(cx.debug_bounds("shape-map").is_some());
    let before = screen(&map, (5., 5.), cx);
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    let drawn = events.borrow().clone();
    let [ShapeMapEvent::Area { min, max }] = drawn.as_slice() else {
        panic!("one box: {:?}", events.borrow());
    };
    assert!(
        (min.0 - 0.).abs() < 0.1 && (min.1 - 0.).abs() < 0.1,
        "{min:?}"
    );
    assert!(
        (max.0 - 10.).abs() < 0.1 && (max.1 - 10.).abs() < 0.1,
        "{max:?}"
    );
    assert_eq!(screen(&map, (5., 5.), cx), before, "drawing doesn't pan");
    assert!(
        !map.read_with(cx, |map, _| map.drawing),
        "one box, then off"
    );

    map.update(cx, |map, cx| {
        map.set_drawing(true, cx);
        map.set_area_tool(None, cx);
    });
    assert!(!map.read_with(cx, |map, _| map.drawing));
}

#[gpui::test]
fn geographic_features_are_drawn_in_mercator_and_boxes_come_back_in_degrees(
    cx: &mut TestAppContext,
) {
    let (map, events, cx) = open(cx);
    map.update(cx, |map, cx| {
        map.set_geographic(true, cx);
        map.set_area_tool(Some("Filter by area".into()), cx);
        map.set_drawing(true, cx);
    });
    cx.run_until_parked();
    let line = map.read_with(cx, |map, _| map.extent.expect("an extent").max.1);
    assert!(line > 20.1, "{line}");
    let at = |c: (f64, f64)| globe::project(c);
    let (from, to) = (
        screen(&map, at((0., 10.)), cx),
        screen(&map, at((10., 0.)), cx),
    );
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    let drawn = events.borrow().clone();
    let [ShapeMapEvent::Area { min, max }] = drawn.as_slice() else {
        panic!("one box: {drawn:?}");
    };
    assert!(min.0.abs() < 0.1 && min.1.abs() < 0.1, "{min:?}");
    assert!(
        (max.0 - 10.).abs() < 0.1 && (max.1 - 10.).abs() < 0.1,
        "in degrees, not projected: {max:?}"
    );
    events.borrow_mut().clear();
    click(screen(&map, at((20., 5.)), cx), Modifiers::none(), cx);
    assert_eq!(
        events.borrow().as_slice(),
        [ShapeMapEvent::Picked {
            id: Some(11),
            extend: false
        }]
    );
}

#[gpui::test]
fn tiles_are_fetched_for_the_view_shown_and_credited(cx: &mut TestAppContext) {
    let (map, _, cx) = open(cx);
    let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = asked.clone();
    let tiles = MapTiles::new("© Test", move |tile| {
        let had = log.lock().ok().map(|mut log| {
            log.push(tile);
            log.len()
        });
        // The first tile asked for fails; the rest come in.
        async move { (had? > 1).then(|| b"\x89PNG\r\n\x1a\n".to_vec()) }
    });
    map.update(cx, |map, cx| map.set_tiles(Some(tiles.clone()), cx));
    cx.run_until_parked();
    assert!(asked.lock().unwrap().is_empty(), "not geographic: no tiles");
    assert!(cx.debug_bounds("shape-map-credit").is_none());

    map.update(cx, |map, cx| map.set_geographic(true, cx));
    cx.run_until_parked();
    let wanted = map.read_with(cx, |map, _| map.wanted_tiles().expect("tiles").1);
    let fetched = asked.lock().unwrap().clone();
    assert!(!wanted.is_empty());
    assert_eq!(fetched.len(), wanted.len(), "each wanted tile once");
    map.read_with(cx, |map, _| {
        let layer = map.tiles.as_ref().expect("tiles");
        assert_eq!(layer.in_flight(), 0);
        let failed = layer
            .tiles
            .values()
            .filter(|t| matches!(t, TileState::Failed(_)))
            .count();
        assert_eq!(failed, 1, "the first, kept as failed");
    });
    assert!(cx.debug_bounds("shape-map-credit").is_some());

    map.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    assert_eq!(asked.lock().unwrap().len(), wanted.len());

    map.update(cx, |map, cx| map.set_tiles(Some(tiles.clone()), cx));
    cx.run_until_parked();
    assert_eq!(asked.lock().unwrap().len(), wanted.len());

    map.update(cx, |map, _| {
        let layer = map.tiles.as_mut().expect("tiles");
        for state in layer.tiles.values_mut() {
            if let TileState::Failed(at) = state {
                *at = Instant::now().checked_sub(TILE_RETRY).expect("past");
            }
        }
    });
    cx.executor().advance_clock(TILE_RETRY);
    cx.run_until_parked();
    assert_eq!(asked.lock().unwrap().len(), wanted.len() + 1);

    let other = MapTiles::new("© Test", |_| async { None });
    map.update(cx, |map, cx| {
        map.set_tiles(Some(other), cx);
        let stale = map.tile_source - 1;
        let tile = Tile { z: 0, x: 0, y: 0 };
        map.tile_arrived(tile, stale, Some(b"\x89PNG".to_vec()), cx);
        assert!(!matches!(
            map.tiles.as_ref().and_then(|l| l.tiles.get(&tile)),
            Some(TileState::Ready(_))
        ));
    });
}

#[gpui::test]
fn tiles_coming_in_together_repaint_once(cx: &mut TestAppContext) {
    let (map, _, cx) = open(cx);
    /*
     * Tiles that fail still come in; none has an image for gpui to load,
     * which would repaint the map itself.
     */
    let tiles = MapTiles::new("© Test", |_| async { None });
    map.update(cx, |map, cx| {
        map.set_geographic(true, cx);
        map.set_tiles(Some(tiles), cx);
    });
    cx.run_until_parked();
    cx.executor().advance_clock(TILE_BATCH);
    cx.run_until_parked();
    let repaints = Rc::new(std::cell::Cell::new(0));
    let count = repaints.clone();
    let _watch = cx.update(|_, cx| cx.observe(&map, move |_, _| count.set(count.get() + 1)));
    map.update(cx, |map, cx| {
        let wanted = map.wanted_tiles().expect("tiles").1;
        map.tiles.as_mut().expect("tiles").tiles.clear();
        map.fetch_tiles(&wanted, cx);
    });
    cx.run_until_parked();
    let had = map.read_with(cx, |map, _| {
        let layer = map.tiles.as_ref().expect("tiles");
        (layer.tiles.len(), layer.in_flight())
    });
    assert_eq!(had.1, 0, "all in, each asking for the next");
    assert!(
        had.0 > TILES_AT_ONCE,
        "more than one batch's worth: {had:?}"
    );
    assert_eq!(repaints.get(), 0, "none yet: the batch is still open");
    cx.executor().advance_clock(TILE_BATCH);
    cx.run_until_parked();
    assert_eq!(repaints.get(), 1, "one repaint for them all");
}

#[gpui::test]
fn tiles_the_view_has_left_are_given_up(cx: &mut TestAppContext) {
    let (map, _, cx) = open(cx);
    let tiles = MapTiles::new("© Test", |_| std::future::pending());
    map.update(cx, |map, cx| {
        map.set_geographic(true, cx);
        map.set_tiles(Some(tiles), cx);
    });
    cx.run_until_parked();
    let first = map.read_with(cx, |map, _| map.tiles.as_ref().expect("tiles").in_flight());
    assert_eq!(first, TILES_AT_ONCE, "as many as allowed, then waiting");
    map.update(cx, |map, cx| {
        map.view = Some(View {
            scale: 256. * 1024. / 360.,
            center: (100., 50.),
        });
        cx.notify();
    });
    cx.run_until_parked();
    map.read_with(cx, |map, _| {
        let wanted = map.wanted_tiles().expect("tiles").1;
        let layer = map.tiles.as_ref().expect("tiles");
        assert_eq!(layer.in_flight(), TILES_AT_ONCE);
        assert!(
            layer.tiles.keys().all(|tile| wanted.contains(tile)),
            "none of the old view's left waiting"
        );
    });
}

#[gpui::test]
fn save_asks_for_the_picture_which_draws_the_view_as_it_shows(cx: &mut TestAppContext) {
    let (map, events, cx) = open(cx);
    map.update(cx, |map, cx| map.set_selected([11], cx));
    cx.run_until_parked();
    let at = cx
        .debug_bounds("shape-map-save")
        .expect("the save button")
        .center();
    cx.simulate_click(at, Modifiers::none());
    assert_eq!(events.borrow().last(), Some(&ShapeMapEvent::SaveImage));

    let picture = cx
        .update(|_, cx| map.read(cx).picture(cx))
        .expect("a picture");
    let svg = picture.svg();
    assert!(svg.starts_with("<svg"), "{svg}");
    assert!(svg.contains("fill-rule=\"evenodd\""), "the polygon");
    assert_eq!(svg.matches("<circle").count(), 1, "the point");
    let selected_radius = format!(
        "r=\"{}\"",
        crate::components::shape_view::DOT_RADIUS * SELECTED_WEIGHT
    );
    assert!(
        svg.contains(&selected_radius),
        "the picked point, larger: {svg}"
    );
    assert!(!svg.contains("<image"), "no tiles without a source");
    let png = std::thread::spawn(move || picture.png(2.))
        .join()
        .expect("the thread")
        .expect("renders");
    assert!(png.starts_with(b"\x89PNG"));
}

#[gpui::test]
fn the_picture_draws_what_the_window_draws(cx: &mut TestAppContext) {
    let (map, _, cx) = open(cx);
    map.update(cx, |map, cx| map.set_selected([10], cx));
    cx.run_until_parked();
    cx.update(|_, cx| {
        let map = map.read(cx);
        let scene = map.scene(cx);
        let order: Vec<(usize, f32)> = scene
            .drawn()
            .map(|(feature, _, weight)| (feature.id, weight))
            .collect();
        assert_eq!(order, [(11, 1.), (12, 1.), (10, SELECTED_WEIGHT)]);
        let (_, selected_color, _) = scene.drawn().last().expect("drawn");
        assert_eq!(selected_color, cx.theme().colors.chart(1));
        let svg = map.picture(cx).expect("a picture").svg();
        let polygon = svg
            .lines()
            .find(|line| line.contains("fill-rule=\"evenodd\""))
            .expect("the polygon");
        assert!(
            polygon.contains(&crate::components::svg::css(selected_color)),
            "{polygon}"
        );
    });
}

#[gpui::test]
fn print_layout_lays_the_view_on_a_page_with_its_legend_and_scale(cx: &mut TestAppContext) {
    let (map, events, cx) = open(cx);
    map.update(cx, |map, cx| {
        map.set_geographic(true, cx);
        map.set_selected([10], cx);
    });
    cx.run_until_parked();
    let at = cx
        .debug_bounds("shape-map-layout")
        .expect("the layout button")
        .center();
    cx.simulate_click(at, Modifiers::none());
    assert_eq!(events.borrow().last(), Some(&ShapeMapEvent::SaveLayout));

    let picture = cx
        .update(|_, cx| map.read(cx).picture(cx))
        .expect("a picture");
    let layout = MapLayout {
        title: "Bus stops".into(),
        paper: Paper::A4,
        orientation: PageOrientation::Landscape,
        subject: Some("stops.place".into()),
        credit: Some("Land: Natural Earth".into()),
    };
    let page = picture.layout(&layout);
    let svg = page.svg();
    assert!(
        svg.contains(r#"width="841.89" height="595.28""#),
        "A4 on its side"
    );
    for text in [">Bus stops<", ">stops.place<", ">N<", "Land: Natural Earth"] {
        assert!(svg.contains(text), "{text} in {svg}");
    }
    assert!(
        svg.contains(">Selected areas<"),
        "the selected polygon's entry"
    );
    assert!(
        svg.contains(" km<") || svg.contains(" m<"),
        "a scale bar's distance"
    );
    assert!(svg.contains("clip-path"), "the map cut to its frame");

    let (png, pdf) = std::thread::spawn(move || (page.png(72.), page.pdf()))
        .join()
        .expect("the thread");
    let png = image::load_from_memory(&png.expect("renders")).expect("a PNG");
    assert_eq!((png.width(), png.height()), (842, 595));
    let pdf = pdf.expect("writes");
    assert!(pdf.starts_with(b"%PDF-"));

    map.update(cx, |map, cx| map.set_geographic(false, cx));
    cx.run_until_parked();
    let flat = cx
        .update(|_, cx| map.read(cx).picture(cx))
        .expect("a picture")
        .layout(&layout)
        .svg();
    assert!(!flat.contains(" km<") && !flat.contains(" m<"), "{flat}");
}

#[gpui::test]
fn a_long_legend_wraps_clear_of_the_credit_and_the_margin(cx: &mut TestAppContext) {
    let (map, _, cx) = open(cx);
    map.update(cx, |map, cx| {
        map.set_geographic(true, cx);
        map.set_selected([10], cx);
    });
    cx.run_until_parked();
    let narrow = MapLayout {
        title: "Bus stops".into(),
        paper: Paper::A4,
        orientation: PageOrientation::Portrait,
        subject: Some("a_rather_long_table_name.its_spatial_column".into()),
        credit: Some("Land: Natural Earth".into()),
    };
    let page = cx
        .update(|_, cx| map.read(cx).picture(cx))
        .expect("a picture")
        .layout(&narrow);
    let texts: Vec<(f32, f32, f32)> = page
        .drawing()
        .marks
        .iter()
        .filter_map(|mark| match mark {
            crate::components::drawing::Mark::Text {
                at,
                size,
                weight,
                text,
                anchor,
                ..
            } if *anchor == crate::components::drawing::Anchor::Start => Some((
                at.x,
                at.x + crate::components::drawing::text_width(text, *size, *weight),
                at.y,
            )),
            _ => None,
        })
        .collect();
    let (width, _) = narrow.page_size();
    let credit_left = width
        - 36.
        - crate::components::drawing::text_width(
            "Land: Natural Earth",
            7.,
            crate::components::drawing::Weight::Regular,
        );
    let footer_top = texts.iter().map(|t| t.2).fold(0., f32::max) - 20.;
    for (left, right, y) in &texts {
        assert!(*right <= width - 36., "{left}..{right} within the margin");
        if *y > footer_top {
            assert!(*right < credit_left, "{left}..{right} clear of the credit");
        }
    }
    let rows: std::collections::BTreeSet<i32> = texts
        .iter()
        .filter(|t| t.2 > footer_top)
        .map(|t| t.2.round() as i32)
        .collect();
    assert_eq!(rows.len(), 2, "two rows: {texts:?}");
}
