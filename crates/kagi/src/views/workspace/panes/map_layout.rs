//! The map's print layout: a dialog asks for the title, paper, orientation and format, then saves the page.

use gpui::{App, Context, Entity, Focusable, SharedString, Window, div, prelude::*, px};
use ui::{
    Field, Form, InputEvent, MapLayout, PageOrientation, Paper, SegmentedControl, ShapeMap,
    TextInput, ToggleItem, prelude::*,
};

use super::map_ground::LAND_CREDIT;
use crate::views::workspace::io::save_as::save_as;

const WIDTH: f32 = 440.;
const TITLE_WIDTH: f32 = 260.;
/// A PNG page's dots per inch: sharp on paper and on screen.
const PNG_DPI: f32 = 200.;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Format {
    #[default]
    Pdf,
    Png,
}

impl Format {
    const ALL: [Self; 2] = [Self::Pdf, Self::Png];

    fn label(self) -> &'static str {
        match self {
            Self::Pdf => "PDF",
            Self::Png => "PNG",
        }
    }

    fn extension(self) -> &'static str {
        match self {
            Self::Pdf => "pdf",
            Self::Png => "png",
        }
    }
}

struct LayoutForm {
    title: Entity<TextInput>,
    paper: Paper,
    orientation: PageOrientation,
    format: Format,
}

impl Render for LayoutForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let choice = |id: &'static str, labels: Vec<&'static str>, value: &'static str| {
            SegmentedControl::new(id)
                .small()
                .items(labels.into_iter().map(|l| ToggleItem::new(l).label(l)))
                .value(value)
        };
        let paper = choice(
            "layout-paper",
            Paper::ALL.map(Paper::label).to_vec(),
            self.paper.label(),
        )
        .on_change(cx.listener(|this, value: &SharedString, _, cx| {
            if let Some(paper) = Paper::ALL.into_iter().find(|p| p.label() == value.as_ref()) {
                this.paper = paper;
                cx.notify();
            }
        }));
        let orientation = choice(
            "layout-orientation",
            PageOrientation::ALL.map(PageOrientation::label).to_vec(),
            self.orientation.label(),
        )
        .on_change(cx.listener(|this, value: &SharedString, _, cx| {
            if let Some(way) = PageOrientation::ALL
                .into_iter()
                .find(|o| o.label() == value.as_ref())
            {
                this.orientation = way;
                cx.notify();
            }
        }));
        let format = choice(
            "layout-format",
            Format::ALL.map(Format::label).to_vec(),
            self.format.label(),
        )
        .on_change(cx.listener(|this, value: &SharedString, _, cx| {
            if let Some(format) = Format::ALL
                .into_iter()
                .find(|f| f.label() == value.as_ref())
            {
                this.format = format;
                cx.notify();
            }
        }));
        Form::new()
            .rows()
            .field(Field::new(div().w(px(TITLE_WIDTH)).child(self.title.clone())).label("Title"))
            .field(Field::new(paper).label("Paper"))
            .field(Field::new(orientation).label("Orientation"))
            .field(Field::new(format).label("Format"))
    }
}

/// Asks how to lay out `map` (its shapes from `column`), then saves it.
pub fn ask(map: &Entity<ShapeMap>, column: &str, window: &mut Window, cx: &mut App) {
    let title = cx.new(|cx| {
        let mut input = TextInput::new(window, cx).placeholder("Title").small();
        input.set_text(column.to_owned(), cx);
        input
    });
    let form = cx.new(|_| LayoutForm {
        title: title.clone(),
        paper: Paper::default(),
        orientation: PageOrientation::default(),
        format: Format::default(),
    });
    let save = {
        let (map, form, column) = (map.clone(), form.clone(), column.to_owned());
        move |window: &mut Window, cx: &mut App| {
            window.close_dialog(cx);
            save(&map, &form, &column, window, cx);
        }
    };
    let submit = {
        let save = save.clone();
        window.subscribe(&title, cx, move |_, event: &InputEvent, window, cx| {
            if let InputEvent::Submit(_) = event {
                save(window, cx);
            }
        })
    };
    window.open_dialog(cx, move |dialog, _, _| {
        let _held = &submit;
        let save = save.clone();
        dialog
            .title("Print layout")
            .description(
                "The map as it shows, on a page with a legend, a scale bar and its credit.",
            )
            .width(px(WIDTH))
            .child(form.clone())
            .footer(
                Button::new("cancel-map-layout")
                    .label("Cancel")
                    .outline()
                    .xsmall()
                    .on_click(|_, window, cx| window.close_dialog(cx)),
            )
            .footer(
                Button::new("save-map-layout")
                    .label("Save")
                    .xsmall()
                    .on_click(move |_, window, cx| save(window, cx)),
            )
    });
    let focus = title.read(cx).focus_handle(cx);
    focus.focus(window, cx);
}

fn save(
    map: &Entity<ShapeMap>,
    form: &Entity<LayoutForm>,
    column: &str,
    window: &mut Window,
    cx: &mut App,
) {
    let failed = |error: String, window: &mut Window, cx: &mut App| {
        window.push_toast(
            cx,
            Toast::new("Could not lay out the map")
                .description(error)
                .variant(ToastVariant::Destructive),
        );
    };
    let Some(picture) = map.read(cx).picture(cx) else {
        failed("It hasn't been drawn yet.".into(), window, cx);
        return;
    };
    let form = form.read(cx);
    let title = form.title.read(cx).text().trim().to_owned();
    let layout = MapLayout {
        title: title.clone().into(),
        paper: form.paper,
        orientation: form.orientation,
        subject: Some(column.to_owned().into()),
        credit: map.read(cx).is_geographic().then(|| LAND_CREDIT.into()),
    };
    let format = form.format;
    let stem = if title.is_empty() { column } else { &title };
    let name = format!("{}.{}", file_stem(stem), format.extension());
    let bytes = cx.background_executor().spawn(async move {
        let page = picture.layout(&layout);
        match format {
            Format::Pdf => page.pdf(),
            Format::Png => page.png(PNG_DPI),
        }
    });
    window
        .spawn(cx, async move |cx| {
            let bytes = bytes.await;
            cx.update(|window, cx| match bytes {
                Ok(bytes) => save_as(&name, bytes, "the map", window, cx),
                Err(error) => failed(error.to_string(), window, cx),
            })
            .ok();
        })
        .detach();
}

/// `title` as a file name: characters a file system refuses dropped.
fn file_stem(title: &str) -> String {
    let stem: String = title
        .chars()
        .filter(|c| !matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
        .filter(|c| !c.is_control())
        .collect();
    let stem = stem.trim();
    if stem.is_empty() {
        "map".into()
    } else {
        stem.into()
    }
}

#[cfg(test)]
mod tests {
    use super::file_stem;

    #[test]
    fn titles_become_file_names() {
        assert_eq!(
            file_stem("Bus stops: Jakarta / 2026"),
            "Bus stops Jakarta  2026"
        );
        assert_eq!(file_stem("  ??  "), "map");
        assert_eq!(file_stem("Zones 市場"), "Zones 市場");
    }
}
