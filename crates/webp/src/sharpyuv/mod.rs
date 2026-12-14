//! Port of the C `sharpyuv` module tree (see PORTING.md).
#![allow(clippy::module_inception)]
pub mod sharpyuv;
pub mod csp;
pub mod dsp;
pub mod gamma;
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
pub mod avx2;
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
pub mod sse2;

#[cfg(target_arch = "aarch64")]
pub mod sharpyuv_neon;
