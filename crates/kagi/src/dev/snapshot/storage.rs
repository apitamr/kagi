//! The snapshot's object storage scenes' bucket, on a [`FakeS3`].

pub use crate::dev::fake_s3::BUCKET;
use crate::dev::fake_s3::FakeS3;

fn objects() -> Vec<(String, Vec<u8>)> {
    let text = |text: &str| text.as_bytes().to_vec();
    vec![
        (
            "README.md",
            text("# Kagi sandbox bucket\n\nSample objects for browsing object storage.\n"),
        ),
        ("images/kagi.png", super::sample_png()),
        ("images/banner.png", super::sample_png()),
        (
            "notes/caf\u{e9} & co/menu.txt",
            text("espresso\nkopi tubruk\n"),
        ),
        (
            "reports/2026/october.csv",
            text("day,orders,revenue\n2026-10-01,12,1840000\n2026-10-02,9,1325000\n"),
        ),
        (
            "reports/summary.json",
            text(r#"{"month": "2026-10", "orders": 36, "currency": "IDR"}"#),
        ),
        ("backup.tar.gz", vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0]),
    ]
    .into_iter()
    .map(|(key, bytes)| (key.to_owned(), bytes))
    .collect()
}

/// Starts the scenes' endpoint; returns its URL.
pub fn serve() -> std::io::Result<String> {
    let fake = FakeS3::serve(objects())?;
    Ok(fake.url().to_owned())
}
