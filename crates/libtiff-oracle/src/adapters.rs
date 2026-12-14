//! Back-ends for the two `rs-libtiff` traits, built on the same zlib / libjpeg the C libtiff oracle links, so that
//! Deflate and JPEG-in-TIFF files can be decoded by the port in differential tests.
//! They are test-side code: the shipping crates register their own engines (see `rs_libtiff::traits`).

#[cfg(feature = "zip")]
pub use zlib::register_zlib;

#[cfg(feature = "zip")]
mod zlib {
    use libz_sys as z;
    use rs_libtiff::traits::{set_inflater_factory, InflateStatus, InflateStep, Inflater};
    use std::ffi::{c_int, CStr};
    use std::mem::MaybeUninit;

    /// `z_stream` driven through the system-independent zlib built by `libz-sys`.
    pub struct ZlibInflater {
        // Boxed: zlib keeps a back pointer to the stream, so it must not move after `inflateInit_`.
        strm: Box<MaybeUninit<z::z_stream>>,
    }

    impl ZlibInflater {
        pub fn new() -> Self {
            let mut strm: Box<MaybeUninit<z::z_stream>> = Box::new(MaybeUninit::zeroed());
            // SAFETY: an all-zero z_stream is the documented initial state (zalloc/zfree/opaque = Z_NULL); the pointer
            // is valid and the struct size passed matches the one libz-sys declares.
            let rc = unsafe {
                z::inflateInit_(strm.as_mut_ptr(), z::zlibVersion(), std::mem::size_of::<z::z_stream>() as c_int)
            };
            assert_eq!(rc, z::Z_OK, "inflateInit failed");
            ZlibInflater { strm }
        }
    }

    impl Default for ZlibInflater {
        fn default() -> Self {
            Self::new()
        }
    }

    impl Drop for ZlibInflater {
        fn drop(&mut self) {
            // SAFETY: the stream was initialised by inflateInit_ and is ended exactly once.
            unsafe { z::inflateEnd(self.strm.as_mut_ptr()) };
        }
    }

    impl Inflater for ZlibInflater {
        fn reset(&mut self) -> bool {
            // SAFETY: initialised stream.
            unsafe { z::inflateReset(self.strm.as_mut_ptr()) == z::Z_OK }
        }

        fn inflate(&mut self, input: &[u8], output: &mut [u8]) -> InflateStep {
            let p = self.strm.as_mut_ptr();
            // SAFETY: `input` and `output` stay alive for the call and zlib only reads/writes within the declared
            // lengths; the stream pointers are cleared again before returning.
            unsafe {
                (*p).next_in = input.as_ptr() as *mut u8;
                (*p).avail_in = input.len() as u32;
                (*p).next_out = output.as_mut_ptr();
                (*p).avail_out = output.len() as u32;
                let rc = z::inflate(p, z::Z_PARTIAL_FLUSH);
                let consumed = input.len() - (*p).avail_in as usize;
                let produced = output.len() - (*p).avail_out as usize;
                (*p).next_in = std::ptr::null_mut();
                (*p).next_out = std::ptr::null_mut();
                (*p).avail_in = 0;
                (*p).avail_out = 0;
                let status = match rc {
                    z::Z_OK => InflateStatus::Ok,
                    z::Z_STREAM_END => InflateStatus::StreamEnd,
                    z::Z_DATA_ERROR => InflateStatus::DataError,
                    other => InflateStatus::Other(other),
                };
                InflateStep { status, consumed, produced }
            }
        }

        fn msg(&self) -> Option<String> {
            // SAFETY: `msg` is NULL or a NUL-terminated string owned by zlib.
            unsafe {
                let m = (*self.strm.as_ptr()).msg;
                if m.is_null() {
                    None
                } else {
                    Some(CStr::from_ptr(m).to_string_lossy().into_owned())
                }
            }
        }
    }

    /// Registers [`ZlibInflater`] as the process-wide Deflate engine of `rs-libtiff`.
    pub fn register_zlib() {
        set_inflater_factory(Some(|| Box::new(ZlibInflater::new())));
    }
}

/// Registers every back-end this build has. Idempotent.
pub fn register_all() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        #[cfg(feature = "zip")]
        register_zlib();
    });
}
