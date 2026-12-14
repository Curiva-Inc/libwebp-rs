//! Instruction-level check of the Rust MSA model (`webp::dsp::msa`, `webp::dsp::msa_macro`) against the REAL MSA
//! instructions: the C handlers in `crates/webp-difftest/mips/g_msa_core.c` execute one `__msa_*` intrinsic (or one
//! `msa_macro.h` macro) of the original libwebp headers on operand registers taken from the case buffer, under
//! qemu-user (CPU P5600), and the Rust model is run on the same operands. 2048 or more random + extreme operand sets
//! per intrinsic/macro (all-0x00/0xff/0x7f/0x80 registers, saturation boundaries, lane extremes of every width, every
//! legal immediate / element index).
//!
//! Run: `cargo test -p webp-difftest --release --features mips-oracle --test mips_msa_core`
#![cfg(feature = "mips-oracle")]
mod mips_common;
use mips_common::*;
use webp::dsp::msa::*;

/// Slots of the case buffer (see g_msa_core.c): operands 0..3, result 3.
const SLOT: usize = 16;
const BUF: usize = 64;

fn lane_extreme(rng: &mut Rng, w: usize) -> Vec<u8> {
    let mut b = vec![0u8; w];
    match rng.below(10) {
        0 => {}
        1 => b[0] = 1,
        2 => b.iter_mut().for_each(|x| *x = 0xff),
        3 => {
            b.iter_mut().for_each(|x| *x = 0xff);
            b[w - 1] = 0x7f;
        }
        4 => b[w - 1] = 0x80,
        5 => {
            b.iter_mut().for_each(|x| *x = 0xff);
            b[w - 1] = 0x7f;
            b[0] = 0xfe;
        }
        6 => {
            b[w - 1] = 0x80;
            b[0] = 1;
        }
        _ => b.iter_mut().for_each(|x| *x = rng.next() as u8),
    }
    b
}

/// One random 128-bit operand: biased bytes, lane extremes of a random width, constant registers, uniform bytes.
fn rand_vec(rng: &mut Rng) -> [u8; 16] {
    let mut v = [0u8; 16];
    match rng.below(6) {
        0 => v.iter_mut().for_each(|x| *x = rng.byte()),
        1 | 2 => {
            let w = [1usize, 2, 4, 8][rng.below(4) as usize];
            for l in 0..16 / w {
                let e = lane_extreme(rng, w);
                v[l * w..(l + 1) * w].copy_from_slice(&e);
            }
        }
        3 => {
            let c = [0x00u8, 0xff, 0x7f, 0x80, 0x01, 0xfe][rng.below(6) as usize];
            v = [c; 16];
        }
        _ => v.iter_mut().for_each(|x| *x = rng.next() as u8),
    }
    v
}

/// Operand set: a, b (sometimes derived from a: equal, complement, +-1 per byte), c.
fn rand_operands(rng: &mut Rng) -> [[u8; 16]; 3] {
    let a = rand_vec(rng);
    let b = match rng.below(8) {
        0 => a,
        1 => a.map(|x| !x),
        2 => a.map(|x| x.wrapping_add(1)),
        3 => a.map(|x| x.wrapping_sub(1)),
        _ => rand_vec(rng),
    };
    [a, b, rand_vec(rng)]
}

fn seed_of(name: &str) -> u64 {
    fnv1a(name.as_bytes()) | 1
}

/// Runs `total` cases of handler `msa/<name>`: `params(i, rng)` gives the integer parameters of case `i`, `f` the
/// Rust model (result bytes written at the result slot).
fn run_core(
    name: &str,
    total: usize,
    params: impl Fn(usize, &mut Rng) -> Vec<i32>,
    f: impl Fn(&[i32], &[[u8; 16]; 3]) -> Vec<u8>,
) {
    let mut rng = Rng(seed_of(name));
    let cases: Vec<Case> = (0..total)
        .map(|i| {
            let ops = rand_operands(&mut rng);
            let mut buf = vec![0u8; BUF];
            for (k, o) in ops.iter().enumerate() {
                buf[k * SLOT..(k + 1) * SLOT].copy_from_slice(o);
            }
            let p = params(i, &mut rng);
            Case::new(&format!("msa/{name}"), &p, buf)
        })
        .collect();
    let n = compare_with_c(&cases, |c| {
        let ops: [[u8; 16]; 3] = core::array::from_fn(|k| c.buf[k * SLOT..(k + 1) * SLOT].try_into().unwrap());
        let r = f(&c.params, &ops);
        let mut out = c.buf.clone();
        out[3 * SLOT..3 * SLOT + r.len()].copy_from_slice(&r);
        out
    });
    println!("{name}: {n} differential cases matched (0 mismatches)");
}

fn total_for(nimm: usize) -> usize {
    (nimm * 8).max(2048)
}

fn v(b: [u8; 16]) -> V16u8 {
    V16u8::from_bytes(b)
}
fn bytes(x: impl Vector) -> Vec<u8> {
    x.to_bytes().to_vec()
}

macro_rules! op2 {
    ($t:ident, $name:literal, $f:path) => {
        #[test]
        fn $t() {
            run_core($name, 2048, |_, _| vec![], |_, o| bytes($f(v(o[0]), v(o[1]))));
        }
    };
}
macro_rules! op3 {
    ($t:ident, $name:literal, $f:path) => {
        #[test]
        fn $t() {
            run_core($name, 2048, |_, _| vec![], |_, o| bytes($f(v(o[0]), v(o[1]), v(o[2]))));
        }
    };
}
/// One immediate from `$imms` (cycled).
macro_rules! op1i {
    ($t:ident, $name:literal, $f:path, $imms:expr) => {
        #[test]
        fn $t() {
            let imms: Vec<i32> = ($imms).collect();
            let total = total_for(imms.len());
            run_core($name, total, |i, _| vec![imms[i % imms.len()]], |p, o| bytes($f(v(o[0]), p[0])));
        }
    };
}
macro_rules! op2i {
    ($t:ident, $name:literal, $f:path, $imms:expr) => {
        #[test]
        fn $t() {
            let imms: Vec<i32> = ($imms).collect();
            let total = total_for(imms.len());
            run_core($name, total, |i, _| vec![imms[i % imms.len()]], |p, o| bytes($f(v(o[0]), v(o[1]), p[0])));
        }
    };
}

// ---- two-operand lane-wise ----
op2!(adds_s_b, "adds_s_b", msa_adds_s_b);
op2!(adds_s_h, "adds_s_h", msa_adds_s_h);
op2!(adds_u_b, "adds_u_b", msa_adds_u_b);
op2!(adds_u_h, "adds_u_h", msa_adds_u_h);
op2!(subs_s_b, "subs_s_b", msa_subs_s_b);
op2!(subs_s_h, "subs_s_h", msa_subs_s_h);
op2!(subs_u_b, "subs_u_b", msa_subs_u_b);
op2!(subs_u_h, "subs_u_h", msa_subs_u_h);
op2!(addv_h, "addv_h", msa_addv_h);
op2!(subv_h, "subv_h", msa_subv_h);
op2!(add_a_h, "add_a_h", msa_add_a_h);
op2!(ave_u_b, "ave_u_b", msa_ave_u_b);
op2!(aver_u_b, "aver_u_b", msa_aver_u_b);
op2!(asub_u_b, "asub_u_b", msa_asub_u_b);
op2!(max_u_b, "max_u_b", msa_max_u_b);
op2!(min_s_h, "min_s_h", msa_min_s_h);
op2!(min_s_w, "min_s_w", msa_min_s_w);
op2!(min_u_h, "min_u_h", msa_min_u_h);
op2!(and_v, "and_v", msa_and_v);
op2!(nor_v, "nor_v", msa_nor_v);
op2!(hadd_u_h, "hadd_u_h", msa_hadd_u_h);
op2!(hadd_u_w, "hadd_u_w", msa_hadd_u_w);
op2!(hadd_u_d, "hadd_u_d", msa_hadd_u_d);
op2!(hadd_s_w, "hadd_s_w", msa_hadd_s_w);
op2!(hadd_s_d, "hadd_s_d", msa_hadd_s_d);
op2!(hsub_u_h, "hsub_u_h", msa_hsub_u_h);
op2!(hsub_s_w, "hsub_s_w", msa_hsub_s_w);
op2!(dotp_s_h, "dotp_s_h", msa_dotp_s_h);
op2!(dotp_s_w, "dotp_s_w", msa_dotp_s_w);
op2!(dotp_u_d, "dotp_u_d", msa_dotp_u_d);
op2!(srar_d, "srar_d", msa_srar_d);
op2!(ilvr_b, "ilvr_b", msa_ilvr_b);
op2!(ilvr_h, "ilvr_h", msa_ilvr_h);
op2!(ilvr_w, "ilvr_w", msa_ilvr_w);
op2!(ilvr_d, "ilvr_d", msa_ilvr_d);
op2!(ilvl_b, "ilvl_b", msa_ilvl_b);
op2!(ilvl_h, "ilvl_h", msa_ilvl_h);
op2!(ilvl_w, "ilvl_w", msa_ilvl_w);
op2!(ilvl_d, "ilvl_d", msa_ilvl_d);
op2!(ilvev_b, "ilvev_b", msa_ilvev_b);
op2!(ilvev_h, "ilvev_h", msa_ilvev_h);
op2!(ilvev_w, "ilvev_w", msa_ilvev_w);
op2!(ilvev_d, "ilvev_d", msa_ilvev_d);
op2!(ilvod_b, "ilvod_b", msa_ilvod_b);
op2!(ilvod_h, "ilvod_h", msa_ilvod_h);
op2!(ilvod_w, "ilvod_w", msa_ilvod_w);
op2!(ilvod_d, "ilvod_d", msa_ilvod_d);
op2!(pckev_b, "pckev_b", msa_pckev_b);
op2!(pckev_h, "pckev_h", msa_pckev_h);
op2!(pckev_w, "pckev_w", msa_pckev_w);
op2!(pckev_d, "pckev_d", msa_pckev_d);
op2!(pckod_b, "pckod_b", msa_pckod_b);
op2!(pckod_h, "pckod_h", msa_pckod_h);
op2!(pckod_w, "pckod_w", msa_pckod_w);
op2!(pckod_d, "pckod_d", msa_pckod_d);

// ---- three operands ----
op3!(bmnz_v, "bmnz_v", msa_bmnz_v);
op3!(dpadd_s_w, "dpadd_s_w", msa_dpadd_s_w);
op3!(vshf_b, "vshf_b", msa_vshf_b);
op3!(vshf_h, "vshf_h", msa_vshf_h);
op3!(vshf_w, "vshf_w", msa_vshf_w);

// vshf with a control register that is mostly valid indices (the random operands rarely are): other lanes are the
// random operand's, so out-of-range selector bits (6, 7, bit 5 beyond 2n) are still exercised.
fn vshf_ctl(rng: &mut Rng, w: usize, n: usize) -> [u8; 16] {
    let mut c = [0u8; 16];
    for l in 0..n {
        let k = match rng.below(8) {
            0 => rng.below(256),            // anything (bits 7..6 -> zero)
            1 => 0x40 | rng.below(64),      // bit 6
            2 => 0x80 | rng.below(64),      // bit 7
            3 => rng.below(64),             // may exceed 2n: modulo
            _ => rng.below(2 * n as u32),   // valid
        };
        c[l * w] = k as u8;
        // upper bytes of wider control lanes: usually 0, sometimes noise (must be ignored)
        for j in 1..w {
            c[l * w + j] = if rng.below(4) == 0 { rng.next() as u8 } else { 0 };
        }
    }
    c
}

fn run_vshf(name: &str, w: usize, f: fn(V16u8, V16u8, V16u8) -> Vec<u8>) {
    let mut rng = Rng(seed_of(name));
    let cases: Vec<Case> = (0..4096)
        .map(|_| {
            let mut buf = vec![0u8; BUF];
            let ctl = vshf_ctl(&mut rng, w, 16 / w);
            buf[..16].copy_from_slice(&ctl);
            buf[16..32].copy_from_slice(&rand_vec(&mut rng));
            buf[32..48].copy_from_slice(&rand_vec(&mut rng));
            Case::new(&format!("msa/{name}"), &[], buf)
        })
        .collect();
    let n = compare_with_c(&cases, |c| {
        let r = f(v(c.buf[..16].try_into().unwrap()), v(c.buf[16..32].try_into().unwrap()), v(c.buf[32..48].try_into().unwrap()));
        let mut out = c.buf.clone();
        out[48..64].copy_from_slice(&r);
        out
    });
    println!("{name} (control-biased): {n} differential cases matched (0 mismatches)");
}

#[test]
fn vshf_b_controls() {
    run_vshf("vshf_b", 1, |a, b, c| bytes(msa_vshf_b(a, b, c)));
}
#[test]
fn vshf_h_controls() {
    run_vshf("vshf_h", 2, |a, b, c| bytes(msa_vshf_h(a, b, c)));
}
#[test]
fn vshf_w_controls() {
    run_vshf("vshf_w", 4, |a, b, c| bytes(msa_vshf_w(a, b, c)));
}

