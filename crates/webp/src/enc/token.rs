// Port of libwebp src/enc/token_enc.c
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! Paginated token buffer.
//!
//! A 'token' is a bit value associated with a probability, either fixed or a later-to-be-determined one after
//! statistics have been collected. For dynamic probabilities we record the slot id (`idx`) in the final
//! probability array.
//!
//! DEVIATION: C chains `VP8Tokens` pages through a `next` pointer and keeps a `tokens` cursor into the last
//! page; here `pages` is a `Vec<Vec<u16>>` (each page holds `page_size` tokens, filled from the end downwards
//! exactly like C), and the "current page" is `pages.last()`. The packed 16-bit token layout is bit-exact.
//! `VP8Residual` (enc/cost.rs) carries no `stats`, so `vp8_record_coeff_tokens` takes the
//! `proba.stats[coeff_type]` array explicitly.
#![allow(
    clippy::needless_range_loop,
    clippy::identity_op,
    clippy::manual_memcpy,
    clippy::manual_checked_ops
)]

use crate::dsp::cost::{vp8_bit_cost, NUM_BANDS, NUM_CTX, NUM_PROBAS, VP8_ENC_BANDS};
use crate::utils::bit_writer::VP8BitWriter;

use super::cost::VP8Residual;
use super::frame::{VP8_CAT3, VP8_CAT4, VP8_CAT5, VP8_CAT6};

/// C: `MIN_PAGE_SIZE` - minimum number of tokens per page.
const MIN_PAGE_SIZE: i32 = 8192;
/// C: `FIXED_PROBA_BIT`.
const FIXED_PROBA_BIT: u32 = 1 << 14;

/// C: `proba_t` stats array for one coefficient type (`StatsArray` entry of `VP8EncProba.stats[type]`).
pub type TypeStats = [[[u32; NUM_PROBAS]; NUM_CTX]; NUM_BANDS];

/// C: `VP8TBuffer`.
#[derive(Clone, Debug, Default)]
pub struct VP8TBuffer {
    /// Pages of `page_size` tokens each; tokens are written from the end of the last page downwards.
    pub pages: Vec<Vec<u16>>,
    /// How many free tokens are left before the (last) page is full.
    pub left: i32,
    /// Number of tokens per page.
    pub page_size: i32,
    /// True in case of malloc error.
    pub error: bool,
}

impl VP8TBuffer {
    /// C: `VP8TBufferInit`.
    pub fn init(page_size: i32) -> VP8TBuffer {
        VP8TBuffer {
            pages: Vec::new(),
            left: 0,
            page_size: if page_size < MIN_PAGE_SIZE {
                MIN_PAGE_SIZE
            } else {
                page_size
            },
            error: false,
        }
    }

    /// C: `VP8TBufferClear`.
    pub fn clear(&mut self) {
        let ps = self.page_size;
        *self = VP8TBuffer::init(ps);
    }

    /// C: `TBufferNewPage`. Returns false if an error is flagged.
    fn new_page(&mut self) -> bool {
        if self.error {
            return false;
        }
        self.pages.push(vec![0u16; self.page_size as usize]);
        self.left = self.page_size;
        true
    }
}

/// C: `VP8RecordStats` (cost_enc.h).
#[inline(always)]
fn record_stats(bit: i32, stats: &mut u32) -> i32 {
    let mut p = *stats;
    // An overflow is inbound; handled at 0xfffe0000 so that p + 1 can't overflow.
    if p >= 0xfffe_0000 {
        p = (p.wrapping_add(1) >> 1) & 0x7fff_7fff; // -> divide the stats by 2.
    }
    // record bit count (lower 16 bits) and increment total count (upper 16 bits).
    p = p.wrapping_add(0x0001_0000 + bit as u32);
    *stats = p;
    bit
}

/// C: `TOKEN_ID` macro.
#[inline(always)]
fn token_id(t: usize, b: usize, ctx: usize) -> u32 {
    (NUM_PROBAS * (ctx + NUM_CTX * (b + NUM_BANDS * t))) as u32
}

