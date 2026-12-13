//! Differential tests: `webp::enc::{backward_references, backward_references_cost}` against the original C
//! `backward_references_enc.c` / `backward_references_cost_enc.c` (flat shim shim_enc_vp8l_b_refs.c).
mod enc_vp8l_b_common;
use enc_vp8l_b_common::*;
use webp::enc::backward_references::*;
use webp::enc::backward_references_cost::vp8l_backward_references_trace_backwards;
use webp_difftest::Rng;

fn rust_hash_chain(img: &Img, quality: i32, low_effort: bool) -> (VP8LHashChain, EncProgress) {
    let mut hc = VP8LHashChain::default();
    assert!(vp8l_hash_chain_init(&mut hc, img.w * img.h));
    let mut pic = EncProgress::default();
    assert!(vp8l_hash_chain_fill(
        &mut hc, quality, &img.argb, img.w, img.h, low_effort, &mut pic, 100
    ));
    (hc, pic)
}

#[test]
fn enc_vp8l_b_hash_chain() {
    let mut cases = 0;
    for img in small_corpus() {
        for &q in &[0, 10, 25, 26, 50, 51, 75, 76, 100] {
            for le in [0, 1] {
                let n = (img.w * img.h) as usize;
                let mut c = vec![0u32; n];
                let mut cp = 0;
                let ok = unsafe {
                    shim_b_hash_chain(
                        img.argb.as_ptr(),
                        img.w,
                        img.h,
                        q,
                        le,
                        c.as_mut_ptr(),
                        &mut cp,
                    )
                };
                assert_eq!(ok, 1);
                let (hc, pic) = rust_hash_chain(&img, q, le == 1);
                assert_eq!(hc.offset_length, c, "{} q={q} le={le}", img.name);
                assert_eq!(pic.percent, cp, "{} q={q} le={le} percent", img.name);
                cases += 1;
            }
        }
    }
    println!("enc_vp8l_b_hash_chain: {cases} differential cases matched");
}

fn rust_refs(kind: i32, img: &Img, quality: i32, le: bool, cache_bits: i32) -> (Vec<u32>, i32) {
    let (hc, _) = rust_hash_chain(img, quality, le);
    let (w, h) = (img.w, img.h);
    let bs = (w * h - 1) / MAX_REFS_BLOCK_PER_IMAGE + 1;
    let mut r0 = VP8LBackwardRefs::new(bs);
    let mut r1 = VP8LBackwardRefs::new(bs);
    let mut hcb = VP8LHashChain::default();
    let mut extra = 0;
    let ok = match kind {
        0 => backward_references_rle(w, h, &img.argb, cache_bits, &mut r0),
        1 => backward_references_lz77(w, h, &img.argb, cache_bits, &hc, &mut r0),
        2 => {
            vp8l_hash_chain_init(&mut hcb, w * h)
                && backward_references_lz77_box(w, h, &img.argb, cache_bits, &hc, &mut hcb, &mut r0)
        }
        3 => {
            backward_references_lz77(w, h, &img.argb, 0, &hc, &mut r1)
                && vp8l_backward_references_trace_backwards(
                    w, h, &img.argb, cache_bits, &hc, &r1, &mut r0,
                )
        }
        4 => {
            let mut best = cache_bits;
            let ok = backward_references_lz77(w, h, &img.argb, 0, &hc, &mut r0)
                && calculate_best_cache_size(&img.argb, quality, &r0, &mut best);
            let ok = ok && (best <= 0 || backward_refs_with_local_cache(&img.argb, best, &mut r0));
            extra = best;
            ok
        }
        _ => {
            vp8l_hash_chain_init(&mut hcb, w * h)
                && backward_references_lz77_box(w, h, &img.argb, 0, &hc, &mut hcb, &mut r1)
                && vp8l_backward_references_trace_backwards(
                    w, h, &img.argb, cache_bits, &hcb, &r1, &mut r0,
                )
        }
    };
    assert!(ok);
    (dump_refs(&r0), extra)
}

