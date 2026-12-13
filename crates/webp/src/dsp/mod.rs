//! Port of the C `dsp` module tree (see PORTING.md).
pub mod alpha_processing;
pub mod cost;
pub mod dec;
pub mod dec_clip_tables;
pub mod enc;
pub mod filters;
pub mod lossless;
pub mod lossless_enc;
pub mod rescaler;
pub mod ssim;
pub mod upsampling;
pub mod yuv;
pub mod cpu;
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[allow(unsafe_code)]
pub mod x86;
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
pub mod dec_sse2;
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
pub mod dec_sse41;
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
pub mod enc_sse2;
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
pub mod enc_sse41;
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
pub mod lossless_sse2;
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
pub mod lossless_sse41;
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
pub mod lossless_avx2;
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
pub mod lossless_enc_sse2;
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
pub mod lossless_enc_sse41;
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
pub mod lossless_enc_avx2;
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
pub mod upsampling_sse2;
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
pub mod upsampling_sse41;
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
pub mod yuv_sse2;
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
pub mod yuv_sse41;
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
pub mod alpha_processing_sse2;
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
pub mod alpha_processing_sse41;
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
pub mod filters_sse2;
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
pub mod rescaler_sse2;
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
pub mod cost_sse2;
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
pub mod ssim_sse2;
