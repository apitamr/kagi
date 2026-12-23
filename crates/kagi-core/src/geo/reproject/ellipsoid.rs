//! The ellipsoids coordinate systems measure on, their Krüger series, and positions on them as geocentric x, y, z.

/*
 * The formulas keep the EPSG guidance's (and Karney's) one-letter symbols,
 * so they read against their sources.
 */
#![allow(clippy::many_single_char_names)]

use std::sync::OnceLock;

/// An ellipsoid a system's coordinates are measured on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Ellipsoid {
    Wgs84,
    /// NAD83's, ETRS89's, RGF93's and JGD's.
    Grs80,
    /// Great Britain's, under OSGB36.
    Airy1830,
    /// Germany's (DHDN) and the Netherlands' (Amersfoort).
    Bessel1841,
    /// NAD27's: only the EPSG guidance's Lambert example uses it.
    #[cfg(test)]
    Clarke1866,
}

impl Ellipsoid {
    /// Its semi-major axis, in metres.
    pub(super) fn a(self) -> f64 {
        match self {
            Self::Wgs84 | Self::Grs80 => 6_378_137.,
            Self::Airy1830 => 6_377_563.396,
            Self::Bessel1841 => 6_377_397.155,
            #[cfg(test)]
            Self::Clarke1866 => 6_378_206.4,
        }
    }

    /// Its flattening.
    pub(super) fn f(self) -> f64 {
        match self {
            Self::Wgs84 => 1. / 298.257_223_563,
            Self::Grs80 => 1. / 298.257_222_101,
            Self::Airy1830 => 1. / 299.324_964_6,
            Self::Bessel1841 => 1. / 299.152_812_8,
            #[cfg(test)]
            Self::Clarke1866 => 1. / 294.978_698_2,
        }
    }

    /// Its eccentricity squared.
    pub(super) fn e2(self) -> f64 {
        let f = self.f();
        f * (2. - f)
    }

    /// Its eccentricity.
    pub(super) fn e(self) -> f64 {
        self.e2().sqrt()
    }

    /// Krüger's series for it, worked out once.
    pub(super) fn series(self) -> &'static Series {
        static SERIES: [OnceLock<Series>; 5] = [const { OnceLock::new() }; 5];
        let slot = match self {
            Self::Wgs84 => 0,
            Self::Grs80 => 1,
            Self::Airy1830 => 2,
            Self::Bessel1841 => 3,
            #[cfg(test)]
            Self::Clarke1866 => 4,
        };
        SERIES[slot].get_or_init(|| Series::of(self.a(), self.f()))
    }

    /// `(lon, lat)` (radians) at height 0 as geocentric x, y, z (metres).
    pub(super) fn geocentric(self, (lon, lat): (f64, f64)) -> [f64; 3] {
        let (a, e2) = (self.a(), self.e2());
        let nu = a / (1. - e2 * lat.sin().powi(2)).sqrt();
        [
            nu * lat.cos() * lon.cos(),
            nu * lat.cos() * lon.sin(),
            nu * (1. - e2) * lat.sin(),
        ]
    }

    /// Geocentric x, y, z as `(lon, lat)` (radians), the height dropped.
    pub(super) fn geodetic(self, [x, y, z]: [f64; 3]) -> (f64, f64) {
        let (a, e2) = (self.a(), self.e2());
        let p = x.hypot(y);
        let mut lat = z.atan2(p * (1. - e2));
        for _ in 0..10 {
            let nu = a / (1. - e2 * lat.sin().powi(2)).sqrt();
            let next = (z + e2 * nu * lat.sin()).atan2(p);
            if (next - lat).abs() < 1e-13 {
                return (y.atan2(x), next);
            }
            lat = next;
        }
        (y.atan2(x), lat)
    }
}

/// Krüger's series' coefficients for an ellipsoid: α, β and δ are Karney 2011's (35), (36) and (26).
pub(super) struct Series {
    pub(super) a: f64,
    pub(super) alpha: [f64; 6],
    pub(super) beta: [f64; 6],
    pub(super) delta: [f64; 6],
    pub(super) eccentricity: f64,
}

impl Series {
    fn of(semi_major: f64, f: f64) -> Self {
        let n = f / (2. - f);
        let [n2, n3, n4, n5, n6] = [n.powi(2), n.powi(3), n.powi(4), n.powi(5), n.powi(6)];
        Self {
            a: semi_major / (1. + n) * (1. + n2 / 4. + n4 / 64. + n6 / 256.),
            alpha: [
                n / 2. - 2. * n2 / 3. + 5. * n3 / 16. + 41. * n4 / 180. - 127. * n5 / 288.
                    + 7891. * n6 / 37800.,
                13. * n2 / 48. - 3. * n3 / 5. + 557. * n4 / 1440. + 281. * n5 / 630.
                    - 1_983_433. * n6 / 1_935_360.,
                61. * n3 / 240. - 103. * n4 / 140.
                    + 15061. * n5 / 26880.
                    + 167_603. * n6 / 181_440.,
                49561. * n4 / 161_280. - 179. * n5 / 168. + 6_601_661. * n6 / 7_257_600.,
                34729. * n5 / 80640. - 3_418_889. * n6 / 1_995_840.,
                212_378_941. * n6 / 319_334_400.,
            ],
            beta: [
                n / 2. - 2. * n2 / 3. + 37. * n3 / 96. - n4 / 360. - 81. * n5 / 512.
                    + 96199. * n6 / 604_800.,
                n2 / 48. + n3 / 15. - 437. * n4 / 1440. + 46. * n5 / 105.
                    - 1_118_711. * n6 / 3_870_720.,
                17. * n3 / 480. - 37. * n4 / 840. - 209. * n5 / 4480. + 5569. * n6 / 90720.,
                4397. * n4 / 161_280. - 11. * n5 / 504. - 830_251. * n6 / 7_257_600.,
                4583. * n5 / 161_280. - 108_847. * n6 / 3_991_680.,
                20_648_693. * n6 / 638_668_800.,
            ],
            delta: [
                2. * n - 2. * n2 / 3. - 2. * n3 + 116. * n4 / 45. + 26. * n5 / 45.
                    - 2854. * n6 / 675.,
                7. * n2 / 3. - 8. * n3 / 5. - 227. * n4 / 45.
                    + 2704. * n5 / 315.
                    + 2323. * n6 / 945.,
                56. * n3 / 15. - 136. * n4 / 35. - 1262. * n5 / 105. + 73814. * n6 / 2835.,
                4279. * n4 / 630. - 332. * n5 / 35. - 399_572. * n6 / 14175.,
                4174. * n5 / 315. - 144_838. * n6 / 6237.,
                601_676. * n6 / 22275.,
            ],
            eccentricity: 2. * n.sqrt() / (1. + n),
        }
    }
}
