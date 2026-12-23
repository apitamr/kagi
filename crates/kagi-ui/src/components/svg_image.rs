/*!
 * `SvgImage`: a multi-colour SVG (a logo) drawn sharp at any display
 * density.
 *
 * GPUI's `img()` rasterises an SVG once, at twice its own size, and lets
 * the GPU shrink that bitmap to the box: fine on a Retina screen, jagged
 * on a 1x monitor, where a 26 px logo is a 48 px bitmap halved without
 * smoothing. `SvgImage` rasterises the asset at the device pixels it is
 * drawn at (the window's scale factor times its size), so each pixel maps
 * to one, and again when the window moves to a screen of another density.
 * One-colour icons don't need it: GPUI's `svg()` (`Icon`) already paints
 * at device pixels.
 */

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, OnceLock},
};

use gpui::{
    App, IntoElement, Pixels, RenderImage, SharedString, StyleRefinement, Window, img, prelude::*,
};
use resvg::{tiny_skia, usvg};
use smallvec::smallvec;

/**
 * Rasterised pictures by asset path and edge in device pixels. Few logos at
 * few sizes, so it is never trimmed.
 */
type Rasters = HashMap<(SharedString, u32), Option<Arc<RenderImage>>>;

fn rasters() -> &'static Mutex<Rasters> {
    static RASTERS: OnceLock<Mutex<Rasters>> = OnceLock::new();
    RASTERS.get_or_init(Mutex::default)
}

/**
 * A square SVG asset `size` on a side, rasterised for the display.
 *
 * ```ignore
 * SvgImage::new("engines/postgres.svg", px(26.)).flex_none()
 * ```
 */
#[derive(IntoElement)]
pub struct SvgImage {
    path: SharedString,
    size: Pixels,
    style: StyleRefinement,
}

impl SvgImage {
    /**
     * The SVG at `path` in the app's assets, `size` on a side (the picture
     * keeps its proportions inside).
     */
    #[must_use]
    pub fn new(path: impl Into<SharedString>, size: Pixels) -> Self {
        Self {
            path: path.into(),
            size,
            style: StyleRefinement::default(),
        }
    }
}

impl Styled for SvgImage {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for SvgImage {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let edge = device_edge(self.size, window.scale_factor());
        let raster = raster(&self.path, edge, cx);
        /*
         * Without a picture (a missing or unreadable asset), GPUI's own
         * loading of the path, which shows nothing worse.
         */
        let mut image = match raster {
            Some(raster) => img(raster),
            None => img(self.path),
        }
        .size(self.size);
        image.style().refine(&self.style);
        image
    }
}

fn device_edge(size: Pixels, scale: f32) -> u32 {
    (f32::from(size) * scale).round().max(1.) as u32
}

fn raster(path: &SharedString, edge: u32, cx: &App) -> Option<Arc<RenderImage>> {
    let key = (path.clone(), edge);
    if let Some(found) = rasters().lock().ok()?.get(&key) {
        return found.clone();
    }
    let made = cx
        .asset_source()
        .load(path)
        .ok()
        .flatten()
        .and_then(|bytes| rasterize(&bytes, edge));
    rasters().lock().ok()?.insert(key, made.clone());
    made
}

/// GPUI's images take premultiplied BGRA.
fn rasterize(svg: &[u8], edge: u32) -> Option<Arc<RenderImage>> {
    let tree = usvg::Tree::from_data(svg, &usvg::Options::default()).ok()?;
    let size = tree.size();
    let scale = edge as f32 / size.width().max(size.height());
    let width = (size.width() * scale).round().max(1.) as u32;
    let height = (size.height() * scale).round().max(1.) as u32;
    let mut pixmap = tiny_skia::Pixmap::new(width, height)?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    let mut pixels = pixmap.take();
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    let buffer = image::RgbaImage::from_raw(width, height, pixels)?;
    Some(Arc::new(RenderImage::new(smallvec![image::Frame::new(
        buffer
    )])))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SQUARE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24"><rect width="24" height="24" fill="red"/></svg>"#;
    const WIDE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="48" height="24" viewBox="0 0 48 24"><rect width="48" height="24" fill="blue"/></svg>"#;

    fn pixels(image: &RenderImage) -> (u32, u32) {
        let size = image.size(0);
        (size.width.0 as u32, size.height.0 as u32)
    }

    #[test]
    fn a_box_covers_its_size_times_the_scale_in_device_pixels() {
        assert_eq!(device_edge(gpui::px(26.), 1.), 26);
        assert_eq!(device_edge(gpui::px(26.), 2.), 52);
        assert_eq!(device_edge(gpui::px(13.), 1.5), 20);
        assert_eq!(device_edge(gpui::px(0.), 2.), 1, "never empty");
    }

    #[test]
    fn a_picture_is_rasterised_at_the_asked_pixels_keeping_its_shape() {
        let square = rasterize(SQUARE.as_bytes(), 26).expect("drawn");
        assert_eq!(pixels(&square), (26, 26));
        let wide = rasterize(WIDE.as_bytes(), 52).expect("drawn");
        assert_eq!(pixels(&wide), (52, 26));
    }

    #[test]
    fn colours_arrive_as_gpui_takes_them() {
        let square = rasterize(SQUARE.as_bytes(), 4).expect("drawn");
        let bytes = square.as_bytes(0).expect("one frame");
        // Red, premultiplied BGRA: blue first.
        assert_eq!(&bytes[..4], &[0, 0, 255, 255]);
    }

    #[test]
    fn something_that_is_not_svg_draws_nothing() {
        assert!(rasterize(b"not an svg", 26).is_none());
    }
}
