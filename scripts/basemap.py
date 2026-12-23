# Run from the repo root: python3 scripts/basemap.py
"""Generates crates/kagi/assets/basemap/world.wkt: the land and the borders between
countries the map draws under a result's shapes when it is offline, one WKT
shape a line (POLYGON for land, LINESTRING for a border), longitude and
latitude rounded to a thousandth of a degree (about 100 m), finer than the
1:50m scale's own detail.

From Natural Earth (https://www.naturalearthdata.com, public domain),
pinned to one release so the file is reproducible."""

import json
import urllib.request

NATURAL_EARTH = (
    "https://raw.githubusercontent.com/nvkelso/natural-earth-vector/v5.1.2/geojson"
)
LAND = "ne_50m_land"
BORDERS = "ne_50m_admin_0_boundary_lines_land"
OUT = "crates/kagi/assets/basemap/world.wkt"


def read(name):
    with urllib.request.urlopen(f"{NATURAL_EARTH}/{name}.geojson") as response:
        return json.load(response)


def coords(ring):
    """A ring or path's WKT positions, repeats left out once rounded."""
    out = []
    for lon, lat, *_ in ring:
        pair = f"{round(lon, 3):g} {round(lat, 3):g}"
        if not out or out[-1] != pair:
            out.append(pair)
    return out


def parts(collection):
    """Each feature's polygons or lines, a multi-shape's one by one."""
    for feature in collection["features"]:
        geometry = feature["geometry"]
        if geometry is None:
            continue
        if geometry["type"] in ("Polygon", "LineString"):
            yield geometry["coordinates"]
        else:
            yield from geometry["coordinates"]


def polygons(collection):
    for polygon in parts(collection):
        rings = [ring for ring in map(coords, polygon) if len(ring) >= 4]
        if rings:
            yield "POLYGON(" + ",".join(f"({','.join(r)})" for r in rings) + ")"


def lines(collection):
    for line in map(coords, parts(collection)):
        if len(line) >= 2:
            yield f"LINESTRING({','.join(line)})"


def main():
    lines_out = list(polygons(read(LAND))) + list(lines(read(BORDERS)))
    with open(OUT, "w") as out:
        out.write("\n".join(lines_out) + "\n")
    print(f"{OUT}: {len(lines_out)} shapes")


if __name__ == "__main__":
    main()
