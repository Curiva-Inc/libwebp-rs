// Port of extras/webp_quality.c and extras/quality_estimate.c.
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! `webp_quality`: estimates the quality factor a lossy WebP was encoded with.

use crate::util::read_file;
use crate::{err, out, Ctx};
use webp::dec::buffer::WebPBitstreamFeatures;
use webp::dec::webp::webp_get_features;
use webp::types::VP8StatusCode;

const INVALID_BIT_POS: u64 = 1u64 << 63;

// C: quality_estimate.c:GetBit
fn get_bit(data: &[u8], mut nb: usize, max_size: u64, bit_pos: &mut u64) -> u32 {
    let mut val = 0u32;
    if *bit_pos + nb as u64 <= 8 * max_size {
        while nb > 0 {
            nb -= 1;
            let p = *bit_pos;
            *bit_pos += 1;
            let bit = (data[(p >> 3) as usize] & (128 >> (p & 7))) != 0;
            val = (val << 1) | bit as u32;
        }
    } else {
        *bit_pos = INVALID_BIT_POS;
    }
    val
}

/// C: quality_estimate.c:VP8EstimateQuality.
pub fn vp8_estimate_quality(data: &[u8]) -> i32 {
    let size = data.len();
    let mut features = WebPBitstreamFeatures::default();
    if webp_get_features(data, &mut features) != VP8StatusCode::Ok {
        return -1;
    }
    if features.format == 2 {
        return 101;
    }
    if features.format == 0 || features.has_animation != 0 {
        return -1;
    }
    let mut pos = 0usize;
    let mut sig = 0u64;
    let mut found = false;
    while pos < size {
        sig = (sig >> 8) | ((data[pos] as u64) << 40);
        pos += 1;
        if (sig >> 24) == 0x2a019d {
            found = true;
            break;
        }
    }
    if !found || pos + 4 > size {
        return -1;
    }
    pos += 4;
    let mut bit_pos = pos as u64 * 8;
    let msize = size as u64;
    let mut q: i32 = -1;
    macro_rules! get_bit {
        ($n:expr) => {
            get_bit(data, $n, msize, &mut bit_pos)
        };
    }
    macro_rules! conditional_skip {
        ($n:expr) => {
            if get_bit!(1) != 0 {
                get_bit!($n)
            } else {
                0
            }
        };
    }
    get_bit!(2);
    if get_bit!(1) != 0 {
        let update_map = get_bit!(1);
        if get_bit!(1) != 0 {
            let absolute_delta = get_bit!(1);
            let mut qs = [0i32; 4];
            for v in qs.iter_mut() {
                if get_bit!(1) != 0 {
                    *v = get_bit!(7) as i32;
                    if get_bit!(1) != 0 {
                        *v = -*v;
                    }
                }
            }
            if absolute_delta != 0 {
                q = qs[0];
            }
            for _ in 0..4 {
                conditional_skip!(7);
            }
        }
        if update_map != 0 {
            for _ in 0..3 {
                conditional_skip!(8);
            }
        }
    }
    get_bit!(1 + 6 + 3);
    if get_bit!(1) != 0 && get_bit!(1) != 0 {
        for _ in 0..8 {
            conditional_skip!(6);
        }
    }
    get_bit!(2);
    {
        let base_q = get_bit!(7) as i32;
        for _ in 0..5 {
            conditional_skip!(5);
        }
        if q < 0 {
            q = base_q;
        }
    }
    if bit_pos == INVALID_BIT_POS {
        return -1;
    }
    q = (127 - q) * 100 / 127;
    if q < 80 {
        q = ((q as f64 / 80.).powf(1. / 0.38) * 80.) as i32;
    }
    q
}

/// C: webp_quality.c:main.
pub fn main(ctx: &mut Ctx, argv: &[String]) -> i32 {
    let mut quiet = false;
    let mut ok = true;
    for a in argv {
        if !ok {
            break;
        }
        if a == "-quiet" {
            quiet = true;
        } else if a == "-help" || a == "-h" {
            out!(ctx, "webp_quality [-h][-quiet] webp_files...\n");
            return 0;
        } else {
            let Some(data) = read_file(ctx, a) else {
                ok = false;
                break;
            };
            let q = vp8_estimate_quality(&data);
            if !quiet {
                out!(ctx, "[{}] ", a);
            }
            if q < 0 {
                err!(ctx, "Not a WebP file, or not a lossy WebP file.\n");
                ok = false;
            } else if !quiet {
                out!(ctx, "Estimated quality factor: {}\n", q);
            } else {
                out!(ctx, "{}\n", q);
            }
        }
    }
    if ok {
        0
    } else {
        1
    }
}
