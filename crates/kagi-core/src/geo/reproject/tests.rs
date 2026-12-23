use super::*;
use crate::parse_shape;

fn central_of(srid: u32) -> f64 {
    f64::from(srid % 100) * 6. - 183.
}

fn close(a: Coord, b: Coord, within: f64) -> bool {
    (a.0 - b.0).abs() <= within && (a.1 - b.1).abs() <= within
}

#[test]
fn utm_zones_have_their_srids() {
    assert_eq!(utm_srid(Datum::Wgs84, 48, false), Some(32648));
    assert_eq!(utm_srid(Datum::Wgs84, 1, true), Some(32701));
    assert_eq!(utm_srid(Datum::Wgs84, 61, false), None);
    assert_eq!(utm_srid(Datum::Wgs84, 0, true), None);
    assert_eq!(utm_srid(Datum::Nad83, 10, false), Some(26910));
    assert_eq!(utm_srid(Datum::Nad83, 10, true), None, "NAD83 has no south");
    assert_eq!(utm_srid(Datum::Etrs89, 32, false), Some(25832));
    assert_eq!(utm_srid(Datum::Etrs89, 10, false), None, "outside Europe");
}

#[test]
fn grs80_zones_meet_their_known_points() {
    /*
     * GRS80's meridian to 45°N is within a tenth of a millimetre of WGS 84's,
     * so a zone's northing there is the same 4 982 950.400 m.
     */
    for srid in [26910, 25832] {
        let system = System::of(srid).expect("UTM");
        let central = central_of(srid);

        assert!(close(
            system.project((central, 45.)),
            (500_000., 4_982_950.400),
            1e-3
        ));
        for d_lon in [-3., 0., 2.5] {
            let place = (central + d_lon, 52.);
            let back = system.unproject(system.project(place));
            assert!(close(back, place, 1e-9), "{srid} {place:?}");
        }
    }
}

#[test]
fn world_mercator_meets_its_known_points_and_comes_back() {
    let system = System::of(WORLD_MERCATOR).expect("World Mercator");
    /*
     * On the ellipsoid, 45°N is 5 591 295.918 m north (Web Mercator's
     * sphere puts it at 5 621 521.486 m).
     */
    let (x, y) = system.project((10., 45.));
    assert!((x - 1_113_194.908).abs() < 1e-3, "{x}");
    assert!((y - 5_591_295.918).abs() < 1e-3, "{y}");
    for place in [(0., 0.), (-120., 33.3), (151.2, -33.9), (25., 70.)] {
        assert!(
            close(system.unproject(system.project(place)), place, 1e-9),
            "{place:?}"
        );
    }
}

#[test]
fn nad83_and_etrs89_degrees_are_drawn_as_they_are() {
    let shape = parse_shape("SRID=4269;POINT(-122.4 37.8)").expect("shape");
    let (source, _) = shapes_on_map(None, vec![(0, shape)]).expect("on the map");
    assert_eq!(source, MapSource::Degrees);
    let bare = parse_shape("POINT(10 50)").expect("shape");
    let (source, _) = shapes_on_map(Some(4258), vec![(0, bare)]).expect("on the map");
    assert_eq!(source, MapSource::Degrees);
}

#[test]
fn utm_meets_its_known_points() {
    let north = System::of(32631).expect("UTM");
    assert!(close(north.project((3., 0.)), (500_000., 0.), 1e-6));
    /*
     * At 45°N on it, the northing is 0.9996 times the meridian's length to
     * there, 4 984 944.378 m on WGS 84.
     */
    let (x, y) = north.project((3., 45.));
    assert!(close((x, y), (500_000., 4_982_950.400), 1e-3), "{y}");
    let south = System::of(32731).expect("UTM");
    assert!(close(
        south.project((3., -45.)),
        (500_000., 5_017_049.600),
        1e-3
    ));
}

#[test]
fn utm_goes_there_and_back_across_its_zone() {
    for srid in [32601, 32648, 32660, 32701, 32748, 32760] {
        let system = System::of(srid).expect("UTM");
        let central = central_of(srid);
        let south = srid > 32700;
        for d_lon in [-3.5, -1., 0., 0.5, 3.] {
            for lat in [0.5, 10., 45., 70., 84.] {
                let lat = if south { -lat } else { lat };
                let lon = central + d_lon;
                let wrapped = if lon < -180. {
                    lon + 360.
                } else if lon > 180. {
                    lon - 360.
                } else {
                    lon
                };
                let (back_lon, back_lat) = system.unproject(system.project((lon, lat)));
                let lon_off = (back_lon - wrapped).rem_euclid(360.);
                assert!(
                    lon_off.min(360. - lon_off) < 1e-9 && (back_lat - lat).abs() < 1e-9,
                    "{srid} {lon} -> {back_lon} {back_lat}"
                );
            }
        }
    }
}

