-- The sandbox's sample sensors for CrateDB: a reading a minute from four
-- stations, with an object column and a geo_point. Loaded until the readings
-- are in, so a load that stopped partway is finished on the next start.
CREATE TABLE IF NOT EXISTS iot.stations (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    location GEO_POINT,
    tags ARRAY(TEXT)
);
CREATE TABLE IF NOT EXISTS iot.readings (
    station_id TEXT,
    at TIMESTAMP WITH TIME ZONE,
    temperature DOUBLE PRECISION,
    humidity REAL,
    meta OBJECT(DYNAMIC) AS (firmware TEXT),
    PRIMARY KEY (station_id, at)
);
INSERT INTO iot.stations (id, name, location, tags) VALUES
    ('jkt-01', 'Jakarta Monas', 'POINT (106.8272 -6.1754)', ['outdoor', 'city']),
    ('bdg-01', 'Bandung Dago', 'POINT (107.6186 -6.8915)', ['outdoor']),
    ('tyo-01', 'Tokyo Shibuya', 'POINT (139.7016 35.6580)', ['rooftop']),
    ('lyo-01', 'Lyon Fourvière', 'POINT (4.8221 45.7623)', [])
ON CONFLICT DO NOTHING;
INSERT INTO iot.readings (station_id, at, temperature, humidity, meta)
SELECT
    ['jkt-01', 'bdg-01', 'tyo-01', 'lyo-01'][g % 4 + 1],
    now() - (g * INTERVAL '1 minute'),
    20 + (g % 15) + random() * 2,
    50 + (g % 40),
    {firmware = '1.' || (g % 3)::TEXT}
FROM generate_series(1, 5000) AS g;
REFRESH TABLE iot.stations, iot.readings;
