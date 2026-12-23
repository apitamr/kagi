//! Numbers read out of a Shapefile's bytes, each read bounds checked.

/// A file's bytes, with the file's name for errors (".shp", ".dbf").
pub(super) struct Bytes<'a> {
    bytes: &'a [u8],
    file: &'static str,
}

impl<'a> Bytes<'a> {
    pub(super) fn new(bytes: &'a [u8], file: &'static str) -> Self {
        Self { bytes, file }
    }

    /// The error a read past the end gives.
    pub(super) fn cut(&self) -> String {
        format!("the {} file is cut short.", self.file)
    }

    fn take<const N: usize>(&self, at: usize) -> Result<[u8; N], String> {
        at.checked_add(N)
            .and_then(|end| self.bytes.get(at..end))
            .and_then(|slice| slice.try_into().ok())
            .ok_or_else(|| self.cut())
    }

    pub(super) fn be_i32(&self, at: usize) -> Result<i32, String> {
        self.take(at).map(i32::from_be_bytes)
    }

    pub(super) fn le_i32(&self, at: usize) -> Result<i32, String> {
        self.take(at).map(i32::from_le_bytes)
    }

    pub(super) fn le_u16(&self, at: usize) -> Result<usize, String> {
        self.take(at).map(u16::from_le_bytes).map(usize::from)
    }

    pub(super) fn le_u32(&self, at: usize) -> Result<usize, String> {
        let value = self.take(at).map(u32::from_le_bytes)?;
        usize::try_from(value).map_err(|_| self.cut())
    }

    pub(super) fn le_f64(&self, at: usize) -> Result<f64, String> {
        self.take(at).map(f64::from_le_bytes)
    }

    /// A count stored as a little-endian `i32`, refused when negative.
    pub(super) fn count(&self, at: usize) -> Result<usize, String> {
        usize::try_from(self.le_i32(at)?)
            .map_err(|_| format!("a negative count in the {} file.", self.file))
    }
}