// ---- immediate forms ----
op1i!(addvi_h, "addvi_h", msa_addvi_h, 0..32);
op1i!(addvi_w, "addvi_w", msa_addvi_w, 0..32);
op1i!(andi_b, "andi_b", msa_andi_b, 0..256);
op1i!(ori_b, "ori_b", msa_ori_b, 0..256);
op1i!(xori_b, "xori_b", msa_xori_b, 0..256);
op1i!(maxi_s_h, "maxi_s_h", msa_maxi_s_h, -16..16);
op1i!(maxi_s_w, "maxi_s_w", msa_maxi_s_w, -16..16);
op1i!(maxi_u_h, "maxi_u_h", msa_maxi_u_h, 0..32);
op1i!(clti_s_b, "clti_s_b", msa_clti_s_b, -16..16);
op1i!(clti_s_h, "clti_s_h", msa_clti_s_h, -16..16);
op1i!(ceqi_w, "ceqi_w", msa_ceqi_w, -16..16);
op1i!(slli_b, "slli_b", msa_slli_b, 0..8);
op1i!(slli_h, "slli_h", msa_slli_h, 0..16);
op1i!(srai_b, "srai_b", msa_srai_b, 0..8);
op1i!(srai_h, "srai_h", msa_srai_h, 0..16);
op1i!(srai_w, "srai_w", msa_srai_w, 0..32);
op1i!(srli_b, "srli_b", msa_srli_b, 0..8);
op1i!(srli_w, "srli_w", msa_srli_w, 0..32);
op1i!(srari_b, "srari_b", msa_srari_b, 0..8);
op1i!(srari_w, "srari_w", msa_srari_w, 0..32);
op1i!(srari_d, "srari_d", msa_srari_d, 0..64);
op1i!(sat_s_h, "sat_s_h", msa_sat_s_h, 0..16);
op1i!(splati_b, "splati_b", msa_splati_b, 0..16);
op1i!(splati_d, "splati_d", msa_splati_d, 0..2);
op2i!(sldi_b, "sldi_b", msa_sldi_b, 0..16);

// ---- fill / ldi ----
fn rand_gp(rng: &mut Rng) -> i32 {
    match rng.below(8) {
        0 => 0,
        1 => -1,
        2 => i32::MAX,
        3 => i32::MIN,
        4 => 0x80,
        5 => 0xff,
        _ => rng.word() as i32,
    }
}

macro_rules! fill {
    ($t:ident, $name:literal, $f:path) => {
        #[test]
        fn $t() {
            run_core($name, 2048, |_, rng| vec![rand_gp(rng)], |p, _| bytes($f(p[0])));
        }
    };
}
fill!(fill_b, "fill_b", msa_fill_b);
fill!(fill_h, "fill_h", msa_fill_h);
fill!(fill_w, "fill_w", msa_fill_w);

macro_rules! ldi {
    ($t:ident, $name:literal, $f:path, $imms:expr) => {
        #[test]
        fn $t() {
            let imms: Vec<i32> = $imms.to_vec();
            run_core($name, 2048, |i, _| vec![imms[i % imms.len()]], |p, _| bytes($f(p[0])));
        }
    };
}
ldi!(ldi_b, "ldi_b", msa_ldi_b, [0, 1, -1, 255, 127, 128, -128, 85, -86, 100, -100]);
ldi!(ldi_h, "ldi_h", msa_ldi_h, [0, 1, -1, 255, 256, 127, 128, -128, -129, 511, -512, 341, -342, 100, -100, 3]);
ldi!(ldi_w, "ldi_w", msa_ldi_w, [0, 1, -1, 255, 256, 127, 128, -128, -129, 511, -512, 341, -342, 100, -100, 3]);

// ---- copy / insert ----
macro_rules! copy {
    ($t:ident, $name:literal, $f:path, $n:expr, $ret:ty) => {
        #[test]
        fn $t() {
            run_core($name, 2048, |i, _| vec![(i % $n) as i32], |p, o| ($f(v(o[0]), p[0]) as $ret).to_le_bytes().to_vec());
        }
    };
}
copy!(copy_s_b, "copy_s_b", msa_copy_s_b, 16, i32);
copy!(copy_s_h, "copy_s_h", msa_copy_s_h, 8, i32);
copy!(copy_s_w, "copy_s_w", msa_copy_s_w, 4, i32);
copy!(copy_s_d, "copy_s_d", msa_copy_s_d, 2, i64);
copy!(copy_u_b, "copy_u_b", msa_copy_u_b, 16, u32);
copy!(copy_u_h, "copy_u_h", msa_copy_u_h, 8, u32);
copy!(copy_u_w, "copy_u_w", msa_copy_u_w, 4, u32);

macro_rules! insert {
    ($t:ident, $name:literal, $f:path, $n:expr) => {
        #[test]
        fn $t() {
            run_core(
                $name,
                2048,
                |i, rng| vec![(i % $n) as i32, rand_gp(rng), rand_gp(rng)],
                |p, o| bytes($f(v(o[0]), p[0], p[1])),
            );
        }
    };
}
insert!(insert_b, "insert_b", msa_insert_b, 16);
insert!(insert_h, "insert_h", msa_insert_h, 8);
insert!(insert_w, "insert_w", msa_insert_w, 4);
#[test]
fn insert_d() {
    run_core(
        "insert_d",
        2048,
        |i, rng| vec![(i % 2) as i32, rand_gp(rng), rand_gp(rng)],
        |p, o| bytes(msa_insert_d(v(o[0]), p[0], ((p[2] as u32 as i64) << 32) | (p[1] as u32 as i64))),
    );
}

// ===============================================================================================================
// msa_macro.h macros (webp::dsp::msa_macro against the macros of the original header, executed under qemu).
use webp::dsp::msa_macro as mm;

/// Output slots of the macro handlers start here; inputs are slots 0..16 (see g_msa_core.c).
const OUT_SLOT0: usize = 16;
const MACRO_BUF: usize = 24 * SLOT;

/// Converts the Rust result of a macro (a vector, a tuple of vectors, a scalar) into the output slots.
trait Outs {
    fn outs(self) -> Vec<[u8; 16]>;
}
macro_rules! outs_single {
    ($($t:ty),*) => {$(impl Outs for $t { fn outs(self) -> Vec<[u8; 16]> { vec![self.to_bytes()] } })*};
}
outs_single!(V16i8, V16u8, V8i16, V8u16, V4i32, V4u32, V2i64, V2u64);
macro_rules! outs_tuple {
    ($(($($t:ident),+)),*) => {$(
        #[allow(non_snake_case)]
        impl<$($t: Vector),+> Outs for ($($t,)+) {
            fn outs(self) -> Vec<[u8; 16]> {
                let ($($t,)+) = self;
                vec![$($t.to_bytes()),+]
            }
        }
    )*};
}
outs_tuple!((A, B), (A, B, C), (A, B, C, D), (A, B, C, D, E, F, G, H));
struct Scalar32(u32);
fn scalar32(v: u32) -> Scalar32 {
    Scalar32(v)
}
impl Outs for Scalar32 {
    fn outs(self) -> Vec<[u8; 16]> {
        let mut o = [0u8; 16];
        o[..4].copy_from_slice(&self.0.to_le_bytes());
        vec![o]
    }
}

fn imm_params(r: core::ops::Range<i32>) -> impl Fn(usize, &mut Rng) -> Vec<i32> {
    let v: Vec<i32> = r.collect();
    move |i, _| vec![v[i % v.len()]]
}
fn gp_params(n: usize) -> impl Fn(usize, &mut Rng) -> Vec<i32> {
    move |_, rng| (0..n).map(|_| rand_gp(rng)).collect()
}
fn no_params() -> impl Fn(usize, &mut Rng) -> Vec<i32> {
    |_, _| vec![]
}

/// Runs `total` cases of handler `msa/<name>`; operand slots `0..nin` are random registers, the slots in `ctl`
/// (slot, lane width) are shuffle control registers.
fn run_macro(
    name: &str,
    total: usize,
    nin: usize,
    ctl: &[(usize, usize)],
    params: impl Fn(usize, &mut Rng) -> Vec<i32>,
    f: impl Fn(&[i32], &[[u8; 16]]) -> Vec<[u8; 16]>,
) {
    let mut rng = Rng(seed_of(name));
    let cases: Vec<Case> = (0..total)
        .map(|i| {
            let mut buf = vec![0u8; MACRO_BUF];
            let mut prev = rand_vec(&mut rng);
            for k in 0..nin {
                let mut x = match rng.below(8) {
                    0 if k > 0 => prev,
                    1 if k > 0 => prev.map(|b| !b),
                    _ => rand_vec(&mut rng),
                };
                if let Some(&(_, w)) = ctl.iter().find(|c| c.0 == k) {
                    x = vshf_ctl(&mut rng, w, 16 / w);
                }
                buf[k * SLOT..(k + 1) * SLOT].copy_from_slice(&x);
                prev = x;
            }
            Case::new(&format!("msa/{name}"), &params(i, &mut rng), buf)
        })
        .collect();
    let n = compare_with_c(&cases, |c| {
        let ops: Vec<[u8; 16]> = (0..16).map(|k| c.buf[k * SLOT..(k + 1) * SLOT].try_into().unwrap()).collect();
        let outs = f(&c.params, &ops);
        let mut out = c.buf.clone();
        for (k, o) in outs.iter().enumerate() {
            out[(OUT_SLOT0 + k) * SLOT..(OUT_SLOT0 + k + 1) * SLOT].copy_from_slice(o);
        }
        out
    });
    println!("{name}: {n} differential cases matched (0 mismatches)");
}

