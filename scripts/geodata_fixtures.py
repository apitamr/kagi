"""Writes the GeoPackage and KML files kagi_core's readers are tested on,
with GDAL through fiona (`pip install fiona==1.10.1`, whose wheels carry
GDAL), so the tests read files a real tool made, not ones shaped to the
reader; plus a KML file as Google Earth saves one, and it zipped as KMZ.

    python3 scripts/geodata_fixtures.py

Writes crates/kagi-core/src/geo/geopackage/fixtures/ and crates/kagi-core/src/geo/kml/fixtures/.
"""

import os
import zipfile

import fiona
from fiona.crs import CRS

ROOT = os.path.join(os.path.dirname(__file__), "..", "crates", "kagi-core", "src", "geo")
GPKG = os.path.join(ROOT, "geopackage", "fixtures")
KML = os.path.join(ROOT, "kml", "fixtures")

fiona.drvsupport.supported_drivers["KML"] = "rw"


def fresh(path):
    if os.path.exists(path):
        os.remove(path)
    return path


def geopackage():
    """Three layers in three systems: points with each kind of field, a NULL
    and a row with no shape (WGS 84); lines with heights (UTM 48S); polygons
    with a hole and a multipolygon (Web Mercator); and a table of
    attributes only, which isn't a layer."""
    path = fresh(os.path.join(GPKG, "transit.gpkg"))
    stops = {
        "geometry": "Point",
        "properties": {
            "name": "str",
            "riders": "int",
            "score": "float",
            "opened": "date",
        },
    }
    with fiona.open(path, "w", driver="GPKG", layer="stops", schema=stops, crs=CRS.from_epsg(4326)) as f:
        f.writerecords(
            [
                {
                    "geometry": {"type": "Point", "coordinates": (106.8227, -6.1754)},
                    "properties": {"name": "Monas", "riders": 1200, "score": 4.5, "opened": "1975-07-12"},
                },
                {
                    "geometry": {"type": "Point", "coordinates": (106.8456, -6.2088)},
                    "properties": {"name": "Pasar Rumput 市場", "riders": None, "score": 3.25, "opened": None},
                },
                {
                    "geometry": None,
                    "properties": {"name": "Unplaced", "riders": 0, "score": None, "opened": None},
                },
            ]
        )
    routes = {"geometry": "3D LineString", "properties": {"code": "str"}}
    with fiona.open(path, "w", driver="GPKG", layer="routes", schema=routes, crs=CRS.from_epsg(32748)) as f:
        f.write(
            {
                "geometry": {
                    "type": "LineString",
                    "coordinates": [(701000.0, 9317000.0, 12.5), (702500.0, 9318250.0, 30.0)],
                },
                "properties": {"code": "1A"},
            }
        )
    zones = {"geometry": "Unknown", "properties": {"zone": "str"}}
    with fiona.open(path, "w", driver="GPKG", layer="zones", schema=zones, crs=CRS.from_epsg(3857)) as f:
        f.writerecords(
            [
                {
                    "geometry": {
                        "type": "Polygon",
                        "coordinates": [
                            [(0, 0), (100, 0), (100, 100), (0, 100), (0, 0)],
                            [(10, 10), (10, 20), (20, 20), (20, 10), (10, 10)],
                        ],
                    },
                    "properties": {"zone": "core"},
                },
                {
                    "geometry": {
                        "type": "MultiPolygon",
                        "coordinates": [
                            [[(200, 0), (300, 0), (300, 50), (200, 0)]],
                            [[(400, 0), (500, 0), (500, 50), (400, 0)]],
                        ],
                    },
                    "properties": {"zone": "edge"},
                },
            ]
        )
    notes = {"geometry": None, "properties": {"note": "str"}}
    with fiona.open(path, "w", driver="GPKG", layer="notes", schema=notes) as f:
        f.write({"geometry": None, "properties": {"note": "no shapes here"}})


