//! Port-side engine registration for the differential tests.
//!
//! The C libtiff of this crate links the real zlib (zlib 1.3.1 from `zlib-png-oracle`); the port decodes Deflate with
//! `rs-zlib` through its `Inflater` trait, so the tests compare our zlib port inside the TIFF reader against the C one.
//! No JPEG engine is registered (JPEG-in-TIFF is not ported).

/// Registers the port's engines. Idempotent.
pub fn register_all() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(rs_libtiff::register_rs_zlib);
}
