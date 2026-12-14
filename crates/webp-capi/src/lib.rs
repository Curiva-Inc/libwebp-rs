// Exports the libwebp C ABI (src/webp/{decode,encode,mux,demux,types}.h) over the Rust port in crate `webp`.
// Upstream libwebp is BSD-3-Clause (see LICENSE.libwebp); this crate is the only place `unsafe` is allowed.
//! C ABI of libwebp, implemented on top of the Rust port.
//!
//! Boundary design: every exported function converts the C structs into the port's owned Rust structs
//! (copy-in), calls the port, and writes the results back into the caller's C struct (copy-out). Memory
//! handed to C (decoded images, picture planes, assembled mux data, memory-writer buffers) is allocated
//! with `malloc` so that `WebPFree`, `free()` and the `WebPPictureFree` family are interchangeable with
//! upstream. Opaque handles (`WebPMux`, `WebPDemuxer`, `WebPAnimDecoder`, ...) are `Box::into_raw` pointers.
#![deny(unsafe_op_in_unsafe_fn)]
#![allow(non_snake_case, non_camel_case_types, clippy::missing_safety_doc)]

pub mod abi;
pub mod anim_enc;
pub mod decode;
pub mod demux;
pub mod encode;
pub mod idec;
pub mod internal;
pub mod mux;
pub mod pic;
pub mod sharpyuv;

#[cfg(test)]
mod layout_tests;