#[test]
fn web_mercator_meets_its_known_points_and_comes_back() {
    let system = System::of(WEB_MERCATOR).expect("Web Mercator");
    assert!(close(
        system.project((180., 0.)),
        (20_037_508.342_789_244, 0.),
        1e-6
    ));
    let (_, top) = system.project((0., projection::MERCATOR_MAX_LAT));
    assert!((top - 20_037_508.342_789_244).abs() < 1e-3, "{top}");
    let jakarta = (106.8272, -6.1754);
    assert!(close(
        system.unproject(system.project(jakarta)),
        jakarta,
        1e-12
    ));
}

#[test]
fn shapes_in_metres_get_a_map_when_kagi_converts_them() {
    let shape = |text: &str| parse_shape(text).expect(text);
    let source = |declared, texts: &[&str]| {
        let shapes = texts
            .iter()
            .enumerate()
            .map(|(n, t)| (n, shape(t)))
            .collect();
        shapes_on_map(declared, shapes)
            .ok()
            .map(|(source, _)| source)
    };
    let degrees = "SRID=4326;POINT(106.8 -6.2)";
    let bare = "POINT(106.8 -6.2)";
    let mercator = "SRID=3857;POINT(11891983 -691632)";
    let utm = "SRID=32748;POINT(700000 9300000)";
    assert_eq!(source(None, &[degrees, bare]), Some(MapSource::Degrees));
    assert_eq!(source(Some(4326), &[bare]), Some(MapSource::Degrees));
    assert_eq!(source(None, &[mercator]), Some(MapSource::Converted(3857)));
    assert_eq!(
        source(Some(32748), &[bare]),
        Some(MapSource::Converted(32748)),
        "declared"
    );
    assert_eq!(source(None, &[utm]), Some(MapSource::Converted(32748)));
    assert_eq!(source(None, &[utm, mercator]), None, "two systems");
    assert_eq!(
        source(Some(3035), &[bare]),
        None,
        "one Kagi doesn't convert"
    );
    assert_eq!(
        source(None, &["POINT(500000 4649776)"]),
        None,
        "off the globe"
    );
    assert_eq!(source(None, &["POINT EMPTY"]), None, "nothing to place");
    assert_eq!(source(None, &[]), None);
}

#[test]
fn shapes_convert_part_by_part_keeping_their_ids() {
    let utm = parse_shape(
        "SRID=32748;POLYGON((700000 9300000,701000 9300000,701000 9301000,700000 9300000))",
    )
    .expect("shape");
    let (source, shapes) = shapes_on_map(None, vec![(7, utm)]).expect("on the map");
    let off = parse_shape("POINT(500000 4649776)").expect("shape");
    let back = shapes_on_map(None, vec![(3, off.clone())]).expect_err("off the globe");
    assert_eq!(back, [(3, off)], "handed back untouched");
    assert_eq!(source, MapSource::Converted(32748));
    let (id, converted) = &shapes[0];
    assert_eq!((*id, converted.srid), (7, Some(WGS84)));
    let ShapePart::Polygon(rings) = &converted.parts[0] else {
        panic!("{converted:?}");
    };
    let (lon, lat) = rings[0][0];
    assert!(
        (106.7..106.9).contains(&lon) && (-6.4..-6.2).contains(&lat),
        "{lon} {lat}"
    );
    assert_eq!(rings[0].len(), 4);
}

#[test]
fn a_box_in_degrees_becomes_one_that_holds_it_in_metres() {
    let degrees = Area::between((106., -7.), (107., -6.));
    let metres = MapSource::Converted(32748)
        .column_area(degrees)
        .expect("converted");
    let system = System::of(32748).expect("UTM");
    for place in [(106., -7.), (107., -6.), (106.5, -6.), (106., -6.5)] {
        let (x, y) = system.project(place);
        assert!(
            (metres.west..=metres.east).contains(&x) && (metres.south..=metres.north).contains(&y),
            "{place:?}"
        );
    }
    assert_eq!(MapSource::Degrees.column_area(degrees), Some(degrees));
    assert!(MapSource::Converted(3035).column_area(degrees).is_none());
}

const US_FOOT: f64 = 1200. / 3937.;

fn degrees_minutes(d: f64, m: f64) -> f64 {
    d.signum() * (d.abs() + m / 60.)
}

