//! Sanity: which CPU features does the (possibly emulated) host report?
#![cfg(any(target_arch = "x86", target_arch = "x86_64"))]
use webp::dsp::cpu::{cpu_info, CpuFeature};

#[test]
fn cpu_features_report() {
    eprintln!(
        "sse2={} ssse3={} sse4.1={} avx={} avx2={}",
        cpu_info(CpuFeature::SSE2),
        cpu_info(CpuFeature::SSSE3),
        cpu_info(CpuFeature::SSE4_1),
        cpu_info(CpuFeature::AVX),
        cpu_info(CpuFeature::AVX2)
    );
    assert!(cpu_info(CpuFeature::SSE2));
}
