//! Where a pointer over a row means a drop lands. Pure, no GPUI.

/// Where a dragged item goes relative to the item it is dropped on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropPlace {
    /// Just before it, among its siblings.
    Before,
    /// Just after it, among its siblings.
    After,
    /// Inside it, as its last child.
    Into,
}

fn fraction(at: f32, start: f32, end: f32) -> f32 {
    ((at - start) / (end - start).max(f32::EPSILON)).clamp(0., 1.)
}

/// The place a pointer at `at` means over `start..end`: outer quarters before and after around a middle half into when `accepts_into`, else halves.
pub(crate) fn zone(at: f32, start: f32, end: f32, accepts_into: bool) -> DropPlace {
    let t = fraction(at, start, end);
    match (accepts_into, t) {
        (true, t) if t < 0.25 => DropPlace::Before,
        (true, t) if t > 0.75 => DropPlace::After,
        (true, _) => DropPlace::Into,
        (false, t) if t <= 0.5 => DropPlace::Before,
        (false, _) => DropPlace::After,
    }
}

/// Before or after: the half of `start..end` the pointer at `at` is in (the exact middle counts as before).
pub(crate) fn halves(at: f32, start: f32, end: f32) -> DropPlace {
    zone(at, start, end, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zones_split_a_row() {
        assert_eq!(zone(1., 0., 20., true), DropPlace::Before);
        assert_eq!(zone(10., 0., 20., true), DropPlace::Into);
        assert_eq!(zone(19., 0., 20., true), DropPlace::After);
        assert_eq!(
            zone(4., 0., 20., false),
            DropPlace::Before,
            "a leaf has halves"
        );
        assert_eq!(zone(11., 0., 20., false), DropPlace::After);
        assert_eq!(
            zone(-5., 0., 20., true),
            DropPlace::Before,
            "off the row clamps"
        );
        assert_eq!(zone(50., 0., 20., false), DropPlace::After);
        assert_eq!(
            zone(1., 5., 5., true),
            DropPlace::Before,
            "an empty row does not divide by zero"
        );
    }

    #[test]
    fn halves_pick_the_nearer_side() {
        assert_eq!(halves(2., 0., 20.), DropPlace::Before);
        assert_eq!(
            halves(10., 0., 20.),
            DropPlace::Before,
            "the middle is before"
        );
        assert_eq!(halves(10.5, 0., 20.), DropPlace::After);
        assert_eq!(halves(18., 0., 20.), DropPlace::After);
        assert_eq!(halves(-3., 0., 20.), DropPlace::Before);
        assert_eq!(halves(99., 0., 20.), DropPlace::After);
    }

    #[test]
    fn the_same_works_sideways() {
        assert_eq!(halves(105., 100., 160.), DropPlace::Before);
        assert_eq!(halves(150., 100., 160.), DropPlace::After);
    }
}
