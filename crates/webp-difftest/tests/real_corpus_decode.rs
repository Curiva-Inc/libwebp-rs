//! Real-corpus differential tests of the decoders: every `.webp` of Google's libwebp-test-data (153 files, see
//! `cargo xtask fetch-test-data`, location `$WEBP_TEST_DATA`) through the port and through the original C.
//!
//! Paths: header parsing, `WebPDecode` over a colourspace x option matrix, `WebPDecode` on truncated and corrupted
//! files, the incremental decoder fed in many chunk patterns (also truncated/corrupted). Statuses, dimensions and
//! every output byte (incremental: per-chunk status, last_y and a hash of all rows) are compared.
//!
//! Default `cargo test` runs the fast subset; `WEBP_FULL=1` (or `-- --ignored`) the exhaustive matrix.
mod dec_idec_common;
mod real_common;
mod real_idec_common;
use dec_idec_common::boundaries;
use real_common::*;
use real_idec_common::run_idec;
use std::panic::AssertUnwindSafe;
use webp::dec::buffer::*;
use webp::dec::webp::{webp_get_features, webp_get_info};
use webp_difftest::real::{self, RealFile};
use webp_difftest::Rng;
use webp_oracle as oracle;

// ---------------------------------------------------------------------------------------------------------
// header parsing

fn features_case(name: &str, data: &[u8]) -> Result<(), String> {
    let o = oracle::get_features(data);
    let mut f = WebPBitstreamFeatures::default();
    let st = guarded(AssertUnwindSafe(|| webp_get_features(data, &mut f)))?;
    let m = [st as i32, f.width, f.height, f.has_alpha, f.has_animation, f.format];
    if m != o {
        return Err(format!("features {name} len {}: C {o:?} Rust {m:?}", data.len()));
    }
    let oi = oracle::get_info(data);
    let mi = guarded(AssertUnwindSafe(|| webp_get_info(data)))?;
    if oi != mi {
        return Err(format!("get_info {name} len {}: C {oi:?} Rust {mi:?}", data.len()));
    }
    Ok(())
}

fn run_features(files: &[RealFile], full: bool) {
    let st = Stats::default();
    par(files, |_, f| {
        st.record(features_case(&f.name, &f.data));
        // every prefix of the first 80 bytes, then structural boundaries and fractions of the length
        let mut cuts: Vec<usize> = (0..=f.data.len().min(80)).collect();
        for b in boundaries(&f.data) {
            for d in [-1i64, 0, 1] {
                let c = b as i64 + d;
                if c >= 0 && (c as usize) <= f.data.len() {
                    cuts.push(c as usize);
                }
            }
        }
        let fr = if full { 64 } else { 8 };
        for k in 1..fr {
            cuts.push(f.data.len() * k / fr);
        }
        cuts.sort_unstable();
        cuts.dedup();
        for c in cuts {
            st.record(features_case(&format!("{}[..{c}]", f.name), &f.data[..c]));
        }
        // single-byte damage in the header region
        let mut rng = Rng(name_seed(&f.name));
        for i in 0..f.data.len().min(64) {
            for v in [0x00u8, 0xff, 0x80, 0x01, 0x7f] {
                let mut d = f.data.clone();
                d[i] = v;
                st.record(features_case(&format!("{} b{i}={v:#x}", f.name), &d));
            }
            let mut d = f.data.clone();
            d[i] ^= 1 << rng.range(8);
            st.record(features_case(&format!("{} xor{i}", f.name), &d));
        }
    });
    st.finish("decode/features+get_info");
}

#[test]
fn real_corpus_features() {
    run_features(&real::webp_files(), real::full());
}

// ---------------------------------------------------------------------------------------------------------
// WebPDecode matrix

