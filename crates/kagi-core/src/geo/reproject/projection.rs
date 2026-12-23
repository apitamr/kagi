//! The projections Kagi converts, between `(lon, lat)` in radians and metres east and north, after the EPSG guidance (Note 7-2).

/*
 * The formulas keep the EPSG guidance's (and Karney's) one-letter symbols,
 * so they read against their sources.
 */
#![allow(clippy::many_single_char_names)]

use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI};

use super::ellipsoid::{Ellipsoid, Series};

/// A projection's parameters.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Projection {
    /// Longitude and latitude themselves, on another datum than WGS 84.
    Geographic,
    WebMercator,
    WorldMercator,
    Tm(Tm),
    Lcc(Lcc),
    Sterea(Sterea),
}

/// Transverse Mercator: origin in radians, false easting and northing in metres.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Tm {
    pub(super) lon0: f64,
    pub(super) lat0: f64,
    pub(super) k0: f64,
    pub(super) fe: f64,
    pub(super) fn_: f64,
}

/// Lambert Conformal Conic with two standard parallels, angles in radians.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Lcc {
    pub(super) lon0: f64,
    pub(super) lat0: f64,
    pub(super) lat1: f64,
    pub(super) lat2: f64,
    pub(super) fe: f64,
    pub(super) fn_: f64,
}

/// Oblique Stereographic: origin in radians, scale there, false easting and northing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Sterea {
    pub(super) lon0: f64,
    pub(super) lat0: f64,
    pub(super) k0: f64,
    pub(super) fe: f64,
    pub(super) fn_: f64,
}

/// The latitude Web Mercator's square world ends at, in degrees.
pub(super) const MERCATOR_MAX_LAT: f64 = 85.051_128_779_806_59;

impl Projection {
    /// `(lon, lat)` (radians) on `ellipsoid` as metres east and north.
    pub(super) fn forward(self, ellipsoid: Ellipsoid, (lon, lat): (f64, f64)) -> (f64, f64) {
        let a = ellipsoid.a();
        match self {
            Self::Geographic => (lon.to_degrees(), lat.to_degrees()),
            Self::WebMercator => {
                let lat = clamp_mercator(lat);
                (a * lon, a * (FRAC_PI_4 + lat / 2.).tan().ln())
            }
            Self::WorldMercator => {
                let lat = clamp_mercator(lat);
                (
                    a * lon,
                    a * (FRAC_PI_4 + lat / 2.).tan().ln()
                        + a * conformal_term(ellipsoid.e(), lat).ln(),
                )
            }
            Self::Tm(tm) => tm.forward(ellipsoid, (lon, lat)),
            Self::Lcc(lcc) => lcc.forward(ellipsoid, (lon, lat)),
            Self::Sterea(sterea) => sterea.forward(ellipsoid, (lon, lat)),
        }
    }

    /// Metres east and north as `(lon, lat)` (radians) on `ellipsoid`.
    pub(super) fn inverse(self, ellipsoid: Ellipsoid, (x, y): (f64, f64)) -> (f64, f64) {
        let a = ellipsoid.a();
        match self {
            Self::Geographic => (x.to_radians(), y.to_radians()),
            Self::WebMercator => (x / a, 2. * (y / a).exp().atan() - FRAC_PI_2),
            Self::WorldMercator => (x / a, isometric_inverse(ellipsoid, y / a)),
            Self::Tm(tm) => tm.inverse(ellipsoid, (x, y)),
            Self::Lcc(lcc) => lcc.inverse(ellipsoid, (x, y)),
            Self::Sterea(sterea) => sterea.inverse(ellipsoid, (x, y)),
        }
    }
}

fn clamp_mercator(lat: f64) -> f64 {
    let max = MERCATOR_MAX_LAT.to_radians();
    lat.clamp(-max, max)
}

fn isometric_inverse(ellipsoid: Ellipsoid, psi: f64) -> f64 {
    let t = (-psi).exp();
    let mut lat = FRAC_PI_2 - 2. * t.atan();
    for _ in 0..15 {
        let next = FRAC_PI_2 - 2. * (t * conformal_term(ellipsoid.e(), lat)).atan();
        if (next - lat).abs() < 1e-13 {
            return next;
        }
        lat = next;
    }
    lat
}

fn twice(j: usize) -> f64 {
    // At most 12: exact.
    #[allow(clippy::cast_precision_loss)]
    let j = (j + 1) as f64;
    2. * j
}

