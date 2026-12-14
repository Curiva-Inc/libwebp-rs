//! Back-end trait for the Deflate codec, whose engine lives in another crate.
//!
//! [`Inflater`] stands in for zlib's `inflate` (Deflate / AdobeDeflate strips). Until an implementation is
//! registered the codec fails with an error that says the engine is "not yet wired". (JPEG-in-TIFF has no such
//! indirection: it uses `rs-libjpeg` directly behind the `jpeg` feature.)

use std::sync::Mutex;

/// Return status of [`Inflater::inflate`], mirroring zlib's codes as used by `tif_zip.c`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum InflateStatus {
    /// `Z_OK`.
    Ok,
    /// `Z_STREAM_END`.
    StreamEnd,
    /// `Z_DATA_ERROR`.
    DataError,
    /// Any other negative zlib code (`Z_BUF_ERROR`, `Z_MEM_ERROR`, `Z_STREAM_ERROR`, ...).
    Other(i32),
}

/// Result of one `inflate(strm, Z_PARTIAL_FLUSH)` call.
#[derive(Clone, Copy, Debug)]
pub struct InflateStep {
    pub status: InflateStatus,
    /// Bytes taken from `input` (`avail_in` before minus after).
    pub consumed: usize,
    /// Bytes written to `output` (`avail_out` before minus after).
    pub produced: usize,
}

/// A zlib-compatible inflate stream (zlib wrapper format).
pub trait Inflater {
    /// `inflateReset`; false on failure.
    fn reset(&mut self) -> bool;
    /// `inflate(&stream, Z_PARTIAL_FLUSH)` over `input` / `output`.
    fn inflate(&mut self, input: &[u8], output: &mut [u8]) -> InflateStep;
    /// `stream.msg` (None when NULL).
    fn msg(&self) -> Option<String>;
}

type InflaterFactory = fn() -> Box<dyn Inflater>;

static INFLATER: Mutex<Option<InflaterFactory>> = Mutex::new(None);

/// Registers the process-wide Deflate engine used by every [`crate::Tiff`] handle.
pub fn set_inflater_factory(f: Option<fn() -> Box<dyn Inflater>>) {
    *INFLATER.lock().unwrap_or_else(|e| e.into_inner()) = f;
}

pub(crate) fn new_inflater() -> Option<Box<dyn Inflater>> {
    INFLATER.lock().unwrap_or_else(|e| e.into_inner()).map(|f| f())
}
