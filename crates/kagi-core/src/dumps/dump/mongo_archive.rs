/*!
 * What a `mongodump` archive holds, read from its prelude: a magic number
 * and a header document, then a document per collection naming its `db`,
 * then a terminator, before any data.
 */

use std::io::Read;

use crate::{Error, Result};

const MAGIC: u32 = 0x8199_e26d;
const TERMINATOR: i32 = -1;
/// The largest document BSON allows, so a damaged length can't ask for more.
const MAX_DOCUMENT: usize = 16 << 20;
/// So a damaged prelude can't run on.
const MAX_COLLECTIONS: usize = 100_000;

/**
 * The databases a gzipped `mongodump` archive holds collections of, in the order they first appear.
 *
 * # Errors
 * [`Error::Query`] when it isn't a gzipped MongoDB archive or its prelude is damaged.
 */
pub fn archive_databases(gzipped: impl Read) -> Result<Vec<String>> {
    prelude_databases(flate2::read::GzDecoder::new(gzipped))
}

fn prelude_databases(mut archive: impl Read) -> Result<Vec<String>> {
    let not_one = || Error::Query("This isn't a gzipped MongoDB archive (mongodump's)".into());
    let mut word = [0; 4];
    archive.read_exact(&mut word).map_err(|_| not_one())?;
    if u32::from_le_bytes(word) != MAGIC {
        return Err(not_one());
    }
    let mut databases: Vec<String> = Vec::new();
    for index in 0..=MAX_COLLECTIONS {
        archive
            .read_exact(&mut word)
            .map_err(|_| damaged("it ends before its list of collections does"))?;
        let length = i32::from_le_bytes(word);
        if length == TERMINATOR {
            return Ok(databases);
        }
        let length = usize::try_from(length)
            .ok()
            .filter(|&n| (5..=MAX_DOCUMENT).contains(&n))
            .ok_or_else(|| damaged("a document's length is wrong"))?;
        let mut document = word.to_vec();
        document.resize(length, 0);
        archive
            .read_exact(document.get_mut(4..).unwrap_or_default())
            .map_err(|_| damaged("a document is cut short"))?;
        if index == 0 {
            continue;
        }
        let db = string_field(&document, "db")
            .ok_or_else(|| damaged("a collection names no database"))?;
        if !databases.contains(&db) {
            databases.push(db);
        }
    }
    Err(damaged("it lists too many collections"))
}

fn damaged(why: &str) -> Error {
    Error::Query(format!("The MongoDB archive is damaged: {why}"))
}

/**
 * The top-level string field `name` of the BSON `document`; `None` also
 * where a value before it is of a kind not read here.
 */
fn string_field(document: &[u8], name: &str) -> Option<String> {
    let mut at = 4;
    loop {
        let kind = *document.get(at)?;
        if kind == 0 {
            return None;
        }
        let key_end = at + 1 + document.get(at + 1..)?.iter().position(|&b| b == 0)?;
        let key = document.get(at + 1..key_end)?;
        let value = key_end + 1;
        let int32 = |from: usize| -> Option<usize> {
            let bytes: [u8; 4] = document.get(from..from + 4)?.try_into().ok()?;
            usize::try_from(i32::from_le_bytes(bytes)).ok()
        };
        let size = match kind {
            // A string: its length (with its closing zero), then its bytes.
            0x02 => {
                let length = int32(value)?;
                if key == name.as_bytes() {
                    let text = document.get(value + 4..(value + 4 + length).checked_sub(1)?)?;
                    return String::from_utf8(text.to_vec()).ok();
                }
                4 + length
            }
            0x01 | 0x09 | 0x11 | 0x12 => 8,
            // A document, an array, code with its scope: their whole length.
            0x03 | 0x04 | 0x0F => int32(value)?,
            0x05 => 5 + int32(value)?,
            0x07 => 12,
            0x08 => 1,
            // Undefined, null, min and max key: nothing.
            0x06 | 0x0A | 0x7F | 0xFF => 0,
            // A regular expression: its pattern and flags, each to a zero.
            0x0B => {
                let pattern = document.get(value..)?.iter().position(|&b| b == 0)? + 1;
                let flags = document
                    .get(value + pattern..)?
                    .iter()
                    .position(|&b| b == 0)?
                    + 1;
                pattern + flags
            }
            // Code and a symbol are strings; a DB pointer a string and an id.
            0x0D | 0x0E => 4 + int32(value)?,
            0x0C => 4 + int32(value)? + 12,
            0x10 => 4,
            0x13 => 16,
            _ => return None,
        };
        at = value + size;
    }
}

