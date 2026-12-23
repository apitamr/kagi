//! Renders each app icon variant to the PNGs, iconsets and `.ico` that `make icon` packs.

use std::{fs, path::Path};

use resvg::{tiny_skia, usvg};

const VARIANTS: [&str; 2] = ["kagi", "kagi-dark"];

/// The largest size drawn from a variant's simpler `-small.svg`.
const SMALL_PX: u32 = 32;

const HICOLOR_SIZES: [u32; 8] = [16, 24, 32, 48, 64, 128, 256, 512];
/// The icon's name on Linux: the app id, as the `.desktop` entry names it.
const APP_ID: &str = "dev.kagi";
const ICO_SIZES: [u32; 7] = [16, 24, 32, 48, 64, 128, 256];

/// The tile, as `kagi.svg` draws it: the foreground leaves it out.
const TILE: &str = r#"<rect x="64" y="64" width="896" height="896" rx="200""#;
/// The tile's square in the 1024 viewBox: its left/top edge and side.
const TILE_SQUARE: (f32, f32) = (64., 896.);
/// The foreground layer's size in pixels, as Icon Composer expects.
const FOREGROUND_PX: u32 = 1024;

const SIZES: [(&str, u32); 10] = [
    ("icon_16x16.png", 16),
    ("icon_16x16@2x.png", 32),
    ("icon_32x32.png", 32),
    ("icon_32x32@2x.png", 64),
    ("icon_128x128.png", 128),
    ("icon_128x128@2x.png", 256),
    ("icon_256x256.png", 256),
    ("icon_256x256@2x.png", 512),
    ("icon_512x512.png", 512),
    ("icon_512x512@2x.png", 1024),
];

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../brand/icon");
    for variant in VARIANTS {
        let svg = fs::read(root.join(format!("{variant}.svg")))?;
        let icon = Icon {
            full: usvg::Tree::from_data(&svg, &usvg::Options::default())?,
            small: usvg::Tree::from_data(
                &fs::read(root.join(format!("{variant}-small.svg")))?,
                &usvg::Options::default(),
            )?,
        };
        let out = root.join(format!("out/{variant}.iconset"));
        fs::create_dir_all(&out)?;

        for (name, px) in SIZES {
            icon.render(px)?.save_png(out.join(name))?;
        }
        println!("wrote {}", out.display());

        if variant == "kagi" {
            for px in HICOLOR_SIZES {
                let dir = root.join(format!("out/hicolor/{px}x{px}/apps"));
                fs::create_dir_all(&dir)?;
                icon.render(px)?
                    .save_png(dir.join(format!("{APP_ID}.png")))?;
            }
            println!("wrote {}", root.join("out/hicolor").display());
            let ico = root.join("kagi.ico");
            fs::write(&ico, ico_file(&icon)?)?;
            println!("wrote {}", ico.display());
        }

        let foreground = root.join(format!("out/{variant}-foreground.png"));
        render_foreground(&svg, &foreground)?;
        println!("wrote {}", foreground.display());
    }
    Ok(())
}

/// A variant's two drawings.
struct Icon {
    full: usvg::Tree,
    small: usvg::Tree,
}

impl Icon {
    fn render(&self, px: u32) -> Result<tiny_skia::Pixmap, Box<dyn std::error::Error>> {
        let tree = if px <= SMALL_PX {
            &self.small
        } else {
            &self.full
        };
        let mut pixmap = tiny_skia::Pixmap::new(px, px).ok_or("zero-sized pixmap")?;
        let scale = px as f32 / tree.size().width();
        resvg::render(
            tree,
            tiny_skia::Transform::from_scale(scale, scale),
            &mut pixmap.as_mut(),
        );
        Ok(pixmap)
    }
}

/**
 * Each image a PNG (which Windows reads since Vista): a 6-byte header, a 16-byte entry per
 * image, then the images.
 */
fn ico_file(icon: &Icon) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let images = ICO_SIZES
        .iter()
        .map(|&px| Ok((px, icon.render(px)?.encode_png()?)))
        .collect::<Result<Vec<_>, Box<dyn std::error::Error>>>()?;
    let count = u16::try_from(images.len())?;
    let mut ico = Vec::new();
    ico.extend(0u16.to_le_bytes());
    ico.extend(1u16.to_le_bytes());
    ico.extend(count.to_le_bytes());
    let mut offset = 6 + 16 * u32::from(count);
    for (px, png) in &images {
        // 256 doesn't fit the byte; 0 stands for it.
        let side = u8::try_from(*px).unwrap_or(0);
        ico.extend([side, side, 0, 0]);
        ico.extend(1u16.to_le_bytes());
        ico.extend(32u16.to_le_bytes());
        let len = u32::try_from(png.len())?;
        ico.extend(len.to_le_bytes());
        ico.extend(offset.to_le_bytes());
        offset += len;
    }
    for (_, png) in images {
        ico.extend(png);
    }
    Ok(ico)
}

fn render_foreground(svg: &[u8], out: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let text = std::str::from_utf8(svg)?;
    let tile = text
        .lines()
        .find(|line| line.trim_start().starts_with(TILE))
        .ok_or("the tile's <rect> is not in the SVG")?;
    let without_tile = text.replacen(tile, "", 1);
    let tree = usvg::Tree::from_data(without_tile.as_bytes(), &usvg::Options::default())?;
    let mut pixmap =
        tiny_skia::Pixmap::new(FOREGROUND_PX, FOREGROUND_PX).ok_or("zero-sized pixmap")?;
    let (edge, side) = TILE_SQUARE;
    let scale = FOREGROUND_PX as f32 / side;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_translate(-edge, -edge).post_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    pixmap.save_png(out)?;
    Ok(())
}
