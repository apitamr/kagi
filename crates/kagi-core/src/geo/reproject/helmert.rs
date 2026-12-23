//! Datum shifts to and from WGS 84 by a 7-parameter Helmert transform (position vector convention), good to a few metres.

use super::ellipsoid::Ellipsoid;

const ARCSEC: f64 = std::f64::consts::PI / 180. / 3600.;

/// A datum's shift to WGS 84: translation (metres), rotation (seconds of arc) and scale (parts per million).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Helmert {
    pub(super) ellipsoid: Ellipsoid,
    pub(super) t: [f64; 3],
    pub(super) r: [f64; 3],
    pub(super) ppm: f64,
}

/// OSGB36 (Great Britain), EPSG:1314.
pub(super) const OSGB36: Helmert = Helmert {
    ellipsoid: Ellipsoid::Airy1830,
    t: [446.448, -125.157, 542.06],
    r: [0.15, 0.247, 0.842],
    ppm: -20.489,
};

/// Amersfoort (the Netherlands), as PROJ's RD New definition carries it.
pub(super) const AMERSFOORT: Helmert = Helmert {
    ellipsoid: Ellipsoid::Bessel1841,
    t: [565.417, 50.3319, 465.552],
    r: [-0.398_957, 0.343_988, -1.8774],
    ppm: 4.0725,
};

/// DHDN (Germany), EPSG:1777.
pub(super) const DHDN: Helmert = Helmert {
    ellipsoid: Ellipsoid::Bessel1841,
    t: [598.1, 73.7, 418.2],
    r: [0.202, 0.045, -2.455],
    ppm: 6.7,
};

impl Helmert {
    /// `(lon, lat)` (radians) on this datum, on WGS 84.
    pub(super) fn onto_wgs84(self, place: (f64, f64)) -> (f64, f64) {
        let [x, y, z] = self.ellipsoid.geocentric(place);
        let [rx, ry, rz] = self.r.map(|r| r * ARCSEC);
        let s = 1. + self.ppm * 1e-6;
        Ellipsoid::Wgs84.geodetic([
            self.t[0] + s * (x - rz * y + ry * z),
            self.t[1] + s * (rz * x + y - rx * z),
            self.t[2] + s * (-ry * x + rx * y + z),
        ])
    }

    /// `(lon, lat)` (radians) on WGS 84, on this datum: the rotation's transpose, good to a nanoradian for angles this small.
    pub(super) fn off_wgs84(self, place: (f64, f64)) -> (f64, f64) {
        let [x, y, z] = Ellipsoid::Wgs84.geocentric(place);
        let [rx, ry, rz] = self.r.map(|r| r * ARCSEC);
        let s = 1. + self.ppm * 1e-6;
        let [dx, dy, dz] = [
            (x - self.t[0]) / s,
            (y - self.t[1]) / s,
            (z - self.t[2]) / s,
        ];
        self.ellipsoid.geodetic([
            dx + rz * dy - ry * dz,
            -rz * dx + dy + rx * dz,
            ry * dx - rx * dy + dz,
        ])
    }
}
