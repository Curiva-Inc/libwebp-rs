//! Differential tests of `webp::mux::{muxinternal,muxread,muxedit}` against the original C mux: random op
//! scripts (set image / push frame / set chunk / canvas / anim / assemble / get ...) run through the port
//! and through `shim_mux_run` (crates/webp-oracle/c/shim_mux.c); every result code, probed mux state and
//! emitted byte must match.
mod mux_common;
use mux_common::*;
use webp_oracle as _;

#[test]
fn mux_random_scripts_match_c() {
    let imgs = small_images(61, 6000);
    assert!(imgs.len() >= 20, "corpus too small: {}", imgs.len());
    assert!(imgs.iter().any(|i| i.alph.is_some()), "no alpha image in corpus");
    let cases = 2500;
    let (mut n_asm, mut n_anim, mut n_alpha, mut n_icc, mut n_exif, mut n_xmp, mut n_unknown, mut n_simple) =
        (0usize, 0usize, 0usize, 0usize, 0usize, 0usize, 0usize, 0usize);
    for seed in 0..cases as u64 {
        let (ops, blob) = gen_script(seed, &imgs);
        let rs = run_rust(&ops, &blob);
        let c = run_c(&ops, &blob);
        assert!(rs == c, "script seed {seed}: {}\nops: {:?}", first_diff(&rs, &c), ops);
        for f in &rs.assembled {
            n_asm += 1;
            let has = |t: &[u8; 4]| f.windows(4).any(|w| w == t);
            if f.len() > 20 && &f[12..16] == b"VP8X" {
                let fl = f[20];
                n_anim += (fl & 2 != 0) as usize;
                n_xmp += (fl & 4 != 0) as usize;
                n_exif += (fl & 8 != 0) as usize;
                n_alpha += (fl & 16 != 0) as usize;
                n_icc += (fl & 32 != 0) as usize;
            } else {
                n_simple += 1;
            }
            n_unknown += has(b"ABCD") as usize;
        }
    }
    eprintln!(
        "mux_random_scripts: {cases} differential cases matched; successful assemblies={n_asm} (simple={n_simple} \
         anim={n_anim} alpha={n_alpha} iccp={n_icc} exif={n_exif} xmp={n_xmp} unknown-chunk={n_unknown})"
    );
    assert!(n_asm > 100 && n_anim > 20 && n_alpha > 10 && n_icc > 10 && n_simple > 10, "weak coverage");
}
