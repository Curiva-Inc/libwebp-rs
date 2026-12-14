//! Real-corpus differential test of the encoder library API: every image of Google's libwebp-test-data (the
//! `.webp` files decoded to pixels by the original decoder, plus the corpus' PAM/PPM pictures) is encoded with a
//! broad option matrix (quality, method, lossless `-z` levels, near-lossless, alpha options, sharp YUV, segments,
//! sns, filter options, partitions, preprocessing, passes, target size / PSNR, exact, delta palette, qmin/qmax,
//! presets, crop, resize, threads, low memory) through the port and through the original C. Compared: the
//! encoded bytes, the error code when the encoder refuses, and the whole `WebPAuxStats` (sizes, PSNR bit
//! patterns, block counts, lossless feature fields). The input format (RGBA/BGRA/RGB/BGR) rotates.
//!
//! Images above the pixel cap are cut to a window of the original's pixels (the cap is 40,000 pixels in the fast
//! subset, 160,000 in the full run). Fast subset: default lossy + default lossless for every image plus one in
//! nine of the settings; `WEBP_FULL=1` or `-- --ignored`: every setting on every image.
mod real_common;
mod real_enc_common;
use real_common::*;
use real_enc_common::*;
use std::panic::AssertUnwindSafe;
use webp_difftest::real;

fn run(full: bool) {
    if real::test_data_dir().is_none() {
        return;
    }
    let images = real_images(if full { 160_000 } else { 40_000 });
    let sets = settings();
    let st = Stats::default();
    par(&images, |ii, img| {
        for (si, (sname, case)) in sets.iter().enumerate() {
            let default_case = sname == "lossy-q75-m4" || sname == "lossless-z6";
            if !full && !default_case && (si + ii) % 9 != 0 {
                continue;
            }
            let fmt = ((si + ii) % 4) as i32;
            let (px, stride) = convert(&img.rgba, img.w, fmt);
            let c = c_encode(&px, img.w, img.h, stride, fmt, case);
            let r = match guarded(AssertUnwindSafe(|| rs_encode(&px, img.w, img.h, stride, fmt, case))) {
                Ok(r) => r,
                Err(m) => {
                    st.fail(format!("{} {sname} fmt{fmt}: {m}", img.name));
                    continue;
                }
            };
            if c == r {
                st.ok();
                st.count(if c.result.is_ok() { "encoded by both" } else { "refused by both" });
            } else {
                st.fail(format!("{} {sname} fmt{fmt} {}x{}: {}", img.name, img.w, img.h, first_diff(&c, &r)));
            }
        }
    });
    st.finish(if full { "encode/library API real images (full)" } else { "encode/library API real images (fast)" });
}

#[test]
fn real_corpus_encode_api() {
    run(real::full());
}

#[test]
#[ignore]
fn real_corpus_encode_api_full() {
    run(true);
}
