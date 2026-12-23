//! A GeoPackage shape, `GeoPackageBinary`: a header before the shape as plain or ISO WKB.

use crate::geo::geometry::{Dims, ewkt_keeping};

const EXTENDED: u8 = 0b10_0000;

/**
 * The shape in `blob` as EWKT (no SRID: the layer gives it), keeping only `keep`'s dimensions.
 *
 * # Errors
 * Not a `GeoPackageBinary`, an extension's type, or WKB it can't read.
 */
pub(super) fn ewkt(blob: &[u8], keep: Dims) -> Result<String, String> {
    let [b'G', b'P', _version, flags, ..] = blob else {
        return Err("its shape isn't a GeoPackage shape.".into());
    };
    if flags & EXTENDED != 0 {
        return Err("its shape is of a type an extension defines, which Kagi doesn't read.".into());
    }
    let envelope = match (flags >> 1) & 0b111 {
        0 => 0,
        1 => 32,
        2 | 3 => 48,
        4 => 64,
        _ => return Err("its shape's header is damaged.".into()),
    };
    let wkb = blob.get(8 + envelope..).ok_or("its shape is cut short.")?;
    ewkt_keeping(wkb, keep)
        .ok_or_else(|| "its shape isn't one Kagi reads (a curve or a surface?).".into())
}
