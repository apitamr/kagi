//! The coordinate systems Kagi converts, by EPSG code, and the names `.prj` files give them.

use super::{
    System,
    ellipsoid::Ellipsoid,
    helmert::{self, Helmert},
    projection::{Lcc, Projection, Sterea, Tm},
};

/// Web Mercator's SRID.
pub(crate) const WEB_MERCATOR: u32 = 3857;
/// World Mercator's SRID: Mercator on the ellipsoid, not the sphere.
pub(crate) const WORLD_MERCATOR: u32 = 3395;

/// Japan's Plane Rectangular zones I–XIX: each origin's latitude and longitude, in degrees.
const JAPAN: [(f64, f64); 19] = [
    (33., 129.5),
    (33., 131.),
    (36., 132. + 1. / 6.),
    (33., 133.5),
    (36., 134. + 1. / 3.),
    (36., 136.),
    (36., 137. + 1. / 6.),
    (36., 138.5),
    (36., 139. + 5. / 6.),
    (40., 140. + 5. / 6.),
    (44., 140.25),
    (44., 142.25),
    (44., 144.25),
    (26., 142.),
    (26., 127.5),
    (26., 124.),
    (26., 131.),
    (20., 136.),
    (26., 154.),
];

/// California's six NAD83 State Plane zones: standard parallels, then the false origin's latitude and longitude, in degrees.
const CALIFORNIA: [(f64, f64, f64, f64); 6] = [
    (41. + 2. / 3., 40., 39. + 1. / 3., -122.),
    (39. + 5. / 6., 38. + 1. / 3., 37. + 2. / 3., -122.),
    (38. + 13. / 30., 37. + 1. / 15., 36.5, -120.5),
    (37.25, 36., 35. + 1. / 3., -119.),
    (35. + 7. / 15., 34. + 1. / 30., 33.5, -118.),
    (33. + 53. / 60., 32. + 47. / 60., 32. + 1. / 6., -116.25),
];

impl System {
    /// For a datum that is WGS 84's or within a map's reach of it (NAD83, ETRS89, RGF93, JGD).
    fn plain(projection: Projection, ellipsoid: Ellipsoid) -> Self {
        Self {
            projection,
            ellipsoid,
            datum: None,
        }
    }

    fn shifted(projection: Projection, datum: Helmert) -> Self {
        Self {
            projection,
            ellipsoid: datum.ellipsoid,
            datum: Some(datum),
        }
    }
}

/// The system with EPSG code `srid`, if Kagi converts it.
pub(super) fn system(srid: u32) -> Option<System> {
    let degrees = f64::to_radians;
    let (plain, shifted) = (System::plain, System::shifted);
    let utm = |zone: u32, south: bool, ellipsoid| {
        plain(
            Projection::Tm(Tm {
                lon0: degrees(f64::from(zone) * 6. - 183.),
                lat0: 0.,
                k0: 0.9996,
                fe: 500_000.,
                fn_: if south { 10_000_000. } else { 0. },
            }),
            ellipsoid,
        )
    };
    Some(match srid {
        WEB_MERCATOR => plain(Projection::WebMercator, Ellipsoid::Wgs84),
        WORLD_MERCATOR => plain(Projection::WorldMercator, Ellipsoid::Wgs84),
        32601..=32660 => utm(srid - 32600, false, Ellipsoid::Wgs84),
        32701..=32760 => utm(srid - 32700, true, Ellipsoid::Wgs84),
        26901..=26923 => utm(srid - 26900, false, Ellipsoid::Grs80),
        25828..=25838 => utm(srid - 25800, false, Ellipsoid::Grs80),
        // OSGB36 / British National Grid, and OSGB36's degrees.
        27700 => shifted(
            Projection::Tm(Tm {
                lon0: degrees(-2.),
                lat0: degrees(49.),
                k0: 0.999_601_271_7,
                fe: 400_000.,
                fn_: -100_000.,
            }),
            helmert::OSGB36,
        ),
        4277 => shifted(Projection::Geographic, helmert::OSGB36),
        // RGF93 / Lambert-93.
        2154 => plain(
            Projection::Lcc(Lcc {
                lon0: degrees(3.),
                lat0: degrees(46.5),
                lat1: degrees(49.),
                lat2: degrees(44.),
                fe: 700_000.,
                fn_: 6_600_000.,
            }),
            Ellipsoid::Grs80,
        ),
        // Amersfoort / RD New, and Amersfoort's degrees.
        28992 => shifted(
            Projection::Sterea(Sterea {
                lon0: degrees(5. + 23. / 60. + 15.5 / 3600.),
                lat0: degrees(52. + 9. / 60. + 22.178 / 3600.),
                k0: 0.999_907_9,
                fe: 155_000.,
                fn_: 463_000.,
            }),
            helmert::AMERSFOORT,
        ),
        4289 => shifted(Projection::Geographic, helmert::AMERSFOORT),
        // DHDN / 3-degree Gauss-Krüger zones 2–5, and DHDN's degrees.
        31466..=31469 => {
            let zone = srid - 31464;
            shifted(
                Projection::Tm(Tm {
                    lon0: degrees(f64::from(zone) * 3.),
                    lat0: 0.,
                    k0: 1.,
                    fe: f64::from(zone) * 1_000_000. + 500_000.,
                    fn_: 0.,
                }),
                helmert::DHDN,
            )
        }
        4314 => shifted(Projection::Geographic, helmert::DHDN),
        2443..=2461 | 6669..=6687 => japan(srid)?,
        26941..=26946 => california(srid)?,
        _ => return None,
    })
}