#[cfg(test)]
pub(super) fn test_archive(collections: &[(&'static str, &'static str)]) -> Vec<u8> {
    use std::io::Write as _;
    let mut zipped = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    zipped.write_all(&tests::archive(collections)).unwrap();
    zipped.finish().unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn document(fields: &[(&str, Field)]) -> Vec<u8> {
        let mut body = Vec::new();
        for (key, value) in fields {
            match value {
                Field::Text(text) => {
                    body.push(0x02);
                    body.extend(key.as_bytes());
                    body.push(0);
                    body.extend(i32::try_from(text.len() + 1).unwrap().to_le_bytes());
                    body.extend(text.as_bytes());
                    body.push(0);
                }
                Field::Int(n) => {
                    body.push(0x10);
                    body.extend(key.as_bytes());
                    body.push(0);
                    body.extend(n.to_le_bytes());
                }
            }
        }
        body.push(0);
        let mut out = i32::try_from(body.len() + 4)
            .unwrap()
            .to_le_bytes()
            .to_vec();
        out.extend(body);
        out
    }

    enum Field {
        Text(&'static str),
        Int(i32),
    }

    pub(super) fn archive(collections: &[(&'static str, &'static str)]) -> Vec<u8> {
        let mut out = MAGIC.to_le_bytes().to_vec();
        out.extend(document(&[
            ("concurrent_collections", Field::Int(4)),
            ("version", Field::Text("0.1")),
        ]));
        for (db, collection) in collections {
            out.extend(document(&[
                ("size", Field::Int(0)),
                ("db", Field::Text(db)),
                ("collection", Field::Text(collection)),
                ("metadata", Field::Text("{\"indexes\":[]}")),
            ]));
        }
        out.extend(TERMINATOR.to_le_bytes());
        out.extend(b"the collections' data follows");
        out
    }

    #[test]
    fn the_prelude_names_each_database_once() {
        let read = prelude_databases(
            &archive(&[
                ("eventco", "events"),
                ("eventco", "tickets"),
                ("billing", "invoices"),
            ])[..],
        )
        .unwrap();
        assert_eq!(read, ["eventco", "billing"]);
        assert_eq!(
            prelude_databases(&archive(&[])[..]).unwrap(),
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_gzipped_archive_is_read_through() {
        let zipped = test_archive(&[("shop", "orders")]);
        assert_eq!(archive_databases(&zipped[..]).unwrap(), ["shop"]);
    }

    #[test]
    fn other_files_and_damage_say_so() {
        let not_one = archive_databases(&b"pg_dump custom"[..]).unwrap_err();
        assert!(
            not_one
                .to_string()
                .contains("isn't a gzipped MongoDB archive")
        );
        assert!(prelude_databases(&b"PGDMP"[..]).is_err());
        let whole = archive(&[("shop", "orders")]);
        for cut in [6, 40, whole.len() - 40] {
            assert!(
                prelude_databases(whole.get(..cut).unwrap()).is_err(),
                "cut at {cut}"
            );
        }
        let mut huge = MAGIC.to_le_bytes().to_vec();
        huge.extend(i32::MAX.to_le_bytes());
        assert!(prelude_databases(&huge[..]).is_err());
    }

    #[test]
    fn a_field_after_other_kinds_is_found() {
        let mut body = vec![0x0B];
        body.extend(b"re\0^a.*\0i\0");
        body.push(0x0D);
        body.extend(b"code\0");
        body.extend(3_i32.to_le_bytes());
        body.extend(b"fn\0");
        body.push(0x7F);
        body.extend(b"max\0");
        body.push(0x08);
        body.extend(b"flag\0");
        body.push(1);
        body.push(0x12);
        body.extend(b"n\0");
        body.extend(7_i64.to_le_bytes());
        body.push(0x02);
        body.extend(b"db\0");
        body.extend(5_i32.to_le_bytes());
        body.extend(b"shop\0");
        body.push(0);
        let mut doc = i32::try_from(body.len() + 4)
            .unwrap()
            .to_le_bytes()
            .to_vec();
        doc.extend(body);
        assert_eq!(string_field(&doc, "db").as_deref(), Some("shop"));
        assert_eq!(string_field(&doc, "collection"), None);
    }
}
