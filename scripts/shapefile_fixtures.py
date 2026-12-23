"""Writes the Shapefiles kagi_core's reader is tested on, with pyshp (the
reference Python writer, `pip install pyshp==2.3.1`), so the tests read
files a real tool made, not ones shaped to the reader.

    python3 scripts/shapefile_fixtures.py

Writes crates/kagi-core/src/geo/shapefile/fixtures/.
"""

import os
import zipfile

import shapefile

OUT = os.path.join(
    os.path.dirname(__file__), "..", "crates", "kagi-core", "src", "geo", "shapefile", "fixtures"
)

WGS84 = (
    'GEOGCS["GCS_WGS_1984",DATUM["D_WGS_1984",SPHEROID["WGS_1984",6378137.0,'
    '298.257223563]],PRIMEM["Greenwich",0.0],UNIT["Degree",0.0174532925199433]]'
)
UTM_48N = (
    'PROJCS["WGS_1984_UTM_Zone_48N",GEOGCS["GCS_WGS_1984",DATUM["D_WGS_1984",'
    'SPHEROID["WGS_1984",6378137.0,298.257223563]],PRIMEM["Greenwich",0.0],'
    'UNIT["Degree",0.0174532925199433]],PROJECTION["Transverse_Mercator"],'
    'PARAMETER["False_Easting",500000.0],PARAMETER["False_Northing",0.0],'
    'PARAMETER["Central_Meridian",105.0],PARAMETER["Scale_Factor",0.9996],'
    'PARAMETER["Latitude_Of_Origin",0.0],UNIT["Meter",1.0]]'
)


def path(name):
    return os.path.join(OUT, name)


def places():
    """Points with each kind of field, a NULL value, text past ASCII and a
    record with no shape; UTF-8 named by a .cpg."""
    w = shapefile.Writer(path("places"), shapeType=shapefile.POINT, encoding="utf-8")
    w.field("name", "C", size=40)
    w.field("pop", "N", size=10, decimal=0)
    w.field("area", "F", size=12, decimal=3)
    w.field("capital", "L")
    w.field("founded", "D")
    w.point(106.8456, -6.2088)
    w.record("Jakarta", 10562088, 661.5, True, "15270622")
    w.point(-46.6333, -23.5505)
    w.record("São Paulo | SP", None, 1521.11, False, "15540125")
    w.null()
    w.record("Nowhere", 0, None, None, None)
    w.close()
    with open(path("places.prj"), "w") as f:
        f.write(WGS84)
    with open(path("places.cpg"), "w") as f:
        f.write("UTF-8")


def roads():
    """Lines in metres, UTM zone 48N: one of one part, one of two."""
    w = shapefile.Writer(path("roads"), shapeType=shapefile.POLYLINE)
    w.field("ref", "C", size=10)
    w.line([[(700000.0, 9300000.0), (701000.0, 9301000.0)]])
    w.record("A1")
    w.line(
        [
            [(700000.0, 9300000.0), (700500.0, 9300000.0)],
            [(702000.0, 9302000.0), (702000.0, 9303000.0), (703000.0, 9303000.0)],
        ]
    )
    w.record("B2")
    w.close()
    with open(path("roads.prj"), "w") as f:
        f.write(UTM_48N)


def parks():
    """Polygons, no .prj: one with a hole (outer clockwise, hole counter-
    clockwise, as Shapefiles have them), one of two separate parts, and one
    with heights (PolygonZ is the same file type with Z after)."""
    w = shapefile.Writer(path("parks"), shapeType=shapefile.POLYGON, encoding="latin1")
    w.field("name", "C", size=20)
    w.poly(
        [
            [(0, 0), (0, 10), (10, 10), (10, 0), (0, 0)],
            [(2, 2), (4, 2), (4, 4), (2, 4), (2, 2)],
        ]
    )
    w.record("Zürich Park")
    w.poly(
        [
            [(20, 0), (20, 5), (25, 5), (25, 0), (20, 0)],
            [(30, 0), (30, 5), (35, 5), (35, 0), (30, 0)],
        ]
    )
    w.record("Twin")
    w.close()
    z = shapefile.Writer(path("hills"), shapeType=shapefile.POLYGONZ)
    z.field("name", "C", size=10)
    z.polyz([[(0, 0, 5), (0, 1, 6), (1, 1, 7), (0, 0, 5)]])
    z.record("Peak")
    z.close()


def measured():
    """Heights and measures kept: points with both, lines with measures
    only, and 3D surfaces (MultiPatch) of a triangle strip and of an outer
    ring with a hole."""
    w = shapefile.Writer(path("stations"), shapeType=shapefile.POINTZ)
    w.field("name", "C", size=10)
    w.pointz(106.8, -6.2, 12.5, 3.0)
    w.record("Gambir")
    w.close()
    w = shapefile.Writer(path("tracks"), shapeType=shapefile.POLYLINEM)
    w.field("name", "C", size=10)
    w.linem([[(0, 0, 0.0), (10, 0, 10.0), (10, 5, 15.0)]])
    w.record("Loop")
    w.close()
    w = shapefile.Writer(path("roofs"), shapeType=shapefile.MULTIPATCH)
    w.field("name", "C", size=10)
    w.multipatch(
        [[(0, 0, 3), (0, 1, 3), (1, 0, 4), (1, 1, 4)]],
        partTypes=[shapefile.TRIANGLE_STRIP],
    )
    w.record("Strip")
    w.multipatch(
        [
            [(0, 0, 1), (0, 10, 1), (10, 10, 1), (10, 0, 1), (0, 0, 1)],
            [(2, 2, 1), (4, 2, 1), (4, 4, 1), (2, 4, 1), (2, 2, 1)],
        ],
        partTypes=[shapefile.OUTER_RING, shapefile.INNER_RING],
    )
    w.record("Courtyard")
    w.close()


def zipped():
    """The places in a .zip, in a folder, as they are often shared."""
    with zipfile.ZipFile(path("places.zip"), "w", zipfile.ZIP_DEFLATED) as archive:
        for ext in ("shp", "shx", "dbf", "prj", "cpg"):
            archive.write(path(f"places.{ext}"), f"data/places.{ext}")


if __name__ == "__main__":
    os.makedirs(OUT, exist_ok=True)
    places()
    roads()
    parks()
    measured()
    zipped()
    print(sorted(os.listdir(OUT)))
