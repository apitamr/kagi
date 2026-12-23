/*!
 * Sizing tokens: control heights, paddings, font sizes.
 *
 * The Lyra look is compact and square: the base radius defaults to `0`.
 */

use std::cell::Cell;

use gpui::{Pixels, px};

thread_local! {
    /**
     * How much bigger than the compact design everything draws: 1.0 is
     * the design; see [`super::Theme::set_ui_scale`]. Per thread, as an
     * app (and each test) runs its UI on one.
     */
    static SCALE: Cell<f32> = const { Cell::new(1.0) };
}

/// The UI scale [`super::Theme::set_ui_scale`] set (1.0 by default).
#[must_use]
pub fn ui_scale() -> f32 {
    SCALE.with(Cell::get)
}

/// Sets the scale [`Size`] and the radius scale read.
pub(super) fn set_ui_scale(scale: f32) {
    SCALE.with(|cell| cell.set(scale));
}

/// `value` pixels of the design at the UI's scale.
pub(crate) fn scaled(value: f32) -> Pixels {
    px(value * ui_scale())
}

/**
 * Size scale shared by every sizable component. Its pixels are the
 * compact design's times [`ui_scale`].
 */
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Size {
    /// Extra small.
    XSmall,
    /// Small.
    Small,
    /// Default size.
    #[default]
    Medium,
    /// Large.
    Large,
}

impl Size {
    /// Height of a single-line control (button, input, select trigger).
    #[must_use]
    pub fn control_height(self) -> Pixels {
        match self {
            Self::XSmall => scaled(24.),
            Self::Small => scaled(28.),
            Self::Medium => scaled(32.),
            Self::Large => scaled(36.),
        }
    }

    /// Horizontal padding inside a control.
    #[must_use]
    pub fn padding_x(self) -> Pixels {
        match self {
            Self::XSmall => scaled(8.),
            Self::Small => scaled(10.),
            Self::Medium => scaled(12.),
            Self::Large => scaled(16.),
        }
    }

    /// Font size for text inside a control.
    #[must_use]
    pub fn text_size(self) -> Pixels {
        match self {
            Self::XSmall => scaled(11.),
            Self::Small | Self::Medium => scaled(12.),
            Self::Large => scaled(13.),
        }
    }

    /// Icon edge length inside a control.
    #[must_use]
    pub fn icon_size(self) -> Pixels {
        match self {
            Self::XSmall => scaled(12.),
            Self::Small | Self::Medium => scaled(14.),
            Self::Large => scaled(16.),
        }
    }

    /// Gap between icon and label inside a control.
    #[must_use]
    pub fn gap(self) -> Pixels {
        match self {
            Self::XSmall => scaled(4.),
            Self::Small | Self::Medium => scaled(6.),
            Self::Large => scaled(8.),
        }
    }
}

/**
 * How controls are shaped, apart from their colors: every component reads it from
 * [`super::Theme::style`], so an app switches the look at once.
 */
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum ControlStyle {
    /// Flush and joined: file-like tabs, full grid lines, square lists, keys on the buttons.
    #[default]
    Console,
    /// Flat pills on a track, solid selections inset from the edge, striped rows without lines.
    Raised,
}

impl ControlStyle {
    /// Whether this is [`Self::Raised`].
    #[must_use]
    pub fn is_raised(self) -> bool {
        self == Self::Raised
    }
}

/// Global, non size-dependent metrics.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Metrics {
    /// Base UI font size (body text).
    pub font_size: Pixels,
    /// Small text (captions, descriptions).
    pub font_size_sm: Pixels,
    /// Border width for all bordered surfaces.
    pub border_width: Pixels,
    /**
     * Base corner radius. `0` (the default) keeps every corner sharp; see
     * [`super::Radius`] for how components derive their corners from it.
     */
    pub radius: Pixels,
    /**
     * The size of every button and toggle, whatever it asks for, so an
     * app's can't drift, the library's own included.
     * `None` (the default) leaves each its own.
     */
    pub button_size: Option<Size>,
    /// How controls are shaped.
    pub style: ControlStyle,
}

impl Default for Metrics {
    fn default() -> Self {
        Self {
            font_size: px(12.),
            font_size_sm: px(11.),
            border_width: px(1.),
            radius: px(0.),
            button_size: None,
            style: ControlStyle::default(),
        }
    }
}
