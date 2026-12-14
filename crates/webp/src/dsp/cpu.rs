// Port of src/dsp/cpu.c / cpu.h (VP8GetCPUInfo) as a Rust runtime feature query.
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! CPU feature detection (`VP8GetCPUInfo` equivalent).
//!
//! The C code picks SIMD implementations in `*_Init` functions by calling `VP8GetCPUInfo(kXxx)`. The Rust port has
//! no function-pointer tables: each dispatched entry point calls [`cpu_info`] (or one of the `have_*` helpers) and
//! routes to the SIMD module when the host supports it. This module is shared by every SIMD backend (NEON, SSE2,
//! SSE4.1, AVX2): a backend only adds `have_<isa>()` arms here, never its own detection.
//!
//! SIMD can be disabled for tests/benchmarks three ways: the environment variable `WEBP_RS_NO_SIMD` (any value but
//! `0`/empty, read once), the process-global [`set_cpu_override`], or the thread-local [`with_simd_disabled`] /
//! [`with_simd_forced`] scopes (race-free in parallel test runs).

use std::cell::Cell;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::OnceLock;

/// `CPUFeature` of `cpu.h`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CpuFeature {
    SSE2,
    SSE3,
    SSSE3,
    SSE4_1,
    AVX,
    AVX2,
    NEON,
    MIPS32,
    MIPSdspR2,
    MSA,
}

/// Process-global override: `None` = follow detection (and `WEBP_RS_NO_SIMD`), `Some(false)` = scalar only,
/// `Some(true)` = detection only (ignore `WEBP_RS_NO_SIMD`).
const OVR_AUTO: u8 = 0;
const OVR_OFF: u8 = 1;
const OVR_ON: u8 = 2;
static GLOBAL_OVERRIDE: AtomicU8 = AtomicU8::new(OVR_AUTO);

thread_local! {
    static THREAD_OVERRIDE: Cell<u8> = const { Cell::new(OVR_AUTO) };
}

/// Sets the process-global override (see module docs). `None` restores automatic behaviour.
pub fn set_cpu_override(simd: Option<bool>) {
    let v = match simd {
        None => OVR_AUTO,
        Some(false) => OVR_OFF,
        Some(true) => OVR_ON,
    };
    GLOBAL_OVERRIDE.store(v, Ordering::Relaxed);
}

/// Runs `f` with SIMD disabled on the current thread only.
pub fn with_simd_disabled<R>(f: impl FnOnce() -> R) -> R {
    with_override(OVR_OFF, f)
}

/// Runs `f` with SIMD enabled on the current thread only (ignores `WEBP_RS_NO_SIMD`).
pub fn with_simd_forced<R>(f: impl FnOnce() -> R) -> R {
    with_override(OVR_ON, f)
}

fn with_override<R>(v: u8, f: impl FnOnce() -> R) -> R {
    let prev = THREAD_OVERRIDE.with(|c| c.replace(v));
    let r = f();
    THREAD_OVERRIDE.with(|c| c.set(prev));
    r
}

fn env_disabled() -> bool {
    static ENV: OnceLock<bool> = OnceLock::new();
    *ENV.get_or_init(|| {
        std::env::var("WEBP_RS_NO_SIMD")
            .map(|v| !v.is_empty() && v != "0")
            .unwrap_or(false)
    })
}

/// True when SIMD may be used right now (no override/env disabling it).
#[inline]
pub fn simd_allowed() -> bool {
    let t = THREAD_OVERRIDE.with(|c| c.get());
    match t {
        OVR_OFF => false,
        OVR_ON => true,
        _ => match GLOBAL_OVERRIDE.load(Ordering::Relaxed) {
            OVR_OFF => false,
            OVR_ON => true,
            _ => !env_disabled(),
        },
    }
}

/// Raw hardware detection, ignoring overrides (cached by `std`).
pub fn hardware_has(feature: CpuFeature) -> bool {
    match feature {
        #[cfg(target_arch = "aarch64")]
        CpuFeature::NEON => std::arch::is_aarch64_feature_detected!("neon"),
        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
        CpuFeature::SSE2 => std::arch::is_x86_feature_detected!("sse2"),
        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
        CpuFeature::SSE3 => std::arch::is_x86_feature_detected!("sse3"),
        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
        CpuFeature::SSSE3 => std::arch::is_x86_feature_detected!("ssse3"),
        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
        CpuFeature::SSE4_1 => std::arch::is_x86_feature_detected!("sse4.1"),
        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
        CpuFeature::AVX => std::arch::is_x86_feature_detected!("avx"),
        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
        CpuFeature::AVX2 => std::arch::is_x86_feature_detected!("avx2"),
        // MIPS: like the C `mipsCPUInfo`, the answer is fixed at build time. The MIPS32 code is used on every
        // 32-bit MIPS target; DSP R2 and MSA need the matching cargo feature (stable Rust cannot see those ASEs).
        CpuFeature::MIPS32 => cfg!(target_arch = "mips"),
        CpuFeature::MIPSdspR2 => cfg!(all(target_arch = "mips", feature = "mips-dsp-r2")),
        CpuFeature::MSA => cfg!(all(target_arch = "mips", feature = "mips-msa")),
        #[allow(unreachable_patterns)]
        _ => false,
    }
}

/// `VP8GetCPUInfo(feature)`: whether SIMD of that kind is both available and allowed.
#[inline]
pub fn cpu_info(feature: CpuFeature) -> bool {
    simd_allowed() && hardware_has(feature)
}

/// NEON implementations may be used.
#[inline]
pub fn have_neon() -> bool {
    cfg!(target_arch = "aarch64") && cpu_info(CpuFeature::NEON)
}

/// SSE2 implementations may be used.
#[inline]
pub fn have_sse2() -> bool {
    cfg!(any(target_arch = "x86", target_arch = "x86_64")) && cpu_info(CpuFeature::SSE2)
}

/// SSE4.1 implementations may be used.
#[inline]
pub fn have_sse4_1() -> bool {
    cfg!(any(target_arch = "x86", target_arch = "x86_64")) && cpu_info(CpuFeature::SSE4_1)
}

/// AVX2 implementations may be used.
#[inline]
pub fn have_avx2() -> bool {
    cfg!(any(target_arch = "x86", target_arch = "x86_64")) && cpu_info(CpuFeature::AVX2)
}

/// The MIPS32 implementations (`*_mips32.rs`) may be used (32-bit MIPS targets only).
#[inline]
pub fn have_mips32() -> bool {
    cfg!(target_arch = "mips") && cpu_info(CpuFeature::MIPS32)
}

/// The MIPS DSP R2 implementations (`*_mips_dsp_r2.rs`) may be used (32-bit MIPS target + cargo feature `mips-dsp-r2`).
#[inline]
pub fn have_mips_dsp_r2() -> bool {
    cfg!(target_arch = "mips") && cpu_info(CpuFeature::MIPSdspR2)
}

/// The MIPS MSA implementations (`*_msa.rs`) may be used (32-bit MIPS target + cargo feature `mips-msa`).
#[inline]
pub fn have_msa() -> bool {
    cfg!(target_arch = "mips") && cpu_info(CpuFeature::MSA)
}

/// Soundness guard for SIMD entry points: panics unless the hardware really supports `feature`
/// (ignores the test/env overrides, which only steer dispatch). Cheap: `std` caches detection.
#[inline]
pub fn assert_hw(feature: CpuFeature) {
    assert!(hardware_has(feature), "SIMD entry point called without {feature:?} support");
}
