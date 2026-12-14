//! The Deflate engine of `tif_zip.c` on `rs-zlib` (our own zlib 1.3.1 port): an [`Inflater`] over `rs_zlib::Inflater`.
use crate::traits::{set_inflater_factory, InflateStatus, InflateStep, Inflater};
use rs_zlib::{Z_DATA_ERROR, Z_OK, Z_PARTIAL_FLUSH, Z_STREAM_END};

struct RsZlib(rs_zlib::Inflater);

impl Inflater for RsZlib {
    fn reset(&mut self) -> bool {
        self.0.reset() == Z_OK
    }

    fn inflate(&mut self, input: &[u8], output: &mut [u8]) -> InflateStep {
        let (rc, consumed, produced) = self.0.inflate(input, output, Z_PARTIAL_FLUSH);
        let status = match rc {
            Z_OK => InflateStatus::Ok,
            Z_STREAM_END => InflateStatus::StreamEnd,
            Z_DATA_ERROR => InflateStatus::DataError,
            other => InflateStatus::Other(other),
        };
        InflateStep { status, consumed, produced }
    }

    fn msg(&self) -> Option<String> {
        self.0.msg()
    }
}

fn make() -> Box<dyn Inflater> {
    // `inflateInit` = windowBits 15, which cannot fail.
    Box::new(RsZlib(rs_zlib::Inflater::new(15).expect("inflateInit(15)")))
}

/// Registers `rs-zlib` as the process-wide Deflate engine used by every [`crate::Tiff`] handle.
pub fn register_rs_zlib() {
    set_inflater_factory(Some(make));
}