/// Transverse Mercator at scale 1: `lon` from the central meridian and `lat` (radians) to metres east of it and north of the equator.
fn krueger_forward(series: &Series, lon: f64, lat: f64) -> (f64, f64) {
    let e = series.eccentricity;
    let tan_conformal = (lat.sin().atanh() - e * (e * lat.sin()).atanh()).sinh();
    let xi = tan_conformal.atan2(lon.cos());
    let eta = (lon.sin() / (1. + tan_conformal * tan_conformal).sqrt()).atanh();
    let (mut east, mut north) = (eta, xi);
    for (j, alpha) in series.alpha.iter().enumerate() {
        let k = twice(j);
        east += alpha * (k * xi).cos() * (k * eta).sinh();
        north += alpha * (k * xi).sin() * (k * eta).cosh();
    }
    (series.a * east, series.a * north)
}

fn krueger_inverse(series: &Series, x: f64, y: f64) -> (f64, f64) {
    let (xi, eta) = (y / series.a, x / series.a);
    let (mut xi1, mut eta1) = (xi, eta);
    for (j, beta) in series.beta.iter().enumerate() {
        let k = twice(j);
        xi1 -= beta * (k * xi).sin() * (k * eta).cosh();
        eta1 -= beta * (k * xi).cos() * (k * eta).sinh();
    }
    let chi = (xi1.sin() / eta1.cosh()).asin();
    let mut lat = chi;
    for (j, delta) in series.delta.iter().enumerate() {
        lat += delta * (twice(j) * chi).sin();
    }
    (eta1.sinh().atan2(xi1.cos()), lat)
}

impl Tm {
    /// The scaled meridian length from the equator to the origin's latitude: what the northing counts from.
    fn origin_northing(self, series: &Series) -> f64 {
        self.k0 * krueger_forward(series, 0., self.lat0).1
    }

    fn forward(self, ellipsoid: Ellipsoid, (lon, lat): (f64, f64)) -> (f64, f64) {
        let series = ellipsoid.series();
        let (x, y) = krueger_forward(series, lon - self.lon0, lat);
        (
            self.fe + self.k0 * x,
            self.fn_ + self.k0 * y - self.origin_northing(series),
        )
    }

    fn inverse(self, ellipsoid: Ellipsoid, (x, y): (f64, f64)) -> (f64, f64) {
        let series = ellipsoid.series();
        let north = (y - self.fn_ + self.origin_northing(series)) / self.k0;
        let (lon, lat) = krueger_inverse(series, (x - self.fe) / self.k0, north);
        (self.lon0 + lon, lat)
    }
}

impl Lcc {
    /// The cone's constant `n`, its `F`, and the false origin's radius.
    fn cone(self, ellipsoid: Ellipsoid) -> (f64, f64, f64) {
        let e = ellipsoid.e();
        let m = |lat: f64| lat.cos() / (1. - e * e * lat.sin().powi(2)).sqrt();
        let t = |lat: f64| (FRAC_PI_4 - lat / 2.).tan() / conformal_term(e, lat);
        let (m1, m2) = (m(self.lat1), m(self.lat2));
        let (t1, t2, t0) = (t(self.lat1), t(self.lat2), t(self.lat0));
        let n = if (self.lat1 - self.lat2).abs() < 1e-12 {
            self.lat1.sin()
        } else {
            (m1.ln() - m2.ln()) / (t1.ln() - t2.ln())
        };
        let f = m1 / (n * t1.powf(n));
        (n, f, ellipsoid.a() * f * t0.powf(n))
    }

    fn forward(self, ellipsoid: Ellipsoid, (lon, lat): (f64, f64)) -> (f64, f64) {
        let e = ellipsoid.e();
        let (n, f, r0) = self.cone(ellipsoid);
        let t = (FRAC_PI_4 - lat / 2.).tan() / conformal_term(e, lat);
        let r = ellipsoid.a() * f * t.powf(n);
        let theta = n * (lon - self.lon0);
        (self.fe + r * theta.sin(), self.fn_ + r0 - r * theta.cos())
    }

    fn inverse(self, ellipsoid: Ellipsoid, (x, y): (f64, f64)) -> (f64, f64) {
        let e = ellipsoid.e();
        let (n, f, r0) = self.cone(ellipsoid);
        let (dx, dy) = (x - self.fe, r0 - (y - self.fn_));
        let r = n.signum() * dx.hypot(dy);
        let theta = (n.signum() * dx).atan2(n.signum() * dy);
        let t = (r / (ellipsoid.a() * f)).powf(1. / n);
        let mut lat = FRAC_PI_2 - 2. * t.atan();
        for _ in 0..15 {
            let next = FRAC_PI_2 - 2. * (t * conformal_term(e, lat)).atan();
            if (next - lat).abs() < 1e-13 {
                lat = next;
                break;
            }
            lat = next;
        }
        (theta / n + self.lon0, lat)
    }
}