/// C: `AddToken`.
#[inline(always)]
fn add_token(b: &mut VP8TBuffer, bit: u32, proba_idx: u32, stats: &mut u32) -> u32 {
    debug_assert!(proba_idx < FIXED_PROBA_BIT);
    debug_assert!(bit <= 1);
    if b.left > 0 || b.new_page() {
        b.left -= 1;
        let slot = b.left as usize;
        let page = b.pages.last_mut().unwrap();
        page[slot] = ((bit << 15) | proba_idx) as u16;
    }
    record_stats(bit as i32, stats);
    bit
}

/// C: `AddConstantToken`.
#[inline(always)]
fn add_constant_token(b: &mut VP8TBuffer, bit: u32, proba: u32) {
    debug_assert!(proba < 256);
    debug_assert!(bit <= 1);
    if b.left > 0 || b.new_page() {
        b.left -= 1;
        let slot = b.left as usize;
        let page = b.pages.last_mut().unwrap();
        page[slot] = ((bit << 15) | FIXED_PROBA_BIT | proba) as u16;
    }
}

/// C: `VP8RecordCoeffTokens`. `stats` is `proba.stats[res.coeff_type]`.
pub fn vp8_record_coeff_tokens(
    ctx: usize,
    res: &VP8Residual,
    stats: &mut TypeStats,
    tokens: &mut VP8TBuffer,
) -> i32 {
    let coeffs = &res.coeffs;
    let coeff_type = res.coeff_type as usize;
    let last = res.last;
    let mut n = res.first as usize;
    let mut base_id = token_id(coeff_type, n, ctx);
    // should be stats[VP8EncBands[n]], but it's equivalent for n=0 or 1
    let (mut sb, mut sc) = (n, ctx);
    if add_token(tokens, (last >= 0) as u32, base_id, &mut stats[sb][sc][0]) == 0 {
        return 0;
    }

    while n < 16 {
        let c = coeffs[n] as i32;
        n += 1;
        let sign = (c < 0) as u32;
        let v: u32 = if c < 0 {
            c.wrapping_neg() as u32
        } else {
            c as u32
        };
        if add_token(tokens, (v != 0) as u32, base_id + 1, &mut stats[sb][sc][1]) == 0 {
            let band = VP8_ENC_BANDS[n] as usize;
            base_id = token_id(coeff_type, band, 0); // ctx=0
            sb = band;
            sc = 0;
            continue;
        }
        if add_token(tokens, (v > 1) as u32, base_id + 2, &mut stats[sb][sc][2]) == 0 {
            let band = VP8_ENC_BANDS[n] as usize;
            base_id = token_id(coeff_type, band, 1); // ctx=1
            sb = band;
            sc = 1;
        } else {
            if add_token(tokens, (v > 4) as u32, base_id + 3, &mut stats[sb][sc][3]) == 0 {
                if add_token(tokens, (v != 2) as u32, base_id + 4, &mut stats[sb][sc][4]) != 0 {
                    add_token(tokens, (v == 4) as u32, base_id + 5, &mut stats[sb][sc][5]);
                }
            } else if add_token(tokens, (v > 10) as u32, base_id + 6, &mut stats[sb][sc][6]) == 0 {
                if add_token(tokens, (v > 6) as u32, base_id + 7, &mut stats[sb][sc][7]) == 0 {
                    add_constant_token(tokens, (v == 6) as u32, 159);
                } else {
                    add_constant_token(tokens, (v >= 9) as u32, 165);
                    add_constant_token(tokens, (v & 1 == 0) as u32, 145);
                }
            } else {
                let mut mask: i32;
                let tab: &[u8];
                let mut residue = v.wrapping_sub(3);
                if residue < (8 << 1) {
                    // VP8Cat3  (3b)
                    add_token(tokens, 0, base_id + 8, &mut stats[sb][sc][8]);
                    add_token(tokens, 0, base_id + 9, &mut stats[sb][sc][9]);
                    residue -= 8 << 0;
                    mask = 1 << 2;
                    tab = &VP8_CAT3;
                } else if residue < (8 << 2) {
                    // VP8Cat4  (4b)
                    add_token(tokens, 0, base_id + 8, &mut stats[sb][sc][8]);
                    add_token(tokens, 1, base_id + 9, &mut stats[sb][sc][9]);
                    residue -= 8 << 1;
                    mask = 1 << 3;
                    tab = &VP8_CAT4;
                } else if residue < (8 << 3) {
                    // VP8Cat5  (5b)
                    add_token(tokens, 1, base_id + 8, &mut stats[sb][sc][8]);
                    add_token(tokens, 0, base_id + 10, &mut stats[sb][sc][10]);
                    residue -= 8 << 2;
                    mask = 1 << 4;
                    tab = &VP8_CAT5;
                } else {
                    // VP8Cat6 (11b)
                    add_token(tokens, 1, base_id + 8, &mut stats[sb][sc][8]);
                    add_token(tokens, 1, base_id + 10, &mut stats[sb][sc][10]);
                    residue -= 8 << 3;
                    mask = 1 << 10;
                    tab = &VP8_CAT6;
                }
                let mut ti = 0usize;
                while mask != 0 {
                    add_constant_token(tokens, (residue & mask as u32 != 0) as u32, tab[ti] as u32);
                    ti += 1;
                    mask >>= 1;
                }
            }
            let band = VP8_ENC_BANDS[n] as usize;
            base_id = token_id(coeff_type, band, 2); // ctx=2
            sb = band;
            sc = 2;
        }
        add_constant_token(tokens, sign, 128);
        if n == 16
            || add_token(
                tokens,
                (n as i32 <= last) as u32,
                base_id,
                &mut stats[sb][sc][0],
            ) == 0
        {
            return 1; // EOB
        }
    }
    1
}

