# Run from the repo root: python3 scripts/engine_tiles.py
"""Generates brand/engines/<engine>.svg and <engine>-dark.svg: the engine's
logo in its brand color, no tile, for light and for dark backgrounds. A brand
color too faint on one of them (a yellow on white, a navy on dark) is
deepened or lightened there until it shows; the others are kept as they are.

Logos and colors come from Simple Icons (https://simpleicons.org, CC0),
pinned to one version so the tiles are reproducible, except where the
engine's own full-color logo is kept in scripts/logos (OFFICIAL): that one is
used as it is on both backgrounds, its colors its own. Engines Simple
Icons doesn't have (Microsoft had its logos taken out) keep their
one-color logo in scripts/logos too (KEPT), drawn like Simple Icons'. The logos
remain trademarks of their owners; they are used only to identify each
engine."""

import json
import re
import urllib.request

SIMPLE_ICONS = "https://cdn.jsdelivr.net/npm/simple-icons@16.34.0"
# Asset name -> Simple Icons slug.
ENGINES = {
    "postgres": "postgresql",
    "sqlite": "sqlite",
    "redis": "redis",
    "mongo": "mongodb",
    "mysql": "mysql",
    "mariadb": "mariadb",
    "cockroachdb": "cockroachlabs",
    "tidb": "tidb",
    "singlestore": "singlestore",
    "supabase": "supabase",
    "neon": "neon",
    "clickhouse": "clickhouse",
    "duckdb": "duckdb",
    "trino": "trino",
    "presto": "presto",
    "doris": "apachedoris",
    "turso": "turso",
    "elasticsearch": "elasticsearch",
    "opensearch": "opensearch",
    "timescale": "timescale",
    "cratedb": "cratedb",
    "minio": "minio",
    "r2": "cloudflare",
    "mqtt": "mqtt",
    "nats": "natsdotio",
    "rabbitmq": "rabbitmq",
    "kafka": "apachekafka",
}
# Engines drawn with their own full-color logo instead: asset name -> the
# file in scripts/logos and where it comes from.
OFFICIAL = {
    "postgres": ("postgresql.svg", "the PostgreSQL logo (PostgreSQL Licence)"),
}
# Engines Simple Icons lacks, their one-color logo kept in scripts/logos:
# asset name -> the file, its brand color and where it comes from.
KEPT = {
    "sqlserver": ("sqlserver.svg", "EE352C", "Devicon's microsoftsqlserver-plain (MIT)"),
    "valkey": ("valkey.svg", "123678", "the Valkey project's logo (valkey.io)"),
    "redpanda": ("redpanda.svg", "E2401B", "Redpanda's mark, from its own repository (redpanda-data/redpanda)"),
    "confluent": ("confluent.svg", "173361", "Confluent's mark, from its logo on Wikimedia Commons (public domain as a text logo)"),
    "aiven": ("aiven.svg", "FF3554", "Aiven's Crabby mark, from its own docs repository (aiven/aiven-docs)"),
}
# Types drawn as what they hold, in their brand's color, where the brand's
# own icon isn't free to use (AWS's are for architecture diagrams): asset
# name -> color, source and the glyph in a 24-unit box.
DRAWN = {
    # Amazon MSK: streams of messages, in AWS's analytics purple.
    "msk": (
        "8C4FFF",
        "drawn for Kagi (streams of messages) in AWS's analytics purple",
        '<g fill="none" stroke="{color}" stroke-width="2" stroke-linecap="round" '
        'stroke-linejoin="round"><path d="M3 6h13M13 3l3 3l-3 3"/>'
        '<path d="M3 12h18M18 9l3 3l-3 3"/><path d="M3 18h9M9 15l3 3l-3 3"/></g>',
    ),
    "s3": (
        "569A31",
        "Tabler's bucket icon (MIT) in S3's green",
        '<g fill="none" stroke="{color}" stroke-width="2" stroke-linecap="round" '
        'stroke-linejoin="round"><path d="M12 7m-8 0a8 4 0 1 0 16 0a8 4 0 1 0 -16 0"/>'
        '<path d="M4 7c0 .664 .088 1.324 .263 1.965l2.737 10.035c.5 1.5 2.239 2 5 2s4.5 -.5 '
        '5 -2c.333 -1 1.246 -4.345 2.737 -10.035a7.45 7.45 0 0 0 .263 -1.965"/></g>',
    ),
}
# Database types without a logo of their own: a database (Lucide's, ISC).
GENERIC_COLOR = "6B7280"
GENERIC_GLYPH = (
    '<g fill="none" stroke="{color}" stroke-width="2" stroke-linecap="round" '
    'stroke-linejoin="round"><ellipse cx="12" cy="5" rx="9" ry="3"/>'
    '<path d="M3 5V19A9 3 0 0 0 21 19V5"/><path d="M3 12A9 3 0 0 0 21 12"/></g>'
)
# The backgrounds a logo must show on, and how much it must stand out
# (WCAG's 3:1 for graphics): white, and the darkest dark surface in use.
LIGHT_BACKGROUND, DARK_BACKGROUND = "FFFFFF", "262626"
MIN_CONTRAST = 3.0


