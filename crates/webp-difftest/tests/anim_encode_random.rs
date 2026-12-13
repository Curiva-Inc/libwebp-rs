//! Differential tests of `webp::mux::anim_encode` (WebPAnimEncoder) against the original C library: random
//! animations (shifting patches, transparent regions, identical frames, noise, tiny and large canvases, lossy and
//! lossless configs, kmin/kmax variants, minimize_size/allow_mixed, bad timestamps, NULL final frame, ...) are
//! run through the port and the oracle; every status code, frame error code, error string and assembled byte
//! must match.
mod anim_encode_common;
use anim_encode_common::*;

fn run_range(lo: u64, hi: u64) {
    let (mut n_asm, mut n_multi, mut n_single, mut n_fail, mut n_mixed, mut n_alpha) = (0usize, 0usize, 0usize, 0usize, 0usize, 0usize);
    for seed in lo..hi {
        let s = gen_script(seed);
        let rs = run_rust(&s);
        let c = run_c(&s);
        assert!(
            rs == c,
            "anim script seed {seed} ({}x{} kmin {} kmax {} minimize {} mixed {}): {}",
            s.w, s.h, s.kmin, s.kmax, s.minimize_size, s.allow_mixed, first_diff(&rs, &c)
        );
        for a in assembled(&rs) {
            n_asm += 1;
            let has = |t: &[u8; 4]| a.windows(4).any(|w| w == t);
            if has(b"ANMF") {
                n_multi += 1;
            } else {
                n_single += 1;
            }
            n_mixed += (has(b"VP8L") && has(b"VP8 ")) as usize;
            n_alpha += has(b"ALPH") as usize;
        }
        n_fail += rs.words.chunks(1).filter(|w| w[0] == 0).count().min(1);
    }
    eprintln!(
        "anim_encode_random[{lo}..{hi}): {} differential cases matched; successful assemblies={n_asm} \
         (animated={n_multi} single-image={n_single} lossy+lossless-mixed={n_mixed} alpha-plane={n_alpha}) cases-with-failure-status={n_fail}",
        hi - lo
    );
}

#[test]
fn anim_encode_random_a() {
    run_range(0, 150);
}
#[test]
fn anim_encode_random_b() {
    run_range(150, 300);
}
#[test]
fn anim_encode_random_c() {
    run_range(300, 450);
}
#[test]
fn anim_encode_random_d() {
    run_range(450, 600);
}
