//! The SRID a `.prj` file's coordinate system has, when Kagi can name it; else none, not a wrong one.

use crate::geo::reproject::{Datum, WEB_MERCATOR, WORLD_MERCATOR, srid_named, utm_srid};

/// The SRID of the coordinate system `prj` describes (WKT), if it is one it can name.
pub(super) fn srid_of(prj: &str) -> Option<u32> {
    let text = prj.trim();
    if let Some(code) = last_epsg(text) {
        return Some(code);
    }
    let upper = text.to_ascii_uppercase().replace(' ', "_");
    let name = text.split('"').nth(1).unwrap_or_default();
    if let Some(srid) = srid_named(name) {
        return Some(srid);
    }
    let datum = datum_of(&upper)?;
    if upper.starts_with("GEOGCS") {
        return Some(match datum {
            Datum::Wgs84 => 4326,
            Datum::Nad83 => 4269,
            Datum::Etrs89 => 4258,
        });
    }
    if !upper.starts_with("PROJCS") {
        return None;
    }
    let name = upper.split('"').nth(1).unwrap_or_default();
    if datum == Datum::Wgs84 {
        if name.contains("PSEUDO_MERCATOR")
            || name.contains("WEB_MERCATOR")
            || name.contains("POPULAR_VISUALISATION")
        {
            return Some(WEB_MERCATOR);
        }
        if name.contains("WORLD_MERCATOR") {
            return Some(WORLD_MERCATOR);
        }
    }
    utm_zone(datum, name)
}

fn datum_of(upper: &str) -> Option<Datum> {
    if upper.contains("WGS_1984") || upper.contains("WGS_84") {
        Some(Datum::Wgs84)
    } else if upper.contains("NORTH_AMERICAN_1983")
        || upper.contains("NAD83")
        || upper.contains("NAD_1983")
    {
        Some(Datum::Nad83)
    } else if upper.contains("ETRS_1989")
        || upper.contains("ETRS89")
        || upper.contains("EUROPEAN_TERRESTRIAL_REFERENCE_SYSTEM_1989")
    {
        Some(Datum::Etrs89)
    } else {
        None
    }
}

/// The `AUTHORITY["EPSG","…"]` directly inside the outermost brackets, not one of its parts'.
fn last_epsg(text: &str) -> Option<u32> {
    let mut depth = 0_usize;
    let mut outer = None;
    for (at, ch) in text.char_indices() {
        match ch {
            '[' => depth += 1,
            ']' => depth = depth.saturating_sub(1),
            'A' if depth == 1 && text[at..].starts_with("AUTHORITY[") => outer = Some(at),
            _ => {}
        }
    }
    let inside = text[outer?..].split(']').next()?;
    let mut fields = inside
        .trim_start_matches("AUTHORITY[")
        .split(',')
        .map(|field| field.trim().trim_matches('"'));
    let authority = fields.next()?;
    let code = fields.next()?.parse().ok()?;
    authority.eq_ignore_ascii_case("EPSG").then_some(code)
}

fn utm_zone(datum: Datum, name: &str) -> Option<u32> {
    let rest = &name[name.find("UTM_ZONE_")? + "UTM_ZONE_".len()..];
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    let zone: u32 = digits.parse().ok()?;
    match rest[digits.len()..].chars().next()? {
        'N' => utm_srid(datum, zone, false),
        'S' => utm_srid(datum, zone, true),
        _ => None,
    }
}