fn param_sets(w: i32, h: i32) -> Vec<(&'static str, Vec<i32>)> {
    let mut v: Vec<(&'static str, Vec<i32>)> = vec![
        ("default", vec![]),
        ("crop-mid", vec![1, w / 3, h / 3, (w / 2).max(1), (h / 2).max(1)]),
        ("crop-odd", vec![1, 1, 1, (w - 1).max(1), (h - 1).max(1)]),
        ("crop-bad", vec![1, w, 0, 1, 1]),
        ("scale-down", vec![0, 0, 0, 0, 0, 1, (w / 2).max(1), (h / 2).max(1)]),
        ("scale-up", vec![0, 0, 0, 0, 0, 1, w * 3 / 2 + 1, h * 3 / 2 + 1]),
        ("scale-aspect", vec![0, 0, 0, 0, 0, 1, 5, 0]),
        (
            "crop+scale",
            vec![1, w / 4, h / 4, (w / 2).max(1), (h / 2).max(1), 1, (w / 3).max(1), (h / 3).max(1)],
        ),
        ("bypass", vec![0, 0, 0, 0, 0, 0, 0, 0, 1]),
        ("nofancy", vec![0, 0, 0, 0, 0, 0, 0, 0, 0, 1]),
        ("bypass+nofancy", vec![0, 0, 0, 0, 0, 0, 0, 0, 1, 1]),
        ("dither", vec![0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 60, 100]),
        ("dither-max", vec![0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 100, 0]),
        ("alpha-dither", vec![0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 100]),
        ("threads", vec![0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]),
        ("threads+nofancy", vec![0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1]),
        ("flip", vec![0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]),
        (
            "flip+crop+scale",
            vec![1, 2, 2, (w - 2).max(1), (h - 2).max(1), 1, (w / 2).max(1), (h / 2).max(1), 0, 0, 0, 0, 0, 0, 0, 1],
        ),
        ("ext", vec![0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0]),
        ("ext-stride", vec![0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 5]),
        (
            "ext-crop-scale",
            vec![1, 2, 2, (w - 2).max(1), (h - 2).max(1), 1, (w / 2).max(1), (h / 2).max(1), 0, 0, 0, 0, 1, 3],
        ),
    ];
    v.retain(|(_, p)| !(p.len() > 4 && p[0] == 1 && (p[3] <= 0 || p[4] <= 0)));
    v
}

const ALL_MODES: [i32; 13] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12];

fn run_decode_matrix(files: &[RealFile], full: bool) {
    let st = Stats::default();
    par(files, |fi, f| {
        let mut ft = WebPBitstreamFeatures::default();
        webp_get_features(&f.data, &mut ft);
        let huge = real::area(&f.data) > HUGE;
        let sets = param_sets(ft.width, ft.height);
        for (pi, (pname, params)) in sets.iter().enumerate() {
            for (mi, &mode) in ALL_MODES.iter().enumerate() {
                if huge && !full && !(matches!(*pname, "default" | "crop-mid" | "scale-down" | "nofancy" | "threads")
                    && matches!(mode, 1 | 6 | 12))
                {
                    continue;
                }
                // fast subset: every file x every parameter set, one in three modes (rotating), plus all modes
                // for the default parameters
                if !full && !huge && *pname != "default" && (mi + pi + fi) % 3 != 0 {
                    continue;
                }
                match decode_case(&f.name, &f.data, mode, pname, params) {
                    Ok(ok) => {
                        st.ok();
                        st.count(if ok { "status OK" } else { "error status" });
                    }
                    Err(m) => st.fail(m),
                }
            }
        }
    });
    st.finish("decode/WebPDecode matrix");
}

#[test]
fn real_corpus_decode_matrix() {
    run_decode_matrix(&real::webp_files(), real::full());
}

#[test]
#[ignore]
fn real_corpus_decode_matrix_full() {
    run_decode_matrix(&real::webp_files(), true);
}

// ---------------------------------------------------------------------------------------------------------
// incremental decoder

#[test]
fn real_corpus_idec() {
    run_idec(&real::webp_files(), real::full(), false);
}

#[test]
#[ignore]
fn real_corpus_idec_full() {
    run_idec(&real::webp_files(), true, false);
}

