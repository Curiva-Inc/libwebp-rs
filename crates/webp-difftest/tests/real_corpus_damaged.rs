//! Real-corpus differential tests on DAMAGED input: every corpus file truncated (at structural boundaries and at
//! fractions of its length) and corrupted (random byte changes, half of them in the first 300 bytes), through
//! `WebPDecode`, the incremental decoder, the demuxer and `WebPAnimDecoder` (the latter on animations assembled
//! from real frames). Statuses, partial output and every byte are compared with the original C.
//!
//! Damaged streams carry out-of-contract coefficients on which the NEON and the scalar transforms differ, so these
//! tests compare matching builds (see `real_common::matching_build`): scalar Rust vs scalar C by default, Rust
//! NEON vs C NEON with `--features simd`. Default `cargo test`: fast subset; `WEBP_FULL=1` or `-- --ignored`: full.
mod dec_idec_common;
mod demux_common;
mod real_anim_common;
mod real_common;
mod real_idec_common;
use real_anim_common::run_animations;
use real_common::*;
use real_idec_common::{damaged_variants, run_idec};
use webp::dec::buffer::*;
use webp_difftest::real::{self, RealFile};

fn run_decode_damaged(files: &[RealFile], full: bool) {
    let st = Stats::default();
    par(files, |fi, f| {
        for (vi, (vname, d)) in damaged_variants(f, full).into_iter().enumerate() {
            let modes: &[i32] = &[MODE_RGBA, MODE_BGR, MODE_RGB_565, MODE_YUVA, MODE_PREMUL_RGBA_4444];
            let mode = modes[(vi + fi) % modes.len()];
            let params: Vec<i32> = match vi % 4 {
                0 => vec![],
                1 => vec![0, 0, 0, 0, 0, 0, 0, 0, 0, 1],
                2 => vec![0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1],
                _ => vec![0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1],
            };
            match decode_case(&vname, &d, mode, "damaged", &params) {
                Ok(ok) => {
                    st.ok();
                    st.count(if ok { "status OK" } else { "error status" });
                }
                Err(m) => st.fail(m),
            }
            if full || vi % 3 == 0 {
                // and RGBA with default options, the most common call
                st.record(decode_case(&vname, &d, MODE_RGBA, "damaged-default", &[]).map(|_| ()));
            }
        }
    });
    st.finish("decode/WebPDecode truncated+corrupted");
}

#[test]
fn real_corpus_decode_damaged() {
    matching_build();
    run_decode_damaged(&real::webp_files(), real::full());
}

#[test]
#[ignore]
fn real_corpus_decode_damaged_full() {
    matching_build();
    run_decode_damaged(&real::webp_files(), true);
}


#[test]
fn real_corpus_idec_damaged() {
    matching_build();
    run_idec(&real::webp_files(), real::full(), true);
}

#[test]
#[ignore]
fn real_corpus_idec_damaged_full() {
    matching_build();
    run_idec(&real::webp_files(), true, true);
}

#[test]
fn real_corpus_anim_damaged() {
    if real::test_data_dir().is_none() {
        return;
    }
    matching_build();
    run_animations(real::full(), true);
}

#[test]
#[ignore]
fn real_corpus_anim_damaged_full() {
    if real::test_data_dir().is_none() {
        return;
    }
    matching_build();
    run_animations(true, true);
}
