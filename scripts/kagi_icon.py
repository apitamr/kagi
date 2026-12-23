# Run from the repo root: python3 scripts/kagi_icon.py, then make icon
"""Writes brand/icon/, the app icon: Kagi, a curious corgi whose white marking
is a keyhole (kagi is Japanese for key). Its outlines are circles joined by
larger arcs that touch them, each circle √2 times the one before (A4's ratio);
the fur's lightness is worked out from the tile's. Four SVGs: light and dark,
each with a simpler `-small` one for 32px and under. `make icon` renders them;
edit this script, not the SVGs."""
import math
from pathlib import Path

ROOT2 = math.sqrt(2)
R = [17 * ROOT2 ** i for i in range(8)]  # 17 24 34 48 68 96 136 192
JOIN = R[7] * 2                          # the arcs between the circles

EAR_LEAN = math.radians(22.5)
HEAD_TILT = 11.25
SCALE = 1.17
# Halfway between the middle of the head's box and its centre of weight, once tilted.
AT = (511.8, 521.8)

# Circles as (x, y, radius), clockwise, round the middle of the crown.
CHIN = R[7] + R[5] + R[1]
CHEEK = (R[6] + R[1], R[6] - R[1], R[5] + R[1])
HEAD = [(0, 0, R[7]), CHEEK, (0, CHIN - R[7], R[7]), (-CHEEK[0], *CHEEK[1:])]


def up_ear(length):
    x, y = R[6] - R[0], -R[3]
    return x + length * math.sin(EAR_LEAN), y - length * math.cos(EAR_LEAN)


EAR = [(*up_ear(0), R[5]), (*up_ear(R[7] + R[4]), R[2])]
INNER_EAR = [(*up_ear(R[1]), R[4]), (*up_ear(R[7] + R[2] + R[0]), R[0])]
KEYHOLE_Y = -R[4] - R[2]
EYE = (R[6] + R[0], R[3])


def mirror(circles):
    return [(-x, y, r) for x, y, r in reversed(circles)]


def outline(circles, join):
    """The path round `circles`, joined by arcs of radius `join` that touch both."""
    n, arcs = len(circles), []
    for i in range(n):
        (x, y, a), (x2, y2, b) = circles[i], circles[(i + 1) % n]
        p, q, d = join - a, join - b, math.hypot(x2 - x, y2 - y)
        along = (p * p - q * q + d * d) / (2 * d)
        aside = math.sqrt(p * p - along * along)
        ux, uy = (x2 - x) / d, (y2 - y) / d
        cx, cy = x + ux * along - uy * aside, y + uy * along + ux * aside
        arcs.append(((cx + (x - cx) * join / p, cy + (y - cy) * join / p),
                     (cx + (x2 - cx) * join / q, cy + (y2 - cy) * join / q)))
    path = "M%.2f,%.2f" % arcs[0][0]
    for i in range(n):
        x, y, r = circles[(i + 1) % n]
        end, start = arcs[i][1], arcs[(i + 1) % n][0]
        turn = math.atan2(start[1] - y, start[0] - x) - math.atan2(end[1] - y, end[0] - x)
        path += "A%.2f,%.2f 0 0 1 %.2f,%.2f" % (join, join, *end)
        path += "A%.2f,%.2f 0 %d 1 %.2f,%.2f" % (r, r, turn % math.tau > math.pi, *start)
    return path + "Z"


def flare(top, top_r, bottom, bottom_r):
    """The keyhole's stem: two circles one over the other, joined by straight sides."""
    lift = (bottom_r - top_r) / (bottom - top)
    out = math.sqrt(1 - lift * lift)
    x, y, x2, y2 = out * top_r, top - lift * top_r, out * bottom_r, bottom - lift * bottom_r
    return (f"M{-x:.2f},{y:.2f}A{top_r:.2f},{top_r:.2f} 0 0 1 {x:.2f},{y:.2f}L{x2:.2f},{y2:.2f}"
            f"A{bottom_r:.2f},{bottom_r:.2f} 0 1 1 {-x2:.2f},{y2:.2f}Z")


def oklch(lightness, chroma, hue):
    a, b = chroma * math.cos(math.radians(hue)), chroma * math.sin(math.radians(hue))
    l = (lightness + .3963377774 * a + .2158037573 * b) ** 3
    m = (lightness - .1055613458 * a - .0638541728 * b) ** 3
    s = (lightness - .0894841775 * a - 1.291485548 * b) ** 3
    rgb = (4.0767416621 * l - 3.3077115913 * m + .2309699292 * s,
           -1.2684380046 * l + 2.6097574011 * m - .3413193965 * s,
           -.0041960863 * l - .7034186147 * m + 1.7076147010 * s)
    return "#%02X%02X%02X" % tuple(
        round(255 * min(1, max(0, 12.92 * v if v <= .0031308 else 1.055 * v ** (1 / 2.4) - .055)))
        for v in rgb)


def luminance(color):
    v = [int(color[i:i + 2], 16) / 255 for i in (1, 3, 5)]
    r, g, b = (x / 12.92 if x <= .04045 else ((x + .055) / 1.055) ** 2.4 for x in v)
    return .2126 * r + .7152 * g + .0722 * b


def halfway(tile, chroma, hue, shade=1.0):
    """The fur as far from `tile` in contrast as white is from it, times `shade`."""
    want = (math.sqrt(1.05 * (luminance(tile) + .05)) - .05) * shade
    low, high = .3, 1.
    for _ in range(40):
        middle = (low + high) / 2
        if luminance(oklch(middle, chroma, hue)) < want:
            low = middle
        else:
            high = middle
    return oklch(low, chroma, hue)


