-- The sandbox's PostGIS database: a made-up bus network around central
-- Jakarta's landmarks, a shape of each kind Kagi reads (points, lines,
-- polygons, a multi-shape, a 3D point and an empty one, in WGS 84).
CREATE EXTENSION IF NOT EXISTS postgis;
-- The image adds these to every database; the demo is PostGIS alone.
DROP EXTENSION IF EXISTS postgis_tiger_geocoder, postgis_topology, fuzzystrmatch CASCADE;
DROP SCHEMA IF EXISTS tiger, tiger_data, topology CASCADE;

CREATE TABLE stops (
    id integer PRIMARY KEY,
    name text NOT NULL,
    place geometry(Point, 4326) NOT NULL
);

INSERT INTO stops VALUES
    (1, 'Monas', 'SRID=4326;POINT(106.8272 -6.1754)'),
    (2, 'Bundaran HI', 'SRID=4326;POINT(106.8230 -6.1950)'),
    (3, 'Dukuh Atas', 'SRID=4326;POINT(106.8227 -6.2008)'),
    (4, 'Senayan', 'SRID=4326;POINT(106.8020 -6.2270)'),
    (5, 'Blok M', 'SRID=4326;POINT(106.7990 -6.2440)'),
    (6, 'Harmoni', 'SRID=4326;POINT(106.8200 -6.1660)'),
    (7, 'Kota', 'SRID=4326;POINT(106.8135 -6.1376)'),
    (8, 'Gelora Bung Karno', 'SRID=4326;POINT(106.8018 -6.2185)');

CREATE TABLE routes (
    id integer PRIMARY KEY,
    code text NOT NULL,
    name text NOT NULL,
    path geometry(LineString, 4326) NOT NULL
);

INSERT INTO routes VALUES
    (1, '1', 'Blok M - Kota',
     'SRID=4326;LINESTRING(106.7990 -6.2440,106.8020 -6.2270,106.8227 -6.2008,106.8230 -6.1950,106.8272 -6.1754,106.8200 -6.1660,106.8135 -6.1376)'),
    (2, '1A', 'Senayan - Monas',
     'SRID=4326;LINESTRING(106.8020 -6.2270,106.8018 -6.2185,106.8227 -6.2008,106.8272 -6.1754)');

CREATE TABLE zones (
    id integer PRIMARY KEY,
    name text NOT NULL,
    area geography(Polygon, 4326) NOT NULL
);

INSERT INTO zones VALUES
    (1, 'Central', 'SRID=4326;POLYGON((106.80 -6.21,106.84 -6.21,106.84 -6.16,106.80 -6.16,106.80 -6.21))'),
    (2, 'South', 'SRID=4326;POLYGON((106.78 -6.26,106.82 -6.26,106.82 -6.21,106.78 -6.21,106.78 -6.26))');

-- Anything goes: no declared shape or SRID.
CREATE TABLE sightings (
    id integer PRIMARY KEY,
    note text NOT NULL,
    shape geometry
);

INSERT INTO sightings VALUES
    (1, 'Stops seen on one walk', 'SRID=4326;MULTIPOINT(106.8272 -6.1754,106.8230 -6.1950)'),
    (2, 'A drone over Monas, 120 m up', 'SRID=4326;POINT(106.8272 -6.1754 120)'),
    (3, 'A stop and its approach', 'SRID=4326;GEOMETRYCOLLECTION(POINT(106.8135 -6.1376),LINESTRING(106.8200 -6.1660,106.8135 -6.1376))'),
    (4, 'Not placed yet', 'POINT EMPTY'),
    (5, 'Unknown', NULL);

-- Spatial indexes, as real PostGIS tables have them.
CREATE INDEX stops_place_idx ON stops USING gist (place);
CREATE INDEX routes_path_idx ON routes USING gist (path);
CREATE INDEX zones_area_idx ON zones USING gist (area);
CREATE INDEX sightings_shape_idx ON sightings USING gist (shape);