/// `((1 − e sin φ) / (1 + e sin φ))^(e/2)`: the ellipsoid's term in the isometric latitude.
fn conformal_term(e: f64, lat: f64) -> f64 {
    ((1. - e * lat.sin()) / (1. + e * lat.sin())).powf(e / 2.)
}

/// The conformal sphere's radius `r`, its `n` and `c`, and the origin's conformal latitude `chi0`.
struct Sphere {
    r: f64,
    n: f64,
    c: f64,
    chi0: f64,
}

impl Sterea {
    fn sphere(self, ellipsoid: Ellipsoid) -> Sphere {
        let (a, e2) = (ellipsoid.a(), ellipsoid.e2());
        let e = e2.sqrt();
        let sin0 = self.lat0.sin();
        let rho0 = a * (1. - e2) / (1. - e2 * sin0 * sin0).powf(1.5);
        let nu0 = a / (1. - e2 * sin0 * sin0).sqrt();
        let n = (1. + e2 * self.lat0.cos().powi(4) / (1. - e2)).sqrt();
        let s1 = (1. + sin0) / (1. - sin0);
        let s2 = (1. - e * sin0) / (1. + e * sin0);
        let w1 = (s1 * s2.powf(e)).powf(n);
        let sin_chi0 = (w1 - 1.) / (w1 + 1.);
        let c = (n + sin0) * (1. - sin_chi0) / ((n - sin0) * (1. + sin_chi0));
        let w2 = c * w1;
        Sphere {
            r: (rho0 * nu0).sqrt(),
            n,
            c,
            chi0: ((w2 - 1.) / (w2 + 1.)).asin(),
        }
    }

    fn forward(self, ellipsoid: Ellipsoid, (lon, lat): (f64, f64)) -> (f64, f64) {
        let e = ellipsoid.e();
        let Sphere { r, n, c, chi0 } = self.sphere(ellipsoid);
        let big_lambda = n * (lon - self.lon0);
        let sa = (1. + lat.sin()) / (1. - lat.sin());
        let sb = (1. - e * lat.sin()) / (1. + e * lat.sin());
        let w = c * (sa * sb.powf(e)).powf(n);
        let chi = ((w - 1.) / (w + 1.)).asin();
        let b = 1. + chi.sin() * chi0.sin() + chi.cos() * chi0.cos() * big_lambda.cos();
        (
            self.fe + 2. * r * self.k0 * chi.cos() * big_lambda.sin() / b,
            self.fn_
                + 2. * r
                    * self.k0
                    * (chi.sin() * chi0.cos() - chi.cos() * chi0.sin() * big_lambda.cos())
                    / b,
        )
    }

    fn inverse(self, ellipsoid: Ellipsoid, (x, y): (f64, f64)) -> (f64, f64) {
        let (e, e2) = (ellipsoid.e(), ellipsoid.e2());
        let Sphere { r, n, c, chi0 } = self.sphere(ellipsoid);
        let (de, dn) = (x - self.fe, y - self.fn_);
        let g = 2. * r * self.k0 * (FRAC_PI_4 - chi0 / 2.).tan();
        let h = 4. * r * self.k0 * chi0.tan() + g;
        let i = de.atan2(h + dn);
        let j = de.atan2(g - dn) - i;
        let chi = chi0 + 2. * ((dn - de * (j / 2.).tan()) / (2. * r * self.k0)).atan();
        let big_lambda = j + 2. * i;
        let lon = big_lambda / n + self.lon0;
        let psi = 0.5 * ((1. + chi.sin()) / (c * (1. - chi.sin()))).ln() / n;
        let mut lat = 2. * psi.exp().atan() - FRAC_PI_2;
        for _ in 0..20 {
            let psi_i = ((lat / 2. + FRAC_PI_4).tan() * conformal_term(e, lat)).ln();
            let next = lat - (psi_i - psi) * lat.cos() * (1. - e2 * lat.sin().powi(2)) / (1. - e2);
            if (next - lat).abs() < 1e-13 {
                lat = next;
                break;
            }
            lat = next;
        }
        (lon, lat)
    }
}

/// Wraps a longitude (radians) into ±π.
pub(super) fn wrap(lon: f64) -> f64 {
    (lon + PI).rem_euclid(2. * PI) - PI
}
