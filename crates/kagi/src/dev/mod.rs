//! Sample data, a made-up store and offscreen rendering, for demos, tests and snapshots.

pub(crate) mod demo;
#[cfg(any(test, feature = "snapshot"))]
pub(crate) mod fake_s3;
#[cfg(feature = "snapshot")]
pub(crate) mod snapshot;
