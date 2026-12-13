//! Shared helpers of the `enc_vp8l_b_*` differential tests.
#![allow(dead_code)]
use webp::enc::backward_references::VP8LBackwardRefs;
use webp::enc::histogram::{vp8l_histogram_num_codes, VP8LHistogram};
use webp_difftest::{image, Alpha, Kind, Rng, ALPHAS, KINDS};
use webp_oracle as _;

extern "C" {
    pub fn shim_b_hash_chain(
        argb: *const u32,
        xsize: i32,
        ysize: i32,
        quality: i32,
        low_effort: i32,
        out: *mut u32,
        out_percent: *mut i32,
    ) -> i32;
    pub fn shim_b_refs(
        kind: i32,
        argb: *const u32,
        xsize: i32,
        ysize: i32,
        quality: i32,
        low_effort: i32,
        cache_bits: i32,
        out: *mut u32,
        extra: *mut i32,
    ) -> i64;
    pub fn shim_b_get_backward_references(
        argb: *const u32,
        xsize: i32,
        ysize: i32,
        quality: i32,
        low_effort: i32,
        lz77_types: i32,
        cache_bits_max: i32,
        do_no_cache: i32,
        out0: *mut u32,
        out1: *mut u32,
        n: *mut i64,
        extra: *mut i32,
    ) -> i32;
    pub fn shim_b_histogram_from_refs(
        argb: *const u32,
        xsize: i32,
        ysize: i32,
        quality: i32,
        cache_bits: i32,
        out: *mut u32,
        est: *mut u64,
    ) -> i64;
    pub fn shim_b_bits_entropy(a: *const u32, n: i32) -> u64;
    pub fn shim_b_histo_symbols(
        argb: *const u32,
        xsize: i32,
        ysize: i32,
        quality: i32,
        low_effort: i32,
        histogram_bits: i32,
        cache_bits: i32,
        symbols: *mut u32,
        out: *mut u32,
        n_out: *mut i64,
        extra: *mut i32,
    ) -> i32;
}

pub struct Img {
    pub name: String,
    pub w: i32,
    pub h: i32,
    pub argb: Vec<u32>,
}

pub fn to_argb(rgba: &[u8]) -> Vec<u32> {
    rgba.as_chunks::<4>()
        .0
        .iter()
        .map(|p| ((p[3] as u32) << 24) | ((p[0] as u32) << 16) | ((p[1] as u32) << 8) | p[2] as u32)
        .collect()
}

pub fn corpus_img(kind: Kind, alpha: Alpha, w: usize, h: usize, seed: u64) -> Img {
    Img {
        name: format!("{kind:?}/{alpha:?}/{w}x{h}/s{seed}"),
        w: w as i32,
        h: h as i32,
        argb: to_argb(&image(kind, alpha, w, h, seed)),
    }
}

/// Random data with controlled repetition (`ncolors` distinct values, `run` max run length).
pub fn random_img(w: usize, h: usize, ncolors: u32, run: u32, seed: u64) -> Img {
    let mut r = Rng(seed | 1);
    let pal: Vec<u32> = (0..ncolors).map(|_| r.next() as u32).collect();
    let mut v = Vec::with_capacity(w * h);
    while v.len() < w * h {
        let c = pal[r.range(ncolors) as usize];
        let n = 1 + r.range(run) as usize;
        for _ in 0..n {
            if v.len() < w * h {
                v.push(c);
            }
        }
    }
    Img {
        name: format!("random/{w}x{h}/c{ncolors}/r{run}/s{seed}"),
        w: w as i32,
        h: h as i32,
        argb: v,
    }
}

/// Small images (<= ~64x64): every kind x alpha at a few shapes, plus degenerate / random shapes.
pub fn small_corpus() -> Vec<Img> {
    let mut v = Vec::new();
    let shapes = [
        (1usize, 1usize),
        (2, 1),
        (1, 7),
        (9, 1),
        (1, 40),
        (3, 3),
        (17, 13),
        (37, 19),
        (48, 48),
    ];
    for (si, &(w, h)) in shapes.iter().enumerate() {
        for (ki, &k) in KINDS.iter().enumerate() {
            let a = ALPHAS[(si + ki) % 4];
            v.push(corpus_img(k, a, w, h, (si * 16 + ki) as u64 + 1));
        }
    }
    for (i, &(w, h, nc, run)) in [
        (64usize, 64usize, 3u32, 9u32),
        (100, 5, 2, 40),
        (5, 100, 4, 3),
        (33, 33, 50, 2),
        (61, 29, 6, 300),
    ]
    .iter()
    .enumerate()
    {
        v.push(random_img(w, h, nc, run, 100 + i as u64));
    }
    // Flat images long enough to exceed MAX_LENGTH (4095) matches.
    v.push(corpus_img(Kind::Flat, Alpha::Opaque, 150, 40, 1));
    v.push(random_img(170, 30, 1, 1, 7));
    v
}

pub fn dump_refs(refs: &VP8LBackwardRefs) -> Vec<u32> {
    let mut o = Vec::new();
    for v in refs.iter() {
        o.push(v.mode as u32);
        o.push(v.len as u32);
        o.push(v.argb_or_distance);
    }
    o
}

pub fn dump_histo(h: &VP8LHistogram, out: &mut Vec<u32>) {
    let nl = vp8l_histogram_num_codes(h.palette_code_bits) as usize;
    out.extend_from_slice(&h.literal[..nl]);
    out.extend_from_slice(&h.red);
    out.extend_from_slice(&h.blue);
    out.extend_from_slice(&h.alpha);
    out.extend_from_slice(&h.distance);
    out.push(h.bit_cost as u32);
    out.push((h.bit_cost >> 32) as u32);
    for c in h.costs {
        out.push(c as u32);
        out.push((c >> 32) as u32);
    }
    for t in h.trivial_symbol {
        out.push(t as u32);
    }
    for u in h.is_used {
        out.push(u as u32);
    }
}
