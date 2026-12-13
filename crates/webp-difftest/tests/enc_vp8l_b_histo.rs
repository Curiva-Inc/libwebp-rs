//! Differential tests: `webp::enc::histogram` against the original C `histogram_enc.c`
//! (flat shim shim_enc_vp8l_b_refs.c).
mod enc_vp8l_b_common;
use enc_vp8l_b_common::*;
use webp::enc::backward_references::*;
use webp::enc::histogram::*;
use webp_difftest::{Alpha, Kind, Rng};

#[test]
fn enc_vp8l_b_bits_entropy() {
    let mut rng = Rng(0x1234);
    let mut cases = 0;
    for n in [1usize, 2, 5, 40, 256, 280, 1304] {
        for density in [1u32, 2, 3, 4, 5, 10, 100] {
            for scale in [1u32, 7, 300, 100_000, 5_000_000] {
                for _ in 0..30 {
                    let a: Vec<u32> = (0..n)
                        .map(|_| {
                            if rng.range(density) == 0 {
                                rng.range(scale) + 1
                            } else {
                                0
                            }
                        })
                        .collect();
                    let c = unsafe { shim_b_bits_entropy(a.as_ptr(), n as i32) };
                    assert_eq!(vp8l_bits_entropy(&a, n as i32), c, "n={n} {a:?}");
                    cases += 1;
                }
            }
        }
    }
    println!("enc_vp8l_b_bits_entropy: {cases} differential cases matched");
}

fn lz77_refs(img: &Img, quality: i32, le: bool, cache_bits: i32) -> VP8LBackwardRefs {
    let mut hc = VP8LHashChain::default();
    assert!(vp8l_hash_chain_init(&mut hc, img.w * img.h));
    let mut pic = EncProgress::default();
    assert!(vp8l_hash_chain_fill(
        &mut hc, quality, &img.argb, img.w, img.h, le, &mut pic, 100
    ));
    let mut r = VP8LBackwardRefs::new((img.w * img.h - 1) / MAX_REFS_BLOCK_PER_IMAGE + 1);
    assert!(backward_references_lz77(
        img.w, img.h, &img.argb, cache_bits, &hc, &mut r
    ));
    r
}

#[test]
fn enc_vp8l_b_histogram_from_refs() {
    let mut cases = 0;
    for img in small_corpus() {
        if img.w * img.h < 2 {
            continue;
        }
        for &q in &[10, 60, 100] {
            for &cb in &[0, 1, 5, 10] {
                let mut out = vec![0u32; 4096];
                let mut est = [0u64; 1];
                let n = unsafe {
                    shim_b_histogram_from_refs(
                        img.argb.as_ptr(),
                        img.w,
                        img.h,
                        q,
                        cb,
                        out.as_mut_ptr(),
                        est.as_mut_ptr(),
                    )
                };
                assert!(n > 0);
                out.truncate(n as usize);
                let refs = lz77_refs(&img, q, false, cb);
                let mut h = vp8l_allocate_histogram(cb);
                vp8l_histogram_create(&mut h, &refs, cb);
                let mut r = Vec::new();
                dump_histo(&h, &mut r);
                assert_eq!(r, out, "{} q={q} cb={cb}", img.name);
                assert_eq!(
                    vp8l_histogram_estimate_bits(&h),
                    est[0],
                    "{} q={q} cb={cb} estimate",
                    img.name
                );
                cases += 1;
            }
        }
    }
    println!("enc_vp8l_b_histogram_from_refs: {cases} differential cases matched");
}

fn big_corpus() -> Vec<Img> {
    let mut v = Vec::new();
    let kinds = [
        Kind::Photo,
        Kind::Blocks,
        Kind::Text,
        Kind::Gradient,
        Kind::Palette200,
        Kind::Noise,
        Kind::Checker,
    ];
    let shapes = [
        (37usize, 19usize),
        (64, 64),
        (130, 33),
        (200, 100),
        (256, 128),
        (97, 211),
    ];
    for (si, &(w, h)) in shapes.iter().enumerate() {
        for (ki, &k) in kinds.iter().enumerate() {
            let a = [Alpha::Opaque, Alpha::Noisy, Alpha::Binary][(si + ki) % 3];
            v.push(corpus_img(k, a, w, h, (si * 8 + ki) as u64 + 3));
        }
    }
    v.push(random_img(160, 90, 4, 20, 55));
    v.push(random_img(300, 40, 40, 6, 56));
    v
}