#[test]
fn enc_vp8l_b_refs_stages() {
    let mut cases = 0;
    let (mut copies, mut cache_idx, mut lits) = (0usize, 0usize, 0usize);
    for img in small_corpus() {
        if img.w * img.h < 2 {
            continue;
        }
        let n = (img.w * img.h) as usize;
        for kind in 0..6 {
            for &(q, le) in &[(0, 1), (30, 0), (50, 0), (100, 0)] {
                for &cb in &[0, 1, 4, 10] {
                    let mut out = vec![0u32; 3 * n + 3];
                    let mut extra = 0i32;
                    let cn = unsafe {
                        shim_b_refs(
                            kind,
                            img.argb.as_ptr(),
                            img.w,
                            img.h,
                            q,
                            le,
                            cb,
                            out.as_mut_ptr(),
                            &mut extra,
                        )
                    };
                    assert!(cn >= 0);
                    out.truncate(3 * cn as usize);
                    let (r, rextra) = rust_refs(kind, &img, q, le == 1, cb);
                    assert_eq!(r, out, "{} kind={kind} q={q} le={le} cb={cb}", img.name);
                    for t in r.as_chunks::<3>().0 {
                        match t[0] as u8 {
                            K_COPY => copies += 1,
                            K_CACHE_IDX => cache_idx += 1,
                            _ => lits += 1,
                        }
                    }
                    if kind == 4 {
                        assert_eq!(
                            rextra, extra,
                            "{} kind=4 best cache bits q={q} cb={cb}",
                            img.name
                        );
                    }
                    cases += 1;
                }
            }
        }
    }
    println!("enc_vp8l_b_refs_stages: {cases} differential cases matched ({copies} copies, {cache_idx} cache refs, {lits} literals compared)");
    assert!(copies > 10_000 && cache_idx > 1_000);
}

#[test]
fn enc_vp8l_b_get_backward_references() {
    let mut cases = 0;
    let mut rng = Rng(0xbeef);
    let types = [1, 2, 4, 3, 5, 6, 7];
    for img in small_corpus() {
        if img.w * img.h < 2 {
            continue;
        }
        let n = (img.w * img.h) as usize;
        for _ in 0..14 {
            let q = [0, 20, 25, 26, 50, 75, 100][rng.range(7) as usize];
            let le = rng.range(5) == 0;
            let t = types[rng.range(7) as usize];
            let cbm = [0, 1, 3, 10][rng.range(4) as usize];
            let dnc = rng.range(2) == 1;

            let mut o0 = vec![0u32; 3 * n + 3];
            let mut o1 = vec![0u32; 3 * n + 3];
            let mut cn = [0i64; 2];
            let mut extra = [0i32; 2];
            let ok = unsafe {
                shim_b_get_backward_references(
                    img.argb.as_ptr(),
                    img.w,
                    img.h,
                    q,
                    le as i32,
                    t,
                    cbm,
                    dnc as i32,
                    o0.as_mut_ptr(),
                    o1.as_mut_ptr(),
                    cn.as_mut_ptr(),
                    extra.as_mut_ptr(),
                )
            };
            assert_eq!(ok, 1);
            o0.truncate(3 * cn[0] as usize);
            o1.truncate(3 * cn[1] as usize);

            let (hc, mut pic) = {
                let mut hc = VP8LHashChain::default();
                vp8l_hash_chain_init(&mut hc, img.w * img.h);
                let mut pic = EncProgress::default();
                assert!(vp8l_hash_chain_fill(
                    &mut hc, q, &img.argb, img.w, img.h, le, &mut pic, 20
                ));
                (hc, pic)
            };
            let bs = (img.w * img.h - 1) / MAX_REFS_BLOCK_PER_IMAGE + 1;
            let mut refs = vec![
                VP8LBackwardRefs::new(bs),
                VP8LBackwardRefs::new(bs),
                VP8LBackwardRefs::new(bs),
            ];
            let mut best = -123;
            assert!(vp8l_get_backward_references(
                img.w, img.h, &img.argb, q, le, t, cbm, dnc, &hc, &mut refs, &mut best, &mut pic,
                30
            ));
            let tag = format!("{} q={q} le={le} t={t} cbm={cbm} dnc={dnc}", img.name);
            assert_eq!(dump_refs(&refs[0]), o0, "{tag} refs[0]");
            if dnc {
                assert_eq!(dump_refs(&refs[1]), o1, "{tag} refs[1]");
            }
            assert_eq!(best, extra[0], "{tag} cache_bits_best");
            assert_eq!(pic.percent, extra[1], "{tag} percent");
            cases += 1;
        }
    }
    println!("enc_vp8l_b_get_backward_references: {cases} differential cases matched");
}
