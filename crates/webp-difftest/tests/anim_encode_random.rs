//! Differential tests of `webp::mux::anim_encode` (WebPAnimEncoder) against the original C library: random
//! animations (shifting patches, transparent regions, identical frames, noise, tiny and large canvases, lossy and
//! lossless configs, kmin/kmax variants, minimize_size/allow_mixed, bad timestamps, NULL final frame, ...) are
//! run through the port and the oracle; every status code, frame error code, error string and assembled byte
//! must match.
mod anim_encode_common;
use anim_encode_common::*;

/// Parses the ANMF chunks of an assembled animation: (frames, dispose-to-background, no-blend, full-canvas).
fn anmf_stats(a: &[u8], cw: i32, ch: i32) -> (usize, usize, usize, usize) {
    let (mut n, mut bg, mut nb, mut full) = (0, 0, 0, 0);
    let mut i = 12;
    while i + 8 <= a.len() {
        let size = u32::from_le_bytes([a[i + 4], a[i + 5], a[i + 6], a[i + 7]]) as usize;
        if &a[i..i + 4] == b"ANMF" && size >= 16 && i + 8 + 16 <= a.len() {
            let p = &a[i + 8..];
            let le24 =
                |o: usize| (p[o] as i32) | ((p[o + 1] as i32) << 8) | ((p[o + 2] as i32) << 16);
            let (fw, fh) = (le24(6) + 1, le24(9) + 1);
            let fl = p[15];
            n += 1;
            bg += (fl & 1) as usize;
            nb += ((fl >> 1) & 1) as usize;
            full += (fw == cw && fh == ch) as usize;
        }
        i += 8 + size + (size & 1);
    }
    (n, bg, nb, full)
}

#[derive(Default)]
struct Stats {
    asm: usize,
    animated: usize,
    single: usize,
    mixed: usize,
    alpha: usize,
    frames: usize,
    bg: usize,
    noblend: usize,
    full: usize,
    add_fail: usize,
    add_ok: usize,
    reasons: std::collections::BTreeMap<String, usize>,
}

fn run_range(lo: u64, hi: u64) -> Stats {
    let mut st = Stats::default();
    for seed in lo..hi {
        let s = gen_script(seed);
        let rs = run_rust(&s);
        let c = run_c(&s);
        assert!(
            rs == c,
            "anim script seed {seed} ({}x{} kmin {} kmax {} minimize {} mixed {}): {}",
            s.w,
            s.h,
            s.kmin,
            s.kmax,
            s.minimize_size,
            s.allow_mixed,
            first_diff(&rs, &c)
        );
        for a in assembled(&rs) {
            st.asm += 1;
            let has = |t: &[u8; 4]| a.windows(4).any(|w| w == t);
            if has(b"ANMF") {
                st.animated += 1;
                let (n, bg, nb, full) = anmf_stats(a, s.w, s.h);
                st.frames += n;
                st.bg += bg;
                st.noblend += nb;
                st.full += full;
            } else {
                st.single += 1;
            }
            st.mixed += (has(b"VP8L") && (has(b"VP8 ") || has(b"VP8X") && has(b"ALPH"))) as usize;
            st.alpha += has(b"ALPH") as usize;
        }
        for e in error_strings(&s, &rs) {
            *st.reasons.entry(e).or_default() += 1;
        }
        // groups of 3 words per op after the 2 header words
        for g in rs.words[2..].chunks(3) {
            if g.len() == 3 && g[2] >= 0 {
                if g[0] == 1 {
                    st.add_ok += 1
                } else {
                    st.add_fail += 1
                }
            }
        }
    }
    eprintln!(
        "anim_encode_random[{lo}..{hi}): {} differential cases matched; successful assemblies={} (animated={} \
         single-image={} lossless+lossy-mixed={} alpha-plane={}); ANMF frames={} dispose-bg={} no-blend={} full-canvas={}; \
         op statuses ok={} failed={}",
        hi - lo, st.asm, st.animated, st.single, st.mixed, st.alpha, st.frames, st.bg, st.noblend, st.full,
        st.add_ok, st.add_fail
    );
    eprintln!("  failure reasons: {:?}", st.reasons);
    st
}

fn check_coverage(st: &Stats) {
    assert!(
        st.animated > 100 && st.single > 10 && st.alpha > 30,
        "weak coverage: assemblies"
    );
    assert!(
        st.bg > 20 && st.noblend > 50 && st.full > 100,
        "weak coverage: frame kinds"
    );
    assert!(
        st.add_fail > 3 && st.add_ok > 500,
        "weak coverage: statuses"
    );
}

#[test]
fn anim_encode_random_a() {
    let st = run_range(0, 700);
    check_coverage(&st);
}
#[test]
fn anim_encode_random_b() {
    let st = run_range(700, 1400);
    check_coverage(&st);
}
#[test]
fn anim_encode_random_c() {
    let st = run_range(1400, 2100);
    check_coverage(&st);
}
#[test]
fn anim_encode_random_d() {
    let st = run_range(2100, 2800);
    check_coverage(&st);
}