def fetch(path):
    with urllib.request.urlopen(f"{SIMPLE_ICONS}/{path}") as response:
        return response.read().decode()


def channels(hex_color):
    return [int(hex_color[i : i + 2], 16) for i in (0, 2, 4)]


def luminance(hex_color):
    def linear(c):
        c /= 255
        return c / 12.92 if c <= 0.03928 else ((c + 0.055) / 1.055) ** 2.4

    r, g, b = (linear(c) for c in channels(hex_color))
    return 0.2126 * r + 0.7152 * g + 0.0722 * b


def contrast(a, b):
    la, lb = sorted((luminance(a), luminance(b)), reverse=True)
    return (la + 0.05) / (lb + 0.05)


def mix(hex_color, toward, amount):
    mixed = [round(c + (t - c) * amount) for c, t in zip(channels(hex_color), channels(toward))]
    return "".join(f"{c:02X}" for c in mixed)


def showing_on(hex_color, background):
    """`hex_color`, moved toward black (on light) or white (on dark) in small
    steps until it stands out on `background`."""
    toward = "000000" if luminance(background) > 0.5 else "FFFFFF"
    for step in range(21):
        color = mix(hex_color, toward, step / 20)
        if contrast(color, background) >= MIN_CONTRAST:
            return color
    return toward


def write(name, source, glyph):
    """Writes the light and dark logos of `name`; `glyph(color)` draws it in
    a 24-unit box."""
    for suffix, background in (("", LIGHT_BACKGROUND), ("-dark", DARK_BACKGROUND)):
        color = showing_on(BRAND[name], background)
        svg = f"""<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="24" height="24">
  <!-- Generated by scripts/engine_tiles.py from {source}. -->
  {glyph("#" + color)}
</svg>
"""
        with open(f"brand/engines/{name}{suffix}.svg", "w") as out:
            out.write(svg)
        print("wrote", f"{name}{suffix}", color, "from", source)


colors = {icon["slug"]: icon["hex"] for icon in json.loads(fetch("data/simple-icons.json"))}
BRAND = {name: colors[slug] for name, slug in ENGINES.items()}
BRAND["generic"] = GENERIC_COLOR
BRAND.update({name: color for name, (_, color, _) in KEPT.items()})
BRAND.update({name: color for name, (color, _, _) in DRAWN.items()})

for name, (file, source) in OFFICIAL.items():
    logo = open(f"scripts/logos/{file}").read()
    for suffix in ("", "-dark"):
        with open(f"brand/engines/{name}{suffix}.svg", "w") as out:
            out.write(logo)
        print("wrote", f"{name}{suffix}", "from", source)

for name, slug in ENGINES.items():
    if name in OFFICIAL:
        continue
    logo = fetch(f"icons/{slug}.svg")
    path = re.search(r'<path d="([^"]+)"', logo).group(1)
    write(name, f"Simple Icons ({slug}, CC0)", lambda color, path=path: f'<path fill="{color}" d="{path}"/>')

def kept_glyph(logo):
    """`logo`'s one path, its view box scaled to fit the 24-unit box and
    centred (a logo needn't be square, nor start at 0 0), its fill rule kept
    (holes cut by `evenodd`)."""
    box = re.search(r'viewBox="([-\d.]+) ([-\d.]+) ([\d.]+) ([\d.]+)"', logo).groups()
    left, top, width, height = (float(n) for n in box)
    path = re.search(r'<path[^>]* d="([^"]+)"', logo).group(1)
    rule = re.search(r'<path[^>]* fill-rule="([^"]+)"', logo)
    rule = f' fill-rule="{rule.group(1)}"' if rule else ""
    scale = 24 / max(width, height)
    dx = (24 - width * scale) / 2 - left * scale
    dy = (24 - height * scale) / 2 - top * scale
    place = f"translate({dx:g} {dy:g}) scale({scale:g})" if dx or dy else f"scale({scale:g})"
    return lambda color: f'<path fill="{color}"{rule} transform="{place}" d="{path}"/>'


for name, (file, _, source) in KEPT.items():
    write(name, source, kept_glyph(open(f"scripts/logos/{file}").read()))

for name, (_, source, glyph) in DRAWN.items():
    write(name, source, lambda color, glyph=glyph: glyph.format(color=color))

write("generic", "Lucide's database icon (ISC)", lambda color: GENERIC_GLYPH.format(color=color))
