/*!
 * A [`Drawing`] as a one-page vector PDF: the faces used embedded whole as `Identity-H` CID fonts,
 * the page flipped once so marks keep their top-left coordinates.
 */

use std::{collections::BTreeMap, io::Write as _, sync::Arc};

use anyhow::Context as _;
use flate2::{Compression, write::ZlibEncoder};
use gpui::Hsla;
use pdf_writer::{
    Content, Filter, Finish, Name, Pdf, Rect, Ref, Str,
    types::{CidFontType, FontFlags, LineCapStyle, LineJoinStyle, SystemInfo, UnicodeCmap},
};

use super::{Anchor, Drawing, Mark, Stroke, Subpath, Weight};
use crate::components::svg::rgb;

#[derive(Default)]
struct Resources {
    fonts: BTreeMap<Weight, BTreeMap<u16, char>>,
    images: Vec<image::RgbaImage>,
    /// By the image's address; `None` when it couldn't be decoded, so it is left out as the SVG leaves it out.
    seen: Vec<(usize, Option<usize>)>,
    /// Each fill and stroke opacity pair used, in thousandths.
    alphas: Vec<(u16, u16)>,
}

impl Resources {
    fn image_index(&mut self, image: &Arc<gpui::Image>) -> Option<usize> {
        let key = Arc::as_ptr(image) as usize;
        if let Some((_, ix)) = self.seen.iter().find(|(seen, _)| *seen == key) {
            return *ix;
        }
        let ix = image::load_from_memory(&image.bytes).ok().map(|decoded| {
            self.images.push(decoded.to_rgba8());
            self.images.len() - 1
        });
        self.seen.push((key, ix));
        ix
    }
}

pub(super) fn write(drawing: &Drawing) -> anyhow::Result<Vec<u8>> {
    let mut resources = Resources::default();
    let mut content = Content::new();
    // Top-left origin, y down, as the marks are given.
    content.transform([1., 0., 0., -1., 0., drawing.height]);
    for mark in &drawing.marks {
        write_mark(&mut content, mark, &mut resources)?;
    }
    let content = deflate(content.finish().as_slice());

    let mut next = 1;
    let mut id = || {
        next += 1;
        Ref::new(next - 1)
    };
    let (catalog, tree, page, contents) = (id(), id(), id(), id());
    let mut pdf = Pdf::new();
    pdf.catalog(catalog).pages(tree);
    pdf.pages(tree).kids([page]).count(1);

    let fonts: Vec<(Weight, Ref)> = resources.fonts.keys().map(|key| (*key, id())).collect();
    let images: Vec<Ref> = resources.images.iter().map(|_| id()).collect();
    let alphas: Vec<Ref> = resources.alphas.iter().map(|_| id()).collect();

    let mut page_dict = pdf.page(page);
    page_dict
        .media_box(Rect::new(0., 0., drawing.width, drawing.height))
        .parent(tree)
        .contents(contents);
    let mut res = page_dict.resources();
    let mut font_dict = res.fonts();
    for (key, font) in &fonts {
        font_dict.pair(key.resource(), *font);
    }
    font_dict.finish();
    let mut x_objects = res.x_objects();
    for (ix, image) in images.iter().enumerate() {
        x_objects.pair(Name(format!("Im{ix}").as_bytes()), *image);
    }
    x_objects.finish();
    let mut states = res.ext_g_states();
    for (ix, state) in alphas.iter().enumerate() {
        states.pair(Name(format!("G{ix}").as_bytes()), *state);
    }
    states.finish();
    res.finish();
    page_dict.finish();
    pdf.stream(contents, &content).filter(Filter::FlateDecode);

    for ((key, font), glyphs) in fonts.iter().zip(resources.fonts.values()) {
        write_font(&mut pdf, *key, *font, glyphs, &mut id)?;
    }
    for (image, at) in resources.images.iter().zip(&images) {
        let mask = id();
        let (width, height) = image.dimensions();
        let (mut rgb, mut alpha) = (Vec::new(), Vec::new());
        for pixel in image.pixels() {
            rgb.extend_from_slice(&pixel.0[..3]);
            alpha.push(pixel.0[3]);
        }
        let (rgb, alpha) = (deflate(&rgb), deflate(&alpha));
        let (width, height) = (i32::try_from(width)?, i32::try_from(height)?);
        let mut x = pdf.image_xobject(*at, &rgb);
        x.filter(Filter::FlateDecode);
        x.width(width)
            .height(height)
            .bits_per_component(8)
            .s_mask(mask);
        x.color_space().device_rgb();
        x.finish();
        let mut m = pdf.image_xobject(mask, &alpha);
        m.filter(Filter::FlateDecode);
        m.width(width).height(height).bits_per_component(8);
        m.color_space().device_gray();
        m.finish();
    }
    for ((fill, stroke), state) in resources.alphas.iter().zip(&alphas) {
        pdf.ext_graphics(*state)
            .non_stroking_alpha(f32::from(*fill) / 1000.)
            .stroking_alpha(f32::from(*stroke) / 1000.);
    }
    Ok(pdf.finish())
}

