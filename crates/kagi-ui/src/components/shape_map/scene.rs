/*!
 * What the map shows now, in the order it is drawn. The window and the saved
 * picture both draw a [`Scene`], so the two can't differ; it holds only shared
 * values, so a picture can be made from it on a background thread.
 */

use std::{collections::HashSet, sync::Arc};

use gpui::{App, Hsla, Image, SharedString};

use super::{
    DARK_TILES_DIM, EDGE_ALPHA, LAND_ALPHA, MapOutlines, SELECTED_WEIGHT, ShapeFeature, View,
};
use crate::{components::shape_view::Extent, theme::ActiveTheme};

/**
 * A tile placed in the view: its box (left, top, right, bottom, in pixels
 * from the view's corner) and its image.
 */
pub(super) type PlacedTile = ([f32; 4], Arc<Image>);

/// The tiles' credit, as the map shows it in its corner.
#[derive(Clone)]
pub(super) struct Credit {
    pub(super) text: SharedString,
    pub(super) color: Hsla,
    pub(super) background: Hsla,
}

/// The map's view, ground, features and credit, with the theme's colours.
#[derive(Clone)]
pub(super) struct Scene {
    /// The view as panned to, or `None` while fitted to `extent`.
    pub(super) view: Option<View>,
    pub(super) extent: Option<Extent>,
    /// Whether the features are in longitude and latitude, so distances are known.
    pub(super) geographic: bool,
    pub(super) background: Hsla,
    /// Text, a page's frame and quieter text, for a printed layout.
    pub(super) ink: Hsla,
    pub(super) rule: Hsla,
    pub(super) muted_ink: Hsla,
    /// The land and borders with their fill and edge colours, when drawn.
    pub(super) land: Option<(MapOutlines, (Hsla, Hsla))>,
    pub(super) tiles: Vec<PlacedTile>,
    /// Laid over the tiles in a dark theme, so they don't glare.
    pub(super) dim: Option<Hsla>,
    pub(super) features: Arc<[ShapeFeature]>,
    /// The selected features' ids, drawn last, bolder, in `selected_color`.
    pub(super) selected: HashSet<usize>,
    pub(super) color: Hsla,
    pub(super) selected_color: Hsla,
    pub(super) credit: Option<Credit>,
}

/// What a scene is made from: the map's state as it is now.
pub(super) struct SceneParts<'a> {
    pub(super) view: Option<View>,
    pub(super) extent: Option<Extent>,
    pub(super) geographic: bool,
    pub(super) outlines: &'a MapOutlines,
    pub(super) tiles: Vec<PlacedTile>,
    pub(super) attribution: Option<SharedString>,
    pub(super) features: &'a Arc<[ShapeFeature]>,
    pub(super) selected: &'a HashSet<usize>,
}

impl Scene {
    /// The scene of `parts` in this theme.
    pub(super) fn new(parts: SceneParts, cx: &App) -> Self {
        let theme = cx.theme();
        let colors = &theme.colors;
        let land = (parts.geographic && !parts.outlines.is_empty()).then(|| {
            (
                parts.outlines.clone(),
                (
                    colors.muted.opacity(LAND_ALPHA),
                    colors.muted_foreground.opacity(EDGE_ALPHA),
                ),
            )
        });
        let dim = (theme.mode.is_dark() && !parts.tiles.is_empty())
            .then(|| colors.background.opacity(DARK_TILES_DIM));

        let credit = parts
            .attribution
            .filter(|_| parts.geographic)
            .map(|text| Credit {
                text,
                color: colors.muted_foreground,
                background: colors.popover.opacity(0.8),
            });
        Self {
            view: parts.view,
            extent: parts.extent,
            geographic: parts.geographic,
            background: colors.background,
            ink: colors.foreground,
            rule: colors.border,
            muted_ink: colors.muted_foreground,
            land,
            tiles: parts.tiles,
            dim,
            features: parts.features.clone(),
            selected: parts.selected.clone(),
            color: colors.chart(0),
            selected_color: colors.chart(1),
            credit,
        }
    }

    /// The features in drawing order, each with its colour and weight.
    pub(super) fn drawn(&self) -> impl Iterator<Item = (&ShapeFeature, Hsla, f32)> {
        [false, true].into_iter().flat_map(move |pick| {
            let (color, weight) = if pick {
                (self.selected_color, SELECTED_WEIGHT)
            } else {
                (self.color, 1.)
            };
            self.features
                .iter()
                .filter(move |f| self.selected.contains(&f.id) == pick)
                .map(move |f| (f, color, weight))
        })
    }
}