// C: VP8EmitTokens - final coding pass, with known probabilities. `probas` is the flattened
// `proba.coeffs[NUM_TYPES][NUM_BANDS][NUM_CTX][NUM_PROBAS]` array (see [`flatten_coeffs`]).
pub fn vp8_emit_tokens(
    b: &mut VP8TBuffer,
    bw: &mut VP8BitWriter,
    probas: &[u8],
    final_pass: bool,
) -> i32 {
    debug_assert!(!b.error);
    let np = b.pages.len();
    for (pi, page) in b.pages.iter().enumerate() {
        let n_stop = if pi + 1 == np { b.left } else { 0 } as usize;
        let mut n = b.page_size as usize;
        while n > n_stop {
            n -= 1;
            let token = page[n] as u32;
            let bit = ((token >> 15) & 1) as i32;
            if token & FIXED_PROBA_BIT != 0 {
                bw.put_bit(bit, (token & 0xff) as i32); // constant proba
            } else {
                bw.put_bit(bit, probas[(token & 0x3fff) as usize] as i32);
            }
        }
    }
    if final_pass {
        b.pages = Vec::new();
    }
    1
}

/// C: `VP8EstimateTokenSize`.
pub fn vp8_estimate_token_size(b: &VP8TBuffer, probas: &[u8]) -> usize {
    let mut size = 0usize;
    debug_assert!(!b.error);
    let np = b.pages.len();
    for (pi, page) in b.pages.iter().enumerate() {
        let n_stop = if pi + 1 == np { b.left } else { 0 } as usize;
        let mut n = b.page_size as usize;
        while n > n_stop {
            n -= 1;
            let token = page[n] as u32;
            let bit = ((token >> 15) & 1) as i32;
            if token & FIXED_PROBA_BIT != 0 {
                size += vp8_bit_cost(bit, (token & 0xff) as u8) as usize;
            } else {
                size += vp8_bit_cost(bit, probas[(token & 0x3fff) as usize]) as usize;
            }
        }
    }
    size
}

/// Flattens `proba.coeffs[t][b][c][p]` into the `uint8_t* probas` view used by `VP8EmitTokens`.
pub fn flatten_coeffs(coeffs: &[[[[u8; NUM_PROBAS]; NUM_CTX]; NUM_BANDS]; 4]) -> Vec<u8> {
    let mut v = Vec::with_capacity(4 * NUM_BANDS * NUM_CTX * NUM_PROBAS);
    for t in coeffs.iter() {
        for b in t.iter() {
            for c in b.iter() {
                v.extend_from_slice(c);
            }
        }
    }
    v
}