fn write_mark(content: &mut Content, mark: &Mark, res: &mut Resources) -> anyhow::Result<()> {
    content.save_state();
    match mark {
        Mark::Rect {
            origin,
            size,
            fill,
            stroke,
        } => {
            paint(content, *fill, *stroke, res);
            content.rect(origin.x, origin.y, size.0, size.1);
            finish_path(content, fill.is_some(), stroke.is_some(), false);
        }
        Mark::Path {
            subpaths,
            fill,
            stroke,
            even_odd,
        } => {
            paint(content, *fill, *stroke, res);
            if trace(content, subpaths) {
                finish_path(content, fill.is_some(), stroke.is_some(), *even_odd);
            }
        }
        Mark::Dot {
            center,
            radius,
            fill,
        } => {
            paint(content, Some(*fill), None, res);
            circle(content, center.x, center.y, *radius);
            content.fill_nonzero();
        }
        Mark::Text {
            at,
            size,
            anchor,
            weight,
            color,
            text,
        } => {
            let face = weight.face().context("a bundled font")?;
            let glyphs = res.fonts.entry(*weight).or_default();
            let mut shown = Vec::with_capacity(text.len() * 2);
            for ch in text.chars().filter(|c| !c.is_control()) {
                let glyph = face.glyph_index(ch).map_or(0, |g| g.0);
                glyphs.entry(glyph).or_insert(ch);
                shown.extend(glyph.to_be_bytes());
            }
            let width = super::text_width(text, *size, *weight);
            let x = match anchor {
                Anchor::Start => at.x,
                Anchor::Middle => at.x - width / 2.,
                Anchor::End => at.x - width,
            };
            paint(content, Some(*color), None, res);
            content
                .begin_text()
                .set_font(weight.resource(), *size)
                // Flipped back, so the glyphs stand upright.
                .set_text_matrix([1., 0., 0., -1., x, at.y])
                .show(Str(&shown))
                .end_text();
        }
        Mark::Image {
            origin,
            size,
            image,
        } => {
            let ix = res.image_index(image);
            let Some(ix) = ix else {
                content.restore_state();
                return Ok(());
            };
            content
                .transform([size.0, 0., 0., -size.1, origin.x, origin.y + size.1])
                .x_object(Name(format!("Im{ix}").as_bytes()));
        }
        Mark::Group {
            offset,
            clip,
            marks,
        } => {
            content.transform([1., 0., 0., 1., offset.x, offset.y]);
            if let Some((width, height)) = clip {
                content
                    .rect(0., 0., *width, *height)
                    .clip_nonzero()
                    .end_path();
            }
            for mark in marks {
                write_mark(content, mark, res)?;
            }
        }
    }
    content.restore_state();
    Ok(())
}

fn paint(content: &mut Content, fill: Option<Hsla>, stroke: Option<Stroke>, res: &mut Resources) {
    let alpha = |c: Option<Hsla>| {
        // Thousandths, 0–1000.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        c.map_or(1000, |c| (c.a.clamp(0., 1.) * 1000.).round() as u16)
    };
    let pair = (alpha(fill), alpha(stroke.map(|s| s.color)));
    if pair != (1000, 1000) {
        let ix = res
            .alphas
            .iter()
            .position(|p| *p == pair)
            .unwrap_or_else(|| {
                res.alphas.push(pair);
                res.alphas.len() - 1
            });
        content.set_parameters(Name(format!("G{ix}").as_bytes()));
    }
    if let Some(fill) = fill {
        let [r, g, b] = rgb(fill);
        content.set_fill_rgb(r, g, b);
    }
    if let Some(stroke) = stroke {
        let [r, g, b] = rgb(stroke.color);
        content.set_stroke_rgb(r, g, b).set_line_width(stroke.width);
        if stroke.round {
            content
                .set_line_cap(LineCapStyle::RoundCap)
                .set_line_join(LineJoinStyle::RoundJoin);
        }
    }
}