// GENERATED-BEGIN (gen_tests.py)
#[test]
fn m_ilvev_b2_ub() {
    run_macro("m_ILVEV_B2_UB", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvev_b2_ub(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_ilvev_b2_sb() {
    run_macro("m_ILVEV_B2_SB", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvev_b2_sb(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_ilvev_b2_uh() {
    run_macro("m_ILVEV_B2_UH", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvev_b2_uh(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_ilvev_b2_sh() {
    run_macro("m_ILVEV_B2_SH", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvev_b2_sh(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_ilvev_b2_sd() {
    run_macro("m_ILVEV_B2_SD", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvev_b2_sd(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_ilvod_b2_ub() {
    run_macro("m_ILVOD_B2_UB", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvod_b2_ub(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_ilvod_b2_sb() {
    run_macro("m_ILVOD_B2_SB", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvod_b2_sb(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_ilvod_b2_uh() {
    run_macro("m_ILVOD_B2_UH", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvod_b2_uh(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_ilvod_b2_sh() {
    run_macro("m_ILVOD_B2_SH", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvod_b2_sh(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_ilvod_b2_sd() {
    run_macro("m_ILVOD_B2_SD", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvod_b2_sd(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_ilvev_h2_ub() {
    run_macro("m_ILVEV_H2_UB", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvev_h2_ub(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_ilvev_h2_uh() {
    run_macro("m_ILVEV_H2_UH", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvev_h2_uh(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_ilvev_h2_sh() {
    run_macro("m_ILVEV_H2_SH", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvev_h2_sh(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_ilvev_h2_sw() {
    run_macro("m_ILVEV_H2_SW", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvev_h2_sw(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_ilvod_h2_ub() {
    run_macro("m_ILVOD_H2_UB", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvod_h2_ub(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_ilvod_h2_uh() {
    run_macro("m_ILVOD_H2_UH", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvod_h2_uh(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_ilvod_h2_sh() {
    run_macro("m_ILVOD_H2_SH", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvod_h2_sh(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_ilvod_h2_sw() {
    run_macro("m_ILVOD_H2_SW", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvod_h2_sw(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_ilvev_w2_ub() {
    run_macro("m_ILVEV_W2_UB", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvev_w2_ub(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_ilvev_w2_sb() {
    run_macro("m_ILVEV_W2_SB", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvev_w2_sb(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_ilvev_w2_uh() {
    run_macro("m_ILVEV_W2_UH", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvev_w2_uh(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_ilvev_w2_sd() {
    run_macro("m_ILVEV_W2_SD", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvev_w2_sd(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_ilvevod_w2_ub() {
    run_macro("m_ILVEVOD_W2_UB", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvevod_w2_ub(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_ilvevod_w2_uh() {
    run_macro("m_ILVEVOD_W2_UH", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvevod_w2_uh(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_ilvevod_w2_sh() {
    run_macro("m_ILVEVOD_W2_SH", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvevod_w2_sh(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_ilvevod_w2_sw() {
    run_macro("m_ILVEVOD_W2_SW", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvevod_w2_sw(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_ilvevod_h2_ub() {
    run_macro("m_ILVEVOD_H2_UB", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvevod_h2_ub(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_ilvevod_h2_uh() {
    run_macro("m_ILVEVOD_H2_UH", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvevod_h2_uh(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_ilvevod_h2_sh() {
    run_macro("m_ILVEVOD_H2_SH", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvevod_h2_sh(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_ilvevod_h2_sw() {
    run_macro("m_ILVEVOD_H2_SW", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvevod_h2_sw(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_ilvev_d2_ub() {
    run_macro("m_ILVEV_D2_UB", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvev_d2_ub(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_ilvev_d2_sb() {
    run_macro("m_ILVEV_D2_SB", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvev_d2_sb(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_ilvev_d2_sw() {
    run_macro("m_ILVEV_D2_SW", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvev_d2_sw(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_ilvev_d2_sd() {
    run_macro("m_ILVEV_D2_SD", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvev_d2_sd(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_ilvl_b2_ub() {
    run_macro("m_ILVL_B2_UB", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvl_b2_ub(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_ilvl_b2_sb() {
    run_macro("m_ILVL_B2_SB", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvl_b2_sb(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_ilvl_b2_uh() {
    run_macro("m_ILVL_B2_UH", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvl_b2_uh(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_ilvl_b2_sh() {
    run_macro("m_ILVL_B2_SH", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvl_b2_sh(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_ilvl_b2_sw() {
    run_macro("m_ILVL_B2_SW", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvl_b2_sw(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_ilvr_b2_ub() {
    run_macro("m_ILVR_B2_UB", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvr_b2_ub(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_ilvr_b2_sb() {
    run_macro("m_ILVR_B2_SB", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvr_b2_sb(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_ilvr_b2_uh() {
    run_macro("m_ILVR_B2_UH", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvr_b2_uh(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_ilvr_b2_sh() {
    run_macro("m_ILVR_B2_SH", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvr_b2_sh(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_ilvr_b2_sw() {
    run_macro("m_ILVR_B2_SW", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvr_b2_sw(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_ilvr_h2_ub() {
    run_macro("m_ILVR_H2_UB", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvr_h2_ub(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_ilvr_h2_sh() {
    run_macro("m_ILVR_H2_SH", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvr_h2_sh(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_ilvr_h2_sw() {
    run_macro("m_ILVR_H2_SW", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvr_h2_sw(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_ilvr_d2_ub() {
    run_macro("m_ILVR_D2_UB", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvr_d2_ub(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_ilvr_d2_sb() {
    run_macro("m_ILVR_D2_SB", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvr_d2_sb(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_ilvr_d2_sh() {
    run_macro("m_ILVR_D2_SH", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvr_d2_sh(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_pckev_b2_sb() {
    run_macro("m_PCKEV_B2_SB", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::pckev_b2_sb(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_pckev_b2_ub() {
    run_macro("m_PCKEV_B2_UB", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::pckev_b2_ub(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_pckev_b2_sh() {
    run_macro("m_PCKEV_B2_SH", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::pckev_b2_sh(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_pckev_b2_sw() {
    run_macro("m_PCKEV_B2_SW", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::pckev_b2_sw(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_pckev_h2_uh() {
    run_macro("m_PCKEV_H2_UH", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::pckev_h2_uh(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_pckev_h2_sh() {
    run_macro("m_PCKEV_H2_SH", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::pckev_h2_sh(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_pckev_h2_sw() {
    run_macro("m_PCKEV_H2_SW", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::pckev_h2_sw(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_pckev_h2_uw() {
    run_macro("m_PCKEV_H2_UW", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::pckev_h2_uw(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_pckev_w2_uh() {
    run_macro("m_PCKEV_W2_UH", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::pckev_w2_uh(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_pckev_w2_sh() {
    run_macro("m_PCKEV_W2_SH", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::pckev_w2_sh(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_pckev_w2_sw() {
    run_macro("m_PCKEV_W2_SW", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::pckev_w2_sw(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_pckev_w2_uw() {
    run_macro("m_PCKEV_W2_UW", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::pckev_w2_uw(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_pckod_h2_uh() {
    run_macro("m_PCKOD_H2_UH", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::pckod_h2_uh(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_pckod_h2_sh() {
    run_macro("m_PCKOD_H2_SH", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::pckod_h2_sh(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_pckod_h2_sw() {
    run_macro("m_PCKOD_H2_SW", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::pckod_h2_sw(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_pckod_h2_uw() {
    run_macro("m_PCKOD_H2_UW", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::pckod_h2_uw(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_ilvr_b4_ub() {
    run_macro("m_ILVR_B4_UB", 2048, 8, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvr_b4_ub(v(o[0]), v(o[1]), v(o[2]), v(o[3]), v(o[4]), v(o[5]), v(o[6]), v(o[7])).outs() });
}

#[test]
fn m_ilvr_b4_sb() {
    run_macro("m_ILVR_B4_SB", 2048, 8, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvr_b4_sb(v(o[0]), v(o[1]), v(o[2]), v(o[3]), v(o[4]), v(o[5]), v(o[6]), v(o[7])).outs() });
}

#[test]
fn m_ilvr_b4_uh() {
    run_macro("m_ILVR_B4_UH", 2048, 8, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvr_b4_uh(v(o[0]), v(o[1]), v(o[2]), v(o[3]), v(o[4]), v(o[5]), v(o[6]), v(o[7])).outs() });
}

#[test]
fn m_ilvr_b4_sh() {
    run_macro("m_ILVR_B4_SH", 2048, 8, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvr_b4_sh(v(o[0]), v(o[1]), v(o[2]), v(o[3]), v(o[4]), v(o[5]), v(o[6]), v(o[7])).outs() });
}

#[test]
fn m_ilvr_b4_sw() {
    run_macro("m_ILVR_B4_SW", 2048, 8, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvr_b4_sw(v(o[0]), v(o[1]), v(o[2]), v(o[3]), v(o[4]), v(o[5]), v(o[6]), v(o[7])).outs() });
}

#[test]
fn m_ilvr_h4_ub() {
    run_macro("m_ILVR_H4_UB", 2048, 8, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvr_h4_ub(v(o[0]), v(o[1]), v(o[2]), v(o[3]), v(o[4]), v(o[5]), v(o[6]), v(o[7])).outs() });
}

#[test]
fn m_ilvr_h4_sh() {
    run_macro("m_ILVR_H4_SH", 2048, 8, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvr_h4_sh(v(o[0]), v(o[1]), v(o[2]), v(o[3]), v(o[4]), v(o[5]), v(o[6]), v(o[7])).outs() });
}

#[test]
fn m_ilvr_h4_sw() {
    run_macro("m_ILVR_H4_SW", 2048, 8, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvr_h4_sw(v(o[0]), v(o[1]), v(o[2]), v(o[3]), v(o[4]), v(o[5]), v(o[6]), v(o[7])).outs() });
}

#[test]
fn m_ilvr_d4_sb() {
    run_macro("m_ILVR_D4_SB", 2048, 8, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvr_d4_sb(v(o[0]), v(o[1]), v(o[2]), v(o[3]), v(o[4]), v(o[5]), v(o[6]), v(o[7])).outs() });
}

#[test]
fn m_ilvr_d4_ub() {
    run_macro("m_ILVR_D4_UB", 2048, 8, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvr_d4_ub(v(o[0]), v(o[1]), v(o[2]), v(o[3]), v(o[4]), v(o[5]), v(o[6]), v(o[7])).outs() });
}

#[test]
fn m_pckev_b4_sb() {
    run_macro("m_PCKEV_B4_SB", 2048, 8, &[], no_params(), |p, o| { let _ = (p, o); mm::pckev_b4_sb(v(o[0]), v(o[1]), v(o[2]), v(o[3]), v(o[4]), v(o[5]), v(o[6]), v(o[7])).outs() });
}

#[test]
fn m_pckev_b4_ub() {
    run_macro("m_PCKEV_B4_UB", 2048, 8, &[], no_params(), |p, o| { let _ = (p, o); mm::pckev_b4_ub(v(o[0]), v(o[1]), v(o[2]), v(o[3]), v(o[4]), v(o[5]), v(o[6]), v(o[7])).outs() });
}

#[test]
fn m_pckev_b4_sh() {
    run_macro("m_PCKEV_B4_SH", 2048, 8, &[], no_params(), |p, o| { let _ = (p, o); mm::pckev_b4_sh(v(o[0]), v(o[1]), v(o[2]), v(o[3]), v(o[4]), v(o[5]), v(o[6]), v(o[7])).outs() });
}

#[test]
fn m_pckev_b4_sw() {
    run_macro("m_PCKEV_B4_SW", 2048, 8, &[], no_params(), |p, o| { let _ = (p, o); mm::pckev_b4_sw(v(o[0]), v(o[1]), v(o[2]), v(o[3]), v(o[4]), v(o[5]), v(o[6]), v(o[7])).outs() });
}

#[test]
fn m_ilvrl_b2_ub() {
    run_macro("m_ILVRL_B2_UB", 2048, 2, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvrl_b2_ub(v(o[0]), v(o[1])).outs() });
}

#[test]
fn m_ilvrl_b2_sb() {
    run_macro("m_ILVRL_B2_SB", 2048, 2, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvrl_b2_sb(v(o[0]), v(o[1])).outs() });
}

#[test]
fn m_ilvrl_b2_uh() {
    run_macro("m_ILVRL_B2_UH", 2048, 2, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvrl_b2_uh(v(o[0]), v(o[1])).outs() });
}

#[test]
fn m_ilvrl_b2_sh() {
    run_macro("m_ILVRL_B2_SH", 2048, 2, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvrl_b2_sh(v(o[0]), v(o[1])).outs() });
}

#[test]
fn m_ilvrl_b2_sw() {
    run_macro("m_ILVRL_B2_SW", 2048, 2, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvrl_b2_sw(v(o[0]), v(o[1])).outs() });
}

#[test]
fn m_ilvrl_h2_ub() {
    run_macro("m_ILVRL_H2_UB", 2048, 2, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvrl_h2_ub(v(o[0]), v(o[1])).outs() });
}

#[test]
fn m_ilvrl_h2_sb() {
    run_macro("m_ILVRL_H2_SB", 2048, 2, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvrl_h2_sb(v(o[0]), v(o[1])).outs() });
}

#[test]
fn m_ilvrl_h2_sh() {
    run_macro("m_ILVRL_H2_SH", 2048, 2, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvrl_h2_sh(v(o[0]), v(o[1])).outs() });
}

#[test]
fn m_ilvrl_h2_sw() {
    run_macro("m_ILVRL_H2_SW", 2048, 2, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvrl_h2_sw(v(o[0]), v(o[1])).outs() });
}

#[test]
fn m_ilvrl_h2_uw() {
    run_macro("m_ILVRL_H2_UW", 2048, 2, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvrl_h2_uw(v(o[0]), v(o[1])).outs() });
}

#[test]
fn m_ilvrl_w2_ub() {
    run_macro("m_ILVRL_W2_UB", 2048, 2, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvrl_w2_ub(v(o[0]), v(o[1])).outs() });
}

#[test]
fn m_ilvrl_w2_sh() {
    run_macro("m_ILVRL_W2_SH", 2048, 2, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvrl_w2_sh(v(o[0]), v(o[1])).outs() });
}

#[test]
fn m_ilvrl_w2_sw() {
    run_macro("m_ILVRL_W2_SW", 2048, 2, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvrl_w2_sw(v(o[0]), v(o[1])).outs() });
}

#[test]
fn m_ilvrl_w2_uw() {
    run_macro("m_ILVRL_W2_UW", 2048, 2, &[], no_params(), |p, o| { let _ = (p, o); mm::ilvrl_w2_uw(v(o[0]), v(o[1])).outs() });
}

#[test]
fn m_vshf_b2_ub() {
    run_macro("m_VSHF_B2_UB", 2048, 6, &[(4, 1), (5, 1)], no_params(), |p, o| { let _ = (p, o); mm::vshf_b2_ub(v(o[0]), v(o[1]), v(o[2]), v(o[3]), v(o[4]), v(o[5])).outs() });
}

#[test]
fn m_vshf_b2_sb() {
    run_macro("m_VSHF_B2_SB", 2048, 6, &[(4, 1), (5, 1)], no_params(), |p, o| { let _ = (p, o); mm::vshf_b2_sb(v(o[0]), v(o[1]), v(o[2]), v(o[3]), v(o[4]), v(o[5])).outs() });
}

#[test]
fn m_vshf_b2_uh() {
    run_macro("m_VSHF_B2_UH", 2048, 6, &[(4, 1), (5, 1)], no_params(), |p, o| { let _ = (p, o); mm::vshf_b2_uh(v(o[0]), v(o[1]), v(o[2]), v(o[3]), v(o[4]), v(o[5])).outs() });
}

#[test]
fn m_vshf_b2_sh() {
    run_macro("m_VSHF_B2_SH", 2048, 6, &[(4, 1), (5, 1)], no_params(), |p, o| { let _ = (p, o); mm::vshf_b2_sh(v(o[0]), v(o[1]), v(o[2]), v(o[3]), v(o[4]), v(o[5])).outs() });
}

#[test]
fn m_vshf_h2_uh() {
    run_macro("m_VSHF_H2_UH", 2048, 6, &[(4, 2), (5, 2)], no_params(), |p, o| { let _ = (p, o); mm::vshf_h2_uh(v(o[0]), v(o[1]), v(o[2]), v(o[3]), v(o[4]), v(o[5])).outs() });
}

#[test]
fn m_vshf_h2_sh() {
    run_macro("m_VSHF_H2_SH", 2048, 6, &[(4, 2), (5, 2)], no_params(), |p, o| { let _ = (p, o); mm::vshf_h2_sh(v(o[0]), v(o[1]), v(o[2]), v(o[3]), v(o[4]), v(o[5])).outs() });
}

#[test]
fn m_vshf_ub() {
    run_macro("m_VSHF_UB", 2048, 3, &[(2, 1)], no_params(), |p, o| { let _ = (p, o); mm::vshf_ub(v(o[0]), v(o[1]), v(o[2])).outs() });
}

#[test]
fn m_vshf_sb() {
    run_macro("m_VSHF_SB", 2048, 3, &[(2, 1)], no_params(), |p, o| { let _ = (p, o); mm::vshf_sb(v(o[0]), v(o[1]), v(o[2])).outs() });
}

#[test]
fn m_vshf_uh() {
    run_macro("m_VSHF_UH", 2048, 3, &[(2, 1)], no_params(), |p, o| { let _ = (p, o); mm::vshf_uh(v(o[0]), v(o[1]), v(o[2])).outs() });
}

#[test]
fn m_vshf_sh() {
    run_macro("m_VSHF_SH", 2048, 3, &[(2, 1)], no_params(), |p, o| { let _ = (p, o); mm::vshf_sh(v(o[0]), v(o[1]), v(o[2])).outs() });
}

#[test]
fn m_sldi_ub() {
    run_macro("m_SLDI_UB", total_for((0..16).collect::<Vec<i32>>().len()), 2, &[], imm_params(0..16), |p, o| { let _ = (p, o); mm::sldi_ub(v(o[0]), v(o[1]), p[0]).outs() });
}

#[test]
fn m_sldi_sb() {
    run_macro("m_SLDI_SB", total_for((0..16).collect::<Vec<i32>>().len()), 2, &[], imm_params(0..16), |p, o| { let _ = (p, o); mm::sldi_sb(v(o[0]), v(o[1]), p[0]).outs() });
}

#[test]
fn m_sldi_sh() {
    run_macro("m_SLDI_SH", total_for((0..16).collect::<Vec<i32>>().len()), 2, &[], imm_params(0..16), |p, o| { let _ = (p, o); mm::sldi_sh(v(o[0]), v(o[1]), p[0]).outs() });
}

#[test]
fn m_addvi_h() {
    run_macro("m_ADDVI_H", total_for((0..32).collect::<Vec<i32>>().len()), 1, &[], imm_params(0..32), |p, o| { let _ = (p, o); mm::addvi_h(v(o[0]), p[0]).outs() });
}

#[test]
fn m_addvi_w() {
    run_macro("m_ADDVI_W", total_for((0..32).collect::<Vec<i32>>().len()), 1, &[], imm_params(0..32), |p, o| { let _ = (p, o); mm::addvi_w(v(o[0]), p[0]).outs() });
}

#[test]
fn m_srai_b() {
    run_macro("m_SRAI_B", total_for((0..8).collect::<Vec<i32>>().len()), 1, &[], imm_params(0..8), |p, o| { let _ = (p, o); mm::srai_b(v(o[0]), p[0]).outs() });
}

#[test]
fn m_srai_h() {
    run_macro("m_SRAI_H", total_for((0..16).collect::<Vec<i32>>().len()), 1, &[], imm_params(0..16), |p, o| { let _ = (p, o); mm::srai_h(v(o[0]), p[0]).outs() });
}

#[test]
fn m_srai_w() {
    run_macro("m_SRAI_W", total_for((0..32).collect::<Vec<i32>>().len()), 1, &[], imm_params(0..32), |p, o| { let _ = (p, o); mm::srai_w(v(o[0]), p[0]).outs() });
}

#[test]
fn m_srli_b() {
    run_macro("m_SRLI_B", total_for((0..8).collect::<Vec<i32>>().len()), 1, &[], imm_params(0..8), |p, o| { let _ = (p, o); mm::srli_b(v(o[0]), p[0]).outs() });
}

#[test]
fn m_slli_h() {
    run_macro("m_SLLI_H", total_for((0..16).collect::<Vec<i32>>().len()), 1, &[], imm_params(0..16), |p, o| { let _ = (p, o); mm::slli_h(v(o[0]), p[0]).outs() });
}

#[test]
fn m_slli_b() {
    run_macro("m_SLLI_B", total_for((0..8).collect::<Vec<i32>>().len()), 1, &[], imm_params(0..8), |p, o| { let _ = (p, o); mm::slli_b(v(o[0]), p[0]).outs() });
}

#[test]
fn m_andi_b() {
    run_macro("m_ANDI_B", total_for((0..256).collect::<Vec<i32>>().len()), 1, &[], imm_params(0..256), |p, o| { let _ = (p, o); mm::andi_b(v(o[0]), p[0]).outs() });
}

#[test]
fn m_ori_b() {
    run_macro("m_ORI_B", total_for((0..256).collect::<Vec<i32>>().len()), 1, &[], imm_params(0..256), |p, o| { let _ = (p, o); mm::ori_b(v(o[0]), p[0]).outs() });
}

#[test]
fn m_srai_w2_sw() {
    run_macro("m_SRAI_W2_SW", total_for((0..32).collect::<Vec<i32>>().len()), 2, &[], imm_params(0..32), |p, o| { let _ = (p, o); mm::srai_w2_sw(v(o[0]), v(o[1]), p[0]).outs() });
}

#[test]
fn m_srai_w2_uw() {
    run_macro("m_SRAI_W2_UW", total_for((0..32).collect::<Vec<i32>>().len()), 2, &[], imm_params(0..32), |p, o| { let _ = (p, o); mm::srai_w2_uw(v(o[0]), v(o[1]), p[0]).outs() });
}

#[test]
fn m_srai_h2_sh() {
    run_macro("m_SRAI_H2_SH", total_for((0..16).collect::<Vec<i32>>().len()), 2, &[], imm_params(0..16), |p, o| { let _ = (p, o); mm::srai_h2_sh(v(o[0]), v(o[1]), p[0]).outs() });
}

#[test]
fn m_srai_h2_uh() {
    run_macro("m_SRAI_H2_UH", total_for((0..16).collect::<Vec<i32>>().len()), 2, &[], imm_params(0..16), |p, o| { let _ = (p, o); mm::srai_h2_uh(v(o[0]), v(o[1]), p[0]).outs() });
}

#[test]
fn m_srari_w2_sw() {
    run_macro("m_SRARI_W2_SW", total_for((0..32).collect::<Vec<i32>>().len()), 2, &[], imm_params(0..32), |p, o| { let _ = (p, o); mm::srari_w2_sw(v(o[0]), v(o[1]), p[0]).outs() });
}

#[test]
fn m_srai_w4_sw() {
    run_macro("m_SRAI_W4_SW", total_for((0..32).collect::<Vec<i32>>().len()), 4, &[], imm_params(0..32), |p, o| { let _ = (p, o); mm::srai_w4_sw(v(o[0]), v(o[1]), v(o[2]), v(o[3]), p[0]).outs() });
}

#[test]
fn m_srai_w4_uw() {
    run_macro("m_SRAI_W4_UW", total_for((0..32).collect::<Vec<i32>>().len()), 4, &[], imm_params(0..32), |p, o| { let _ = (p, o); mm::srai_w4_uw(v(o[0]), v(o[1]), v(o[2]), v(o[3]), p[0]).outs() });
}

#[test]
fn m_srari_w4_sh() {
    run_macro("m_SRARI_W4_SH", total_for((0..32).collect::<Vec<i32>>().len()), 4, &[], imm_params(0..32), |p, o| { let _ = (p, o); mm::srari_w4_sh(v(o[0]), v(o[1]), v(o[2]), v(o[3]), p[0]).outs() });
}

#[test]
fn m_srari_w4_uw() {
    run_macro("m_SRARI_W4_UW", total_for((0..32).collect::<Vec<i32>>().len()), 4, &[], imm_params(0..32), |p, o| { let _ = (p, o); mm::srari_w4_uw(v(o[0]), v(o[1]), v(o[2]), v(o[3]), p[0]).outs() });
}

#[test]
fn m_srari_w4_sw() {
    run_macro("m_SRARI_W4_SW", total_for((0..32).collect::<Vec<i32>>().len()), 4, &[], imm_params(0..32), |p, o| { let _ = (p, o); mm::srari_w4_sw(v(o[0]), v(o[1]), v(o[2]), v(o[3]), p[0]).outs() });
}

#[test]
fn m_srar_d2_sw() {
    run_macro("m_SRAR_D2_SW", 2048, 3, &[], no_params(), |p, o| { let _ = (p, o); mm::srar_d2_sw(v(o[0]), v(o[1]), v(o[2])).outs() });
}

#[test]
fn m_srar_d2_sd() {
    run_macro("m_SRAR_D2_SD", 2048, 3, &[], no_params(), |p, o| { let _ = (p, o); mm::srar_d2_sd(v(o[0]), v(o[1]), v(o[2])).outs() });
}

#[test]
fn m_srar_d2_ud() {
    run_macro("m_SRAR_D2_UD", 2048, 3, &[], no_params(), |p, o| { let _ = (p, o); mm::srar_d2_ud(v(o[0]), v(o[1]), v(o[2])).outs() });
}

#[test]
fn m_srar_d4_sd() {
    run_macro("m_SRAR_D4_SD", 2048, 5, &[], no_params(), |p, o| { let _ = (p, o); mm::srar_d4_sd(v(o[0]), v(o[1]), v(o[2]), v(o[3]), v(o[4])).outs() });
}

#[test]
fn m_srar_d4_ud() {
    run_macro("m_SRAR_D4_UD", 2048, 5, &[], no_params(), |p, o| { let _ = (p, o); mm::srar_d4_ud(v(o[0]), v(o[1]), v(o[2]), v(o[3]), v(o[4])).outs() });
}

#[test]
fn m_addvi_h2_sh() {
    run_macro("m_ADDVI_H2_SH", total_for((0..32).collect::<Vec<i32>>().len()), 2, &[], imm_params(0..32), |p, o| { let _ = (p, o); mm::addvi_h2_sh(v(o[0]), p[0], v(o[1]), (p[0] ^ 21) & 31).outs() });
}

#[test]
fn m_addvi_h2_uh() {
    run_macro("m_ADDVI_H2_UH", total_for((0..32).collect::<Vec<i32>>().len()), 2, &[], imm_params(0..32), |p, o| { let _ = (p, o); mm::addvi_h2_uh(v(o[0]), p[0], v(o[1]), (p[0] ^ 21) & 31).outs() });
}

#[test]
fn m_addvi_w2_sw() {
    run_macro("m_ADDVI_W2_SW", total_for((0..32).collect::<Vec<i32>>().len()), 2, &[], imm_params(0..32), |p, o| { let _ = (p, o); mm::addvi_w2_sw(v(o[0]), p[0], v(o[1]), (p[0] ^ 21) & 31).outs() });
}

#[test]
fn m_dotp_sb2_sh() {
    run_macro("m_DOTP_SB2_SH", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::dotp_sb2_sh(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_dotp_sh2_sw() {
    run_macro("m_DOTP_SH2_SW", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::dotp_sh2_sw(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_dotp_uw2_ud() {
    run_macro("m_DOTP_UW2_UD", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::dotp_uw2_ud(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_dpadd_sh2_sw() {
    run_macro("m_DPADD_SH2_SW", 2048, 6, &[], no_params(), |p, o| { let _ = (p, o); mm::dpadd_sh2_sw(v(o[0]), v(o[1]), v(o[2]), v(o[3]), v(o[4]), v(o[5])).outs() });
}

#[test]
fn m_aver_ub2_ub() {
    run_macro("m_AVER_UB2_UB", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::aver_ub2_ub(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_clip_sh_0_255() {
    run_macro("m_CLIP_SH_0_255", 2048, 1, &[], no_params(), |p, o| { let _ = (p, o); mm::clip_sh_0_255(v(o[0])).outs() });
}

#[test]
fn m_clip_uh_0_255() {
    run_macro("m_CLIP_UH_0_255", 2048, 1, &[], no_params(), |p, o| { let _ = (p, o); mm::clip_uh_0_255(v(o[0])).outs() });
}

#[test]
fn m_clip_sw_0_255() {
    run_macro("m_CLIP_SW_0_255", 2048, 1, &[], no_params(), |p, o| { let _ = (p, o); mm::clip_sw_0_255(v(o[0])).outs() });
}

#[test]
fn m_clip_sh2_0_255() {
    run_macro("m_CLIP_SH2_0_255", 2048, 2, &[], no_params(), |p, o| { let _ = (p, o); mm::clip_sh2_0_255(v(o[0]), v(o[1])).outs() });
}

#[test]
fn m_clip_uh2_0_255() {
    run_macro("m_CLIP_UH2_0_255", 2048, 2, &[], no_params(), |p, o| { let _ = (p, o); mm::clip_uh2_0_255(v(o[0]), v(o[1])).outs() });
}

#[test]
fn m_clip_sh4_0_255() {
    run_macro("m_CLIP_SH4_0_255", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::clip_sh4_0_255(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_clip_sw4_0_255() {
    run_macro("m_CLIP_SW4_0_255", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::clip_sw4_0_255(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_hadd_sw_s32() {
    run_macro("m_HADD_SW_S32", 2048, 1, &[], no_params(), |p, o| { let _ = (p, o); scalar32(mm::hadd_sw_s32(V4i32::from_bytes(o[0])) as u32).outs() });
}

#[test]
fn m_hadd_sh_s32() {
    run_macro("m_HADD_SH_S32", 2048, 1, &[], no_params(), |p, o| { let _ = (p, o); scalar32(mm::hadd_sh_s32(V8i16::from_bytes(o[0])) as u32).outs() });
}

#[test]
fn m_hadd_uh_u32() {
    run_macro("m_HADD_UH_U32", 2048, 1, &[], no_params(), |p, o| { let _ = (p, o); scalar32(mm::hadd_uh_u32(V8u16::from_bytes(o[0])) as u32).outs() });
}

#[test]
fn m_hadd_sh2_sw() {
    run_macro("m_HADD_SH2_SW", 2048, 2, &[], no_params(), |p, o| { let _ = (p, o); mm::hadd_sh2_sw(v(o[0]), v(o[1])).outs() });
}

#[test]
fn m_hadd_sh4_sw() {
    run_macro("m_HADD_SH4_SW", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::hadd_sh4_sw(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_hsub_ub2_uh() {
    run_macro("m_HSUB_UB2_UH", 2048, 2, &[], no_params(), |p, o| { let _ = (p, o); mm::hsub_ub2_uh(v(o[0]), v(o[1])).outs() });
}

#[test]
fn m_hsub_ub2_sh() {
    run_macro("m_HSUB_UB2_SH", 2048, 2, &[], no_params(), |p, o| { let _ = (p, o); mm::hsub_ub2_sh(v(o[0]), v(o[1])).outs() });
}

#[test]
fn m_hsub_ub2_sw() {
    run_macro("m_HSUB_UB2_SW", 2048, 2, &[], no_params(), |p, o| { let _ = (p, o); mm::hsub_ub2_sw(v(o[0]), v(o[1])).outs() });
}

#[test]
fn m_insert_w2_ub() {
    run_macro("m_INSERT_W2_UB", 2048, 1, &[], gp_params(4), |p, o| { let _ = (p, o); mm::insert_w2_ub(p[0] as u32, p[1] as u32, v(o[0])).outs() });
}

#[test]
fn m_insert_w2_sb() {
    run_macro("m_INSERT_W2_SB", 2048, 1, &[], gp_params(4), |p, o| { let _ = (p, o); mm::insert_w2_sb(p[0] as u32, p[1] as u32, v(o[0])).outs() });
}

#[test]
fn m_insert_w4_ub() {
    run_macro("m_INSERT_W4_UB", 2048, 1, &[], gp_params(4), |p, o| { let _ = (p, o); mm::insert_w4_ub(p[0] as u32, p[1] as u32, p[2] as u32, p[3] as u32, v(o[0])).outs() });
}

#[test]
fn m_insert_w4_sb() {
    run_macro("m_INSERT_W4_SB", 2048, 1, &[], gp_params(4), |p, o| { let _ = (p, o); mm::insert_w4_sb(p[0] as u32, p[1] as u32, p[2] as u32, p[3] as u32, v(o[0])).outs() });
}

#[test]
fn m_insert_w4_sw() {
    run_macro("m_INSERT_W4_SW", 2048, 1, &[], gp_params(4), |p, o| { let _ = (p, o); mm::insert_w4_sw(p[0] as u32, p[1] as u32, p[2] as u32, p[3] as u32, v(o[0])).outs() });
}

#[test]
fn m_insert_d2_ub() {
    run_macro("m_INSERT_D2_UB", 2048, 1, &[], gp_params(4), |p, o| { let _ = (p, o); mm::insert_d2_ub(((p[1] as u32 as u64) << 32) | p[0] as u32 as u64, ((p[3] as u32 as u64) << 32) | p[2] as u32 as u64, v(o[0])).outs() });
}

#[test]
fn m_insert_d2_sb() {
    run_macro("m_INSERT_D2_SB", 2048, 1, &[], gp_params(4), |p, o| { let _ = (p, o); mm::insert_d2_sb(((p[1] as u32 as u64) << 32) | p[0] as u32 as u64, ((p[3] as u32 as u64) << 32) | p[2] as u32 as u64, v(o[0])).outs() });
}

#[test]
fn m_fill_w2_sw() {
    run_macro("m_FILL_W2_SW", 2048, 0, &[], gp_params(4), |p, o| { let _ = (p, o); mm::fill_w2_sw(p[0], p[1]).outs() });
}

#[test]
fn m_unpck_r_sh_sw() {
    run_macro("m_UNPCK_R_SH_SW", 2048, 1, &[], no_params(), |p, o| { let _ = (p, o); mm::unpck_r_sh_sw(v(o[0])).outs() });
}

#[test]
fn m_unpck_sh_sw() {
    run_macro("m_UNPCK_SH_SW", 2048, 1, &[], no_params(), |p, o| { let _ = (p, o); mm::unpck_sh_sw(v(o[0])).outs() });
}

#[test]
fn m_transpose4x4_sw_sw() {
    run_macro("m_TRANSPOSE4x4_SW_SW", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::transpose4x4_sw_sw(v(o[0]), v(o[1]), v(o[2]), v(o[3])).outs() });
}

#[test]
fn m_transpose16x4_ub_ub() {
    run_macro("m_TRANSPOSE16x4_UB_UB", 2048, 16, &[], no_params(), |p, o| { let _ = (p, o); mm::transpose16x4_ub_ub(v(o[0]), v(o[1]), v(o[2]), v(o[3]), v(o[4]), v(o[5]), v(o[6]), v(o[7]), v(o[8]), v(o[9]), v(o[10]), v(o[11]), v(o[12]), v(o[13]), v(o[14]), v(o[15])).outs() });
}

#[test]
fn m_transpose16x8_ub_ub() {
    run_macro("m_TRANSPOSE16x8_UB_UB", 2048, 16, &[], no_params(), |p, o| { let _ = (p, o); mm::transpose16x8_ub_ub(v(o[0]), v(o[1]), v(o[2]), v(o[3]), v(o[4]), v(o[5]), v(o[6]), v(o[7]), v(o[8]), v(o[9]), v(o[10]), v(o[11]), v(o[12]), v(o[13]), v(o[14]), v(o[15])).outs() });
}

#[test]
fn m_add2_sw() {
    run_macro("m_ADD2_sw", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::add2(V4i32::from_bytes(o[0]), V4i32::from_bytes(o[1]), V4i32::from_bytes(o[2]), V4i32::from_bytes(o[3])).outs() });
}

#[test]
fn m_add4_sw() {
    run_macro("m_ADD4_sw", 2048, 8, &[], no_params(), |p, o| { let _ = (p, o); mm::add4(V4i32::from_bytes(o[0]), V4i32::from_bytes(o[1]), V4i32::from_bytes(o[2]), V4i32::from_bytes(o[3]), V4i32::from_bytes(o[4]), V4i32::from_bytes(o[5]), V4i32::from_bytes(o[6]), V4i32::from_bytes(o[7])).outs() });
}

#[test]
fn m_sub2_sw() {
    run_macro("m_SUB2_sw", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::sub2(V4i32::from_bytes(o[0]), V4i32::from_bytes(o[1]), V4i32::from_bytes(o[2]), V4i32::from_bytes(o[3])).outs() });
}

#[test]
fn m_sub3_sw() {
    run_macro("m_SUB3_sw", 2048, 6, &[], no_params(), |p, o| { let _ = (p, o); mm::sub3(V4i32::from_bytes(o[0]), V4i32::from_bytes(o[1]), V4i32::from_bytes(o[2]), V4i32::from_bytes(o[3]), V4i32::from_bytes(o[4]), V4i32::from_bytes(o[5])).outs() });
}

#[test]
fn m_sub4_sw() {
    run_macro("m_SUB4_sw", 2048, 8, &[], no_params(), |p, o| { let _ = (p, o); mm::sub4(V4i32::from_bytes(o[0]), V4i32::from_bytes(o[1]), V4i32::from_bytes(o[2]), V4i32::from_bytes(o[3]), V4i32::from_bytes(o[4]), V4i32::from_bytes(o[5]), V4i32::from_bytes(o[6]), V4i32::from_bytes(o[7])).outs() });
}

#[test]
fn m_addsub2_sw() {
    run_macro("m_ADDSUB2_sw", 2048, 2, &[], no_params(), |p, o| { let _ = (p, o); mm::addsub2(V4i32::from_bytes(o[0]), V4i32::from_bytes(o[1])).outs() });
}

#[test]
fn m_mul2_sw() {
    run_macro("m_MUL2_sw", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::mul2(V4i32::from_bytes(o[0]), V4i32::from_bytes(o[1]), V4i32::from_bytes(o[2]), V4i32::from_bytes(o[3])).outs() });
}

#[test]
fn m_mul4_sw() {
    run_macro("m_MUL4_sw", 2048, 8, &[], no_params(), |p, o| { let _ = (p, o); mm::mul4(V4i32::from_bytes(o[0]), V4i32::from_bytes(o[1]), V4i32::from_bytes(o[2]), V4i32::from_bytes(o[3]), V4i32::from_bytes(o[4]), V4i32::from_bytes(o[5]), V4i32::from_bytes(o[6]), V4i32::from_bytes(o[7])).outs() });
}

#[test]
fn m_butterfly_4_sw() {
    run_macro("m_BUTTERFLY_4_sw", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::butterfly_4(V4i32::from_bytes(o[0]), V4i32::from_bytes(o[1]), V4i32::from_bytes(o[2]), V4i32::from_bytes(o[3])).outs() });
}

#[test]
fn m_add2_sh() {
    run_macro("m_ADD2_sh", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::add2(V8i16::from_bytes(o[0]), V8i16::from_bytes(o[1]), V8i16::from_bytes(o[2]), V8i16::from_bytes(o[3])).outs() });
}

#[test]
fn m_add4_sh() {
    run_macro("m_ADD4_sh", 2048, 8, &[], no_params(), |p, o| { let _ = (p, o); mm::add4(V8i16::from_bytes(o[0]), V8i16::from_bytes(o[1]), V8i16::from_bytes(o[2]), V8i16::from_bytes(o[3]), V8i16::from_bytes(o[4]), V8i16::from_bytes(o[5]), V8i16::from_bytes(o[6]), V8i16::from_bytes(o[7])).outs() });
}

#[test]
fn m_sub2_sh() {
    run_macro("m_SUB2_sh", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::sub2(V8i16::from_bytes(o[0]), V8i16::from_bytes(o[1]), V8i16::from_bytes(o[2]), V8i16::from_bytes(o[3])).outs() });
}

#[test]
fn m_sub3_sh() {
    run_macro("m_SUB3_sh", 2048, 6, &[], no_params(), |p, o| { let _ = (p, o); mm::sub3(V8i16::from_bytes(o[0]), V8i16::from_bytes(o[1]), V8i16::from_bytes(o[2]), V8i16::from_bytes(o[3]), V8i16::from_bytes(o[4]), V8i16::from_bytes(o[5])).outs() });
}

#[test]
fn m_sub4_sh() {
    run_macro("m_SUB4_sh", 2048, 8, &[], no_params(), |p, o| { let _ = (p, o); mm::sub4(V8i16::from_bytes(o[0]), V8i16::from_bytes(o[1]), V8i16::from_bytes(o[2]), V8i16::from_bytes(o[3]), V8i16::from_bytes(o[4]), V8i16::from_bytes(o[5]), V8i16::from_bytes(o[6]), V8i16::from_bytes(o[7])).outs() });
}

#[test]
fn m_addsub2_sh() {
    run_macro("m_ADDSUB2_sh", 2048, 2, &[], no_params(), |p, o| { let _ = (p, o); mm::addsub2(V8i16::from_bytes(o[0]), V8i16::from_bytes(o[1])).outs() });
}

#[test]
fn m_mul2_sh() {
    run_macro("m_MUL2_sh", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::mul2(V8i16::from_bytes(o[0]), V8i16::from_bytes(o[1]), V8i16::from_bytes(o[2]), V8i16::from_bytes(o[3])).outs() });
}

#[test]
fn m_mul4_sh() {
    run_macro("m_MUL4_sh", 2048, 8, &[], no_params(), |p, o| { let _ = (p, o); mm::mul4(V8i16::from_bytes(o[0]), V8i16::from_bytes(o[1]), V8i16::from_bytes(o[2]), V8i16::from_bytes(o[3]), V8i16::from_bytes(o[4]), V8i16::from_bytes(o[5]), V8i16::from_bytes(o[6]), V8i16::from_bytes(o[7])).outs() });
}

#[test]
fn m_butterfly_4_sh() {
    run_macro("m_BUTTERFLY_4_sh", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::butterfly_4(V8i16::from_bytes(o[0]), V8i16::from_bytes(o[1]), V8i16::from_bytes(o[2]), V8i16::from_bytes(o[3])).outs() });
}

#[test]
fn m_add2_ub() {
    run_macro("m_ADD2_ub", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::add2(V16u8::from_bytes(o[0]), V16u8::from_bytes(o[1]), V16u8::from_bytes(o[2]), V16u8::from_bytes(o[3])).outs() });
}

#[test]
fn m_add4_ub() {
    run_macro("m_ADD4_ub", 2048, 8, &[], no_params(), |p, o| { let _ = (p, o); mm::add4(V16u8::from_bytes(o[0]), V16u8::from_bytes(o[1]), V16u8::from_bytes(o[2]), V16u8::from_bytes(o[3]), V16u8::from_bytes(o[4]), V16u8::from_bytes(o[5]), V16u8::from_bytes(o[6]), V16u8::from_bytes(o[7])).outs() });
}

#[test]
fn m_sub2_ub() {
    run_macro("m_SUB2_ub", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::sub2(V16u8::from_bytes(o[0]), V16u8::from_bytes(o[1]), V16u8::from_bytes(o[2]), V16u8::from_bytes(o[3])).outs() });
}

#[test]
fn m_sub3_ub() {
    run_macro("m_SUB3_ub", 2048, 6, &[], no_params(), |p, o| { let _ = (p, o); mm::sub3(V16u8::from_bytes(o[0]), V16u8::from_bytes(o[1]), V16u8::from_bytes(o[2]), V16u8::from_bytes(o[3]), V16u8::from_bytes(o[4]), V16u8::from_bytes(o[5])).outs() });
}

#[test]
fn m_sub4_ub() {
    run_macro("m_SUB4_ub", 2048, 8, &[], no_params(), |p, o| { let _ = (p, o); mm::sub4(V16u8::from_bytes(o[0]), V16u8::from_bytes(o[1]), V16u8::from_bytes(o[2]), V16u8::from_bytes(o[3]), V16u8::from_bytes(o[4]), V16u8::from_bytes(o[5]), V16u8::from_bytes(o[6]), V16u8::from_bytes(o[7])).outs() });
}

#[test]
fn m_addsub2_ub() {
    run_macro("m_ADDSUB2_ub", 2048, 2, &[], no_params(), |p, o| { let _ = (p, o); mm::addsub2(V16u8::from_bytes(o[0]), V16u8::from_bytes(o[1])).outs() });
}

#[test]
fn m_mul2_ub() {
    run_macro("m_MUL2_ub", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::mul2(V16u8::from_bytes(o[0]), V16u8::from_bytes(o[1]), V16u8::from_bytes(o[2]), V16u8::from_bytes(o[3])).outs() });
}

#[test]
fn m_mul4_ub() {
    run_macro("m_MUL4_ub", 2048, 8, &[], no_params(), |p, o| { let _ = (p, o); mm::mul4(V16u8::from_bytes(o[0]), V16u8::from_bytes(o[1]), V16u8::from_bytes(o[2]), V16u8::from_bytes(o[3]), V16u8::from_bytes(o[4]), V16u8::from_bytes(o[5]), V16u8::from_bytes(o[6]), V16u8::from_bytes(o[7])).outs() });
}

#[test]
fn m_butterfly_4_ub() {
    run_macro("m_BUTTERFLY_4_ub", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::butterfly_4(V16u8::from_bytes(o[0]), V16u8::from_bytes(o[1]), V16u8::from_bytes(o[2]), V16u8::from_bytes(o[3])).outs() });
}

#[test]
fn m_add2_sd() {
    run_macro("m_ADD2_sd", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::add2(V2i64::from_bytes(o[0]), V2i64::from_bytes(o[1]), V2i64::from_bytes(o[2]), V2i64::from_bytes(o[3])).outs() });
}

#[test]
fn m_add4_sd() {
    run_macro("m_ADD4_sd", 2048, 8, &[], no_params(), |p, o| { let _ = (p, o); mm::add4(V2i64::from_bytes(o[0]), V2i64::from_bytes(o[1]), V2i64::from_bytes(o[2]), V2i64::from_bytes(o[3]), V2i64::from_bytes(o[4]), V2i64::from_bytes(o[5]), V2i64::from_bytes(o[6]), V2i64::from_bytes(o[7])).outs() });
}

#[test]
fn m_sub2_sd() {
    run_macro("m_SUB2_sd", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::sub2(V2i64::from_bytes(o[0]), V2i64::from_bytes(o[1]), V2i64::from_bytes(o[2]), V2i64::from_bytes(o[3])).outs() });
}

#[test]
fn m_sub3_sd() {
    run_macro("m_SUB3_sd", 2048, 6, &[], no_params(), |p, o| { let _ = (p, o); mm::sub3(V2i64::from_bytes(o[0]), V2i64::from_bytes(o[1]), V2i64::from_bytes(o[2]), V2i64::from_bytes(o[3]), V2i64::from_bytes(o[4]), V2i64::from_bytes(o[5])).outs() });
}

#[test]
fn m_sub4_sd() {
    run_macro("m_SUB4_sd", 2048, 8, &[], no_params(), |p, o| { let _ = (p, o); mm::sub4(V2i64::from_bytes(o[0]), V2i64::from_bytes(o[1]), V2i64::from_bytes(o[2]), V2i64::from_bytes(o[3]), V2i64::from_bytes(o[4]), V2i64::from_bytes(o[5]), V2i64::from_bytes(o[6]), V2i64::from_bytes(o[7])).outs() });
}

#[test]
fn m_addsub2_sd() {
    run_macro("m_ADDSUB2_sd", 2048, 2, &[], no_params(), |p, o| { let _ = (p, o); mm::addsub2(V2i64::from_bytes(o[0]), V2i64::from_bytes(o[1])).outs() });
}

#[test]
fn m_mul2_sd() {
    run_macro("m_MUL2_sd", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::mul2(V2i64::from_bytes(o[0]), V2i64::from_bytes(o[1]), V2i64::from_bytes(o[2]), V2i64::from_bytes(o[3])).outs() });
}

#[test]
fn m_mul4_sd() {
    run_macro("m_MUL4_sd", 2048, 8, &[], no_params(), |p, o| { let _ = (p, o); mm::mul4(V2i64::from_bytes(o[0]), V2i64::from_bytes(o[1]), V2i64::from_bytes(o[2]), V2i64::from_bytes(o[3]), V2i64::from_bytes(o[4]), V2i64::from_bytes(o[5]), V2i64::from_bytes(o[6]), V2i64::from_bytes(o[7])).outs() });
}

#[test]
fn m_butterfly_4_sd() {
    run_macro("m_BUTTERFLY_4_sd", 2048, 4, &[], no_params(), |p, o| { let _ = (p, o); mm::butterfly_4(V2i64::from_bytes(o[0]), V2i64::from_bytes(o[1]), V2i64::from_bytes(o[2]), V2i64::from_bytes(o[3])).outs() });
}
// GENERATED-END

// ---------------------------------------------------------------------------------------------------------------
// Memory macros (LD_*, ST_*, LW, SW4, ST4x4_UB, ADDBLK_ST4x4_UB, ...): case buffer = 256-byte memory region, input
// vector slots at 256.., output slots at 384.. (see g_msa_core.c).
const MEM_IN: usize = 256;
const MEM_OUT: usize = 384;
const MEM_BUF: usize = 512;

/// Element types of the C pointer the macro is applied to (native-endian memory image).
trait Elem: Copy + webp::dsp::msa::MsaMem {
    fn from_ne(b: &[u8]) -> Self;
    fn put_ne(self, out: &mut Vec<u8>);
}
macro_rules! elem_impl {
    ($($t:ty),*) => {$(impl Elem for $t {
        fn from_ne(b: &[u8]) -> Self { <$t>::from_ne_bytes(b.try_into().unwrap()) }
        fn put_ne(self, out: &mut Vec<u8>) { out.extend_from_slice(&self.to_ne_bytes()) }
    })*};
}
elem_impl!(u8, i8, u16, i16, u32, i32);
fn elems<T: Elem>(reg: &[u8]) -> Vec<T> {
    reg.chunks_exact(core::mem::size_of::<T>()).map(T::from_ne).collect()
}
fn put_elems<T: Elem>(reg: &mut Vec<u8>, m: &[T]) {
    let mut out = Vec::with_capacity(reg.len());
    for &e in m {
        e.put_ne(&mut out);
    }
    *reg = out;
}

struct Scalar64(u64);
fn scalar64(v: u64) -> Scalar64 {
    Scalar64(v)
}
impl Outs for Scalar64 {
    fn outs(self) -> Vec<[u8; 16]> {
        let mut o = [0u8; 16];
        o[..8].copy_from_slice(&self.0.to_le_bytes());
        vec![o]
    }
}
struct Words4([u32; 4]);
fn words4(r: (u32, u32, u32, u32)) -> Words4 {
    Words4([r.0, r.1, r.2, r.3])
}
impl Outs for Words4 {
    fn outs(self) -> Vec<[u8; 16]> {
        let mut o = [0u8; 16];
        for (i, w) in self.0.iter().enumerate() {
            o[i * 4..i * 4 + 4].copy_from_slice(&w.to_le_bytes());
        }
        vec![o]
    }
}

/// Access pattern of a memory macro: `rows` accesses of `width` bytes at byte positions `base + k * stride`.
struct MemShape {
    es: usize,
    rows: usize,
    width: usize,
    align: usize,
    strides: &'static [i32],
    byte_unit: bool,
}
enum MemExtra {
    /// params[2] in `0..n` (a selector of a compile-time variant of the macro).
    Sel(i32),
    /// `n` random GP-register values in params[2..].
    Gp(usize),
}

fn run_mem(
    name: &str,
    shape: &MemShape,
    extra: MemExtra,
    f: impl Fn(&[i32], &mut Vec<u8>, &[[u8; 16]]) -> Vec<[u8; 16]>,
) {
    let mut rng = Rng(seed_of(name));
    let cases: Vec<Case> = (0..2048)
        .map(|_| {
            // pick a stride and a base such that every access stays inside the 256-byte region
            let (base, stride) = loop {
                let stride = shape.strides[rng.below(shape.strides.len() as u32) as usize] as i64;
                let slots = (256 - shape.width) / shape.align + 1;
                let base = (rng.below(slots as u32) as usize * shape.align) as i64;
                if (0..shape.rows as i64).all(|k| {
                    let pos = base + k * stride;
                    pos >= 0 && pos + shape.width as i64 <= 256
                }) {
                    break (base, stride);
                }
            };
            let mut p = vec![(base as usize / shape.es) as i32, if shape.byte_unit { stride as i32 } else { stride as i32 / shape.es as i32 }];
            match extra {
                MemExtra::Sel(n) => p.push(rng.below(n as u32) as i32),
                MemExtra::Gp(n) => (0..n).for_each(|_| p.push(rand_gp(&mut rng))),
            }
            let mut buf = vec![0u8; MEM_BUF];
            buf[..256].copy_from_slice(&rng.bytes(256));
            for k in 0..8 {
                let x = rand_vec(&mut rng);
                buf[MEM_IN + k * SLOT..MEM_IN + (k + 1) * SLOT].copy_from_slice(&x);
            }
            Case::new(&format!("msa/{name}"), &p, buf)
        })
        .collect();
    let n = compare_with_c(&cases, |c| {
        let mut reg = c.buf[..256].to_vec();
        let ins: Vec<[u8; 16]> = (0..8).map(|k| c.buf[MEM_IN + k * SLOT..MEM_IN + (k + 1) * SLOT].try_into().unwrap()).collect();
        let outs = f(&c.params, &mut reg, &ins);
        let mut out = c.buf.clone();
        out[..256].copy_from_slice(&reg);
        for (k, o) in outs.iter().enumerate() {
            out[MEM_OUT + k * SLOT..MEM_OUT + (k + 1) * SLOT].copy_from_slice(o);
        }
        out
    });
    println!("{name}: {n} differential cases matched (0 mismatches)");
}

// MEM-BEGIN (gen_mem.py)
#[test]
#[allow(unused_variables)]
fn mem_ld_ub() {
    run_mem("mem_LD_UB", &MemShape { es: 1, rows: 1, width: 16, align: 16, strides: &[16,32,48,-16,-32], byte_unit: false }, MemExtra::Gp(0), |p, reg, ins| {
        let m = elems::<u8>(reg);
        vec![mm::ld_ub(&m, p[0] as usize).to_bytes()]
    });
}

#[test]
#[allow(unused_variables)]
fn mem_ld_ub2() {
    run_mem("mem_LD_UB2", &MemShape { es: 1, rows: 2, width: 16, align: 16, strides: &[16,32,48,-16,-32], byte_unit: false }, MemExtra::Gp(0), |p, reg, ins| {
        let m = elems::<u8>(reg);
        mm::ld_ub2(&m, p[0] as usize, p[1] as isize).outs()
    });
}

#[test]
#[allow(unused_variables)]
fn mem_ld_ub3() {
    run_mem("mem_LD_UB3", &MemShape { es: 1, rows: 3, width: 16, align: 16, strides: &[16,32,48,-16,-32], byte_unit: false }, MemExtra::Gp(0), |p, reg, ins| {
        let m = elems::<u8>(reg);
        mm::ld_ub3(&m, p[0] as usize, p[1] as isize).outs()
    });
}

#[test]
#[allow(unused_variables)]
fn mem_ld_ub4() {
    run_mem("mem_LD_UB4", &MemShape { es: 1, rows: 4, width: 16, align: 16, strides: &[16,32,48,-16,-32], byte_unit: false }, MemExtra::Gp(0), |p, reg, ins| {
        let m = elems::<u8>(reg);
        mm::ld_ub4(&m, p[0] as usize, p[1] as isize).outs()
    });
}

#[test]
#[allow(unused_variables)]
fn mem_ld_ub8() {
    run_mem("mem_LD_UB8", &MemShape { es: 1, rows: 8, width: 16, align: 16, strides: &[16,32,48,-16,-32], byte_unit: false }, MemExtra::Gp(0), |p, reg, ins| {
        let m = elems::<u8>(reg);
        mm::ld_ub8(&m, p[0] as usize, p[1] as isize).outs()
    });
}

#[test]
#[allow(unused_variables)]
fn mem_ld_sb() {
    run_mem("mem_LD_SB", &MemShape { es: 1, rows: 1, width: 16, align: 16, strides: &[16,32,48,-16,-32], byte_unit: false }, MemExtra::Gp(0), |p, reg, ins| {
        let m = elems::<i8>(reg);
        vec![mm::ld_sb(&m, p[0] as usize).to_bytes()]
    });
}

#[test]
#[allow(unused_variables)]
fn mem_ld_sb2() {
    run_mem("mem_LD_SB2", &MemShape { es: 1, rows: 2, width: 16, align: 16, strides: &[16,32,48,-16,-32], byte_unit: false }, MemExtra::Gp(0), |p, reg, ins| {
        let m = elems::<i8>(reg);
        mm::ld_sb2(&m, p[0] as usize, p[1] as isize).outs()
    });
}

#[test]
#[allow(unused_variables)]
fn mem_ld_sb3() {
    run_mem("mem_LD_SB3", &MemShape { es: 1, rows: 3, width: 16, align: 16, strides: &[16,32,48,-16,-32], byte_unit: false }, MemExtra::Gp(0), |p, reg, ins| {
        let m = elems::<i8>(reg);
        mm::ld_sb3(&m, p[0] as usize, p[1] as isize).outs()
    });
}

#[test]
#[allow(unused_variables)]
fn mem_ld_sb4() {
    run_mem("mem_LD_SB4", &MemShape { es: 1, rows: 4, width: 16, align: 16, strides: &[16,32,48,-16,-32], byte_unit: false }, MemExtra::Gp(0), |p, reg, ins| {
        let m = elems::<i8>(reg);
        mm::ld_sb4(&m, p[0] as usize, p[1] as isize).outs()
    });
}

#[test]
#[allow(unused_variables)]
fn mem_ld_sb8() {
    run_mem("mem_LD_SB8", &MemShape { es: 1, rows: 8, width: 16, align: 16, strides: &[16,32,48,-16,-32], byte_unit: false }, MemExtra::Gp(0), |p, reg, ins| {
        let m = elems::<i8>(reg);
        mm::ld_sb8(&m, p[0] as usize, p[1] as isize).outs()
    });
}

#[test]
#[allow(unused_variables)]
fn mem_ld_uh() {
    run_mem("mem_LD_UH", &MemShape { es: 2, rows: 1, width: 16, align: 16, strides: &[16,32,48,-16,-32], byte_unit: false }, MemExtra::Gp(0), |p, reg, ins| {
        let m = elems::<u16>(reg);
        vec![mm::ld_uh(&m, p[0] as usize).to_bytes()]
    });
}

#[test]
#[allow(unused_variables)]
fn mem_ld_uh2() {
    run_mem("mem_LD_UH2", &MemShape { es: 2, rows: 2, width: 16, align: 16, strides: &[16,32,48,-16,-32], byte_unit: false }, MemExtra::Gp(0), |p, reg, ins| {
        let m = elems::<u16>(reg);
        mm::ld_uh2(&m, p[0] as usize, p[1] as isize).outs()
    });
}

#[test]
#[allow(unused_variables)]
fn mem_ld_sh() {
    run_mem("mem_LD_SH", &MemShape { es: 2, rows: 1, width: 16, align: 16, strides: &[16,32,48,-16,-32], byte_unit: false }, MemExtra::Gp(0), |p, reg, ins| {
        let m = elems::<i16>(reg);
        vec![mm::ld_sh(&m, p[0] as usize).to_bytes()]
    });
}

#[test]
#[allow(unused_variables)]
fn mem_ld_sh2() {
    run_mem("mem_LD_SH2", &MemShape { es: 2, rows: 2, width: 16, align: 16, strides: &[16,32,48,-16,-32], byte_unit: false }, MemExtra::Gp(0), |p, reg, ins| {
        let m = elems::<i16>(reg);
        mm::ld_sh2(&m, p[0] as usize, p[1] as isize).outs()
    });
}

#[test]
#[allow(unused_variables)]
fn mem_ld_uw() {
    run_mem("mem_LD_UW", &MemShape { es: 4, rows: 1, width: 16, align: 16, strides: &[16,32,48,-16,-32], byte_unit: false }, MemExtra::Gp(0), |p, reg, ins| {
        let m = elems::<u32>(reg);
        vec![mm::ld_uw(&m, p[0] as usize).to_bytes()]
    });
}

#[test]
#[allow(unused_variables)]
fn mem_ld_uw2() {
    run_mem("mem_LD_UW2", &MemShape { es: 4, rows: 2, width: 16, align: 16, strides: &[16,32,48,-16,-32], byte_unit: false }, MemExtra::Gp(0), |p, reg, ins| {
        let m = elems::<u32>(reg);
        mm::ld_uw2(&m, p[0] as usize, p[1] as isize).outs()
    });
}

#[test]
#[allow(unused_variables)]
fn mem_ld_uw3() {
    run_mem("mem_LD_UW3", &MemShape { es: 4, rows: 3, width: 16, align: 16, strides: &[16,32,48,-16,-32], byte_unit: false }, MemExtra::Gp(0), |p, reg, ins| {
        let m = elems::<u32>(reg);
        mm::ld_uw3(&m, p[0] as usize, p[1] as isize).outs()
    });
}

#[test]
#[allow(unused_variables)]
fn mem_ld_uw4() {
    run_mem("mem_LD_UW4", &MemShape { es: 4, rows: 4, width: 16, align: 16, strides: &[16,32,48,-16,-32], byte_unit: false }, MemExtra::Gp(0), |p, reg, ins| {
        let m = elems::<u32>(reg);
        mm::ld_uw4(&m, p[0] as usize, p[1] as isize).outs()
    });
}

#[test]
#[allow(unused_variables)]
fn mem_ld_sw() {
    run_mem("mem_LD_SW", &MemShape { es: 4, rows: 1, width: 16, align: 16, strides: &[16,32,48,-16,-32], byte_unit: false }, MemExtra::Gp(0), |p, reg, ins| {
        let m = elems::<i32>(reg);
        vec![mm::ld_sw(&m, p[0] as usize).to_bytes()]
    });
}

#[test]
#[allow(unused_variables)]
fn mem_ld_sw2() {
    run_mem("mem_LD_SW2", &MemShape { es: 4, rows: 2, width: 16, align: 16, strides: &[16,32,48,-16,-32], byte_unit: false }, MemExtra::Gp(0), |p, reg, ins| {
        let m = elems::<i32>(reg);
        mm::ld_sw2(&m, p[0] as usize, p[1] as isize).outs()
    });
}

#[test]
#[allow(unused_variables)]
fn mem_ld_sw3() {
    run_mem("mem_LD_SW3", &MemShape { es: 4, rows: 3, width: 16, align: 16, strides: &[16,32,48,-16,-32], byte_unit: false }, MemExtra::Gp(0), |p, reg, ins| {
        let m = elems::<i32>(reg);
        mm::ld_sw3(&m, p[0] as usize, p[1] as isize).outs()
    });
}

#[test]
#[allow(unused_variables)]
fn mem_ld_sw4() {
    run_mem("mem_LD_SW4", &MemShape { es: 4, rows: 4, width: 16, align: 16, strides: &[16,32,48,-16,-32], byte_unit: false }, MemExtra::Gp(0), |p, reg, ins| {
        let m = elems::<i32>(reg);
        mm::ld_sw4(&m, p[0] as usize, p[1] as isize).outs()
    });
}

#[test]
#[allow(unused_variables)]
fn mem_st_ub() {
    run_mem("mem_ST_UB", &MemShape { es: 1, rows: 1, width: 16, align: 16, strides: &[16,32,48,-16,-32], byte_unit: false }, MemExtra::Gp(0), |p, reg, ins| {
        let mut m = elems::<u8>(reg);
        mm::st_ub(v(ins[0]), &mut m, p[0] as usize);
        put_elems(reg, &m);
        vec![]
    });
}

#[test]
#[allow(unused_variables)]
fn mem_st_ub2() {
    run_mem("mem_ST_UB2", &MemShape { es: 1, rows: 2, width: 16, align: 16, strides: &[16,32,48,-16,-32], byte_unit: false }, MemExtra::Gp(0), |p, reg, ins| {
        let mut m = elems::<u8>(reg);
        mm::st_ub2(v(ins[0]), v(ins[1]), &mut m, p[0] as usize, p[1] as isize);
        put_elems(reg, &m);
        vec![]
    });
}

#[test]
#[allow(unused_variables)]
fn mem_st_ub4() {
    run_mem("mem_ST_UB4", &MemShape { es: 1, rows: 4, width: 16, align: 16, strides: &[16,32,48,-16,-32], byte_unit: false }, MemExtra::Gp(0), |p, reg, ins| {
        let mut m = elems::<u8>(reg);
        mm::st_ub4(v(ins[0]), v(ins[1]), v(ins[2]), v(ins[3]), &mut m, p[0] as usize, p[1] as isize);
        put_elems(reg, &m);
        vec![]
    });
}

#[test]
#[allow(unused_variables)]
fn mem_st_ub8() {
    run_mem("mem_ST_UB8", &MemShape { es: 1, rows: 8, width: 16, align: 16, strides: &[16,32,48,-16,-32], byte_unit: false }, MemExtra::Gp(0), |p, reg, ins| {
        let mut m = elems::<u8>(reg);
        mm::st_ub8(v(ins[0]), v(ins[1]), v(ins[2]), v(ins[3]), v(ins[4]), v(ins[5]), v(ins[6]), v(ins[7]), &mut m, p[0] as usize, p[1] as isize);
        put_elems(reg, &m);
        vec![]
    });
}

#[test]
#[allow(unused_variables)]
fn mem_st_sb() {
    run_mem("mem_ST_SB", &MemShape { es: 1, rows: 1, width: 16, align: 16, strides: &[16,32,48,-16,-32], byte_unit: false }, MemExtra::Gp(0), |p, reg, ins| {
        let mut m = elems::<i8>(reg);
        mm::st_sb(v(ins[0]), &mut m, p[0] as usize);
        put_elems(reg, &m);
        vec![]
    });
}

#[test]
#[allow(unused_variables)]
fn mem_st_sb2() {
    run_mem("mem_ST_SB2", &MemShape { es: 1, rows: 2, width: 16, align: 16, strides: &[16,32,48,-16,-32], byte_unit: false }, MemExtra::Gp(0), |p, reg, ins| {
        let mut m = elems::<i8>(reg);
        mm::st_sb2(v(ins[0]), v(ins[1]), &mut m, p[0] as usize, p[1] as isize);
        put_elems(reg, &m);
        vec![]
    });
}

#[test]
#[allow(unused_variables)]
fn mem_st_sb4() {
    run_mem("mem_ST_SB4", &MemShape { es: 1, rows: 4, width: 16, align: 16, strides: &[16,32,48,-16,-32], byte_unit: false }, MemExtra::Gp(0), |p, reg, ins| {
        let mut m = elems::<i8>(reg);
        mm::st_sb4(v(ins[0]), v(ins[1]), v(ins[2]), v(ins[3]), &mut m, p[0] as usize, p[1] as isize);
        put_elems(reg, &m);
        vec![]
    });
}

#[test]
#[allow(unused_variables)]
fn mem_st_uh() {
    run_mem("mem_ST_UH", &MemShape { es: 2, rows: 1, width: 16, align: 16, strides: &[16,32,48,-16,-32], byte_unit: false }, MemExtra::Gp(0), |p, reg, ins| {
        let mut m = elems::<u16>(reg);
        mm::st_uh(v(ins[0]), &mut m, p[0] as usize);
        put_elems(reg, &m);
        vec![]
    });
}

#[test]
#[allow(unused_variables)]
fn mem_st_uh2() {
    run_mem("mem_ST_UH2", &MemShape { es: 2, rows: 2, width: 16, align: 16, strides: &[16,32,48,-16,-32], byte_unit: false }, MemExtra::Gp(0), |p, reg, ins| {
        let mut m = elems::<u16>(reg);
        mm::st_uh2(v(ins[0]), v(ins[1]), &mut m, p[0] as usize, p[1] as isize);
        put_elems(reg, &m);
        vec![]
    });
}

#[test]
#[allow(unused_variables)]
fn mem_st_sh() {
    run_mem("mem_ST_SH", &MemShape { es: 2, rows: 1, width: 16, align: 16, strides: &[16,32,48,-16,-32], byte_unit: false }, MemExtra::Gp(0), |p, reg, ins| {
        let mut m = elems::<i16>(reg);
        mm::st_sh(v(ins[0]), &mut m, p[0] as usize);
        put_elems(reg, &m);
        vec![]
    });
}

#[test]
#[allow(unused_variables)]
fn mem_st_sh2() {
    run_mem("mem_ST_SH2", &MemShape { es: 2, rows: 2, width: 16, align: 16, strides: &[16,32,48,-16,-32], byte_unit: false }, MemExtra::Gp(0), |p, reg, ins| {
        let mut m = elems::<i16>(reg);
        mm::st_sh2(v(ins[0]), v(ins[1]), &mut m, p[0] as usize, p[1] as isize);
        put_elems(reg, &m);
        vec![]
    });
}

#[test]
#[allow(unused_variables)]
fn mem_st_uw() {
    run_mem("mem_ST_UW", &MemShape { es: 4, rows: 1, width: 16, align: 16, strides: &[16,32,48,-16,-32], byte_unit: false }, MemExtra::Gp(0), |p, reg, ins| {
        let mut m = elems::<u32>(reg);
        mm::st_uw(v(ins[0]), &mut m, p[0] as usize);
        put_elems(reg, &m);
        vec![]
    });
}

#[test]
#[allow(unused_variables)]
fn mem_st_uw2() {
    run_mem("mem_ST_UW2", &MemShape { es: 4, rows: 2, width: 16, align: 16, strides: &[16,32,48,-16,-32], byte_unit: false }, MemExtra::Gp(0), |p, reg, ins| {
        let mut m = elems::<u32>(reg);
        mm::st_uw2(v(ins[0]), v(ins[1]), &mut m, p[0] as usize, p[1] as isize);
        put_elems(reg, &m);
        vec![]
    });
}

#[test]
#[allow(unused_variables)]
fn mem_st_uw3() {
    run_mem("mem_ST_UW3", &MemShape { es: 4, rows: 3, width: 16, align: 16, strides: &[16,32,48,-16,-32], byte_unit: false }, MemExtra::Gp(0), |p, reg, ins| {
        let mut m = elems::<u32>(reg);
        mm::st_uw3(v(ins[0]), v(ins[1]), v(ins[2]), &mut m, p[0] as usize, p[1] as isize);
        put_elems(reg, &m);
        vec![]
    });
}

#[test]
#[allow(unused_variables)]
fn mem_st_uw4() {
    run_mem("mem_ST_UW4", &MemShape { es: 4, rows: 4, width: 16, align: 16, strides: &[16,32,48,-16,-32], byte_unit: false }, MemExtra::Gp(0), |p, reg, ins| {
        let mut m = elems::<u32>(reg);
        mm::st_uw4(v(ins[0]), v(ins[1]), v(ins[2]), v(ins[3]), &mut m, p[0] as usize, p[1] as isize);
        put_elems(reg, &m);
        vec![]
    });
}

#[test]
#[allow(unused_variables)]
fn mem_st_sw() {
    run_mem("mem_ST_SW", &MemShape { es: 4, rows: 1, width: 16, align: 16, strides: &[16,32,48,-16,-32], byte_unit: false }, MemExtra::Gp(0), |p, reg, ins| {
        let mut m = elems::<i32>(reg);
        mm::st_sw(v(ins[0]), &mut m, p[0] as usize);
        put_elems(reg, &m);
        vec![]
    });
}

#[test]
#[allow(unused_variables)]
fn mem_st_sw2() {
    run_mem("mem_ST_SW2", &MemShape { es: 4, rows: 2, width: 16, align: 16, strides: &[16,32,48,-16,-32], byte_unit: false }, MemExtra::Gp(0), |p, reg, ins| {
        let mut m = elems::<i32>(reg);
        mm::st_sw2(v(ins[0]), v(ins[1]), &mut m, p[0] as usize, p[1] as isize);
        put_elems(reg, &m);
        vec![]
    });
}

#[test]
#[allow(unused_variables)]
fn mem_st_sw3() {
    run_mem("mem_ST_SW3", &MemShape { es: 4, rows: 3, width: 16, align: 16, strides: &[16,32,48,-16,-32], byte_unit: false }, MemExtra::Gp(0), |p, reg, ins| {
        let mut m = elems::<i32>(reg);
        mm::st_sw3(v(ins[0]), v(ins[1]), v(ins[2]), &mut m, p[0] as usize, p[1] as isize);
        put_elems(reg, &m);
        vec![]
    });
}

#[test]
#[allow(unused_variables)]
fn mem_st_sw4() {
    run_mem("mem_ST_SW4", &MemShape { es: 4, rows: 4, width: 16, align: 16, strides: &[16,32,48,-16,-32], byte_unit: false }, MemExtra::Gp(0), |p, reg, ins| {
        let mut m = elems::<i32>(reg);
        mm::st_sw4(v(ins[0]), v(ins[1]), v(ins[2]), v(ins[3]), &mut m, p[0] as usize, p[1] as isize);
        put_elems(reg, &m);
        vec![]
    });
}

#[test]
#[allow(unused_variables)]
fn mem_lw_u8() {
    run_mem("mem_LW_u8", &MemShape { es: 1, rows: 1, width: 4, align: 1, strides: &[0], byte_unit: false }, MemExtra::Gp(0), |p, reg, ins| {
        let m = elems::<u8>(reg);
        scalar64(mm::lw(&m, p[0] as usize) as u64).outs()
    });
}

#[test]
#[allow(unused_variables)]
fn mem_lw_u32() {
    run_mem("mem_LW_u32", &MemShape { es: 4, rows: 1, width: 4, align: 4, strides: &[0], byte_unit: false }, MemExtra::Gp(0), |p, reg, ins| {
        let m = elems::<u32>(reg);
        scalar64(mm::lw(&m, p[0] as usize) as u64).outs()
    });
}

#[test]
#[allow(unused_variables)]
fn mem_lh_u8() {
    run_mem("mem_LH_u8", &MemShape { es: 1, rows: 1, width: 2, align: 1, strides: &[0], byte_unit: false }, MemExtra::Gp(0), |p, reg, ins| {
        let m = elems::<u8>(reg);
        scalar64(mm::lh(&m, p[0] as usize) as u64).outs()
    });
}

#[test]
#[allow(unused_variables)]
fn mem_lh_u16() {
    run_mem("mem_LH_u16", &MemShape { es: 2, rows: 1, width: 2, align: 2, strides: &[0], byte_unit: false }, MemExtra::Gp(0), |p, reg, ins| {
        let m = elems::<u16>(reg);
        scalar64(mm::lh(&m, p[0] as usize) as u64).outs()
    });
}

#[test]
#[allow(unused_variables)]
fn mem_ld_u8() {
    run_mem("mem_LD_u8", &MemShape { es: 1, rows: 1, width: 8, align: 1, strides: &[0], byte_unit: false }, MemExtra::Gp(0), |p, reg, ins| {
        let m = elems::<u8>(reg);
        scalar64(mm::ld(&m, p[0] as usize) as u64).outs()
    });
}

#[test]
#[allow(unused_variables)]
fn mem_ld_u32() {
    run_mem("mem_LD_u32", &MemShape { es: 4, rows: 1, width: 20, align: 4, strides: &[0], byte_unit: false }, MemExtra::Gp(0), |p, reg, ins| {
        let m = elems::<u32>(reg);
        scalar64(mm::ld(&m, p[0] as usize) as u64).outs()
    });
}

#[test]
#[allow(unused_variables)]
fn mem_sw_u8() {
    run_mem("mem_SW_u8", &MemShape { es: 1, rows: 1, width: 4, align: 1, strides: &[0], byte_unit: false }, MemExtra::Gp(2), |p, reg, ins| {
        let mut m = elems::<u8>(reg);
        mm::sw(p[2] as u32, &mut m, p[0] as usize);
        put_elems(reg, &m);
        vec![]
    });
}

#[test]
#[allow(unused_variables)]
fn mem_sw_u32() {
    run_mem("mem_SW_u32", &MemShape { es: 4, rows: 1, width: 4, align: 4, strides: &[0], byte_unit: false }, MemExtra::Gp(2), |p, reg, ins| {
        let mut m = elems::<u32>(reg);
        mm::sw(p[2] as u32, &mut m, p[0] as usize);
        put_elems(reg, &m);
        vec![]
    });
}

#[test]
#[allow(unused_variables)]
fn mem_sh_u8() {
    run_mem("mem_SH_u8", &MemShape { es: 1, rows: 1, width: 2, align: 1, strides: &[0], byte_unit: false }, MemExtra::Gp(2), |p, reg, ins| {
        let mut m = elems::<u8>(reg);
        mm::sh(p[2] as u16, &mut m, p[0] as usize);
        put_elems(reg, &m);
        vec![]
    });
}

#[test]
#[allow(unused_variables)]
fn mem_sh_u16() {
    run_mem("mem_SH_u16", &MemShape { es: 2, rows: 1, width: 2, align: 2, strides: &[0], byte_unit: false }, MemExtra::Gp(2), |p, reg, ins| {
        let mut m = elems::<u16>(reg);
        mm::sh(p[2] as u16, &mut m, p[0] as usize);
        put_elems(reg, &m);
        vec![]
    });
}

#[test]
#[allow(unused_variables)]
fn mem_sd_u8() {
    run_mem("mem_SD_u8", &MemShape { es: 1, rows: 1, width: 8, align: 1, strides: &[0], byte_unit: false }, MemExtra::Gp(2), |p, reg, ins| {
        let mut m = elems::<u8>(reg);
        mm::sd(((p[3] as u32 as u64) << 32) | p[2] as u32 as u64, &mut m, p[0] as usize);
        put_elems(reg, &m);
        vec![]
    });
}

#[test]
#[allow(unused_variables)]
fn mem_sd_u32() {
    run_mem("mem_SD_u32", &MemShape { es: 4, rows: 1, width: 8, align: 4, strides: &[0], byte_unit: false }, MemExtra::Gp(2), |p, reg, ins| {
        let mut m = elems::<u32>(reg);
        mm::sd(((p[3] as u32 as u64) << 32) | p[2] as u32 as u64, &mut m, p[0] as usize);
        put_elems(reg, &m);
        vec![]
    });
}

#[test]
#[allow(unused_variables)]
fn mem_lw4_u8() {
    run_mem("mem_LW4_u8", &MemShape { es: 1, rows: 4, width: 4, align: 1, strides: &[4,8,16,32,-4,-8,-16,5,7,12,33,-9], byte_unit: true }, MemExtra::Gp(0), |p, reg, ins| {
        let m = elems::<u8>(reg);
        let r = mm::lw4(&m, p[0] as usize, p[1] as isize);
        words4(r).outs()
    });
}

#[test]
#[allow(unused_variables)]
fn mem_lw4_u32() {
    run_mem("mem_LW4_u32", &MemShape { es: 4, rows: 4, width: 4, align: 4, strides: &[4,8,16,32,-4,-8,-16,5,7,12,33,-9], byte_unit: true }, MemExtra::Gp(0), |p, reg, ins| {
        let m = elems::<u32>(reg);
        let r = mm::lw4(&m, p[0] as usize, p[1] as isize);
        words4(r).outs()
    });
}

#[test]
#[allow(unused_variables)]
fn mem_sw4_u8() {
    run_mem("mem_SW4_u8", &MemShape { es: 1, rows: 4, width: 4, align: 1, strides: &[4,8,16,32,-4,-8,-16,5,7,12,33,-9], byte_unit: true }, MemExtra::Gp(4), |p, reg, ins| {
        let mut m = elems::<u8>(reg);
        mm::sw4(p[2] as u32, p[3] as u32, p[4] as u32, p[5] as u32, &mut m, p[0] as usize, p[1] as isize);
        put_elems(reg, &m);
        vec![]
    });
}

#[test]
#[allow(unused_variables)]
fn mem_sw4_u32() {
    run_mem("mem_SW4_u32", &MemShape { es: 4, rows: 4, width: 4, align: 4, strides: &[4,8,16,32,-4,-8,-16,5,7,12,33,-9], byte_unit: true }, MemExtra::Gp(4), |p, reg, ins| {
        let mut m = elems::<u32>(reg);
        mm::sw4(p[2] as u32, p[3] as u32, p[4] as u32, p[5] as u32, &mut m, p[0] as usize, p[1] as isize);
        put_elems(reg, &m);
        vec![]
    });
}

#[test]
#[allow(unused_variables)]
fn mem_sw3_u8() {
    run_mem("mem_SW3_u8", &MemShape { es: 1, rows: 3, width: 4, align: 1, strides: &[4,8,16,32,-4,-8,-16,5,7,12,33,-9], byte_unit: true }, MemExtra::Gp(3), |p, reg, ins| {
        let mut m = elems::<u8>(reg);
        mm::sw3(p[2] as u32, p[3] as u32, p[4] as u32, &mut m, p[0] as usize, p[1] as isize);
        put_elems(reg, &m);
        vec![]
    });
}

#[test]
#[allow(unused_variables)]
fn mem_sw3_u32() {
    run_mem("mem_SW3_u32", &MemShape { es: 4, rows: 3, width: 4, align: 4, strides: &[4,8,16,32,-4,-8,-16,5,7,12,33,-9], byte_unit: true }, MemExtra::Gp(3), |p, reg, ins| {
        let mut m = elems::<u32>(reg);
        mm::sw3(p[2] as u32, p[3] as u32, p[4] as u32, &mut m, p[0] as usize, p[1] as isize);
        put_elems(reg, &m);
        vec![]
    });
}

#[test]
#[allow(unused_variables)]
fn mem_sw2_u8() {
    run_mem("mem_SW2_u8", &MemShape { es: 1, rows: 2, width: 4, align: 1, strides: &[4,8,16,32,-4,-8,-16,5,7,12,33,-9], byte_unit: true }, MemExtra::Gp(2), |p, reg, ins| {
        let mut m = elems::<u8>(reg);
        mm::sw2(p[2] as u32, p[3] as u32, &mut m, p[0] as usize, p[1] as isize);
        put_elems(reg, &m);
        vec![]
    });
}

#[test]
#[allow(unused_variables)]
fn mem_sw2_u32() {
    run_mem("mem_SW2_u32", &MemShape { es: 4, rows: 2, width: 4, align: 4, strides: &[4,8,16,32,-4,-8,-16,5,7,12,33,-9], byte_unit: true }, MemExtra::Gp(2), |p, reg, ins| {
        let mut m = elems::<u32>(reg);
        mm::sw2(p[2] as u32, p[3] as u32, &mut m, p[0] as usize, p[1] as isize);
        put_elems(reg, &m);
        vec![]
    });
}

#[test]
#[allow(unused_variables)]
fn mem_sd4_u8() {
    run_mem("mem_SD4_u8", &MemShape { es: 1, rows: 4, width: 8, align: 1, strides: &[4,8,16,32,-4,-8,-16,5,7,12,33,-9], byte_unit: true }, MemExtra::Gp(0), |p, reg, ins| {
        let mut m = elems::<u8>(reg);
        let q = |i: usize| u64::from_le_bytes(ins[i / 2][(i % 2) * 8..(i % 2) * 8 + 8].try_into().unwrap());
        mm::sd4(q(0), q(1), q(2), q(3), &mut m, p[0] as usize, p[1] as isize);
        put_elems(reg, &m);
        vec![]
    });
}

#[test]
#[allow(unused_variables)]
fn mem_sd4_u32() {
    run_mem("mem_SD4_u32", &MemShape { es: 4, rows: 4, width: 8, align: 4, strides: &[4,8,16,32,-4,-8,-16,5,7,12,33,-9], byte_unit: true }, MemExtra::Gp(0), |p, reg, ins| {
        let mut m = elems::<u32>(reg);
        let q = |i: usize| u64::from_le_bytes(ins[i / 2][(i % 2) * 8..(i % 2) * 8 + 8].try_into().unwrap());
        mm::sd4(q(0), q(1), q(2), q(3), &mut m, p[0] as usize, p[1] as isize);
        put_elems(reg, &m);
        vec![]
    });
}

#[test]
#[allow(unused_variables)]
fn mem_st2x4_ub() {
    run_mem("mem_ST2x4_UB", &MemShape { es: 1, rows: 4, width: 2, align: 1, strides: &[2,4,8,16,-2,-8,3,7,33], byte_unit: true }, MemExtra::Sel(5), |p, reg, ins| {
        let mut m = elems::<u8>(reg);
        mm::st2x4_ub(v(ins[0]), p[2], &mut m, p[0] as usize, p[1] as isize);
        put_elems(reg, &m);
        vec![]
    });
}

#[test]
#[allow(unused_variables)]
fn mem_st4x4_ub() {
    run_mem("mem_ST4x4_UB", &MemShape { es: 1, rows: 4, width: 4, align: 1, strides: &[4,8,16,32,-4,-8,5,7,12,33], byte_unit: true }, MemExtra::Sel(5), |p, reg, ins| {
        let mut m = elems::<u8>(reg);
        match p[2] {
            0 => mm::st4x4_ub(v(ins[0]), v(ins[1]), 0, 1, 2, 3, &mut m, p[0] as usize, p[1] as isize),
            1 => mm::st4x4_ub(v(ins[0]), v(ins[1]), 3, 2, 1, 0, &mut m, p[0] as usize, p[1] as isize),
            2 => mm::st4x4_ub(v(ins[0]), v(ins[1]), 0, 2, 0, 2, &mut m, p[0] as usize, p[1] as isize),
            3 => mm::st4x4_ub(v(ins[0]), v(ins[1]), 0, 1, 0, 1, &mut m, p[0] as usize, p[1] as isize),
            4 => mm::st4x4_ub(v(ins[0]), v(ins[1]), 1, 3, 0, 2, &mut m, p[0] as usize, p[1] as isize),
            _ => unreachable!(),
        }
        put_elems(reg, &m);
        vec![]
    });
}

#[test]
#[allow(unused_variables)]
fn mem_st4x8_ub() {
    run_mem("mem_ST4x8_UB", &MemShape { es: 1, rows: 8, width: 4, align: 1, strides: &[4,8,16,-4,-8,5,7,12], byte_unit: true }, MemExtra::Gp(0), |p, reg, ins| {
        let mut m = elems::<u8>(reg);
        mm::st4x8_ub(v(ins[0]), v(ins[1]), &mut m, p[0] as usize, p[1] as isize);
        put_elems(reg, &m);
        vec![]
    });
}

#[test]
#[allow(unused_variables)]
fn mem_addblk_st4x4_ub() {
    run_mem("mem_ADDBLK_ST4x4_UB", &MemShape { es: 1, rows: 4, width: 4, align: 1, strides: &[4,8,16,32,-4,-8,5,7,12,33], byte_unit: true }, MemExtra::Gp(0), |p, reg, ins| {
        let mut m = elems::<u8>(reg);
        mm::addblk_st4x4_ub(v(ins[0]), v(ins[1]), v(ins[2]), v(ins[3]), &mut m, p[0] as usize, p[1] as isize);
        put_elems(reg, &m);
        vec![]
    });
}

#[test]
#[allow(unused_variables)]
fn mem_pckev_st4x4_ub() {
    run_mem("mem_PCKEV_ST4x4_UB", &MemShape { es: 1, rows: 4, width: 4, align: 1, strides: &[4,8,16,32,-4,-8,5,7,12,33], byte_unit: true }, MemExtra::Gp(0), |p, reg, ins| {
        let mut m = elems::<u8>(reg);
        mm::pckev_st4x4_ub(v(ins[0]), v(ins[1]), v(ins[2]), v(ins[3]), &mut m, p[0] as usize, p[1] as isize);
        put_elems(reg, &m);
        vec![]
    });
}
// MEM-END