#[test]
fn enc_vp8l_b_histo_image_symbols() {
    let mut cases = 0;
    let mut rng = Rng(0xfeed);
    let (mut multi, mut single, mut combos_big) = (0, 0, 0);
    for img in big_corpus() {
        for _ in 0..30 {
            let q = [0, 10, 25, 30, 50, 51, 75, 89, 90, 99, 100][rng.range(11) as usize];
            let le = rng.range(4) == 0;
            let hb = [2, 3, 4, 5, 6, 9][rng.range(6) as usize];
            let cb = [0, 3, 10][rng.range(3) as usize];
            let hx = ((img.w + (1 << hb) - 1) >> hb) as usize;
            let hy = ((img.h + (1 << hb) - 1) >> hb) as usize;
            let mut csym = vec![0xdead_beefu32; hx * hy];
            let nc = 1304 + 768 + 100;
            let mut cout = vec![0u32; nc * hx * hy + 16];
            let mut cn = 0i64;
            let mut extra = [0i32; 1];
            let csize = unsafe {
                shim_b_histo_symbols(
                    img.argb.as_ptr(),
                    img.w,
                    img.h,
                    q,
                    le as i32,
                    hb,
                    cb,
                    csym.as_mut_ptr(),
                    cout.as_mut_ptr(),
                    &mut cn,
                    extra.as_mut_ptr(),
                )
            };
            assert!(csize > 0);
            cout.truncate(cn as usize);

            let refs = lz77_refs(&img, q, le, cb);
            let mut rsym = vec![0xdead_beefu32; hx * hy];
            let mut set = None;
            let mut pic = EncProgress::default();
            assert!(vp8l_get_histo_image_symbols(
                img.w, img.h, &refs, q, le, hb, cb, &mut set, &mut rsym, &mut pic, 40
            ));
            let set = set.unwrap();
            let tag = format!("{} q={q} le={le} hb={hb} cb={cb}", img.name);
            assert_eq!(set.size, csize, "{tag} size");
            let mut rout = Vec::new();
            for i in 0..set.size as usize {
                dump_histo(&set.histograms[i], &mut rout);
            }
            assert_eq!(rsym, csym, "{tag} symbols");
            assert_eq!(rout, cout, "{tag} histograms");
            assert_eq!(pic.percent, extra[0], "{tag} percent");
            if csize > 1 {
                multi += 1
            } else {
                single += 1
            }
            if hx * hy > 200 {
                combos_big += 1
            }
            cases += 1;
        }
    }
    println!(
        "enc_vp8l_b_histo_image_symbols: {cases} differential cases matched ({multi} multi-cluster, {single} single-cluster, {combos_big} with >200 tiles)"
    );
}

extern "C" {
    fn shim_b_histo_stage(
        refs: *const u32,
        n: i64,
        xsize: i32,
        ysize: i32,
        hb: i32,
        cb: i32,
        min_cluster: i32,
        out: *mut u64,
    ) -> i32;
}

#[test]
fn enc_vp8l_b_histo_stages() {
    let mut rng = Rng(0x77);
    let mut cases = 0;
    for img in big_corpus() {
        for _ in 0..8 {
            let hb = [2, 3, 4, 5, 6][rng.range(5) as usize];
            let cb = [0, 3, 10][rng.range(3) as usize];
            let minc = [1, 2, 4, 10, 40][rng.range(5) as usize];
            let refs = lz77_refs(&img, 50, false, cb);
            let dump = dump_refs(&refs);
            let hx = ((img.w + (1 << hb) - 1) >> hb) as usize;
            let hy = ((img.h + (1 << hb) - 1) >> hb) as usize;
            let mut out = vec![0u64; 2 * (4 + hx * hy + 4)];
            let ok = unsafe {
                shim_b_histo_stage(
                    dump.as_ptr(),
                    (dump.len() / 3) as i64,
                    img.w,
                    img.h,
                    hb,
                    cb,
                    minc,
                    out.as_mut_ptr(),
                )
            };
            assert_eq!(ok, 1);
            let mut set = vp8l_allocate_histogram_set((hx * hy) as i32, cb);
            histogram_build(img.w, hb, &refs, &mut set);
            histogram_analyze_in_place(&mut set);
            let tag = format!("{} hb={hb} cb={cb} minc={minc}", img.name);
            assert_eq!(set.size as u64, out[0], "{tag} after analyze");
            for i in 0..set.size as usize {
                assert_eq!(
                    set.histograms[i].bit_cost,
                    out[4 + hx * hy + 4 + i],
                    "{tag} analyze bit_cost[{i}]"
                );
            }
            let (ok, do_greedy) = histogram_combine_stochastic(&mut set, minc);
            assert!(ok);
            assert_eq!(set.size as u64, out[1], "{tag} after stochastic");
            assert_eq!(do_greedy as u64, out[2], "{tag} do_greedy");
            if do_greedy {
                histogram_combine_greedy(&mut set);
            }
            assert_eq!(set.size as u64, out[3], "{tag} after greedy");
            for i in 0..set.size as usize {
                assert_eq!(
                    set.histograms[i].bit_cost,
                    out[4 + i],
                    "{tag} bit_cost[{i}]"
                );
            }
            cases += 1;
        }
    }
    println!("enc_vp8l_b_histo_stages: {cases} differential cases matched");
}
