use gpui::{Context, IntoElement, Render, TestAppContext, Window, div, px};

use super::*;

struct Host(Box<dyn Fn() -> AnyElement>);

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().w(px(600.)).child((self.0)())
    }
}

fn show(
    cx: &mut TestAppContext,
    build: impl Fn() -> AnyElement + 'static,
) -> &mut gpui::VisualTestContext {
    cx.update(crate::init);
    let (_, cx) = cx.add_window_view(|_, _| Host(Box::new(build)));
    cx.run_until_parked();
    cx
}

fn control() -> gpui::Div {
    div()
        .h(px(32.))
        .w_full()
        .debug_selector(|| "control".into())
}

#[gpui::test]
fn a_field_shows_label_control_and_description(cx: &mut TestAppContext) {
    let cx = show(cx, || {
        Field::new(control())
            .label("Email")
            .description("Used for receipts.")
            .into_any_element()
    });
    let (label, control, description) = (
        cx.debug_bounds("field-label").expect("label"),
        cx.debug_bounds("control").expect("control"),
        cx.debug_bounds("field-description").expect("description"),
    );
    assert!(label.bottom() <= control.top(), "the label is above");
    assert!(control.bottom() <= description.top(), "the help is below");
    assert!(cx.debug_bounds("field-error").is_none());
    assert!(cx.debug_bounds("field-outline").is_none());
}

#[gpui::test]
fn an_error_replaces_the_description_and_outlines_the_control(cx: &mut TestAppContext) {
    let cx = show(cx, || {
        Field::new(control())
            .label("Email")
            .description("Used for receipts.")
            .error(Some("Enter an email"))
            .into_any_element()
    });
    assert!(cx.debug_bounds("field-error").is_some());
    assert!(
        cx.debug_bounds("field-description").is_none(),
        "the error takes its place"
    );
    let (outline, control) = (
        cx.debug_bounds("field-outline").unwrap(),
        cx.debug_bounds("control").unwrap(),
    );
    assert_eq!(outline, control, "the outline hugs the control");
}

#[gpui::test]
fn the_outline_can_be_left_off(cx: &mut TestAppContext) {
    let cx = show(cx, || {
        Field::new(control())
            .error(Some("No"))
            .no_outline()
            .into_any_element()
    });
    assert!(cx.debug_bounds("field-error").is_some());
    assert!(cx.debug_bounds("field-outline").is_none());
}

#[gpui::test]
fn no_error_means_none_shown(cx: &mut TestAppContext) {
    let cx = show(cx, || {
        Field::new(control()).error(None::<&str>).into_any_element()
    });
    assert!(cx.debug_bounds("field-error").is_none());
    assert!(
        cx.debug_bounds("field-label").is_none(),
        "no label unless asked"
    );
}

#[gpui::test]
fn a_label_beside_the_control_lines_up_with_it(cx: &mut TestAppContext) {
    let cx = show(cx, || {
        Field::new(control().h(Size::Small.control_height()))
            .label("Email")
            .label_width(px(120.))
            .into_any_element()
    });
    let (label, control) = (
        cx.debug_bounds("field-label").unwrap(),
        cx.debug_bounds("control").unwrap(),
    );
    assert!(label.right() <= control.left(), "the label is to the left");
    assert!(
        control.left() >= label.left() + px(120.),
        "after its column"
    );
    assert!(
        (label.center().y - control.center().y).abs() < px(1.),
        "level with the control"
    );
}

#[gpui::test]
fn a_label_is_level_with_a_control_lower_than_its_line(cx: &mut TestAppContext) {
    let cx = show(cx, || {
        Field::new(control().h(px(16.)))
            .label("Color")
            .label_width(px(120.))
            .into_any_element()
    });
    let (label, control) = (
        cx.debug_bounds("field-label").unwrap(),
        cx.debug_bounds("control").unwrap(),
    );
    assert!((label.center().y - control.center().y).abs() < px(1.));
}

#[gpui::test]
fn a_form_stacks_fields_and_puts_the_actions_at_the_bottom_right(cx: &mut TestAppContext) {
    let cx = show(cx, || {
        Form::new()
            .title("Profile")
            .description("Shown publicly.")
            .field(
                Field::new(div().h(px(32.)).w_full().debug_selector(|| "first".into()))
                    .label("Name"),
            )
            .field(
                Field::new(div().h(px(32.)).w_full().debug_selector(|| "second".into()))
                    .label("Bio"),
            )
            .action(
                div()
                    .w(px(60.))
                    .h(px(24.))
                    .debug_selector(|| "cancel".into()),
            )
            .action(div().w(px(60.)).h(px(24.)).debug_selector(|| "save".into()))
            .into_any_element()
    });
    let (first, second) = (
        cx.debug_bounds("first").unwrap(),
        cx.debug_bounds("second").unwrap(),
    );
    assert!(first.bottom() < second.top(), "stacked in order");
    let (cancel, save) = (
        cx.debug_bounds("cancel").unwrap(),
        cx.debug_bounds("save").unwrap(),
    );
    assert!(cancel.right() <= save.left(), "actions keep their order");
    assert!(save.top() > second.bottom(), "under the fields");
    let form = cx.debug_bounds("form").unwrap();
    assert_eq!(save.right(), form.right(), "at the right edge");
}

