//! Runtime CPU feature detection: the Rust counterpart of `VP8GetCPUInfo` (`src/dsp/cpu.c`/`cpu.h`).
//! Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//!
//! `cpu_info(CpuFeature::SSE2)` replaces `VP8GetCPUInfo(kSSE2)` in the `*Init` functions' dispatch.
//! Detection uses `is_x86_feature_detected!` / `is_aarch64_feature_detected!` and is cached.
//! Setting the environment variable `WEBP_RS_NO_SIMD` (any value) before first use forces the scalar
//! paths; `set_simd_enabled(false)` does the same at run time (used by the SIMD-vs-scalar tests).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

/// C: `CPUFeature` in `src/dsp/cpu.h`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CpuFeature {
    SSE2,
    SSE3,
    SlowSSSE3,
    SSE4_1,
    AVX,
    AVX2,
    NEON,
}

static SIMD_ENABLED: AtomicBool = AtomicBool::new(true);

/// Enable or disable every SIMD path at run time (global, for tests). Does not alter detection.
pub fn set_simd_enabled(on: bool) {
    SIMD_ENABLED.store(on, Ordering::Relaxed);
}

fn env_disabled() -> bool {
    static D: OnceLock<bool> = OnceLock::new();
    *D.get_or_init(|| std::env::var_os("WEBP_RS_NO_SIMD").is_some())
}

fn detect(f: CpuFeature) -> bool {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        return match f {
            CpuFeature::SSE2 => std::is_x86_feature_detected!("sse2"),
            // C: kSSE3 means SSSE3 in VP8GetCPUInfo (cpu_info[2] & 0x200).
            CpuFeature::SSE3 => std::is_x86_feature_detected!("ssse3"),
            // kSlowSSSE3 only identifies slow Atom-era CPUs; not detectable without CPUID model tables.
            CpuFeature::SlowSSSE3 => false,
            CpuFeature::SSE4_1 => std::is_x86_feature_detected!("sse4.1"),
            CpuFeature::AVX => std::is_x86_feature_detected!("avx"),
            CpuFeature::AVX2 => std::is_x86_feature_detected!("avx2"),
            CpuFeature::NEON => false,
        };
    }
    #[cfg(target_arch = "aarch64")]
    {
        return match f {
            CpuFeature::NEON => std::arch::is_aarch64_feature_detected!("neon"),
            _ => false,
        };
    }
    #[allow(unreachable_code)]
    {
        let _ = f;
        false
    }
}

fn cached(f: CpuFeature) -> bool {
    static BITS: OnceLock<u32> = OnceLock::new();
    let bits = *BITS.get_or_init(|| {
        if env_disabled() {
            return 0;
        }
        let all = [
            CpuFeature::SSE2,
            CpuFeature::SSE3,
            CpuFeature::SlowSSSE3,
            CpuFeature::SSE4_1,
            CpuFeature::AVX,
            CpuFeature::AVX2,
            CpuFeature::NEON,
        ];
        all.iter()
            .enumerate()
            .fold(0u32, |b, (i, &x)| if detect(x) { b | (1 << i) } else { b })
    });
    bits & (1 << (f as u32)) != 0
}

/// C: `VP8GetCPUInfo(feature)`.
pub fn cpu_info(f: CpuFeature) -> bool {
    SIMD_ENABLED.load(Ordering::Relaxed) && cached(f)
}

/// Like `cpu_info` but ignores `set_simd_enabled`: used by the SIMD entry points' own safety checks.
pub fn cpu_supports(f: CpuFeature) -> bool {
    cached(f)
}
