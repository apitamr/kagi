use std::sync::Arc;

use gpui::{Image, ImageFormat, hsla, point};

use super::*;

fn page() -> Drawing {
    let ink = hsla(0., 0., 0.1, 1.);
    let mut drawing = Drawing::new(200., 100.);
    drawing.marks = vec![
        Mark::Rect {
            origin: point(0., 0.),
            size: (200., 100.),
            fill: Some(hsla(0., 0., 1., 1.)),
            stroke: None,
        },
        Mark::Group {
            offset: point(10., 10.),
            clip: Some((50., 50.)),
            marks: vec![Mark::Path {
                subpaths: vec![Subpath {
                    points: vec![point(0., 0.), point(80., 0.), point(80., 80.)],
                    closed: true,
                }],
                fill: Some(ink.opacity(0.5)),
                stroke: Some(Stroke {
                    color: ink,
                    width: 1.5,
                    round: true,
                }),
                even_odd: true,
            }],
        },
        Mark::Dot {
            center: point(100., 50.),
            radius: 3.,
            fill: ink,
        },
        Mark::Text {
            at: point(190., 90.),
            size: 12.,
            anchor: Anchor::End,
            weight: Weight::Bold,
            color: ink,
            text: "Jakarta & <co>".into(),
        },
    ];
    drawing
}

#[test]
fn svg_has_each_mark_with_its_text_escaped_and_its_clip() {
    let svg = page().svg();
    assert!(svg.starts_with("<svg"), "{svg}");
    assert!(svg.contains(r#"clip-path="url(#clip1)""#), "{svg}");
    assert!(svg.contains(r#"fill-rule="evenodd""#), "{svg}");
    assert!(svg.contains("Jakarta &amp; &lt;co&gt;"), "{svg}");
    assert!(svg.contains(r#"font-weight="bold""#), "{svg}");
    assert!(svg.contains("<circle"), "{svg}");
}

#[test]
fn the_png_renders_at_its_scale() {
    let png = page().png(2.).unwrap();
    let image = image::load_from_memory(&png).unwrap();
    assert_eq!((image.width(), image.height()), (400, 200));
}

#[test]
fn the_pdf_is_one_page_with_the_face_used_embedded() {
    let pdf = page().pdf().unwrap();
    let text = String::from_utf8_lossy(&pdf);
    assert!(text.starts_with("%PDF-"), "a PDF");
    assert!(
        text.contains("/MediaBox [0 0 200 100]"),
        "its size in points"
    );
    assert!(text.contains("/JetBrainsMono-Bold"), "the bold face");
    assert!(!text.contains("/JetBrainsMono-Regular"), "only faces used");
    assert!(text.contains("/FontFile2"), "the face embedded");
    assert!(text.contains("/ToUnicode"), "text copies back");
    assert!(text.contains("/ca 0.5"), "the fill's opacity");
    assert!(text.trim_end().ends_with("%%EOF"));
}

#[test]
fn images_go_into_the_pdf_with_their_transparency() {
    let mut png = Vec::new();
    image::RgbaImage::from_pixel(2, 2, image::Rgba([255, 0, 0, 128]))
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    let mut drawing = Drawing::new(10., 10.);
    drawing.marks.push(Mark::Image {
        origin: point(0., 0.),
        size: (10., 10.),
        image: Arc::new(Image::from_bytes(ImageFormat::Png, png)),
    });
    let again = drawing.marks[0].clone();
    drawing.marks.push(again);
    let text = String::from_utf8_lossy(&drawing.pdf().unwrap()).into_owned();
    assert!(text.contains("/SMask"), "its alpha as a soft mask");
    assert!(text.contains("/Im0"));
    drawing.marks.push(Mark::Image {
        origin: point(0., 0.),
        size: (10., 10.),
        image: Arc::new(Image::from_bytes(ImageFormat::Png, b"not a png".to_vec())),
    });
    let text = String::from_utf8_lossy(&drawing.pdf().expect("written")).into_owned();
    assert!(
        text.contains("/Im0") && !text.contains("/Im1"),
        "a broken image left out, as the SVG leaves it out"
    );
}

#[test]
fn text_is_as_wide_as_its_advances() {
    // JetBrains Mono: every glyph 600 units of 1000.
    assert!((text_width("abcd", 10., Weight::Regular) - 24.).abs() < 0.01);
    assert_eq!(text_width("", 10., Weight::Bold), 0.);
}
