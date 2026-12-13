//! Shared x86/x86_64 SIMD prelude: re-exports `core::arch` for the current target so the
//! `*_sse2.rs`, `*_sse41.rs` and `*_avx2.rs` modules compile for both x86 and x86_64.
//! Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp

#[cfg(target_arch = "x86")]
pub use core::arch::x86::*;
#[cfg(target_arch = "x86_64")]
pub use core::arch::x86_64::*;