fn japan(srid: u32) -> Option<System> {
    let zone = if srid >= 6669 {
        srid - 6669
    } else {
        srid - 2443
    };
    let (lat0, lon0) = JAPAN.get(usize::try_from(zone).ok()?).copied()?;
    Some(System::plain(
        Projection::Tm(Tm {
            lon0: lon0.to_radians(),
            lat0: lat0.to_radians(),
            k0: 0.9999,
            fe: 0.,
            fn_: 0.,
        }),
        Ellipsoid::Grs80,
    ))
}

fn california(srid: u32) -> Option<System> {
    let (lat1, lat2, lat0, lon0) = CALIFORNIA
        .get(usize::try_from(srid - 26941).ok()?)
        .copied()?;
    Some(System::plain(
        Projection::Lcc(Lcc {
            lon0: lon0.to_radians(),
            lat0: lat0.to_radians(),
            lat1: lat1.to_radians(),
            lat2: lat2.to_radians(),
            fe: 2_000_000.,
            fn_: 500_000.,
        }),
        Ellipsoid::Grs80,
    ))
}

const ROMAN: [&str; 19] = [
    "I", "II", "III", "IV", "V", "VI", "VII", "VIII", "IX", "X", "XI", "XII", "XIII", "XIV", "XV",
    "XVI", "XVII", "XVIII", "XIX",
];

/// The SRID a `.prj`'s coordinate system name stands for, compared by its letters and digits only, any case.
pub(crate) fn srid_named(name: &str) -> Option<u32> {
    let key: String = name
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect::<String>()
        .to_ascii_uppercase();
    let fixed = [
        (
            27700,
            ["OSGB1936BRITISHNATIONALGRID", "BRITISHNATIONALGRID"],
        ),
        (2154, ["RGF93LAMBERT93", "RGF1993LAMBERT93"]),
        (28992, ["AMERSFOORTRDNEW", "RDNEW"]),
        (4277, ["GCSOSGB1936", "OSGB1936"]),
        (4289, ["GCSAMERSFOORT", "AMERSFOORT"]),
        (4314, ["GCSDEUTSCHESHAUPTDREIECKSNETZ", "DHDN"]),
    ];
    if let Some((srid, _)) = fixed
        .iter()
        .find(|(_, names)| names.contains(&key.as_str()))
    {
        return Some(*srid);
    }
    let numbered = |prefixes: &[&str]| {
        prefixes
            .iter()
            .find_map(|prefix| key.strip_prefix(prefix))
            .map(str::to_owned)
    };
    if let Some(zone) = numbered(&["DHDN3DEGREEGAUSSKRUGERZONE", "DHDN3DEGREEGAUSSZONE"]) {
        let zone: u32 = zone.parse().ok()?;
        return (2..=5).contains(&zone).then(|| 31464 + zone);
    }
    for (base, prefixes) in [
        (2443, ["JGD2000JAPANPLANERECTANGULARCS", "JGD2000JAPANZONE"]),
        (6669, ["JGD2011JAPANPLANERECTANGULARCS", "JGD2011JAPANZONE"]),
    ] {
        if let Some(zone) = numbered(&prefixes) {
            let index = match zone.parse::<usize>() {
                Ok(n) => n.checked_sub(1)?,
                Err(_) => ROMAN.iter().position(|r| *r == zone)?,
            };
            if index >= JAPAN.len() {
                return None;
            }
            return Some(base + u32::try_from(index).ok()?);
        }
    }
    if let Some(zone) = numbered(&["NAD83CALIFORNIAZONE"]) {
        let zone: u32 = zone.parse().ok()?;
        return (1..=6).contains(&zone).then(|| 26940 + zone);
    }
    // ESRI's: `NAD_1983_StatePlane_California_III_FIPS_0403`.
    let rest = key.strip_prefix("NAD1983STATEPLANECALIFORNIA")?;
    let fips = rest.split("FIPS").nth(1)?;
    let zone: u32 = fips.get(..4)?.strip_prefix("040")?.parse().ok()?;
    (1..=6).contains(&zone).then(|| 26940 + zone)
}
