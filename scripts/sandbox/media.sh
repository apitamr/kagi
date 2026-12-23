#!/bin/sh
# Writes the sandbox bucket's media/ samples into seed/minio/media: a file
# of each kind the value panel draws (SVG, BMP, TIFF, ICO) or hands to
# Quick Look or its app (a PDF, a Word document, a spreadsheet, a video,
# sounds, an archive). Small, made here, so they open for real. Needs
# python3, ffmpeg and (for the Word document) macOS's textutil.
set -e
cd "$(dirname "$0")/seed/minio"
rm -rf media
mkdir media
cd media

python3 -I - <<'EOF'
import struct, zipfile, zlib

# A two-page PDF, its offsets counted so viewers need no repair.
pages = ["Kagi sandbox report", "Page two: the numbers"]
objects = ["<< /Type /Catalog /Pages 2 0 R >>",
           "<< /Type /Pages /Kids [%s] /Count %d >>" % (
               " ".join("%d 0 R" % (4 + 2 * i) for i in range(len(pages))), len(pages)),
           "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>"]
for i, text in enumerate(pages):
    stream = "BT /F1 28 Tf 72 700 Td (%s) Tj ET" % text
    objects.append("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] "
                   "/Resources << /Font << /F1 3 0 R >> >> /Contents %d 0 R >>" % (5 + 2 * i))
    objects.append("<< /Length %d >>\nstream\n%s\nendstream" % (len(stream), stream))
out = b"%PDF-1.4\n"
offsets = []
for n, body in enumerate(objects, 1):
    offsets.append(len(out))
    out += b"%d 0 obj\n%s\nendobj\n" % (n, body.encode())
xref = len(out)
out += b"xref\n0 %d\n0000000000 65535 f \n" % (len(objects) + 1)
out += b"".join(b"%010d 00000 n \n" % o for o in offsets)
out += b"trailer\n<< /Size %d /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF\n" % (len(objects) + 1, xref)
open("report.pdf", "wb").write(out)

# A spreadsheet: the least a workbook needs.
rows = [("item", "price"), ("corgi plush", 12.5), ("key ring", 4), ("mug", 9.75)]
def cell(ref, value):
    if isinstance(value, str):
        return '<c r="%s" t="inlineStr"><is><t>%s</t></is></c>' % (ref, value)
    return '<c r="%s"><v>%s</v></c>' % (ref, value)
sheet = "".join('<row r="%d">%s</row>' % (r + 1, "".join(cell("%s%d" % ("AB"[c], r + 1), v)
                for c, v in enumerate(row))) for r, row in enumerate(rows))
main = "http://schemas.openxmlformats.org/spreadsheetml/2006/main"
rel = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
with zipfile.ZipFile("prices.xlsx", "w", zipfile.ZIP_DEFLATED) as z:
    z.writestr("[Content_Types].xml",
        '<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">'
        '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>'
        '<Default Extension="xml" ContentType="application/xml"/>'
        '<Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>'
        '<Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>')
    z.writestr("_rels/.rels",
        '<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">'
        '<Relationship Id="r1" Type="%s/officeDocument" Target="xl/workbook.xml"/></Relationships>' % rel)
    z.writestr("xl/workbook.xml",
        '<?xml version="1.0" encoding="UTF-8"?><workbook xmlns="%s" xmlns:r="%s">'
        '<sheets><sheet name="Prices" sheetId="1" r:id="r1"/></sheets></workbook>' % (main, rel))
    z.writestr("xl/_rels/workbook.xml.rels",
        '<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">'
        '<Relationship Id="r1" Type="%s/worksheet" Target="worksheets/sheet1.xml"/></Relationships>' % rel)
    z.writestr("xl/worksheets/sheet1.xml",
        '<?xml version="1.0" encoding="UTF-8"?><worksheet xmlns="%s"><sheetData>%s</sheetData></worksheet>' % (main, sheet))

# An SVG, drawn by the panel though it reads as text.
open("logo.svg", "w").write(
    '<?xml version="1.0" encoding="UTF-8"?>\n'
    '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 120 120" width="240" height="240">\n'
    '  <rect width="120" height="120" rx="24" fill="#f4a340"/>\n'
    '  <circle cx="60" cy="56" r="30" fill="#fff4e0"/>\n'
    '  <circle cx="50" cy="50" r="4" fill="#3a2a1a"/><circle cx="70" cy="50" r="4" fill="#3a2a1a"/>\n'
    '</svg>\n')

# A PNG for the ICO to wrap: a 32×32 orange square.
def png(size, rgb):
    raw = b"".join(b"\0" + bytes(rgb) * size for _ in range(size))
    chunk = lambda kind, data: (struct.pack(">I", len(data)) + kind + data
                                + struct.pack(">I", zlib.crc32(kind + data)))
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", size, size, 8, 2, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(raw)) + chunk(b"IEND", b""))
image = png(32, (0xf4, 0xa3, 0x40))
open("favicon.ico", "wb").write(struct.pack("<HHH", 0, 1, 1)
    + struct.pack("<BBBBHHII", 32, 32, 0, 0, 1, 32, len(image), 22) + image)

# An archive of two of them.
with zipfile.ZipFile("logos.zip", "w", zipfile.ZIP_DEFLATED) as z:
    z.write("logo.svg")
    z.write("favicon.ico")
EOF

# A Word document, from HTML.
printf '<h1>Kagi sandbox plan</h1><p>A Word document for Quick Look: <b>bold</b>, <i>italic</i>, a list:</p><ul><li>browse</li><li>preview</li><li>download</li></ul>' > plan.html
textutil -convert docx -output plan.docx plan.html
rm plan.html

# Pictures, a video and sounds.
q="-hide_banner -loglevel error -y"
ffmpeg $q -f lavfi -i "testsrc=size=160x120:rate=1" -frames:v 1 tile.bmp
ffmpeg $q -f lavfi -i "smptebars=size=160x120:rate=1" -frames:v 1 bars.tiff
ffmpeg $q -f lavfi -i "testsrc=size=320x240:rate=24" -f lavfi -i "sine=frequency=440:sample_rate=44100" \
    -t 3 -c:v libx264 -pix_fmt yuv420p -preset veryfast -crf 32 -c:a aac -b:a 64k -shortest clip.mp4
ffmpeg $q -f lavfi -i "sine=frequency=660:sample_rate=44100" -t 2 -c:a libmp3lame -b:a 64k tone.mp3
ffmpeg $q -f lavfi -i "sine=frequency=880:sample_rate=22050" -t 1 chime.wav
ls -l