#[test]
fn projections_meet_the_epsg_guidances_worked_examples() {
    use projection::{Lcc, Projection};
    let bng = System::of(27700).expect("BNG");
    let (e, n) = bng
        .projection
        .forward(bng.ellipsoid, (0.5_f64.to_radians(), 50.5_f64.to_radians()));
    assert!(close((e, n), (577_274.99, 69_740.50), 0.01), "{e} {n}");
    let rd = System::of(28992).expect("RD");
    let (e, n) = rd
        .projection
        .forward(rd.ellipsoid, (6_f64.to_radians(), 53_f64.to_radians()));
    assert!(close((e, n), (196_105.283, 557_057.739), 0.01), "{e} {n}");
    let texas = Projection::Lcc(Lcc {
        lon0: (-99_f64).to_radians(),
        lat0: degrees_minutes(27., 50.).to_radians(),
        lat1: degrees_minutes(28., 23.).to_radians(),
        lat2: degrees_minutes(30., 17.).to_radians(),
        fe: 2_000_000. * US_FOOT,
        fn_: 0.,
    });
    let place = ((-96_f64).to_radians(), 28.5_f64.to_radians());
    let (e, n) = texas.forward(Ellipsoid::Clarke1866, place);
    assert!(
        close((e / US_FOOT, n / US_FOOT), (2_963_503.91, 254_759.80), 0.05),
        "{} {}",
        e / US_FOOT,
        n / US_FOOT
    );
    let (lon, lat) = texas.inverse(Ellipsoid::Clarke1866, (e, n));
    assert!(close((lon, lat), place, 1e-11));
}

#[test]
fn a_datum_shift_moves_greenwich_where_the_world_knows_it_is() {
    // WGS 84 puts Airy's transit circle at Greenwich 102.5 m west of OSGB36's zero meridian (0.00148° there); the shift is good to 15 m.
    let osgb = System::of(4277).expect("OSGB36");
    let transit = (0., 51. + 28. / 60. + 38.2 / 3600.);
    let (lon, _) = osgb.unproject(transit);
    assert!((lon - -0.001_48).abs() < 0.000_22, "{lon}");
    let bng = System::of(27700).expect("BNG");
    let on_grid = bng.projection.forward(
        bng.ellipsoid,
        (transit.0.to_radians(), transit.1.to_radians()),
    );
    assert!(close(bng.unproject(on_grid), osgb.unproject(transit), 1e-9));
    assert!(
        close(osgb.project(osgb.unproject(transit)), transit, 1e-7),
        "and back"
    );
}

#[test]
fn every_system_in_the_table_goes_there_and_back() {
    let cases = [
        (27700, (-1.5, 53.)),
        (4277, (-1.5, 53.)),
        (2154, (2.35, 48.85)),
        (28992, (4.9, 52.37)),
        (4289, (4.9, 52.37)),
        (31466, (6.9, 50.9)),
        (31467, (9.2, 48.8)),
        (31468, (11.6, 48.1)),
        (31469, (13.4, 52.5)),
        (4314, (13.4, 52.5)),
        (2451, (139.7, 35.7)),
        (6677, (139.7, 35.7)),
        (2443, (130.4, 33.6)),
        (26941, (-122.4, 40.5)),
        (26943, (-121.9, 37.3)),
        (26946, (-117.2, 32.7)),
    ];
    for (srid, place) in cases {
        let system = System::of(srid).unwrap_or_else(|| panic!("{srid}"));
        let back = system.unproject(system.project(place));
        assert!(close(back, place, 1e-7), "{srid} {place:?} -> {back:?}");
    }
}

#[test]
fn origins_land_on_their_false_easting_and_northing() {
    for (srid, origin, false_origin) in [
        (2154, (3., 46.5), (700_000., 6_600_000.)),
        (2451, (139. + 5. / 6., 36.), (0., 0.)),
        (26943, (-120.5, 36.5), (2_000_000., 500_000.)),
    ] {
        let system = System::of(srid).expect("table");
        let got = system.project(origin);
        assert!(close(got, false_origin, 1e-4), "{srid} {got:?}");
    }
}

#[test]
fn names_a_prj_gives_find_their_codes() {
    for (name, srid) in [
        ("OSGB 1936 / British National Grid", 27700),
        ("British_National_Grid", 27700),
        ("RGF93 / Lambert-93", 2154),
        ("RGF_1993_Lambert_93", 2154),
        ("Amersfoort / RD New", 28992),
        ("DHDN / 3-degree Gauss-Kruger zone 4", 31468),
        ("DHDN_3_Degree_Gauss_Zone_2", 31466),
        ("JGD2000 / Japan Plane Rectangular CS IX", 2451),
        ("JGD_2011_Japan_Zone_9", 6677),
        ("NAD83 / California zone 3", 26943),
        ("NAD_1983_StatePlane_California_VI_FIPS_0406", 26946),
        ("GCS_OSGB_1936", 4277),
    ] {
        assert_eq!(table::srid_named(name), Some(srid), "{name}");
    }
    for name in [
        "DHDN / 3-degree Gauss-Kruger zone 6",
        "JGD2000 / Japan Plane Rectangular CS XX",
        "Tokyo",
    ] {
        assert_eq!(table::srid_named(name), None, "{name}");
    }
}