#[gpui::test]
fn a_form_label_width_lines_up_every_control(cx: &mut TestAppContext) {
    let cx = show(cx, || {
        Form::new()
            .label_width(px(120.))
            .field(
                Field::new(div().h(px(32.)).w_full().debug_selector(|| "first".into()))
                    .label("Name"),
            )
            .field(
                Field::new(div().h(px(32.)).w_full().debug_selector(|| "second".into()))
                    .label("A longer label"),
            )
            .child(div().debug_selector(|| "between".into()).h(px(1.)))
            .into_any_element()
    });
    let (first, second) = (
        cx.debug_bounds("first").unwrap(),
        cx.debug_bounds("second").unwrap(),
    );
    assert_eq!(
        first.left(),
        second.left(),
        "controls start at the same column"
    );
    assert!(cx.debug_bounds("between").is_some(), "other children stay");
}

#[gpui::test]
fn a_reset_icon_follows_the_control_and_calls_back(cx: &mut TestAppContext) {
    let resets = Rc::new(std::cell::Cell::new(0));
    let counted = resets.clone();
    let cx = show(cx, move || {
        let counted = counted.clone();
        Field::new(
            div()
                .h(px(32.))
                .w(px(200.))
                .debug_selector(|| "control".into()),
        )
        .label("Size")
        .reset("reset-size", move |_, _| counted.set(counted.get() + 1))
        .into_any_element()
    });
    let control = cx.debug_bounds("control").expect("control");
    let reset = cx.debug_bounds("field-reset").expect("reset icon");
    assert!(reset.left() >= control.right(), "after the control");
    assert!(reset.left() - control.right() < px(16.), "right beside it");
    cx.simulate_click(reset.center(), gpui::Modifiers::none());
    assert_eq!(resets.get(), 1);
}

#[gpui::test]
fn a_field_without_reset_shows_no_icon(cx: &mut TestAppContext) {
    let cx = show(cx, || {
        Field::new(control()).label("Name").into_any_element()
    });
    assert!(cx.debug_bounds("field-reset").is_none());
}

#[gpui::test]
fn rows_put_controls_at_the_end_lined_up_with_or_without_a_reset(cx: &mut TestAppContext) {
    let cx = show(cx, || {
        let control = |name: &'static str| {
            div()
                .h(px(28.))
                .w(px(120.))
                .debug_selector(move || name.into())
        };
        Form::new()
            .rows()
            .field(
                Field::new(control("plain"))
                    .label("Size")
                    .description("How big."),
            )
            .field(Field::new(control("changed")).reset("reset-font", |_, _| {}))
            .into_any_element()
    });
    let (plain, changed) = (
        cx.debug_bounds("plain").expect("plain control"),
        cx.debug_bounds("changed").expect("changed control"),
    );
    let label = cx.debug_bounds("field-label").expect("label");
    assert!(label.right() <= plain.left(), "label on the left");
    assert_eq!(plain.right(), changed.right(), "controls line up");
    let reset = cx.debug_bounds("field-reset").expect("reset icon");
    assert!(
        reset.right() <= changed.left(),
        "the reset before its control"
    );
    let description = cx.debug_bounds("field-description").expect("description");
    assert!(description.top() >= label.bottom(), "under the label");
}

#[gpui::test]
fn a_rows_group_puts_its_rows_in_a_card_between_its_title_and_note(cx: &mut TestAppContext) {
    let cx = show(cx, || {
        let control = |name: &'static str| {
            div()
                .h(px(28.))
                .w(px(120.))
                .debug_selector(move || name.into())
        };
        Form::new()
            .rows()
            .group(
                FormGroup::new()
                    .title("Theme")
                    .field(Field::new(control("mode")).label("Mode"))
                    .field(Field::new(control("light")).label("Light theme"))
                    .description("Match the system follows macOS."),
            )
            .into_any_element()
    });
    let title = cx.debug_bounds("form-group-title").expect("title");
    let card = cx.debug_bounds("form-card").expect("card");
    let note = cx.debug_bounds("form-group-description").expect("note");
    let (mode, light) = (
        cx.debug_bounds("mode").expect("mode"),
        cx.debug_bounds("light").expect("light"),
    );
    assert!(title.bottom() <= card.top(), "the title above the card");
    assert!(note.top() >= card.bottom(), "the note under it");
    for control in [mode, light] {
        assert!(card.contains(&control.center()), "each row in the card");
    }
    assert_eq!(mode.right(), light.right(), "controls line up");
}

#[gpui::test]
fn rows_outside_a_group_share_one_card(cx: &mut TestAppContext) {
    let cx = show(cx, || {
        Form::new()
            .rows()
            .field(Field::new(div()).label("One"))
            .field(Field::new(div()).label("Two"))
            .into_any_element()
    });
    let card = cx.debug_bounds("form-card").expect("card");
    let labels = cx.debug_bounds("field-label").expect("label");
    assert!(card.contains(&labels.center()), "in the card");
    assert!(cx.debug_bounds("form-group-title").is_none(), "no title");
}

#[test]
fn matching_keeps_the_fields_and_groups_holding_every_word() {
    let form = || {
        Form::new()
            .field(Field::new(div()).label("Vim mode"))
            .child(div())
            .group(
                FormGroup::new()
                    .title("Text")
                    .field(
                        Field::new(div())
                            .label("Font")
                            .description("Monospace only."),
                    )
                    .field(Field::new(div()).label("Tab size")),
            )
    };
    let kept = |query: &str| {
        form().matching(query).map(|form| {
            form.items
                .iter()
                .map(|item| match item {
                    Item::Entry(_) => 1,
                    Item::Group(group) => group.entries.len(),
                })
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(kept("MODE vim"), Some(vec![1]));
    assert_eq!(
        kept("font monospace"),
        Some(vec![1]),
        "label and description"
    );
    assert_eq!(
        kept("text"),
        Some(vec![2]),
        "the title keeps its group whole"
    );
    assert_eq!(kept("vim font"), None);
}
