//! A connection's color to and from ui's label colors.

use kagi_core::ConnectionColor;
use ui::theme::LabelColor;

/// The theme's label for `color`.
pub fn label(color: ConnectionColor) -> LabelColor {
    match color {
        ConnectionColor::Red => LabelColor::Red,
        ConnectionColor::Orange => LabelColor::Orange,
        ConnectionColor::Yellow => LabelColor::Yellow,
        ConnectionColor::Green => LabelColor::Green,
        ConnectionColor::Blue => LabelColor::Blue,
        ConnectionColor::Purple => LabelColor::Purple,
    }
}

/// The connection color picked as the theme's `label`.
pub fn from_label(label: LabelColor) -> ConnectionColor {
    match label {
        LabelColor::Red => ConnectionColor::Red,
        LabelColor::Orange => ConnectionColor::Orange,
        LabelColor::Yellow => ConnectionColor::Yellow,
        LabelColor::Green => ConnectionColor::Green,
        LabelColor::Blue => ConnectionColor::Blue,
        LabelColor::Purple => ConnectionColor::Purple,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_color_maps_to_a_label_and_back() {
        for color in ConnectionColor::ALL {
            assert_eq!(from_label(label(color)), color);
        }
    }
}