# The tiles; AppIcon.icon.json draws the same colors, as sRGB fractions.
TILES = {
    "": (oklch(.715, .185, 55), oklch(.565, .225, 8)),
    "-dark": (oklch(.36, .08, 50), oklch(.21, .045, 350)),
}
TOP, MIDDLE = TILES[""][0], oklch(.645, .215, 33)
FUR = (halfway(TOP, .125, 68), halfway(MIDDLE, .135, 56))
EAR_FUR = (halfway(TOP, .125, 68, 1.06), halfway(MIDDLE, .15, 53, .86))
INNER = ("#FFF4E6", oklch(.90, .06, 65))
CREAM = oklch(.945, .025, 60)
DARK = oklch(.25, .06, 10)
SHADOW = oklch(.32, .13, 15)


def gradient(name, stops, box, extra=""):
    x1, y1, x2, y2 = box
    lines = "".join(f'<stop offset="{at}" stop-color="{color}"' +
                    (f' stop-opacity="{alpha}"' if alpha < 1 else "") + "/>" for at, color, alpha in stops)
    return (f'    <linearGradient id="{name}" x1="{x1}" y1="{y1}" x2="{x2}" y2="{y2}"{extra}>'
            f"{lines}</linearGradient>")


def two(colors):
    return [(0, colors[0], 1), (1, colors[1], 1)]


def drawing(tile, small):
    """The icon on `tile`; `small` drops the fine parts and enlarges the eyes, nose and keyhole."""
    eye = R[2] * (1.35 if small else 1.06)
    nose_y, nose_r = R[5], R[2] * (1.2 if small else 1)
    keyhole_r = R[4] * (1.12 if small else 1)
    nose = [(-nose_r, nose_y, nose_r), (nose_r, nose_y, nose_r),
            (0, nose_y + nose_r / ROOT2, nose_r)]
    out = [
        '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024" width="1024" height="1024">',
        "  <defs>",
        gradient("tile", two(tile), (.15, 0, .85, 1)),
        gradient("fur", two(FUR), (.2, 0, .8, 1)),
        gradient("ear", two(EAR_FUR), (0, 0, 0, 1)),
        gradient("inner", two(INNER), (0, 0, 0, 1)),
        gradient("white", [(0, "#FFFFFF", 1), (.5, "#FFFFFF", 1), (1, CREAM, 1)],
                 (-60, -160, 60, round(CHIN)), ' gradientUnits="userSpaceOnUse"'),
        gradient("rim", [(0, "#FFFFFF", .75), (.5, "#FFFFFF", .12), (1, "#FFFFFF", 0)], (.2, 0, .7, 1)),
        f'    <radialGradient id="shadow"><stop offset="0" stop-color="{SHADOW}" stop-opacity="0.55"/>'
        f'<stop offset="0.55" stop-color="{SHADOW}" stop-opacity="0.28"/>'
        f'<stop offset="1" stop-color="{SHADOW}" stop-opacity="0"/></radialGradient>',
        '    <clipPath id="edge"><rect x="64" y="64" width="896" height="896" rx="200"/></clipPath>',
        "  </defs>",
        '  <rect x="64" y="64" width="896" height="896" rx="200" fill="url(#tile)"/>',
        '  <g clip-path="url(#edge)">',
        f'  <g transform="translate({AT[0]} {AT[1]}) scale({SCALE}) rotate({HEAD_TILT})">',
    ]
    if not small:
        out.append(f'    <ellipse cy="{R[6] + R[3]:.0f}" rx="345" ry="300" fill="url(#shadow)"/>')
    for shape, fill in ((EAR, "ear"), (INNER_EAR, "inner")):
        for side in (shape, mirror(shape)):
            out.append(f'    <path d="{outline(side, JOIN)}" fill="url(#{fill})"/>')
    rim = "" if small else ' stroke="url(#rim)" stroke-width="7"'
    out.append(f'    <path d="{outline(HEAD, JOIN)}" fill="url(#fur)"{rim}/>')
    out.append(f'    <path d="{flare(KEYHOLE_Y + R[1], R[2], CHIN - R[6], R[6])}" fill="url(#white)"/>')
    out.append(f'    <circle cy="{KEYHOLE_Y:.2f}" r="{keyhole_r:.2f}" fill="url(#white)"/>')
    for x in (-EYE[0], EYE[0]):
        out.append(f'    <ellipse cx="{x:.2f}" cy="{EYE[1]:.2f}" rx="{eye:.2f}" ry="{eye * 2 ** .25:.2f}" fill="{DARK}"/>')
        if not small:
            out.append(f'    <circle cx="{x - eye * .3:.2f}" cy="{EYE[1] - eye * .42:.2f}" r="{eye / 3:.2f}" fill="#FFFFFF"/>')
    out.append(f'    <path d="{outline(nose, R[6])}" fill="{DARK}"/>')
    if not small:
        lip, smile = nose_y + R[1] + R[2], R[3]
        end = smile * math.cos(math.pi / 4)
        out.append(f'    <path d="M0,{lip - 8:.2f}V{lip:.2f}A{smile:.2f},{smile:.2f} 0 0 0 {smile + end:.2f},{lip + end:.2f}"'
                   f' fill="none" stroke="{DARK}" stroke-width="{R[0]}" stroke-linecap="round"/>')
    return "\n".join([*out, "  </g>", "  </g>", "</svg>", ""])


if __name__ == "__main__":
    folder = Path(__file__).resolve().parent.parent / "brand/icon"
    for name, tile in TILES.items():
        for small in (False, True):
            (folder / f"kagi{name}{'-small' if small else ''}.svg").write_text(drawing(tile, small))
        print(f"tile{name}:", *(",".join(f"{int(c[i:i + 2], 16) / 255:.5f}" for i in (1, 3, 5)) for c in tile))