def gdal_kml():
    """Points, lines and polygons as GDAL's KML driver writes them: its
    attributes as SchemaData, a hole in a polygon."""
    path = fresh(os.path.join(KML, "gdal.kml"))
    schema = {"geometry": "Unknown", "properties": {"name": "str", "lanes": "int"}}
    with fiona.open(path, "w", driver="KML", layer="roads", schema=schema, crs=CRS.from_epsg(4326)) as f:
        f.writerecords(
            [
                {
                    "geometry": {"type": "Point", "coordinates": (106.8, -6.2)},
                    "properties": {"name": "Gate", "lanes": None},
                },
                {
                    "geometry": {"type": "LineString", "coordinates": [(106.8, -6.2), (106.9, -6.25)]},
                    "properties": {"name": "Sudirman", "lanes": 6},
                },
                {
                    "geometry": {
                        "type": "Polygon",
                        "coordinates": [
                            [(106.0, -6.0), (107.0, -6.0), (107.0, -7.0), (106.0, -6.0)],
                            [(106.5, -6.3), (106.6, -6.3), (106.6, -6.4), (106.5, -6.3)],
                        ],
                    },
                    "properties": {"name": "Area", "lanes": 0},
                },
            ]
        )


EARTH = """<?xml version="1.0" encoding="UTF-8"?>
<kml xmlns="http://www.opengis.net/kml/2.2" xmlns:gx="http://www.google.com/kml/ext/2.2" xmlns:kml="http://www.opengis.net/kml/2.2" xmlns:atom="http://www.w3.org/2005/Atom">
<Document>
	<name>Trip.kml</name>
	<Style id="s_ylw-pushpin">
		<IconStyle><scale>1.1</scale><Icon><href>http://maps.google.com/mapfiles/kml/pushpin/ylw-pushpin.png</href></Icon></IconStyle>
	</Style>
	<Folder>
		<name>Day one</name>
		<open>1</open>
		<Placemark>
			<name>Summit</name>
			<description><![CDATA[<b>Gede</b> &amp; Pangrango]]></description>
			<LookAt><longitude>106.98</longitude><latitude>-6.78</latitude><altitude>0</altitude></LookAt>
			<styleUrl>#s_ylw-pushpin</styleUrl>
			<ExtendedData>
				<Data name="height"><value>2958</value></Data>
				<Data name="note"><displayName>Note</displayName><value></value></Data>
			</ExtendedData>
			<Point>
				<gx:drawOrder>1</gx:drawOrder>
				<coordinates>106.9832,-6.7818,2958 </coordinates>
			</Point>
		</Placemark>
		<Placemark>
			<name>Trail</name>
			<LineString>
				<tessellate>1</tessellate>
				<coordinates>
					106.95,-6.75,1400 106.97,-6.77,2100
					106.9832,-6.7818,2958
				</coordinates>
			</LineString>
		</Placemark>
		<Folder>
			<name>Camps</name>
			<Placemark>
				<name>Camp and path</name>
				<ExtendedData><Data name="height"><value>2400</value></Data></ExtendedData>
				<MultiGeometry>
					<Point><coordinates>106.97,-6.77</coordinates></Point>
					<LineString><coordinates>106.97,-6.77 106.98,-6.78</coordinates></LineString>
				</MultiGeometry>
			</Placemark>
			<Placemark>
				<name>Fields</name>
				<MultiGeometry>
					<Polygon><outerBoundaryIs><LinearRing><coordinates>0,0 1,0 1,1 0,0</coordinates></LinearRing></outerBoundaryIs></Polygon>
					<Polygon><outerBoundaryIs><LinearRing><coordinates>2,0 3,0 3,1</coordinates></LinearRing></outerBoundaryIs></Polygon>
				</MultiGeometry>
			</Placemark>
		</Folder>
		<Placemark>
			<name>Recorded walk</name>
			<gx:Track><when>2024-05-01T06:00:00Z</when><gx:coord>106.95 -6.75 1400</gx:coord></gx:Track>
		</Placemark>
	</Folder>
</Document>
</kml>
"""


def earth_kml():
    """A trip as Google Earth saves one: namespaces, styles, folders in
    folders, Data with an empty value, heights, a mixed MultiGeometry, a
    ring left open and a track (which has no shape here); and the same
    zipped as KMZ, as doc.kml beside an image."""
    with open(fresh(os.path.join(KML, "earth.kml")), "w", encoding="utf-8") as f:
        f.write(EARTH)
    with zipfile.ZipFile(fresh(os.path.join(KML, "earth.kmz")), "w", zipfile.ZIP_DEFLATED) as z:
        z.writestr("files/pin.png", b"\x89PNG\r\n\x1a\n")
        z.writestr("doc.kml", EARTH)


if __name__ == "__main__":
    os.makedirs(GPKG, exist_ok=True)
    os.makedirs(KML, exist_ok=True)
    geopackage()
    gdal_kml()
    earth_kml()
