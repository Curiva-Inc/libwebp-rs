//! Port of the C `dsp` module tree (see PORTING.md).
pub mod alpha_processing;
pub mod cost;
pub mod cpu;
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

#[cfg(target_arch = "aarch64")]
pub mod yuv_neon;

#[cfg(target_arch = "aarch64")]
pub mod alpha_processing_neon;

#[cfg(target_arch = "aarch64")]
pub mod upsampling_neon;

#[cfg(target_arch = "aarch64")]
pub mod lossless_neon;

#[cfg(target_arch = "aarch64")]
pub mod lossless_enc_neon;

#[cfg(target_arch = "aarch64")]
pub mod filters_neon;

#[cfg(target_arch = "aarch64")]
pub mod rescaler_neon;

#[cfg(target_arch = "aarch64")]
pub mod cost_neon;

#[cfg(target_arch = "aarch64")]
pub mod dec_neon;

#[cfg(target_arch = "aarch64")]
pub mod enc_neon;
pub mod alpha_processing_mips_dsp_r2;
pub mod cost_mips32;
pub mod cost_mips_dsp_r2;
pub mod dec_mips32;
pub mod dec_mips_dsp_r2;
pub mod dec_msa;
pub mod enc_mips32;
pub mod enc_mips_dsp_r2;
pub mod enc_msa;
pub mod filters_mips_dsp_r2;
pub mod filters_msa;
pub mod lossless_enc_mips32;
pub mod lossless_enc_mips_dsp_r2;
pub mod lossless_enc_msa;
pub mod lossless_mips_dsp_r2;
pub mod lossless_msa;
pub mod rescaler_mips32;
pub mod rescaler_mips_dsp_r2;
pub mod rescaler_msa;
pub mod upsampling_mips_dsp_r2;
pub mod upsampling_msa;
pub mod yuv_mips32;
pub mod yuv_mips_dsp_r2;
pub mod mips_dsp;
pub mod msa;
pub mod msa_macro;