/// Traces `subpaths`; whether any was.
fn trace(content: &mut Content, subpaths: &[Subpath]) -> bool {
    let mut any = false;
    for subpath in subpaths {
        let Some((first, rest)) = subpath.points.split_first() else {
            continue;
        };
        content.move_to(first.x, first.y);
        for p in rest {
            content.line_to(p.x, p.y);
        }
        if subpath.closed {
            content.close_path();
        }
        any = true;
    }
    any
}

fn finish_path(content: &mut Content, fill: bool, stroke: bool, even_odd: bool) {
    match (fill, stroke, even_odd) {
        (true, true, true) => content.fill_even_odd_and_stroke(),
        (true, true, false) => content.fill_nonzero_and_stroke(),
        (true, false, true) => content.fill_even_odd(),
        (true, false, false) => content.fill_nonzero(),
        (false, true, _) => content.stroke(),
        (false, false, _) => content.end_path(),
    };
}

fn circle(content: &mut Content, x: f32, y: f32, r: f32) {
    // How far a quarter's control points lie along its tangents.
    const K: f32 = 0.552_284_8;
    let k = K * r;
    content
        .move_to(x + r, y)
        .cubic_to(x + r, y + k, x + k, y + r, x, y + r)
        .cubic_to(x - k, y + r, x - r, y + k, x - r, y)
        .cubic_to(x - r, y - k, x - k, y - r, x, y - r)
        .cubic_to(x + k, y - r, x + r, y - k, x + r, y)
        .close_path();
}

fn write_font(
    pdf: &mut Pdf,
    key: Weight,
    font: Ref,
    glyphs: &BTreeMap<u16, char>,
    id: &mut impl FnMut() -> Ref,
) -> anyhow::Result<()> {
    let data = key.font();
    let face = key.face().context("a bundled font")?;
    let per_unit = 1000. / f32::from(face.units_per_em());
    let units = |v: i16| f32::from(v) * per_unit;
    let (cid, descriptor, file, cmap) = (id(), id(), id(), id());
    let system = SystemInfo {
        registry: Str(b"Adobe"),
        ordering: Str(b"Identity"),
        supplement: 0,
    };

    pdf.type0_font(font)
        .base_font(key.postscript())
        .encoding_predefined(Name(b"Identity-H"))
        .descendant_font(cid)
        .to_unicode(cmap);

    let mut cid_font = pdf.cid_font(cid);
    cid_font
        .subtype(CidFontType::Type2)
        .base_font(key.postscript())
        .system_info(system)
        .font_descriptor(descriptor)
        .cid_to_gid_map_predefined(Name(b"Identity"));
    let mut widths = cid_font.widths();
    for glyph in glyphs.keys() {
        let advance = face
            .glyph_hor_advance(ttf_parser::GlyphId(*glyph))
            .unwrap_or(0);
        widths.consecutive(*glyph, [f32::from(advance) * per_unit]);
    }
    widths.finish();
    cid_font.finish();

    let bbox = face.global_bounding_box();
    pdf.font_descriptor(descriptor)
        .name(key.postscript())
        .flags(FontFlags::FIXED_PITCH | FontFlags::SYMBOLIC)
        .bbox(Rect::new(
            units(bbox.x_min),
            units(bbox.y_min),
            units(bbox.x_max),
            units(bbox.y_max),
        ))
        .italic_angle(0.)
        .ascent(units(face.ascender()))
        .descent(units(face.descender()))
        .cap_height(units(face.capital_height().unwrap_or(face.ascender())))
        .stem_v(80.)
        .font_file2(file);
    pdf.stream(file, &deflate(data)).filter(Filter::FlateDecode);

    let mut unicode = UnicodeCmap::new(Name(b"Custom"), system);
    for (glyph, ch) in glyphs {
        unicode.pair(*glyph, *ch);
    }
    pdf.cmap(cmap, unicode.finish().as_slice());
    Ok(())
}

fn deflate(bytes: &[u8]) -> Vec<u8> {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    // Writing to a Vec doesn't fail.
    let _ = encoder.write_all(bytes);
    encoder.finish().unwrap_or_default()
}
