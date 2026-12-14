//! Regression test: the incremental decoder with `use_threads` must deliver, when a chunk ends in SUSPENDED,
//! exactly the rows the C delivers (`last_y`, row hashes). The C synchronises the worker before returning
//! SUSPENDED (idec_dec.c, DecodeRemaining); the port used to return with the last row still undelivered, so its
//! `last_y` lagged (found with the real corpus: vp80-05-sharpness-1443.webp, lossy_alpha2.webp,
//! vp80-00-comprehensive-008.webp, alpha_color_cache.webp). The C itself is deterministic here: run to run its
//! traces were identical in 100 repetitions of each of those four cases.
mod dec_idec_common;
use dec_idec_common::*;
use webp::dec::buffer::*;
use webp_difftest::{image, oracle_encode, Alpha, Kind};

/// The decoder only runs a worker thread for images at least 512 pixels wide (`VP8GetThreadMethod`).
#[test]
fn dec_idec_threads_suspend_delivers_rows_like_c() {
    let cfg = Cfg { opts: Some([0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0]), ext: 0, ext_extra: 0 };
    let mut cases = 0;
    let mut partial = 0;
    let mut i = 0usize;
    for (k, a) in [(Kind::Photo, Alpha::Opaque), (Kind::Gradient, Alpha::Smooth), (Kind::Blocks, Alpha::Binary)] {
        for (w, h) in [(520usize, 40usize), (640, 33), (513, 70)] {
            for params in [vec![0, 6000, 4], vec![0, 9000, 2, -1, -1, -1, 3]] {
                let img = image(k, a, w, h, 7 + i as u64);
                let Some(data) = oracle_encode(&img, w, h, &params) else { continue };
                for chunk in [7usize, 64, 1000] {
                    let n = data.len().div_ceil(chunk);
                    if n > 6000 {
                        continue;
                    }
                    let chunks = vec![chunk as i32; n];
                    let mode = [MODE_RGBA, MODE_YUVA, MODE_BGR][(i + chunk) % 3];
                    let name = format!("{k:?}/{a:?}/{w}x{h}/{params:?}");
                    let t = check(&name, &data, &chunks, mode, i.is_multiple_of(2), cfg);
                    cases += 1;
                    if t.last_ys.iter().any(|&y| y > 0 && y < t.wh[1]) {
                        partial += 1;
                    }
                }
                i += 1;
            }
        }
    }
    println!("dec_idec_threads_sync: {cases} differential cases matched ({partial} with partial rows delivered)");
    assert!(cases > 30 && partial > 20);
}
