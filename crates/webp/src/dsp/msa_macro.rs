// Port of src/dsp/msa_macro.h: the macros of the MSA header as Rust functions, on top of the model in msa.rs.
// Copyright 2016 Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//
// Conventions (see also msa.rs):
// * Only the clang branch of the header (`#ifdef CLANG_BUILD`) is ported: it is the one built for MIPS by clang and
//   used by the oracle.
// * Name = macro name lowercased (`ILVRL_B2_UB` -> `ilvrl_b2_ub`). Macro arguments that are inputs become function
//   arguments in the C order. Macro OUTPUT arguments become return values (a tuple in the C output order); macros that
//   update an argument in place (`CLIP_SH_0_255(val)`, `SRAI_W2(in0, in1, shift)`, `INSERT_W2(in0, in1, out)`,
//   `DPADD_SH2(.., out0, out1)`) take its previous value as an argument (where the previous value matters) and return
//   the new one.
// * The `_UB/_SB/_UH/_SH/_UW/_SW/_SD/_UD` suffix is the C result type (the macro casts its result to it); the operands
//   are bit-cast to the operand type the macro uses (any [`Vector`] is accepted, like the C lax conversions).
// * Memory macros take a slice and an element offset (the C pointer), see "memory access" below.
// * `ADD2`, `SUB2`, `MUL4`, ... are generic over the vector type (the C `+ - *` operators).
#![allow(
    clippy::too_many_arguments,
    clippy::many_single_char_names,
    clippy::type_complexity
)]

use super::msa::*;
use core::ops::{Add, Mul, Sub};

// ---- clang-branch element-wise helpers (the `#ifdef CLANG_BUILD` branch, which the oracle uses) ----

// C: src/dsp/msa_macro.h:29 (ALPHAVAL)
pub const ALPHAVAL: i32 = -1;

// C: src/dsp/msa_macro.h:30 (ADDVI_H)
#[inline]
pub fn addvi_h(a: impl Vector, b: i32) -> V8i16 {
    msa_addvi_h(a, b)
}

// C: src/dsp/msa_macro.h:31 (ADDVI_W)
#[inline]
pub fn addvi_w(a: impl Vector, b: i32) -> V4i32 {
    msa_addvi_w(a, b)
}

// C: src/dsp/msa_macro.h:32 (SRAI_B)
#[inline]
pub fn srai_b(a: impl Vector, b: i32) -> V16i8 {
    msa_srai_b(a, b)
}

// C: src/dsp/msa_macro.h:33 (SRAI_H)
#[inline]
pub fn srai_h(a: impl Vector, b: i32) -> V8i16 {
    msa_srai_h(a, b)
}

// C: src/dsp/msa_macro.h:34 (SRAI_W)
#[inline]
pub fn srai_w(a: impl Vector, b: i32) -> V4i32 {
    msa_srai_w(a, b)
}

// C: src/dsp/msa_macro.h:35 (SRLI_B)
#[inline]
pub fn srli_b(a: impl Vector, b: i32) -> V16i8 {
    msa_srli_b(a, b)
}

// C: src/dsp/msa_macro.h:36 (SLLI_H)
#[inline]
pub fn slli_h(a: impl Vector, b: i32) -> V8i16 {
    msa_slli_h(a, b)
}

// C: src/dsp/msa_macro.h:37 (SLLI_B)
#[inline]
pub fn slli_b(a: impl Vector, b: i32) -> V16i8 {
    msa_slli_b(a, b)
}

// C: src/dsp/msa_macro.h:38 (ANDI_B)
#[inline]
pub fn andi_b(a: impl Vector, b: i32) -> V16u8 {
    msa_andi_b(a, b)
}

// C: src/dsp/msa_macro.h:39 (ORI_B)
#[inline]
pub fn ori_b(a: impl Vector, b: i32) -> V16u8 {
    msa_ori_b(a, b)
}

// ---- memory access ----
//
// A C pointer `psrc`/`pdst` is a slice plus an ELEMENT offset `off` (`psrc + off`); the element type `T` is the C
// pointee type (`uint8_t`, `int16_t`, `uint32_t`, ...). Where the C macro does pointer arithmetic on the typed pointer
// (`LD_B2`, `ST_W4`, ... : `psrc + stride`), `stride` counts ELEMENTS of `T`; where the macro first casts to
// `uint8_t*` (`LW4`, `SW4`, `SW3`, `SW2`, `SD4`, `ST2x4_UB`, `ST4x4_UB`, `ST4x8_UB`), `stride` counts BYTES. Strides are
// `isize` (the C code passes negative strides in places). Out-of-bounds accesses panic. Scalar loads/stores and vector
// loads/stores use the native-endian memory image (see msa.rs).

#[inline]
fn at(off: usize, k: isize, stride: isize) -> usize {
    usize::try_from(off as isize + k * stride).expect("negative offset")
}

// C: src/dsp/msa_macro.h:105 (LW)
/// `LW(psrc)`: unaligned 32-bit load (non-R6 `ulw`), native endianness.
#[inline]
pub fn lw<T: MsaMem>(src: &[T], off: usize) -> u32 {
    u32::from_ne_bytes(load_bytes(src, off))
}
// C: src/dsp/msa_macro.h:122 (LH)
/// `LH(psrc)`: unaligned 16-bit load.
#[inline]
pub fn lh<T: MsaMem>(src: &[T], off: usize) -> u16 {
    u16::from_ne_bytes(load_bytes(src, off))
}
// C: src/dsp/msa_macro.h:129 (LD)
/// `LD(psrc)` on a 32-bit MIPS target: `((u64)LW(psrc + 4) << 32) | LW(psrc)`. NOTE the `+ 4` is pointer arithmetic on
/// the typed pointer (elements of `T`), exactly like the macro; it is a byte offset only for byte pointers.
#[inline]
pub fn ld<T: MsaMem>(src: &[T], off: usize) -> u64 {
    ((lw(src, off + 4) as u64) << 32) | lw(src, off) as u64
}
// C: src/dsp/msa_macro.h:134 (SH)
/// `SH(val, pdst)`: unaligned 16-bit store.
#[inline]
pub fn sh<T: MsaMem>(val: u16, dst: &mut [T], off: usize) {
    store_bytes(dst, off, &val.to_ne_bytes());
}
// C: src/dsp/msa_macro.h:136 (SW)
/// `SW(val, pdst)`: unaligned 32-bit store.
#[inline]
pub fn sw<T: MsaMem>(val: u32, dst: &mut [T], off: usize) {
    store_bytes(dst, off, &val.to_ne_bytes());
}
// C: src/dsp/msa_macro.h:137 (SD)
/// `SD(val, pdst)` on a 32-bit MIPS target: two `SW`: the low word at `pdst`, the high word at `pdst + 4 BYTES`
/// (the macro casts `pdst` to `uint8_t*` first).
#[inline]
pub fn sd<T: MsaMem>(val: u64, dst: &mut [T], off: usize) {
    store_bytes(dst, off, &(val as u32).to_ne_bytes());
    store_bytes_at(dst, off * T::SIZE + 4, &((val >> 32) as u32).to_ne_bytes());
}

// C: src/dsp/msa_macro.h:155 (LW4)
/// `LW4(psrc, stride, out0..out3)`: four 32-bit loads, `stride` in BYTES.
#[inline]
pub fn lw4<T: MsaMem>(src: &[T], off: usize, stride: isize) -> (u32, u32, u32, u32) {
    let l = |k: isize| u32::from_ne_bytes(load_bytes_at(src, at(off * T::SIZE, k, stride)));
    (l(0), l(1), l(2), l(3))
}
// C: src/dsp/msa_macro.h:174 (SW4)
/// `SW4(in0..in3, pdst, stride)`: four 32-bit stores, `stride` in BYTES.
#[inline]
pub fn sw4<T: MsaMem>(
    in0: u32,
    in1: u32,
    in2: u32,
    in3: u32,
    dst: &mut [T],
    off: usize,
    stride: isize,
) {
    for (k, v) in [in0, in1, in2, in3].into_iter().enumerate() {
        store_bytes_at(dst, at(off * T::SIZE, k as isize, stride), &v.to_ne_bytes());
    }
}
// C: src/dsp/msa_macro.h:186 (SW3)
/// `SW3(in0, in1, in2, pdst, stride)`, `stride` in BYTES.
#[inline]
pub fn sw3<T: MsaMem>(in0: u32, in1: u32, in2: u32, dst: &mut [T], off: usize, stride: isize) {
    for (k, v) in [in0, in1, in2].into_iter().enumerate() {
        store_bytes_at(dst, at(off * T::SIZE, k as isize, stride), &v.to_ne_bytes());
    }
}
// C: src/dsp/msa_macro.h:196 (SW2)
/// `SW2(in0, in1, pdst, stride)`, `stride` in BYTES.
#[inline]
pub fn sw2<T: MsaMem>(in0: u32, in1: u32, dst: &mut [T], off: usize, stride: isize) {
    for (k, v) in [in0, in1].into_iter().enumerate() {
        store_bytes_at(dst, at(off * T::SIZE, k as isize, stride), &v.to_ne_bytes());
    }
}
// C: src/dsp/msa_macro.h:211 (SD4)
/// `SD4(in0..in3, pdst, stride)`: four `SD`, `stride` in BYTES.
#[inline]
pub fn sd4<T: MsaMem>(
    in0: u64,
    in1: u64,
    in2: u64,
    in3: u64,
    dst: &mut [T],
    off: usize,
    stride: isize,
) {
    for (k, v) in [in0, in1, in2, in3].into_iter().enumerate() {
        let b = at(off * T::SIZE, k as isize, stride);
        store_bytes_at(dst, b, &(v as u32).to_ne_bytes());
        store_bytes_at(dst, b + 4, &((v >> 32) as u32).to_ne_bytes());
    }
}

// C: src/dsp/msa_macro.h:55 (LD_UB)
/// `LD_UB(psrc)`: aligned 16-byte vector load from `src + off`.
#[inline]
pub fn ld_ub<T: MsaMem>(src: &[T], off: usize) -> V16u8 {
    V16u8::from_mem(load_bytes(src, off))
}

// C: src/dsp/msa_macro.h:56 (LD_SB)
/// `LD_SB(psrc)`: aligned 16-byte vector load from `src + off`.
#[inline]
pub fn ld_sb<T: MsaMem>(src: &[T], off: usize) -> V16i8 {
    V16i8::from_mem(load_bytes(src, off))
}

// C: src/dsp/msa_macro.h:59 (LD_UH)
/// `LD_UH(psrc)`: aligned 16-byte vector load from `src + off`.
#[inline]
pub fn ld_uh<T: MsaMem>(src: &[T], off: usize) -> V8u16 {
    V8u16::from_mem(load_bytes(src, off))
}

// C: src/dsp/msa_macro.h:60 (LD_SH)
/// `LD_SH(psrc)`: aligned 16-byte vector load from `src + off`.
#[inline]
pub fn ld_sh<T: MsaMem>(src: &[T], off: usize) -> V8i16 {
    V8i16::from_mem(load_bytes(src, off))
}

// C: src/dsp/msa_macro.h:63 (LD_UW)
/// `LD_UW(psrc)`: aligned 16-byte vector load from `src + off`.
#[inline]
pub fn ld_uw<T: MsaMem>(src: &[T], off: usize) -> V4u32 {
    V4u32::from_mem(load_bytes(src, off))
}

// C: src/dsp/msa_macro.h:64 (LD_SW)
/// `LD_SW(psrc)`: aligned 16-byte vector load from `src + off`.
#[inline]
pub fn ld_sw<T: MsaMem>(src: &[T], off: usize) -> V4i32 {
    V4i32::from_mem(load_bytes(src, off))
}

// C: src/dsp/msa_macro.h:67 (ST_UB)
/// `ST_UB(in, pdst)`: 16-byte vector store to `dst + off` (`in` is converted to the vector type like C does).
#[inline]
pub fn st_ub<T: MsaMem>(in0: impl Vector, dst: &mut [T], off: usize) {
    store_bytes(dst, off, &in0.cast::<V16u8>().to_mem());
}

// C: src/dsp/msa_macro.h:68 (ST_SB)
/// `ST_SB(in, pdst)`: 16-byte vector store to `dst + off` (`in` is converted to the vector type like C does).
#[inline]
pub fn st_sb<T: MsaMem>(in0: impl Vector, dst: &mut [T], off: usize) {
    store_bytes(dst, off, &in0.cast::<V16i8>().to_mem());
}

// C: src/dsp/msa_macro.h:71 (ST_UH)
/// `ST_UH(in, pdst)`: 16-byte vector store to `dst + off` (`in` is converted to the vector type like C does).
#[inline]
pub fn st_uh<T: MsaMem>(in0: impl Vector, dst: &mut [T], off: usize) {
    store_bytes(dst, off, &in0.cast::<V8u16>().to_mem());
}

// C: src/dsp/msa_macro.h:72 (ST_SH)
/// `ST_SH(in, pdst)`: 16-byte vector store to `dst + off` (`in` is converted to the vector type like C does).
#[inline]
pub fn st_sh<T: MsaMem>(in0: impl Vector, dst: &mut [T], off: usize) {
    store_bytes(dst, off, &in0.cast::<V8i16>().to_mem());
}

// C: src/dsp/msa_macro.h:75 (ST_UW)
/// `ST_UW(in, pdst)`: 16-byte vector store to `dst + off` (`in` is converted to the vector type like C does).
#[inline]
pub fn st_uw<T: MsaMem>(in0: impl Vector, dst: &mut [T], off: usize) {
    store_bytes(dst, off, &in0.cast::<V4u32>().to_mem());
}

// C: src/dsp/msa_macro.h:76 (ST_SW)
/// `ST_SW(in, pdst)`: 16-byte vector store to `dst + off` (`in` is converted to the vector type like C does).
#[inline]
pub fn st_sw<T: MsaMem>(in0: impl Vector, dst: &mut [T], off: usize) {
    store_bytes(dst, off, &in0.cast::<V4i32>().to_mem());
}

// C: src/dsp/msa_macro.h:235 (LD_UB2)
/// `LD_UB2(psrc, stride, out0..)`: 2 vector loads at `src + off + k*stride` (`stride` in ELEMENTS of `T`).
#[inline]
pub fn ld_ub2<T: MsaMem>(src: &[T], off: usize, stride: isize) -> (V16u8, V16u8) {
    (
        V16u8::from_mem(load_bytes(src, at(off, 0, stride))),
        V16u8::from_mem(load_bytes(src, at(off, 1, stride))),
    )
}

// C: src/dsp/msa_macro.h:243 (LD_UB3)
/// `LD_UB3(psrc, stride, out0..)`: 3 vector loads at `src + off + k*stride` (`stride` in ELEMENTS of `T`).
#[inline]
pub fn ld_ub3<T: MsaMem>(src: &[T], off: usize, stride: isize) -> (V16u8, V16u8, V16u8) {
    (
        V16u8::from_mem(load_bytes(src, at(off, 0, stride))),
        V16u8::from_mem(load_bytes(src, at(off, 1, stride))),
        V16u8::from_mem(load_bytes(src, at(off, 2, stride))),
    )
}

// C: src/dsp/msa_macro.h:251 (LD_UB4)
/// `LD_UB4(psrc, stride, out0..)`: 4 vector loads at `src + off + k*stride` (`stride` in ELEMENTS of `T`).
#[inline]
pub fn ld_ub4<T: MsaMem>(src: &[T], off: usize, stride: isize) -> (V16u8, V16u8, V16u8, V16u8) {
    (
        V16u8::from_mem(load_bytes(src, at(off, 0, stride))),
        V16u8::from_mem(load_bytes(src, at(off, 1, stride))),
        V16u8::from_mem(load_bytes(src, at(off, 2, stride))),
        V16u8::from_mem(load_bytes(src, at(off, 3, stride))),
    )
}

// C: src/dsp/msa_macro.h:260 (LD_UB8)
/// `LD_UB8(psrc, stride, out0..)`: 8 vector loads at `src + off + k*stride` (`stride` in ELEMENTS of `T`).
#[inline]
pub fn ld_ub8<T: MsaMem>(
    src: &[T],
    off: usize,
    stride: isize,
) -> (V16u8, V16u8, V16u8, V16u8, V16u8, V16u8, V16u8, V16u8) {
    (
        V16u8::from_mem(load_bytes(src, at(off, 0, stride))),
        V16u8::from_mem(load_bytes(src, at(off, 1, stride))),
        V16u8::from_mem(load_bytes(src, at(off, 2, stride))),
        V16u8::from_mem(load_bytes(src, at(off, 3, stride))),
        V16u8::from_mem(load_bytes(src, at(off, 4, stride))),
        V16u8::from_mem(load_bytes(src, at(off, 5, stride))),
        V16u8::from_mem(load_bytes(src, at(off, 6, stride))),
        V16u8::from_mem(load_bytes(src, at(off, 7, stride))),
    )
}

// C: src/dsp/msa_macro.h:236 (LD_SB2)
/// `LD_SB2(psrc, stride, out0..)`: 2 vector loads at `src + off + k*stride` (`stride` in ELEMENTS of `T`).
#[inline]
pub fn ld_sb2<T: MsaMem>(src: &[T], off: usize, stride: isize) -> (V16i8, V16i8) {
    (
        V16i8::from_mem(load_bytes(src, at(off, 0, stride))),
        V16i8::from_mem(load_bytes(src, at(off, 1, stride))),
    )
}

// C: src/dsp/msa_macro.h:244 (LD_SB3)
/// `LD_SB3(psrc, stride, out0..)`: 3 vector loads at `src + off + k*stride` (`stride` in ELEMENTS of `T`).
#[inline]
pub fn ld_sb3<T: MsaMem>(src: &[T], off: usize, stride: isize) -> (V16i8, V16i8, V16i8) {
    (
        V16i8::from_mem(load_bytes(src, at(off, 0, stride))),
        V16i8::from_mem(load_bytes(src, at(off, 1, stride))),
        V16i8::from_mem(load_bytes(src, at(off, 2, stride))),
    )
}

// C: src/dsp/msa_macro.h:252 (LD_SB4)
/// `LD_SB4(psrc, stride, out0..)`: 4 vector loads at `src + off + k*stride` (`stride` in ELEMENTS of `T`).
#[inline]
pub fn ld_sb4<T: MsaMem>(src: &[T], off: usize, stride: isize) -> (V16i8, V16i8, V16i8, V16i8) {
    (
        V16i8::from_mem(load_bytes(src, at(off, 0, stride))),
        V16i8::from_mem(load_bytes(src, at(off, 1, stride))),
        V16i8::from_mem(load_bytes(src, at(off, 2, stride))),
        V16i8::from_mem(load_bytes(src, at(off, 3, stride))),
    )
}

// C: src/dsp/msa_macro.h:261 (LD_SB8)
/// `LD_SB8(psrc, stride, out0..)`: 8 vector loads at `src + off + k*stride` (`stride` in ELEMENTS of `T`).
#[inline]
pub fn ld_sb8<T: MsaMem>(
    src: &[T],
    off: usize,
    stride: isize,
) -> (V16i8, V16i8, V16i8, V16i8, V16i8, V16i8, V16i8, V16i8) {
    (
        V16i8::from_mem(load_bytes(src, at(off, 0, stride))),
        V16i8::from_mem(load_bytes(src, at(off, 1, stride))),
        V16i8::from_mem(load_bytes(src, at(off, 2, stride))),
        V16i8::from_mem(load_bytes(src, at(off, 3, stride))),
        V16i8::from_mem(load_bytes(src, at(off, 4, stride))),
        V16i8::from_mem(load_bytes(src, at(off, 5, stride))),
        V16i8::from_mem(load_bytes(src, at(off, 6, stride))),
        V16i8::from_mem(load_bytes(src, at(off, 7, stride))),
    )
}

// C: src/dsp/msa_macro.h:274 (LD_UH2)
/// `LD_UH2(psrc, stride, out0..)`: 2 vector loads at `src + off + k*stride` (`stride` in ELEMENTS of `T`).
#[inline]
pub fn ld_uh2<T: MsaMem>(src: &[T], off: usize, stride: isize) -> (V8u16, V8u16) {
    (
        V8u16::from_mem(load_bytes(src, at(off, 0, stride))),
        V8u16::from_mem(load_bytes(src, at(off, 1, stride))),
    )
}

// C: src/dsp/msa_macro.h:275 (LD_SH2)
/// `LD_SH2(psrc, stride, out0..)`: 2 vector loads at `src + off + k*stride` (`stride` in ELEMENTS of `T`).
#[inline]
pub fn ld_sh2<T: MsaMem>(src: &[T], off: usize, stride: isize) -> (V8i16, V8i16) {
    (
        V8i16::from_mem(load_bytes(src, at(off, 0, stride))),
        V8i16::from_mem(load_bytes(src, at(off, 1, stride))),
    )
}

// C: src/dsp/msa_macro.h:290 (LD_UW2)
/// `LD_UW2(psrc, stride, out0..)`: 2 vector loads at `src + off + k*stride` (`stride` in ELEMENTS of `T`).
#[inline]
pub fn ld_uw2<T: MsaMem>(src: &[T], off: usize, stride: isize) -> (V4u32, V4u32) {
    (
        V4u32::from_mem(load_bytes(src, at(off, 0, stride))),
        V4u32::from_mem(load_bytes(src, at(off, 1, stride))),
    )
}

// C: src/dsp/msa_macro.h:298 (LD_UW3)
/// `LD_UW3(psrc, stride, out0..)`: 3 vector loads at `src + off + k*stride` (`stride` in ELEMENTS of `T`).
#[inline]
pub fn ld_uw3<T: MsaMem>(src: &[T], off: usize, stride: isize) -> (V4u32, V4u32, V4u32) {
    (
        V4u32::from_mem(load_bytes(src, at(off, 0, stride))),
        V4u32::from_mem(load_bytes(src, at(off, 1, stride))),
        V4u32::from_mem(load_bytes(src, at(off, 2, stride))),
    )
}

// C: src/dsp/msa_macro.h:306 (LD_UW4)
/// `LD_UW4(psrc, stride, out0..)`: 4 vector loads at `src + off + k*stride` (`stride` in ELEMENTS of `T`).
#[inline]
pub fn ld_uw4<T: MsaMem>(src: &[T], off: usize, stride: isize) -> (V4u32, V4u32, V4u32, V4u32) {
    (
        V4u32::from_mem(load_bytes(src, at(off, 0, stride))),
        V4u32::from_mem(load_bytes(src, at(off, 1, stride))),
        V4u32::from_mem(load_bytes(src, at(off, 2, stride))),
        V4u32::from_mem(load_bytes(src, at(off, 3, stride))),
    )
}

// C: src/dsp/msa_macro.h:291 (LD_SW2)
/// `LD_SW2(psrc, stride, out0..)`: 2 vector loads at `src + off + k*stride` (`stride` in ELEMENTS of `T`).
#[inline]
pub fn ld_sw2<T: MsaMem>(src: &[T], off: usize, stride: isize) -> (V4i32, V4i32) {
    (
        V4i32::from_mem(load_bytes(src, at(off, 0, stride))),
        V4i32::from_mem(load_bytes(src, at(off, 1, stride))),
    )
}

// C: src/dsp/msa_macro.h:299 (LD_SW3)
/// `LD_SW3(psrc, stride, out0..)`: 3 vector loads at `src + off + k*stride` (`stride` in ELEMENTS of `T`).
#[inline]
pub fn ld_sw3<T: MsaMem>(src: &[T], off: usize, stride: isize) -> (V4i32, V4i32, V4i32) {
    (
        V4i32::from_mem(load_bytes(src, at(off, 0, stride))),
        V4i32::from_mem(load_bytes(src, at(off, 1, stride))),
        V4i32::from_mem(load_bytes(src, at(off, 2, stride))),
    )
}

// C: src/dsp/msa_macro.h:307 (LD_SW4)
/// `LD_SW4(psrc, stride, out0..)`: 4 vector loads at `src + off + k*stride` (`stride` in ELEMENTS of `T`).
#[inline]
pub fn ld_sw4<T: MsaMem>(src: &[T], off: usize, stride: isize) -> (V4i32, V4i32, V4i32, V4i32) {
    (
        V4i32::from_mem(load_bytes(src, at(off, 0, stride))),
        V4i32::from_mem(load_bytes(src, at(off, 1, stride))),
        V4i32::from_mem(load_bytes(src, at(off, 2, stride))),
        V4i32::from_mem(load_bytes(src, at(off, 3, stride))),
    )
}

// C: src/dsp/msa_macro.h:319 (ST_UB2)
/// `ST_UB2(in0.., pdst, stride)`: 2 vector stores at `dst + off + k*stride` (`stride` in ELEMENTS of `T`).
#[inline]
pub fn st_ub2<T: MsaMem>(
    in0: impl Vector,
    in1: impl Vector,
    dst: &mut [T],
    off: usize,
    stride: isize,
) {
    store_bytes(dst, at(off, 0, stride), &in0.cast::<V16u8>().to_mem());
    store_bytes(dst, at(off, 1, stride), &in1.cast::<V16u8>().to_mem());
}

// C: src/dsp/msa_macro.h:327 (ST_UB4)
/// `ST_UB4(in0.., pdst, stride)`: 4 vector stores at `dst + off + k*stride` (`stride` in ELEMENTS of `T`).
#[inline]
pub fn st_ub4<T: MsaMem>(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
    dst: &mut [T],
    off: usize,
    stride: isize,
) {
    store_bytes(dst, at(off, 0, stride), &in0.cast::<V16u8>().to_mem());
    store_bytes(dst, at(off, 1, stride), &in1.cast::<V16u8>().to_mem());
    store_bytes(dst, at(off, 2, stride), &in2.cast::<V16u8>().to_mem());
    store_bytes(dst, at(off, 3, stride), &in3.cast::<V16u8>().to_mem());
}

// C: src/dsp/msa_macro.h:335 (ST_UB8)
/// `ST_UB8(in0.., pdst, stride)`: 8 vector stores at `dst + off + k*stride` (`stride` in ELEMENTS of `T`).
#[inline]
pub fn st_ub8<T: MsaMem>(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
    in4: impl Vector,
    in5: impl Vector,
    in6: impl Vector,
    in7: impl Vector,
    dst: &mut [T],
    off: usize,
    stride: isize,
) {
    store_bytes(dst, at(off, 0, stride), &in0.cast::<V16u8>().to_mem());
    store_bytes(dst, at(off, 1, stride), &in1.cast::<V16u8>().to_mem());
    store_bytes(dst, at(off, 2, stride), &in2.cast::<V16u8>().to_mem());
    store_bytes(dst, at(off, 3, stride), &in3.cast::<V16u8>().to_mem());
    store_bytes(dst, at(off, 4, stride), &in4.cast::<V16u8>().to_mem());
    store_bytes(dst, at(off, 5, stride), &in5.cast::<V16u8>().to_mem());
    store_bytes(dst, at(off, 6, stride), &in6.cast::<V16u8>().to_mem());
    store_bytes(dst, at(off, 7, stride), &in7.cast::<V16u8>().to_mem());
}

// C: src/dsp/msa_macro.h:320 (ST_SB2)
/// `ST_SB2(in0.., pdst, stride)`: 2 vector stores at `dst + off + k*stride` (`stride` in ELEMENTS of `T`).
#[inline]
pub fn st_sb2<T: MsaMem>(
    in0: impl Vector,
    in1: impl Vector,
    dst: &mut [T],
    off: usize,
    stride: isize,
) {
    store_bytes(dst, at(off, 0, stride), &in0.cast::<V16i8>().to_mem());
    store_bytes(dst, at(off, 1, stride), &in1.cast::<V16i8>().to_mem());
}

// C: src/dsp/msa_macro.h:328 (ST_SB4)
/// `ST_SB4(in0.., pdst, stride)`: 4 vector stores at `dst + off + k*stride` (`stride` in ELEMENTS of `T`).
#[inline]
pub fn st_sb4<T: MsaMem>(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
    dst: &mut [T],
    off: usize,
    stride: isize,
) {
    store_bytes(dst, at(off, 0, stride), &in0.cast::<V16i8>().to_mem());
    store_bytes(dst, at(off, 1, stride), &in1.cast::<V16i8>().to_mem());
    store_bytes(dst, at(off, 2, stride), &in2.cast::<V16i8>().to_mem());
    store_bytes(dst, at(off, 3, stride), &in3.cast::<V16i8>().to_mem());
}

// C: src/dsp/msa_macro.h:349 (ST_UW2)
/// `ST_UW2(in0.., pdst, stride)`: 2 vector stores at `dst + off + k*stride` (`stride` in ELEMENTS of `T`).
#[inline]
pub fn st_uw2<T: MsaMem>(
    in0: impl Vector,
    in1: impl Vector,
    dst: &mut [T],
    off: usize,
    stride: isize,
) {
    store_bytes(dst, at(off, 0, stride), &in0.cast::<V4u32>().to_mem());
    store_bytes(dst, at(off, 1, stride), &in1.cast::<V4u32>().to_mem());
}

// C: src/dsp/msa_macro.h:357 (ST_UW3)
/// `ST_UW3(in0.., pdst, stride)`: 3 vector stores at `dst + off + k*stride` (`stride` in ELEMENTS of `T`).
#[inline]
pub fn st_uw3<T: MsaMem>(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    dst: &mut [T],
    off: usize,
    stride: isize,
) {
    store_bytes(dst, at(off, 0, stride), &in0.cast::<V4u32>().to_mem());
    store_bytes(dst, at(off, 1, stride), &in1.cast::<V4u32>().to_mem());
    store_bytes(dst, at(off, 2, stride), &in2.cast::<V4u32>().to_mem());
}

// C: src/dsp/msa_macro.h:365 (ST_UW4)
/// `ST_UW4(in0.., pdst, stride)`: 4 vector stores at `dst + off + k*stride` (`stride` in ELEMENTS of `T`).
#[inline]
pub fn st_uw4<T: MsaMem>(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
    dst: &mut [T],
    off: usize,
    stride: isize,
) {
    store_bytes(dst, at(off, 0, stride), &in0.cast::<V4u32>().to_mem());
    store_bytes(dst, at(off, 1, stride), &in1.cast::<V4u32>().to_mem());
    store_bytes(dst, at(off, 2, stride), &in2.cast::<V4u32>().to_mem());
    store_bytes(dst, at(off, 3, stride), &in3.cast::<V4u32>().to_mem());
}

// C: src/dsp/msa_macro.h:350 (ST_SW2)
/// `ST_SW2(in0.., pdst, stride)`: 2 vector stores at `dst + off + k*stride` (`stride` in ELEMENTS of `T`).
#[inline]
pub fn st_sw2<T: MsaMem>(
    in0: impl Vector,
    in1: impl Vector,
    dst: &mut [T],
    off: usize,
    stride: isize,
) {
    store_bytes(dst, at(off, 0, stride), &in0.cast::<V4i32>().to_mem());
    store_bytes(dst, at(off, 1, stride), &in1.cast::<V4i32>().to_mem());
}

// C: src/dsp/msa_macro.h:358 (ST_SW3)
/// `ST_SW3(in0.., pdst, stride)`: 3 vector stores at `dst + off + k*stride` (`stride` in ELEMENTS of `T`).
#[inline]
pub fn st_sw3<T: MsaMem>(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    dst: &mut [T],
    off: usize,
    stride: isize,
) {
    store_bytes(dst, at(off, 0, stride), &in0.cast::<V4i32>().to_mem());
    store_bytes(dst, at(off, 1, stride), &in1.cast::<V4i32>().to_mem());
    store_bytes(dst, at(off, 2, stride), &in2.cast::<V4i32>().to_mem());
}

// C: src/dsp/msa_macro.h:366 (ST_SW4)
/// `ST_SW4(in0.., pdst, stride)`: 4 vector stores at `dst + off + k*stride` (`stride` in ELEMENTS of `T`).
#[inline]
pub fn st_sw4<T: MsaMem>(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
    dst: &mut [T],
    off: usize,
    stride: isize,
) {
    store_bytes(dst, at(off, 0, stride), &in0.cast::<V4i32>().to_mem());
    store_bytes(dst, at(off, 1, stride), &in1.cast::<V4i32>().to_mem());
    store_bytes(dst, at(off, 2, stride), &in2.cast::<V4i32>().to_mem());
    store_bytes(dst, at(off, 3, stride), &in3.cast::<V4i32>().to_mem());
}

// C: src/dsp/msa_macro.h:378 (ST_UH2)
/// `ST_UH2(in0.., pdst, stride)`: 2 vector stores at `dst + off + k*stride` (`stride` in ELEMENTS of `T`).
#[inline]
pub fn st_uh2<T: MsaMem>(
    in0: impl Vector,
    in1: impl Vector,
    dst: &mut [T],
    off: usize,
    stride: isize,
) {
    store_bytes(dst, at(off, 0, stride), &in0.cast::<V8u16>().to_mem());
    store_bytes(dst, at(off, 1, stride), &in1.cast::<V8u16>().to_mem());
}

// C: src/dsp/msa_macro.h:379 (ST_SH2)
/// `ST_SH2(in0.., pdst, stride)`: 2 vector stores at `dst + off + k*stride` (`stride` in ELEMENTS of `T`).
#[inline]
pub fn st_sh2<T: MsaMem>(
    in0: impl Vector,
    in1: impl Vector,
    dst: &mut [T],
    off: usize,
    stride: isize,
) {
    store_bytes(dst, at(off, 0, stride), &in0.cast::<V8i16>().to_mem());
    store_bytes(dst, at(off, 1, stride), &in1.cast::<V8i16>().to_mem());
}

// C: src/dsp/msa_macro.h:392 (ST2x4_UB)
/// `ST2x4_UB(in, stidx, pdst, stride)`: halfwords `stidx..stidx+4` of `in` stored (`SH`) at `pdst + k*stride`
/// (`stride` in BYTES).
#[inline]
pub fn st2x4_ub<T: MsaMem>(in0: impl Vector, stidx: i32, dst: &mut [T], off: usize, stride: isize) {
    for k in 0..4 {
        let v = msa_copy_s_h(in0, stidx + k) as u16;
        store_bytes_at(dst, at(off * T::SIZE, k as isize, stride), &v.to_ne_bytes());
    }
}

// C: src/dsp/msa_macro.h:419 (ST4x4_UB)
/// `ST4x4_UB(in0, in1, idx0, idx1, idx2, idx3, pdst, stride)`: words `idx0`, `idx1` of `in0` and `idx2`, `idx3` of
/// `in1` stored (`SW4`) at `pdst + k*stride` (`stride` in BYTES).
#[inline]
pub fn st4x4_ub<T: MsaMem>(
    in0: impl Vector,
    in1: impl Vector,
    idx0: i32,
    idx1: i32,
    idx2: i32,
    idx3: i32,
    dst: &mut [T],
    off: usize,
    stride: isize,
) {
    let out0 = msa_copy_s_w(in0, idx0) as u32;
    let out1 = msa_copy_s_w(in0, idx1) as u32;
    let out2 = msa_copy_s_w(in1, idx2) as u32;
    let out3 = msa_copy_s_w(in1, idx3) as u32;
    sw4(out0, out1, out2, out3, dst, off, stride);
}

// C: src/dsp/msa_macro.h:429 (ST4x8_UB)
/// `ST4x8_UB(in0, in1, pdst, stride)`: `ST4x4_UB(in0, in0, 0, 1, 2, 3, ..)` then `ST4x4_UB(in1, in1, 0, 1, 2, 3, pdst + 4*stride)`.
#[inline]
pub fn st4x8_ub<T: MsaMem>(
    in0: impl Vector,
    in1: impl Vector,
    dst: &mut [T],
    off: usize,
    stride: isize,
) {
    st4x4_ub(in0, in0, 0, 1, 2, 3, dst, off, stride);
    // `pblk_4x8 + 4 * stride` is a byte pointer: continue at the byte offset
    let boff = at(off * T::SIZE, 4, stride);
    let out: [u32; 4] = [
        msa_copy_s_w(in1, 0) as u32,
        msa_copy_s_w(in1, 1) as u32,
        msa_copy_s_w(in1, 2) as u32,
        msa_copy_s_w(in1, 3) as u32,
    ];
    for (k, v) in out.into_iter().enumerate() {
        store_bytes_at(dst, at(boff, k as isize, stride), &v.to_ne_bytes());
    }
}

// ---- slide / shuffle ----

// C: src/dsp/msa_macro.h:446 (SLDI_UB)
#[inline]
pub fn sldi_ub(in0: impl Vector, in1: impl Vector, slide_val: i32) -> V16u8 {
    msa_sldi_b(in0, in1, slide_val).cast()
}

// C: src/dsp/msa_macro.h:447 (SLDI_SB)
#[inline]
pub fn sldi_sb(in0: impl Vector, in1: impl Vector, slide_val: i32) -> V16i8 {
    msa_sldi_b(in0, in1, slide_val).cast()
}

// C: src/dsp/msa_macro.h:448 (SLDI_SH)
#[inline]
pub fn sldi_sh(in0: impl Vector, in1: impl Vector, slide_val: i32) -> V8i16 {
    msa_sldi_b(in0, in1, slide_val).cast()
}

// C: src/dsp/msa_macro.h:460 (VSHF_UB)
#[inline]
pub fn vshf_ub(in0: impl Vector, in1: impl Vector, mask: impl Vector) -> V16u8 {
    msa_vshf_b(mask, in1, in0).cast()
}

// C: src/dsp/msa_macro.h:461 (VSHF_SB)
#[inline]
pub fn vshf_sb(in0: impl Vector, in1: impl Vector, mask: impl Vector) -> V16i8 {
    msa_vshf_b(mask, in1, in0).cast()
}

// C: src/dsp/msa_macro.h:462 (VSHF_UH)
#[inline]
pub fn vshf_uh(in0: impl Vector, in1: impl Vector, mask: impl Vector) -> V8u16 {
    msa_vshf_b(mask, in1, in0).cast()
}

// C: src/dsp/msa_macro.h:463 (VSHF_SH)
#[inline]
pub fn vshf_sh(in0: impl Vector, in1: impl Vector, mask: impl Vector) -> V8i16 {
    msa_vshf_b(mask, in1, in0).cast()
}

// C: src/dsp/msa_macro.h:470 (VSHF_B2_UB)
#[inline]
pub fn vshf_b2_ub(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
    mask0: impl Vector,
    mask1: impl Vector,
) -> (V16u8, V16u8) {
    (
        msa_vshf_b(mask0, in1, in0).cast(),
        msa_vshf_b(mask1, in3, in2).cast(),
    )
}

// C: src/dsp/msa_macro.h:471 (VSHF_B2_SB)
#[inline]
pub fn vshf_b2_sb(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
    mask0: impl Vector,
    mask1: impl Vector,
) -> (V16i8, V16i8) {
    (
        msa_vshf_b(mask0, in1, in0).cast(),
        msa_vshf_b(mask1, in3, in2).cast(),
    )
}

// C: src/dsp/msa_macro.h:472 (VSHF_B2_UH)
#[inline]
pub fn vshf_b2_uh(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
    mask0: impl Vector,
    mask1: impl Vector,
) -> (V8u16, V8u16) {
    (
        msa_vshf_b(mask0, in1, in0).cast(),
        msa_vshf_b(mask1, in3, in2).cast(),
    )
}

// C: src/dsp/msa_macro.h:473 (VSHF_B2_SH)
#[inline]
pub fn vshf_b2_sh(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
    mask0: impl Vector,
    mask1: impl Vector,
) -> (V8i16, V8i16) {
    (
        msa_vshf_b(mask0, in1, in0).cast(),
        msa_vshf_b(mask1, in3, in2).cast(),
    )
}

// C: src/dsp/msa_macro.h:487 (VSHF_H2_UH)
#[inline]
pub fn vshf_h2_uh(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
    mask0: impl Vector,
    mask1: impl Vector,
) -> (V8u16, V8u16) {
    (
        msa_vshf_h(mask0, in1, in0).cast(),
        msa_vshf_h(mask1, in3, in2).cast(),
    )
}

// C: src/dsp/msa_macro.h:488 (VSHF_H2_SH)
#[inline]
pub fn vshf_h2_sh(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
    mask0: impl Vector,
    mask1: impl Vector,
) -> (V8i16, V8i16) {
    (
        msa_vshf_h(mask0, in1, in0).cast(),
        msa_vshf_h(mask1, in3, in2).cast(),
    )
}

// ---- dot products ----

// C: src/dsp/msa_macro.h:505 (DOTP_SB2_SH)
#[inline]
pub fn dotp_sb2_sh(
    mult0: impl Vector,
    mult1: impl Vector,
    cnst0: impl Vector,
    cnst1: impl Vector,
) -> (V8i16, V8i16) {
    (msa_dotp_s_h(mult0, cnst0), msa_dotp_s_h(mult1, cnst1))
}

// C: src/dsp/msa_macro.h:522 (DOTP_SH2_SW)
#[inline]
pub fn dotp_sh2_sw(
    mult0: impl Vector,
    mult1: impl Vector,
    cnst0: impl Vector,
    cnst1: impl Vector,
) -> (V4i32, V4i32) {
    (msa_dotp_s_w(mult0, cnst0), msa_dotp_s_w(mult1, cnst1))
}

// C: src/dsp/msa_macro.h:539 (DOTP_UW2_UD)
#[inline]
pub fn dotp_uw2_ud(
    mult0: impl Vector,
    mult1: impl Vector,
    cnst0: impl Vector,
    cnst1: impl Vector,
) -> (V2u64, V2u64) {
    (msa_dotp_u_d(mult0, cnst0), msa_dotp_u_d(mult1, cnst1))
}

// C: src/dsp/msa_macro.h:556 (DPADD_SH2_SW)
/// In/out macro: `out0`/`out1` are the accumulators on entry and the results on return.
#[inline]
pub fn dpadd_sh2_sw(
    mult0: impl Vector,
    mult1: impl Vector,
    cnst0: impl Vector,
    cnst1: impl Vector,
    out0: impl Vector,
    out1: impl Vector,
) -> (V4i32, V4i32) {
    (
        msa_dpadd_s_w(out0, mult0, cnst0),
        msa_dpadd_s_w(out1, mult1, cnst1),
    )
}

// ---- clipping to 0..255 (in/out macros: the value in, the clipped value returned) ----

// C: src/dsp/msa_macro.h:563 (CLIP_SH_0_255)
#[inline]
pub fn clip_sh_0_255(val: impl Vector) -> V8i16 {
    let max_m = msa_ldi_h(255);
    let val = msa_maxi_s_h(val, 0);
    msa_min_s_h(max_m, val)
}

// C: src/dsp/msa_macro.h:570 (CLIP_SH2_0_255)
#[inline]
pub fn clip_sh2_0_255(in0: impl Vector, in1: impl Vector) -> (V8i16, V8i16) {
    (clip_sh_0_255(in0), clip_sh_0_255(in1))
}

// C: src/dsp/msa_macro.h:576 (CLIP_SH4_0_255)
#[inline]
pub fn clip_sh4_0_255(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V8i16, V8i16, V8i16, V8i16) {
    (
        clip_sh_0_255(in0),
        clip_sh_0_255(in1),
        clip_sh_0_255(in2),
        clip_sh_0_255(in3),
    )
}

// C: src/dsp/msa_macro.h:588 (CLIP_UH_0_255)
#[inline]
pub fn clip_uh_0_255(inp: impl Vector) -> V8u16 {
    let max_m = msa_ldi_h(255).uh();
    let v = msa_maxi_u_h(inp, 0);
    msa_min_u_h(max_m, v)
}

// C: src/dsp/msa_macro.h:595 (CLIP_UH2_0_255)
#[inline]
pub fn clip_uh2_0_255(in0: impl Vector, in1: impl Vector) -> (V8u16, V8u16) {
    (clip_uh_0_255(in0), clip_uh_0_255(in1))
}

// C: src/dsp/msa_macro.h:606 (CLIP_SW_0_255)
#[inline]
pub fn clip_sw_0_255(val: impl Vector) -> V4i32 {
    let max_m = msa_ldi_w(255);
    let val = msa_maxi_s_w(val, 0);
    msa_min_s_w(max_m, val)
}

// C: src/dsp/msa_macro.h:613 (CLIP_SW4_0_255)
#[inline]
pub fn clip_sw4_0_255(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V4i32, V4i32, V4i32, V4i32) {
    (
        clip_sw_0_255(in0),
        clip_sw_0_255(in1),
        clip_sw_0_255(in2),
        clip_sw_0_255(in3),
    )
}

// ---- horizontal adds / subtracts ----

// C: src/dsp/msa_macro.h:635 (HADD_SW_S32)
/// `HADD_SW_S32(in)` (`func_hadd_sw_s32`): sum of the four word lanes (low 32 bits of the 64-bit sum).
#[inline]
pub fn hadd_sw_s32(inp: V4i32) -> i32 {
    let res0 = msa_hadd_s_d(inp, inp);
    let res1 = msa_splati_d(res0, 1);
    let out = res0 + res1;
    msa_copy_s_w(out, 0)
}

// C: src/dsp/msa_macro.h:652 (HADD_SH_S32)
/// `HADD_SH_S32(in)` (`func_hadd_sh_s32`): sum of the eight halfword lanes.
#[inline]
pub fn hadd_sh_s32(inp: V8i16) -> i32 {
    let res = msa_hadd_s_w(inp, inp);
    let res0 = msa_hadd_s_d(res, res);
    let res1 = msa_splati_d(res0, 1);
    let res2 = res0 + res1;
    msa_copy_s_w(res2, 0)
}

// C: src/dsp/msa_macro.h:670 (HADD_UH_U32)
/// `HADD_UH_U32(in)` (`func_hadd_uh_u32`): sum of the eight unsigned halfword lanes.
#[inline]
pub fn hadd_uh_u32(inp: V8u16) -> u32 {
    let res = msa_hadd_u_w(inp, inp);
    let res0 = msa_hadd_u_d(res, res);
    let res1 = msa_splati_d(res0, 1).ud();
    let sum = res0 + res1;
    msa_copy_s_w(sum, 0) as u32
}

// C: src/dsp/msa_macro.h:685 (HADD_SH2_SW)
#[inline]
pub fn hadd_sh2_sw(in0: impl Vector, in1: impl Vector) -> (V4i32, V4i32) {
    (msa_hadd_s_w(in0, in0), msa_hadd_s_w(in1, in1))
}

// C: src/dsp/msa_macro.h:692 (HADD_SH4_SW)
#[inline]
pub fn hadd_sh4_sw(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V4i32, V4i32, V4i32, V4i32) {
    (
        msa_hadd_s_w(in0, in0),
        msa_hadd_s_w(in1, in1),
        msa_hadd_s_w(in2, in2),
        msa_hadd_s_w(in3, in3),
    )
}

// C: src/dsp/msa_macro.h:707 (HSUB_UB2_UH)
#[inline]
pub fn hsub_ub2_uh(in0: impl Vector, in1: impl Vector) -> (V8u16, V8u16) {
    (msa_hsub_u_h(in0, in0).cast(), msa_hsub_u_h(in1, in1).cast())
}

// C: src/dsp/msa_macro.h:708 (HSUB_UB2_SH)
#[inline]
pub fn hsub_ub2_sh(in0: impl Vector, in1: impl Vector) -> (V8i16, V8i16) {
    (msa_hsub_u_h(in0, in0).cast(), msa_hsub_u_h(in1, in1).cast())
}

// C: src/dsp/msa_macro.h:709 (HSUB_UB2_SW)
#[inline]
pub fn hsub_ub2_sw(in0: impl Vector, in1: impl Vector) -> (V4i32, V4i32) {
    (msa_hsub_u_h(in0, in0).cast(), msa_hsub_u_h(in1, in1).cast())
}

// ---- insert (in/out macros: `out` is the register before, the result is returned) ----

// C: src/dsp/msa_macro.h:722 (INSERT_W2_UB)
#[inline]
pub fn insert_w2_ub(in0: impl Gp32, in1: impl Gp32, out: impl Vector) -> V16u8 {
    let out = msa_insert_w(out, 0, in0);
    msa_insert_w(out, 1, in1).cast()
}

// C: src/dsp/msa_macro.h:723 (INSERT_W2_SB)
#[inline]
pub fn insert_w2_sb(in0: impl Gp32, in1: impl Gp32, out: impl Vector) -> V16i8 {
    let out = msa_insert_w(out, 0, in0);
    msa_insert_w(out, 1, in1).cast()
}

// C: src/dsp/msa_macro.h:732 (INSERT_W4_UB)
#[inline]
pub fn insert_w4_ub(
    in0: impl Gp32,
    in1: impl Gp32,
    in2: impl Gp32,
    in3: impl Gp32,
    out: impl Vector,
) -> V16u8 {
    let out = msa_insert_w(out, 0, in0);
    let out = msa_insert_w(out, 1, in1);
    let out = msa_insert_w(out, 2, in2);
    msa_insert_w(out, 3, in3).cast()
}

// C: src/dsp/msa_macro.h:733 (INSERT_W4_SB)
#[inline]
pub fn insert_w4_sb(
    in0: impl Gp32,
    in1: impl Gp32,
    in2: impl Gp32,
    in3: impl Gp32,
    out: impl Vector,
) -> V16i8 {
    let out = msa_insert_w(out, 0, in0);
    let out = msa_insert_w(out, 1, in1);
    let out = msa_insert_w(out, 2, in2);
    msa_insert_w(out, 3, in3).cast()
}

// C: src/dsp/msa_macro.h:734 (INSERT_W4_SW)
#[inline]
pub fn insert_w4_sw(
    in0: impl Gp32,
    in1: impl Gp32,
    in2: impl Gp32,
    in3: impl Gp32,
    out: impl Vector,
) -> V4i32 {
    let out = msa_insert_w(out, 0, in0);
    let out = msa_insert_w(out, 1, in1);
    let out = msa_insert_w(out, 2, in2);
    msa_insert_w(out, 3, in3).cast()
}

// C: src/dsp/msa_macro.h:748 (INSERT_D2_UB)
#[inline]
pub fn insert_d2_ub(in0: impl Gp64, in1: impl Gp64, out: impl Vector) -> V16u8 {
    let out = msa_insert_d(out, 0, in0);
    msa_insert_d(out, 1, in1).cast()
}

// C: src/dsp/msa_macro.h:749 (INSERT_D2_SB)
#[inline]
pub fn insert_d2_sb(in0: impl Gp64, in1: impl Gp64, out: impl Vector) -> V16i8 {
    let out = msa_insert_d(out, 0, in0);
    msa_insert_d(out, 1, in1).cast()
}

// ---- interleave / pack ----

// C: src/dsp/msa_macro.h:763 (ILVEV_B2_UB)
#[inline]
pub fn ilvev_b2_ub(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V16u8, V16u8) {
    (msa_ilvev_b(in1, in0).cast(), msa_ilvev_b(in3, in2).cast())
}

// C: src/dsp/msa_macro.h:764 (ILVEV_B2_SB)
#[inline]
pub fn ilvev_b2_sb(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V16i8, V16i8) {
    (msa_ilvev_b(in1, in0).cast(), msa_ilvev_b(in3, in2).cast())
}

// C: src/dsp/msa_macro.h:765 (ILVEV_B2_UH)
#[inline]
pub fn ilvev_b2_uh(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V8u16, V8u16) {
    (msa_ilvev_b(in1, in0).cast(), msa_ilvev_b(in3, in2).cast())
}

// C: src/dsp/msa_macro.h:766 (ILVEV_B2_SH)
#[inline]
pub fn ilvev_b2_sh(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V8i16, V8i16) {
    (msa_ilvev_b(in1, in0).cast(), msa_ilvev_b(in3, in2).cast())
}

// C: src/dsp/msa_macro.h:767 (ILVEV_B2_SD)
#[inline]
pub fn ilvev_b2_sd(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V2i64, V2i64) {
    (msa_ilvev_b(in1, in0).cast(), msa_ilvev_b(in3, in2).cast())
}

// C: src/dsp/msa_macro.h:781 (ILVOD_B2_UB)
#[inline]
pub fn ilvod_b2_ub(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V16u8, V16u8) {
    (msa_ilvod_b(in1, in0).cast(), msa_ilvod_b(in3, in2).cast())
}

// C: src/dsp/msa_macro.h:782 (ILVOD_B2_SB)
#[inline]
pub fn ilvod_b2_sb(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V16i8, V16i8) {
    (msa_ilvod_b(in1, in0).cast(), msa_ilvod_b(in3, in2).cast())
}

// C: src/dsp/msa_macro.h:783 (ILVOD_B2_UH)
#[inline]
pub fn ilvod_b2_uh(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V8u16, V8u16) {
    (msa_ilvod_b(in1, in0).cast(), msa_ilvod_b(in3, in2).cast())
}

// C: src/dsp/msa_macro.h:784 (ILVOD_B2_SH)
#[inline]
pub fn ilvod_b2_sh(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V8i16, V8i16) {
    (msa_ilvod_b(in1, in0).cast(), msa_ilvod_b(in3, in2).cast())
}

// C: src/dsp/msa_macro.h:785 (ILVOD_B2_SD)
#[inline]
pub fn ilvod_b2_sd(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V2i64, V2i64) {
    (msa_ilvod_b(in1, in0).cast(), msa_ilvod_b(in3, in2).cast())
}

// C: src/dsp/msa_macro.h:799 (ILVEV_H2_UB)
#[inline]
pub fn ilvev_h2_ub(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V16u8, V16u8) {
    (msa_ilvev_h(in1, in0).cast(), msa_ilvev_h(in3, in2).cast())
}

// C: src/dsp/msa_macro.h:800 (ILVEV_H2_UH)
#[inline]
pub fn ilvev_h2_uh(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V8u16, V8u16) {
    (msa_ilvev_h(in1, in0).cast(), msa_ilvev_h(in3, in2).cast())
}

// C: src/dsp/msa_macro.h:801 (ILVEV_H2_SH)
#[inline]
pub fn ilvev_h2_sh(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V8i16, V8i16) {
    (msa_ilvev_h(in1, in0).cast(), msa_ilvev_h(in3, in2).cast())
}

// C: src/dsp/msa_macro.h:802 (ILVEV_H2_SW)
#[inline]
pub fn ilvev_h2_sw(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V4i32, V4i32) {
    (msa_ilvev_h(in1, in0).cast(), msa_ilvev_h(in3, in2).cast())
}

// C: src/dsp/msa_macro.h:816 (ILVOD_H2_UB)
#[inline]
pub fn ilvod_h2_ub(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V16u8, V16u8) {
    (msa_ilvod_h(in1, in0).cast(), msa_ilvod_h(in3, in2).cast())
}

// C: src/dsp/msa_macro.h:817 (ILVOD_H2_UH)
#[inline]
pub fn ilvod_h2_uh(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V8u16, V8u16) {
    (msa_ilvod_h(in1, in0).cast(), msa_ilvod_h(in3, in2).cast())
}

// C: src/dsp/msa_macro.h:818 (ILVOD_H2_SH)
#[inline]
pub fn ilvod_h2_sh(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V8i16, V8i16) {
    (msa_ilvod_h(in1, in0).cast(), msa_ilvod_h(in3, in2).cast())
}

// C: src/dsp/msa_macro.h:819 (ILVOD_H2_SW)
#[inline]
pub fn ilvod_h2_sw(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V4i32, V4i32) {
    (msa_ilvod_h(in1, in0).cast(), msa_ilvod_h(in3, in2).cast())
}

// C: src/dsp/msa_macro.h:833 (ILVEV_W2_UB)
#[inline]
pub fn ilvev_w2_ub(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V16u8, V16u8) {
    (msa_ilvev_w(in1, in0).cast(), msa_ilvev_w(in3, in2).cast())
}

// C: src/dsp/msa_macro.h:834 (ILVEV_W2_SB)
#[inline]
pub fn ilvev_w2_sb(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V16i8, V16i8) {
    (msa_ilvev_w(in1, in0).cast(), msa_ilvev_w(in3, in2).cast())
}

// C: src/dsp/msa_macro.h:835 (ILVEV_W2_UH)
#[inline]
pub fn ilvev_w2_uh(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V8u16, V8u16) {
    (msa_ilvev_w(in1, in0).cast(), msa_ilvev_w(in3, in2).cast())
}

// C: src/dsp/msa_macro.h:836 (ILVEV_W2_SD)
#[inline]
pub fn ilvev_w2_sd(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V2i64, V2i64) {
    (msa_ilvev_w(in1, in0).cast(), msa_ilvev_w(in3, in2).cast())
}

// C: src/dsp/msa_macro.h:852 (ILVEVOD_W2_UB)
#[inline]
pub fn ilvevod_w2_ub(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V16u8, V16u8) {
    (msa_ilvev_w(in1, in0).cast(), msa_ilvod_w(in3, in2).cast())
}

// C: src/dsp/msa_macro.h:853 (ILVEVOD_W2_UH)
#[inline]
pub fn ilvevod_w2_uh(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V8u16, V8u16) {
    (msa_ilvev_w(in1, in0).cast(), msa_ilvod_w(in3, in2).cast())
}

// C: src/dsp/msa_macro.h:854 (ILVEVOD_W2_SH)
#[inline]
pub fn ilvevod_w2_sh(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V8i16, V8i16) {
    (msa_ilvev_w(in1, in0).cast(), msa_ilvod_w(in3, in2).cast())
}

// C: src/dsp/msa_macro.h:855 (ILVEVOD_W2_SW)
#[inline]
pub fn ilvevod_w2_sw(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V4i32, V4i32) {
    (msa_ilvev_w(in1, in0).cast(), msa_ilvod_w(in3, in2).cast())
}

// C: src/dsp/msa_macro.h:871 (ILVEVOD_H2_UB)
#[inline]
pub fn ilvevod_h2_ub(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V16u8, V16u8) {
    (msa_ilvev_h(in1, in0).cast(), msa_ilvod_h(in3, in2).cast())
}

// C: src/dsp/msa_macro.h:872 (ILVEVOD_H2_UH)
#[inline]
pub fn ilvevod_h2_uh(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V8u16, V8u16) {
    (msa_ilvev_h(in1, in0).cast(), msa_ilvod_h(in3, in2).cast())
}

// C: src/dsp/msa_macro.h:873 (ILVEVOD_H2_SH)
#[inline]
pub fn ilvevod_h2_sh(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V8i16, V8i16) {
    (msa_ilvev_h(in1, in0).cast(), msa_ilvod_h(in3, in2).cast())
}

// C: src/dsp/msa_macro.h:874 (ILVEVOD_H2_SW)
#[inline]
pub fn ilvevod_h2_sw(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V4i32, V4i32) {
    (msa_ilvev_h(in1, in0).cast(), msa_ilvod_h(in3, in2).cast())
}

// C: src/dsp/msa_macro.h:888 (ILVEV_D2_UB)
#[inline]
pub fn ilvev_d2_ub(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V16u8, V16u8) {
    (msa_ilvev_d(in1, in0).cast(), msa_ilvev_d(in3, in2).cast())
}

// C: src/dsp/msa_macro.h:889 (ILVEV_D2_SB)
#[inline]
pub fn ilvev_d2_sb(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V16i8, V16i8) {
    (msa_ilvev_d(in1, in0).cast(), msa_ilvev_d(in3, in2).cast())
}

// C: src/dsp/msa_macro.h:890 (ILVEV_D2_SW)
#[inline]
pub fn ilvev_d2_sw(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V4i32, V4i32) {
    (msa_ilvev_d(in1, in0).cast(), msa_ilvev_d(in3, in2).cast())
}

// C: src/dsp/msa_macro.h:891 (ILVEV_D2_SD)
#[inline]
pub fn ilvev_d2_sd(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V2i64, V2i64) {
    (msa_ilvev_d(in1, in0).cast(), msa_ilvev_d(in3, in2).cast())
}

// C: src/dsp/msa_macro.h:905 (ILVL_B2_UB)
#[inline]
pub fn ilvl_b2_ub(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V16u8, V16u8) {
    (msa_ilvl_b(in0, in1).cast(), msa_ilvl_b(in2, in3).cast())
}

// C: src/dsp/msa_macro.h:906 (ILVL_B2_SB)
#[inline]
pub fn ilvl_b2_sb(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V16i8, V16i8) {
    (msa_ilvl_b(in0, in1).cast(), msa_ilvl_b(in2, in3).cast())
}

// C: src/dsp/msa_macro.h:907 (ILVL_B2_UH)
#[inline]
pub fn ilvl_b2_uh(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V8u16, V8u16) {
    (msa_ilvl_b(in0, in1).cast(), msa_ilvl_b(in2, in3).cast())
}

// C: src/dsp/msa_macro.h:908 (ILVL_B2_SH)
#[inline]
pub fn ilvl_b2_sh(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V8i16, V8i16) {
    (msa_ilvl_b(in0, in1).cast(), msa_ilvl_b(in2, in3).cast())
}

// C: src/dsp/msa_macro.h:909 (ILVL_B2_SW)
#[inline]
pub fn ilvl_b2_sw(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V4i32, V4i32) {
    (msa_ilvl_b(in0, in1).cast(), msa_ilvl_b(in2, in3).cast())
}

// C: src/dsp/msa_macro.h:923 (ILVR_B2_UB)
#[inline]
pub fn ilvr_b2_ub(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V16u8, V16u8) {
    (msa_ilvr_b(in0, in1).cast(), msa_ilvr_b(in2, in3).cast())
}

// C: src/dsp/msa_macro.h:924 (ILVR_B2_SB)
#[inline]
pub fn ilvr_b2_sb(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V16i8, V16i8) {
    (msa_ilvr_b(in0, in1).cast(), msa_ilvr_b(in2, in3).cast())
}

// C: src/dsp/msa_macro.h:925 (ILVR_B2_UH)
#[inline]
pub fn ilvr_b2_uh(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V8u16, V8u16) {
    (msa_ilvr_b(in0, in1).cast(), msa_ilvr_b(in2, in3).cast())
}

// C: src/dsp/msa_macro.h:926 (ILVR_B2_SH)
#[inline]
pub fn ilvr_b2_sh(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V8i16, V8i16) {
    (msa_ilvr_b(in0, in1).cast(), msa_ilvr_b(in2, in3).cast())
}

// C: src/dsp/msa_macro.h:927 (ILVR_B2_SW)
#[inline]
pub fn ilvr_b2_sw(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V4i32, V4i32) {
    (msa_ilvr_b(in0, in1).cast(), msa_ilvr_b(in2, in3).cast())
}

// C: src/dsp/msa_macro.h:935 (ILVR_B4_UB)
#[inline]
pub fn ilvr_b4_ub(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
    in4: impl Vector,
    in5: impl Vector,
    in6: impl Vector,
    in7: impl Vector,
) -> (V16u8, V16u8, V16u8, V16u8) {
    (
        msa_ilvr_b(in0, in1).cast(),
        msa_ilvr_b(in2, in3).cast(),
        msa_ilvr_b(in4, in5).cast(),
        msa_ilvr_b(in6, in7).cast(),
    )
}

// C: src/dsp/msa_macro.h:936 (ILVR_B4_SB)
#[inline]
pub fn ilvr_b4_sb(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
    in4: impl Vector,
    in5: impl Vector,
    in6: impl Vector,
    in7: impl Vector,
) -> (V16i8, V16i8, V16i8, V16i8) {
    (
        msa_ilvr_b(in0, in1).cast(),
        msa_ilvr_b(in2, in3).cast(),
        msa_ilvr_b(in4, in5).cast(),
        msa_ilvr_b(in6, in7).cast(),
    )
}

// C: src/dsp/msa_macro.h:937 (ILVR_B4_UH)
#[inline]
pub fn ilvr_b4_uh(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
    in4: impl Vector,
    in5: impl Vector,
    in6: impl Vector,
    in7: impl Vector,
) -> (V8u16, V8u16, V8u16, V8u16) {
    (
        msa_ilvr_b(in0, in1).cast(),
        msa_ilvr_b(in2, in3).cast(),
        msa_ilvr_b(in4, in5).cast(),
        msa_ilvr_b(in6, in7).cast(),
    )
}

// C: src/dsp/msa_macro.h:938 (ILVR_B4_SH)
#[inline]
pub fn ilvr_b4_sh(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
    in4: impl Vector,
    in5: impl Vector,
    in6: impl Vector,
    in7: impl Vector,
) -> (V8i16, V8i16, V8i16, V8i16) {
    (
        msa_ilvr_b(in0, in1).cast(),
        msa_ilvr_b(in2, in3).cast(),
        msa_ilvr_b(in4, in5).cast(),
        msa_ilvr_b(in6, in7).cast(),
    )
}

// C: src/dsp/msa_macro.h:939 (ILVR_B4_SW)
#[inline]
pub fn ilvr_b4_sw(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
    in4: impl Vector,
    in5: impl Vector,
    in6: impl Vector,
    in7: impl Vector,
) -> (V4i32, V4i32, V4i32, V4i32) {
    (
        msa_ilvr_b(in0, in1).cast(),
        msa_ilvr_b(in2, in3).cast(),
        msa_ilvr_b(in4, in5).cast(),
        msa_ilvr_b(in6, in7).cast(),
    )
}

// C: src/dsp/msa_macro.h:953 (ILVR_H2_UB)
#[inline]
pub fn ilvr_h2_ub(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V16u8, V16u8) {
    (msa_ilvr_h(in0, in1).cast(), msa_ilvr_h(in2, in3).cast())
}

// C: src/dsp/msa_macro.h:954 (ILVR_H2_SH)
#[inline]
pub fn ilvr_h2_sh(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V8i16, V8i16) {
    (msa_ilvr_h(in0, in1).cast(), msa_ilvr_h(in2, in3).cast())
}

// C: src/dsp/msa_macro.h:955 (ILVR_H2_SW)
#[inline]
pub fn ilvr_h2_sw(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V4i32, V4i32) {
    (msa_ilvr_h(in0, in1).cast(), msa_ilvr_h(in2, in3).cast())
}

// C: src/dsp/msa_macro.h:963 (ILVR_H4_UB)
#[inline]
pub fn ilvr_h4_ub(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
    in4: impl Vector,
    in5: impl Vector,
    in6: impl Vector,
    in7: impl Vector,
) -> (V16u8, V16u8, V16u8, V16u8) {
    (
        msa_ilvr_h(in0, in1).cast(),
        msa_ilvr_h(in2, in3).cast(),
        msa_ilvr_h(in4, in5).cast(),
        msa_ilvr_h(in6, in7).cast(),
    )
}

// C: src/dsp/msa_macro.h:964 (ILVR_H4_SH)
#[inline]
pub fn ilvr_h4_sh(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
    in4: impl Vector,
    in5: impl Vector,
    in6: impl Vector,
    in7: impl Vector,
) -> (V8i16, V8i16, V8i16, V8i16) {
    (
        msa_ilvr_h(in0, in1).cast(),
        msa_ilvr_h(in2, in3).cast(),
        msa_ilvr_h(in4, in5).cast(),
        msa_ilvr_h(in6, in7).cast(),
    )
}

// C: src/dsp/msa_macro.h:965 (ILVR_H4_SW)
#[inline]
pub fn ilvr_h4_sw(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
    in4: impl Vector,
    in5: impl Vector,
    in6: impl Vector,
    in7: impl Vector,
) -> (V4i32, V4i32, V4i32, V4i32) {
    (
        msa_ilvr_h(in0, in1).cast(),
        msa_ilvr_h(in2, in3).cast(),
        msa_ilvr_h(in4, in5).cast(),
        msa_ilvr_h(in6, in7).cast(),
    )
}

// C: src/dsp/msa_macro.h:979 (ILVR_D2_UB)
#[inline]
pub fn ilvr_d2_ub(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V16u8, V16u8) {
    (msa_ilvr_d(in0, in1).cast(), msa_ilvr_d(in2, in3).cast())
}

// C: src/dsp/msa_macro.h:980 (ILVR_D2_SB)
#[inline]
pub fn ilvr_d2_sb(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V16i8, V16i8) {
    (msa_ilvr_d(in0, in1).cast(), msa_ilvr_d(in2, in3).cast())
}

// C: src/dsp/msa_macro.h:981 (ILVR_D2_SH)
#[inline]
pub fn ilvr_d2_sh(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V8i16, V8i16) {
    (msa_ilvr_d(in0, in1).cast(), msa_ilvr_d(in2, in3).cast())
}

// C: src/dsp/msa_macro.h:989 (ILVR_D4_SB)
#[inline]
pub fn ilvr_d4_sb(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
    in4: impl Vector,
    in5: impl Vector,
    in6: impl Vector,
    in7: impl Vector,
) -> (V16i8, V16i8, V16i8, V16i8) {
    (
        msa_ilvr_d(in0, in1).cast(),
        msa_ilvr_d(in2, in3).cast(),
        msa_ilvr_d(in4, in5).cast(),
        msa_ilvr_d(in6, in7).cast(),
    )
}

// C: src/dsp/msa_macro.h:990 (ILVR_D4_UB)
#[inline]
pub fn ilvr_d4_ub(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
    in4: impl Vector,
    in5: impl Vector,
    in6: impl Vector,
    in7: impl Vector,
) -> (V16u8, V16u8, V16u8, V16u8) {
    (
        msa_ilvr_d(in0, in1).cast(),
        msa_ilvr_d(in2, in3).cast(),
        msa_ilvr_d(in4, in5).cast(),
        msa_ilvr_d(in6, in7).cast(),
    )
}

// C: src/dsp/msa_macro.h:1004 (ILVRL_B2_UB)
#[inline]
pub fn ilvrl_b2_ub(in0: impl Vector, in1: impl Vector) -> (V16u8, V16u8) {
    (msa_ilvr_b(in0, in1).cast(), msa_ilvl_b(in0, in1).cast())
}

// C: src/dsp/msa_macro.h:1005 (ILVRL_B2_SB)
#[inline]
pub fn ilvrl_b2_sb(in0: impl Vector, in1: impl Vector) -> (V16i8, V16i8) {
    (msa_ilvr_b(in0, in1).cast(), msa_ilvl_b(in0, in1).cast())
}

// C: src/dsp/msa_macro.h:1006 (ILVRL_B2_UH)
#[inline]
pub fn ilvrl_b2_uh(in0: impl Vector, in1: impl Vector) -> (V8u16, V8u16) {
    (msa_ilvr_b(in0, in1).cast(), msa_ilvl_b(in0, in1).cast())
}

// C: src/dsp/msa_macro.h:1007 (ILVRL_B2_SH)
#[inline]
pub fn ilvrl_b2_sh(in0: impl Vector, in1: impl Vector) -> (V8i16, V8i16) {
    (msa_ilvr_b(in0, in1).cast(), msa_ilvl_b(in0, in1).cast())
}

// C: src/dsp/msa_macro.h:1008 (ILVRL_B2_SW)
#[inline]
pub fn ilvrl_b2_sw(in0: impl Vector, in1: impl Vector) -> (V4i32, V4i32) {
    (msa_ilvr_b(in0, in1).cast(), msa_ilvl_b(in0, in1).cast())
}

// C: src/dsp/msa_macro.h:1015 (ILVRL_H2_UB)
#[inline]
pub fn ilvrl_h2_ub(in0: impl Vector, in1: impl Vector) -> (V16u8, V16u8) {
    (msa_ilvr_h(in0, in1).cast(), msa_ilvl_h(in0, in1).cast())
}

// C: src/dsp/msa_macro.h:1016 (ILVRL_H2_SB)
#[inline]
pub fn ilvrl_h2_sb(in0: impl Vector, in1: impl Vector) -> (V16i8, V16i8) {
    (msa_ilvr_h(in0, in1).cast(), msa_ilvl_h(in0, in1).cast())
}

// C: src/dsp/msa_macro.h:1017 (ILVRL_H2_SH)
#[inline]
pub fn ilvrl_h2_sh(in0: impl Vector, in1: impl Vector) -> (V8i16, V8i16) {
    (msa_ilvr_h(in0, in1).cast(), msa_ilvl_h(in0, in1).cast())
}

// C: src/dsp/msa_macro.h:1018 (ILVRL_H2_SW)
#[inline]
pub fn ilvrl_h2_sw(in0: impl Vector, in1: impl Vector) -> (V4i32, V4i32) {
    (msa_ilvr_h(in0, in1).cast(), msa_ilvl_h(in0, in1).cast())
}

// C: src/dsp/msa_macro.h:1019 (ILVRL_H2_UW)
#[inline]
pub fn ilvrl_h2_uw(in0: impl Vector, in1: impl Vector) -> (V4u32, V4u32) {
    (msa_ilvr_h(in0, in1).cast(), msa_ilvl_h(in0, in1).cast())
}

// C: src/dsp/msa_macro.h:1026 (ILVRL_W2_UB)
#[inline]
pub fn ilvrl_w2_ub(in0: impl Vector, in1: impl Vector) -> (V16u8, V16u8) {
    (msa_ilvr_w(in0, in1).cast(), msa_ilvl_w(in0, in1).cast())
}

// C: src/dsp/msa_macro.h:1027 (ILVRL_W2_SH)
#[inline]
pub fn ilvrl_w2_sh(in0: impl Vector, in1: impl Vector) -> (V8i16, V8i16) {
    (msa_ilvr_w(in0, in1).cast(), msa_ilvl_w(in0, in1).cast())
}

// C: src/dsp/msa_macro.h:1028 (ILVRL_W2_SW)
#[inline]
pub fn ilvrl_w2_sw(in0: impl Vector, in1: impl Vector) -> (V4i32, V4i32) {
    (msa_ilvr_w(in0, in1).cast(), msa_ilvl_w(in0, in1).cast())
}

// C: src/dsp/msa_macro.h:1029 (ILVRL_W2_UW)
#[inline]
pub fn ilvrl_w2_uw(in0: impl Vector, in1: impl Vector) -> (V4u32, V4u32) {
    (msa_ilvr_w(in0, in1).cast(), msa_ilvl_w(in0, in1).cast())
}

// C: src/dsp/msa_macro.h:1044 (PCKEV_B2_SB)
#[inline]
pub fn pckev_b2_sb(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V16i8, V16i8) {
    (msa_pckev_b(in0, in1).cast(), msa_pckev_b(in2, in3).cast())
}

// C: src/dsp/msa_macro.h:1045 (PCKEV_B2_UB)
#[inline]
pub fn pckev_b2_ub(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V16u8, V16u8) {
    (msa_pckev_b(in0, in1).cast(), msa_pckev_b(in2, in3).cast())
}

// C: src/dsp/msa_macro.h:1046 (PCKEV_B2_SH)
#[inline]
pub fn pckev_b2_sh(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V8i16, V8i16) {
    (msa_pckev_b(in0, in1).cast(), msa_pckev_b(in2, in3).cast())
}

// C: src/dsp/msa_macro.h:1047 (PCKEV_B2_SW)
#[inline]
pub fn pckev_b2_sw(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V4i32, V4i32) {
    (msa_pckev_b(in0, in1).cast(), msa_pckev_b(in2, in3).cast())
}

// C: src/dsp/msa_macro.h:1055 (PCKEV_B4_SB)
#[inline]
pub fn pckev_b4_sb(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
    in4: impl Vector,
    in5: impl Vector,
    in6: impl Vector,
    in7: impl Vector,
) -> (V16i8, V16i8, V16i8, V16i8) {
    (
        msa_pckev_b(in0, in1).cast(),
        msa_pckev_b(in2, in3).cast(),
        msa_pckev_b(in4, in5).cast(),
        msa_pckev_b(in6, in7).cast(),
    )
}

// C: src/dsp/msa_macro.h:1056 (PCKEV_B4_UB)
#[inline]
pub fn pckev_b4_ub(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
    in4: impl Vector,
    in5: impl Vector,
    in6: impl Vector,
    in7: impl Vector,
) -> (V16u8, V16u8, V16u8, V16u8) {
    (
        msa_pckev_b(in0, in1).cast(),
        msa_pckev_b(in2, in3).cast(),
        msa_pckev_b(in4, in5).cast(),
        msa_pckev_b(in6, in7).cast(),
    )
}

// C: src/dsp/msa_macro.h:1057 (PCKEV_B4_SH)
#[inline]
pub fn pckev_b4_sh(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
    in4: impl Vector,
    in5: impl Vector,
    in6: impl Vector,
    in7: impl Vector,
) -> (V8i16, V8i16, V8i16, V8i16) {
    (
        msa_pckev_b(in0, in1).cast(),
        msa_pckev_b(in2, in3).cast(),
        msa_pckev_b(in4, in5).cast(),
        msa_pckev_b(in6, in7).cast(),
    )
}

// C: src/dsp/msa_macro.h:1058 (PCKEV_B4_SW)
#[inline]
pub fn pckev_b4_sw(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
    in4: impl Vector,
    in5: impl Vector,
    in6: impl Vector,
    in7: impl Vector,
) -> (V4i32, V4i32, V4i32, V4i32) {
    (
        msa_pckev_b(in0, in1).cast(),
        msa_pckev_b(in2, in3).cast(),
        msa_pckev_b(in4, in5).cast(),
        msa_pckev_b(in6, in7).cast(),
    )
}

// C: src/dsp/msa_macro.h:1073 (PCKEV_H2_UH)
#[inline]
pub fn pckev_h2_uh(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V8u16, V8u16) {
    (msa_pckev_h(in0, in1).cast(), msa_pckev_h(in2, in3).cast())
}

// C: src/dsp/msa_macro.h:1074 (PCKEV_H2_SH)
#[inline]
pub fn pckev_h2_sh(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V8i16, V8i16) {
    (msa_pckev_h(in0, in1).cast(), msa_pckev_h(in2, in3).cast())
}

// C: src/dsp/msa_macro.h:1075 (PCKEV_H2_SW)
#[inline]
pub fn pckev_h2_sw(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V4i32, V4i32) {
    (msa_pckev_h(in0, in1).cast(), msa_pckev_h(in2, in3).cast())
}

// C: src/dsp/msa_macro.h:1076 (PCKEV_H2_UW)
#[inline]
pub fn pckev_h2_uw(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V4u32, V4u32) {
    (msa_pckev_h(in0, in1).cast(), msa_pckev_h(in2, in3).cast())
}

// C: src/dsp/msa_macro.h:1091 (PCKEV_W2_UH)
#[inline]
pub fn pckev_w2_uh(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V8u16, V8u16) {
    (msa_pckev_w(in0, in1).cast(), msa_pckev_w(in2, in3).cast())
}

// C: src/dsp/msa_macro.h:1092 (PCKEV_W2_SH)
#[inline]
pub fn pckev_w2_sh(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V8i16, V8i16) {
    (msa_pckev_w(in0, in1).cast(), msa_pckev_w(in2, in3).cast())
}

// C: src/dsp/msa_macro.h:1093 (PCKEV_W2_SW)
#[inline]
pub fn pckev_w2_sw(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V4i32, V4i32) {
    (msa_pckev_w(in0, in1).cast(), msa_pckev_w(in2, in3).cast())
}

// C: src/dsp/msa_macro.h:1094 (PCKEV_W2_UW)
#[inline]
pub fn pckev_w2_uw(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V4u32, V4u32) {
    (msa_pckev_w(in0, in1).cast(), msa_pckev_w(in2, in3).cast())
}

// C: src/dsp/msa_macro.h:1109 (PCKOD_H2_UH)
#[inline]
pub fn pckod_h2_uh(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V8u16, V8u16) {
    (msa_pckod_h(in0, in1).cast(), msa_pckod_h(in2, in3).cast())
}

// C: src/dsp/msa_macro.h:1110 (PCKOD_H2_SH)
#[inline]
pub fn pckod_h2_sh(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V8i16, V8i16) {
    (msa_pckod_h(in0, in1).cast(), msa_pckod_h(in2, in3).cast())
}

// C: src/dsp/msa_macro.h:1111 (PCKOD_H2_SW)
#[inline]
pub fn pckod_h2_sw(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V4i32, V4i32) {
    (msa_pckod_h(in0, in1).cast(), msa_pckod_h(in2, in3).cast())
}

// C: src/dsp/msa_macro.h:1112 (PCKOD_H2_UW)
#[inline]
pub fn pckod_h2_uw(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V4u32, V4u32) {
    (msa_pckod_h(in0, in1).cast(), msa_pckod_h(in2, in3).cast())
}

// ---- shifts (in-place macros: values in, results returned; `shift` is a plain immediate) ----

// C: src/dsp/msa_macro.h:1126 (SRAI_W2_SW)
#[inline]
pub fn srai_w2_sw(in0: impl Vector, in1: impl Vector, shift: i32) -> (V4i32, V4i32) {
    (msa_srai_w(in0, shift).cast(), msa_srai_w(in1, shift).cast())
}

// C: src/dsp/msa_macro.h:1127 (SRAI_W2_UW)
#[inline]
pub fn srai_w2_uw(in0: impl Vector, in1: impl Vector, shift: i32) -> (V4u32, V4u32) {
    (msa_srai_w(in0, shift).cast(), msa_srai_w(in1, shift).cast())
}

// C: src/dsp/msa_macro.h:1134 (SRAI_W4_SW)
#[inline]
pub fn srai_w4_sw(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
    shift: i32,
) -> (V4i32, V4i32, V4i32, V4i32) {
    (
        msa_srai_w(in0, shift).cast(),
        msa_srai_w(in1, shift).cast(),
        msa_srai_w(in2, shift).cast(),
        msa_srai_w(in3, shift).cast(),
    )
}

// C: src/dsp/msa_macro.h:1135 (SRAI_W4_UW)
#[inline]
pub fn srai_w4_uw(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
    shift: i32,
) -> (V4u32, V4u32, V4u32, V4u32) {
    (
        msa_srai_w(in0, shift).cast(),
        msa_srai_w(in1, shift).cast(),
        msa_srai_w(in2, shift).cast(),
        msa_srai_w(in3, shift).cast(),
    )
}

// C: src/dsp/msa_macro.h:1149 (SRAI_H2_SH)
#[inline]
pub fn srai_h2_sh(in0: impl Vector, in1: impl Vector, shift: i32) -> (V8i16, V8i16) {
    (msa_srai_h(in0, shift).cast(), msa_srai_h(in1, shift).cast())
}

// C: src/dsp/msa_macro.h:1150 (SRAI_H2_UH)
#[inline]
pub fn srai_h2_uh(in0: impl Vector, in1: impl Vector, shift: i32) -> (V8u16, V8u16) {
    (msa_srai_h(in0, shift).cast(), msa_srai_h(in1, shift).cast())
}

// C: src/dsp/msa_macro.h:1164 (SRARI_W2_SW)
#[inline]
pub fn srari_w2_sw(in0: impl Vector, in1: impl Vector, shift: i32) -> (V4i32, V4i32) {
    (
        msa_srari_w(in0, shift).cast(),
        msa_srari_w(in1, shift).cast(),
    )
}

// C: src/dsp/msa_macro.h:1171 (SRARI_W4_SH)
#[inline]
pub fn srari_w4_sh(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
    shift: i32,
) -> (V8i16, V8i16, V8i16, V8i16) {
    (
        msa_srari_w(in0, shift).cast(),
        msa_srari_w(in1, shift).cast(),
        msa_srari_w(in2, shift).cast(),
        msa_srari_w(in3, shift).cast(),
    )
}

// C: src/dsp/msa_macro.h:1172 (SRARI_W4_UW)
#[inline]
pub fn srari_w4_uw(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
    shift: i32,
) -> (V4u32, V4u32, V4u32, V4u32) {
    (
        msa_srari_w(in0, shift).cast(),
        msa_srari_w(in1, shift).cast(),
        msa_srari_w(in2, shift).cast(),
        msa_srari_w(in3, shift).cast(),
    )
}

// C: src/dsp/msa_macro.h:1173 (SRARI_W4_SW)
#[inline]
pub fn srari_w4_sw(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
    shift: i32,
) -> (V4i32, V4i32, V4i32, V4i32) {
    (
        msa_srari_w(in0, shift).cast(),
        msa_srari_w(in1, shift).cast(),
        msa_srari_w(in2, shift).cast(),
        msa_srari_w(in3, shift).cast(),
    )
}

// C: src/dsp/msa_macro.h:1190 (SRAR_D2_SW)
#[inline]
pub fn srar_d2_sw(in0: impl Vector, in1: impl Vector, shift: impl Vector) -> (V4i32, V4i32) {
    (msa_srar_d(in0, shift).cast(), msa_srar_d(in1, shift).cast())
}

// C: src/dsp/msa_macro.h:1191 (SRAR_D2_SD)
#[inline]
pub fn srar_d2_sd(in0: impl Vector, in1: impl Vector, shift: impl Vector) -> (V2i64, V2i64) {
    (msa_srar_d(in0, shift).cast(), msa_srar_d(in1, shift).cast())
}

// C: src/dsp/msa_macro.h:1192 (SRAR_D2_UD)
#[inline]
pub fn srar_d2_ud(in0: impl Vector, in1: impl Vector, shift: impl Vector) -> (V2u64, V2u64) {
    (msa_srar_d(in0, shift).cast(), msa_srar_d(in1, shift).cast())
}

// C: src/dsp/msa_macro.h:1199 (SRAR_D4_SD)
#[inline]
pub fn srar_d4_sd(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
    shift: impl Vector,
) -> (V2i64, V2i64, V2i64, V2i64) {
    (
        msa_srar_d(in0, shift).cast(),
        msa_srar_d(in1, shift).cast(),
        msa_srar_d(in2, shift).cast(),
        msa_srar_d(in3, shift).cast(),
    )
}

// C: src/dsp/msa_macro.h:1200 (SRAR_D4_UD)
#[inline]
pub fn srar_d4_ud(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
    shift: impl Vector,
) -> (V2u64, V2u64, V2u64, V2u64) {
    (
        msa_srar_d(in0, shift).cast(),
        msa_srar_d(in1, shift).cast(),
        msa_srar_d(in2, shift).cast(),
        msa_srar_d(in3, shift).cast(),
    )
}

// ---- add-immediate / fill pairs ----

// C: src/dsp/msa_macro.h:1213 (ADDVI_H2_SH)
/// `ADDVI_H2(in0, in1, in2, in3, out0, out1)`: `out0 = in0 + imm in1`, `out1 = in2 + imm in3`.
#[inline]
pub fn addvi_h2_sh(in0: impl Vector, in1: i32, in2: impl Vector, in3: i32) -> (V8i16, V8i16) {
    (msa_addvi_h(in0, in1).cast(), msa_addvi_h(in2, in3).cast())
}

// C: src/dsp/msa_macro.h:1214 (ADDVI_H2_UH)
/// `ADDVI_H2(in0, in1, in2, in3, out0, out1)`: `out0 = in0 + imm in1`, `out1 = in2 + imm in3`.
#[inline]
pub fn addvi_h2_uh(in0: impl Vector, in1: i32, in2: impl Vector, in3: i32) -> (V8u16, V8u16) {
    (msa_addvi_h(in0, in1).cast(), msa_addvi_h(in2, in3).cast())
}

// C: src/dsp/msa_macro.h:1227 (ADDVI_W2_SW)
#[inline]
pub fn addvi_w2_sw(in0: impl Vector, in1: i32, in2: impl Vector, in3: i32) -> (V4i32, V4i32) {
    (msa_addvi_w(in0, in1).cast(), msa_addvi_w(in2, in3).cast())
}

// C: src/dsp/msa_macro.h:1240 (FILL_W2_SW)
#[inline]
pub fn fill_w2_sw(in0: impl Gp32, in1: impl Gp32) -> (V4i32, V4i32) {
    (msa_fill_w(in0), msa_fill_w(in1))
}

// ---- arithmetic on pairs of vectors (the C `+ - *` operators; generic over the vector type) ----

// C: src/dsp/msa_macro.h:1248 (ADD2)
#[inline]
pub fn add2<T: Add<Output = T>>(in0: T, in1: T, in2: T, in3: T) -> (T, T) {
    (in0 + in1, in2 + in3)
}
// C: src/dsp/msa_macro.h:1254 (ADD4)
#[inline]
pub fn add4<T: Add<Output = T>>(
    in0: T,
    in1: T,
    in2: T,
    in3: T,
    in4: T,
    in5: T,
    in6: T,
    in7: T,
) -> (T, T, T, T) {
    (in0 + in1, in2 + in3, in4 + in5, in6 + in7)
}
// C: src/dsp/msa_macro.h:1266 (SUB2)
#[inline]
pub fn sub2<T: Sub<Output = T>>(in0: T, in1: T, in2: T, in3: T) -> (T, T) {
    (in0 - in1, in2 - in3)
}
// C: src/dsp/msa_macro.h:1272 (SUB3)
#[inline]
pub fn sub3<T: Sub<Output = T>>(in0: T, in1: T, in2: T, in3: T, in4: T, in5: T) -> (T, T, T) {
    (in0 - in1, in2 - in3, in4 - in5)
}
// C: src/dsp/msa_macro.h:1279 (SUB4)
#[inline]
pub fn sub4<T: Sub<Output = T>>(
    in0: T,
    in1: T,
    in2: T,
    in3: T,
    in4: T,
    in5: T,
    in6: T,
    in7: T,
) -> (T, T, T, T) {
    (in0 - in1, in2 - in3, in4 - in5, in6 - in7)
}
// C: src/dsp/msa_macro.h:1295 (ADDSUB2)
#[inline]
pub fn addsub2<T: Add<Output = T> + Sub<Output = T> + Copy>(in0: T, in1: T) -> (T, T) {
    (in0 + in1, in0 - in1)
}
// C: src/dsp/msa_macro.h:1307 (MUL2)
#[inline]
pub fn mul2<T: Mul<Output = T>>(in0: T, in1: T, in2: T, in3: T) -> (T, T) {
    (in0 * in1, in2 * in3)
}
// C: src/dsp/msa_macro.h:1313 (MUL4)
#[inline]
pub fn mul4<T: Mul<Output = T>>(
    in0: T,
    in1: T,
    in2: T,
    in3: T,
    in4: T,
    in5: T,
    in6: T,
    in7: T,
) -> (T, T, T, T) {
    (in0 * in1, in2 * in3, in4 * in5, in6 * in7)
}
// C: src/dsp/msa_macro.h:1355 (BUTTERFLY_4)
#[inline]
pub fn butterfly_4<T: Add<Output = T> + Sub<Output = T> + Copy>(
    in0: T,
    in1: T,
    in2: T,
    in3: T,
) -> (T, T, T, T) {
    (in0 + in3, in1 + in2, in1 - in2, in0 - in3)
}

// ---- sign extension ----

// C: src/dsp/msa_macro.h:1327 (UNPCK_R_SH_SW)
/// `UNPCK_R_SH_SW(in, out)`: the right four halfwords of `in`, sign-extended to words.
#[inline]
pub fn unpck_r_sh_sw(inp: impl Vector) -> V4i32 {
    let sign_m = msa_clti_s_h(inp, 0);
    msa_ilvr_h(sign_m, inp).cast()
}
// C: src/dsp/msa_macro.h:1344 (UNPCK_SH_SW)
/// `UNPCK_SH_SW(in, out0, out1)`: right and left four halfwords of `in`, sign-extended to words.
#[inline]
pub fn unpck_sh_sw(inp: impl Vector) -> (V4i32, V4i32) {
    let tmp_m = msa_clti_s_h(inp, 0);
    ilvrl_h2_sw(tmp_m, inp)
}

// C: src/dsp/msa_macro.h:1481 (AVER_UB2_UB)
#[inline]
pub fn aver_ub2_ub(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V16u8, V16u8) {
    (msa_aver_u_b(in0, in1), msa_aver_u_b(in2, in3))
}

// ---- transposes ----

// C: src/dsp/msa_macro.h:1431 (TRANSPOSE4x4_SW_SW)
/// `TRANSPOSE4x4_SW_SW(in0..in3, out0..out3)`: transpose of a 4x4 block of words.
#[inline]
pub fn transpose4x4_sw_sw(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
) -> (V4i32, V4i32, V4i32, V4i32) {
    let (s0, s1) = ilvrl_w2_sw(in1, in0);
    let (s2, s3) = ilvrl_w2_sw(in3, in2);
    (
        msa_ilvr_d(s2, s0).cast(),
        msa_ilvl_d(s2, s0).cast(),
        msa_ilvr_d(s3, s1).cast(),
        msa_ilvl_d(s3, s1).cast(),
    )
}

// C: src/dsp/msa_macro.h:1369 (TRANSPOSE16x4_UB_UB)
/// `TRANSPOSE16x4_UB_UB(in0..in15, out0..out3)`.
#[inline]
pub fn transpose16x4_ub_ub(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
    in4: impl Vector,
    in5: impl Vector,
    in6: impl Vector,
    in7: impl Vector,
    in8: impl Vector,
    in9: impl Vector,
    in10: impl Vector,
    in11: impl Vector,
    in12: impl Vector,
    in13: impl Vector,
    in14: impl Vector,
    in15: impl Vector,
) -> (V16u8, V16u8, V16u8, V16u8) {
    let (tmp2, tmp3) = ilvev_w2_sd(in0, in4, in8, in12);
    let (tmp0, tmp1) = ilvev_w2_sd(in1, in5, in9, in13);
    let (out1, out3) = ilvev_d2_ub(tmp2, tmp3, tmp0, tmp1);
    let (tmp4, tmp5) = ilvev_w2_sd(in2, in6, in10, in14);
    let (tmp0, tmp1) = ilvev_w2_sd(in3, in7, in11, in15);
    let (tmp2, tmp3) = ilvev_d2_sd(tmp4, tmp5, tmp0, tmp1);
    let (tmp0, tmp1) = ilvev_b2_sd(out1, out3, tmp2, tmp3);
    let (out0, out2) = ilvevod_h2_ub(tmp0, tmp1, tmp0, tmp1);
    let (tmp0, tmp1) = ilvod_b2_sd(out1, out3, tmp2, tmp3);
    let (out1, out3) = ilvevod_h2_ub(tmp0, tmp1, tmp0, tmp1);
    (out0, out1, out2, out3)
}

// C: src/dsp/msa_macro.h:1392 (TRANSPOSE16x8_UB_UB)
/// `TRANSPOSE16x8_UB_UB(in0..in15, out0..out7)`.
#[inline]
pub fn transpose16x8_ub_ub(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
    in4: impl Vector,
    in5: impl Vector,
    in6: impl Vector,
    in7: impl Vector,
    in8: impl Vector,
    in9: impl Vector,
    in10: impl Vector,
    in11: impl Vector,
    in12: impl Vector,
    in13: impl Vector,
    in14: impl Vector,
    in15: impl Vector,
) -> (V16u8, V16u8, V16u8, V16u8, V16u8, V16u8, V16u8, V16u8) {
    let (out7, out6) = ilvev_d2_ub(in0, in8, in1, in9);
    let (out5, out4) = ilvev_d2_ub(in2, in10, in3, in11);
    let (out3, out2) = ilvev_d2_ub(in4, in12, in5, in13);
    let (out1, out0) = ilvev_d2_ub(in6, in14, in7, in15);
    let (tmp0, tmp1) = ilvev_b2_sh(out7, out6, out5, out4);
    let (tmp4, tmp5) = ilvod_b2_sh(out7, out6, out5, out4);
    let (out5, out7) = ilvev_b2_ub(out3, out2, out1, out0);
    let (tmp6, tmp7) = ilvod_b2_sh(out3, out2, out1, out0);
    let (tmp2, tmp3) = ilvev_h2_sw(tmp0, tmp1, out5, out7);
    let (out0, out4) = ilvevod_w2_ub(tmp2, tmp3, tmp2, tmp3);
    let (tmp2, tmp3) = ilvod_h2_sw(tmp0, tmp1, out5, out7);
    let (out2, out6) = ilvevod_w2_ub(tmp2, tmp3, tmp2, tmp3);
    let (tmp2, tmp3) = ilvev_h2_sw(tmp4, tmp5, tmp6, tmp7);
    let (out1, out5) = ilvevod_w2_ub(tmp2, tmp3, tmp2, tmp3);
    let (tmp2, tmp3) = ilvod_h2_sw(tmp4, tmp5, tmp6, tmp7);
    let (out3, out7) = ilvevod_w2_ub(tmp2, tmp3, tmp2, tmp3);
    (out0, out1, out2, out3, out4, out5, out6, out7)
}

// C: src/dsp/msa_macro.h:1438 (ADDBLK_ST4x4_UB)
/// `ADDBLK_ST4x4_UB(in0..in3, pdst, stride)`: the low four bytes of each input are added to the 4x4 block at
/// `pdst` (`stride` in BYTES), clipped to 0..255 and stored back.
#[inline]
pub fn addblk_st4x4_ub<T: MsaMem>(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
    dst: &mut [T],
    off: usize,
    stride: isize,
) {
    let dst0_m = V16i8::default();
    let dst1_m = V16i8::default();
    let zero_m = V16i8::default();
    let (inp0, inp1) = ilvr_d2_sh(in1, in0, in3, in2);
    let (src0, src1, src2, src3) = lw4(dst, off, stride);
    let dst0_m = insert_w2_sb(src0, src1, dst0_m);
    let dst1_m = insert_w2_sb(src2, src3, dst1_m);
    let (res0, res1) = ilvr_b2_sh(zero_m, dst0_m, zero_m, dst1_m);
    let (res0, res1) = add2(res0, inp0, res1, inp1);
    let (res0, res1) = clip_sh2_0_255(res0, res1);
    let (dst0_m, dst1_m) = pckev_b2_sb(res0, res0, res1, res1);
    st4x4_ub(dst0_m, dst1_m, 0, 1, 0, 1, dst, off, stride);
}

// C: src/dsp/msa_macro.h:1461 (PCKEV_ST4x4_UB)
/// `PCKEV_ST4x4_UB(in0..in3, pdst, stride)`: `PCKEV_B2_SB(in1, in0, in3, in2)` then `ST4x4_UB(.., 0, 2, 0, 2, ..)`.
#[inline]
pub fn pckev_st4x4_ub<T: MsaMem>(
    in0: impl Vector,
    in1: impl Vector,
    in2: impl Vector,
    in3: impl Vector,
    dst: &mut [T],
    off: usize,
    stride: isize,
) {
    let (tmp0, tmp1) = pckev_b2_sb(in1, in0, in3, in2);
    st4x4_ub(tmp0, tmp1, 0, 2, 0, 2, dst, off, stride);
}

// ---------------------------------------------------------------------------------------------------------------
// Always-on unit tests: hand-computed values per macro family (no qemu needed). Every function of this file is
// compared with the macros of the original header under qemu in crates/webp-difftest/tests/mips_msa_core.rs.

#[cfg(test)]
mod tests {
    use super::*;

    fn seq(base: u8) -> V16u8 {
        V16u8(core::array::from_fn(|i| base + i as u8))
    }

    #[test]
    fn interleave_and_pack_argument_order() {
        let (a, b) = (seq(0), seq(16));
        // ILVRL_B2(in0, in1): out0 = ilvr_b(in0, in1) (in1 bytes first), out1 = ilvl_b(in0, in1)
        let (r, l) = ilvrl_b2_ub(a, b);
        assert_eq!(r.0, [16, 0, 17, 1, 18, 2, 19, 3, 20, 4, 21, 5, 22, 6, 23, 7]);
        assert_eq!(l.0, [24, 8, 25, 9, 26, 10, 27, 11, 28, 12, 29, 13, 30, 14, 31, 15]);
        // ILVEV_B2(in0, in1, in2, in3): out0 = ilvev_b(in1, in0): in0 bytes first
        let (e, _) = ilvev_b2_ub(a, b, a, b);
        assert_eq!(e.0, [0, 16, 2, 18, 4, 20, 6, 22, 8, 24, 10, 26, 12, 28, 14, 30]);
        // PCKEV_B2(in0, in1, ..): low half = even bytes of in1, high half = even bytes of in0
        let (p, _) = pckev_b2_ub(a, b, a, b);
        assert_eq!(p.0, [16, 18, 20, 22, 24, 26, 28, 30, 0, 2, 4, 6, 8, 10, 12, 14]);
        // the result type is just a bitcast of the same register
        let (ps, _) = pckev_b2_sw(a, b, a, b);
        assert_eq!(ps.ub().0, p.0);
        assert_eq!(ps.0[0], i32::from_le_bytes([16, 18, 20, 22]));
        // ILVR_D2(in0, in1, ..): low doubleword of in1 first, then of in0
        let (d, _) = ilvr_d2_ub(a, b, a, b);
        assert_eq!(&d.0[..8], &b.0[..8]);
        assert_eq!(&d.0[8..], &a.0[..8]);
        // VSHF_UB(in0, in1, mask): index < 16 selects in0, 16.. selects in1, bit 6/7 gives 0
        let mask = V16u8([0, 16, 1, 17, 15, 31, 64, 128, 2, 2, 2, 2, 3, 3, 3, 3]);
        assert_eq!(vshf_ub(a, b, mask).0, [0, 16, 1, 17, 15, 31, 0, 0, 2, 2, 2, 2, 3, 3, 3, 3]);
        // SLDI_UB(in0, in1, n): bytes of in1 slide down, in0 enters at the top
        assert_eq!(sldi_ub(a, b, 15).0[..2], [31, 0]);
    }

    #[test]
    fn shifts_clips_and_widening() {
        let (a, b) = srai_w2_sw(V4i32::splat(-16), V4i32::splat(16), 2);
        assert_eq!((a.0, b.0), ([-4; 4], [4; 4]));
        let (a, _, _, d) = srari_w4_sw(V4i32::splat(5), V4i32::splat(0), V4i32::splat(0), V4i32::splat(-5), 1);
        assert_eq!((a.0, d.0), ([3; 4], [-2; 4]));
        let (a, b) = srar_d2_sd(V2i64::splat(9), V2i64::splat(-9), V2i64::splat(2));
        assert_eq!((a.0, b.0), ([2; 2], [-2; 2]));
        assert_eq!(clip_sh_0_255(V8i16([-5, 0, 100, 255, 256, 1000, 32767, -32768])).0, [0, 0, 100, 255, 255, 255, 255, 0]);
        assert_eq!(clip_uh_0_255(V8u16([0, 255, 256, 65535, 7, 7, 7, 7])).0, [0, 255, 255, 255, 7, 7, 7, 7]);
        assert_eq!(clip_sw_0_255(V4i32([-1, 255, 256, i32::MAX])).0, [0, 255, 255, 255]);
        assert_eq!(hadd_sh_s32(V8i16([1, 2, 3, 4, 5, 6, 7, 8])), 36);
        assert_eq!(hadd_sh_s32(V8i16::splat(i16::MIN)), 8 * i16::MIN as i32);
        assert_eq!(hadd_uh_u32(V8u16::splat(65535)), 8 * 65535);
        assert_eq!(hadd_sw_s32(V4i32::splat(i32::MAX)), -4); // 4 * (2^31 - 1) mod 2^32
        let (lo, hi) = unpck_sh_sw(V8i16([-1, 2, -3, 4, -5, 6, -7, 8]));
        assert_eq!((lo.0, hi.0), ([-1, 2, -3, 4], [-5, 6, -7, 8]));
        assert_eq!(unpck_r_sh_sw(V8i16([-1, 2, -3, 4, 9, 9, 9, 9])).0, [-1, 2, -3, 4]);
        let (x, y) = hsub_ub2_sh(seq(0), seq(100));
        assert_eq!((x.0[0], y.0[7]), (1, 115 - 114));
        let (x, y, z, w) = butterfly_4(V4i32::splat(1), V4i32::splat(2), V4i32::splat(4), V4i32::splat(8));
        assert_eq!((x.0[0], y.0[0], z.0[0], w.0[0]), (9, 6, -2, -7));
        let (s, d) = addsub2(V8i16::splat(i16::MAX), V8i16::splat(1));
        assert_eq!((s.0[0], d.0[0]), (i16::MIN, i16::MAX - 1));
        let (m, _) = mul2(V4i32::splat(0x10000), V4i32::splat(0x10000), V4i32::splat(3), V4i32::splat(5));
        assert_eq!(m.0, [0; 4]); // wraps like the C vector multiply
        let (a, b) = dotp_sh2_sw(V8i16::splat(2), V8i16::splat(3), V8i16::splat(5), V8i16::splat(7));
        assert_eq!((a.0, b.0), ([20; 4], [42; 4]));
        let (a, _) = dpadd_sh2_sw(V8i16::splat(2), V8i16::splat(3), V8i16::splat(5), V8i16::splat(7), V4i32::splat(100), V4i32::splat(0));
        assert_eq!(a.0, [120; 4]);
        let (a, b) = addvi_h2_sh(V8i16::splat(1), 3, V8i16::splat(-1), 31);
        assert_eq!((a.0[0], b.0[0]), (4, 30));
        assert_eq!(ALPHAVAL, -1);
    }

    #[test]
    fn insert_and_fill() {
        let v = insert_w4_ub(1u32, 2u32, 3u32, 0xaabbccddu32, V16u8::default());
        assert_eq!(v.sw().0, [1, 2, 3, 0xaabbccddu32 as i32]);
        let v = insert_w2_sb(7u32, 8u32, V16i8::splat(-1));
        assert_eq!(v.sw().0, [7, 8, -1, -1]); // lanes 2, 3 keep the previous value
        let v = insert_d2_ub(0x1122334455667788u64, 5u64, V16u8::default());
        assert_eq!(v.ub().0[..9], [0x88, 0x77, 0x66, 0x55, 0x44, 0x33, 0x22, 0x11, 5]);
        let (a, b) = fill_w2_sw(-1i32, 0x1234u32);
        assert_eq!((a.0, b.0), ([-1; 4], [0x1234; 4]));
    }

    #[test]
    fn loads_and_stores() {
        let mut mem: Vec<u8> = (0..64).collect();
        let (a, b) = ld_ub2(&mem, 4, 16);
        assert_eq!((a.0[0], b.0[0], b.0[15]), (4, 20, 35));
        let mut out = vec![0u8; 64];
        st_ub2(b, a, &mut out, 16, 16);
        assert_eq!(out[16], 20);
        assert_eq!(out[32], 4);
        assert_eq!(out[0], 0);
        // typed pointer arithmetic: halfword elements, stride in elements
        let h: Vec<i16> = (0..32).collect();
        let (x, y) = ld_sh2(&h, 0, 8);
        assert_eq!((x.0, y.0), ([0, 1, 2, 3, 4, 5, 6, 7], [8, 9, 10, 11, 12, 13, 14, 15]));
        // LW/LD/SW/SD: native endianness, LD = (LW(p + 4) << 32) | LW(p)
        assert_eq!(lw(&mem, 1), u32::from_ne_bytes([1, 2, 3, 4]));
        assert_eq!(ld(&mem, 2), ((u32::from_ne_bytes([6, 7, 8, 9]) as u64) << 32) | u32::from_ne_bytes([2, 3, 4, 5]) as u64);
        sd(0x0102030405060708, &mut mem, 8);
        assert_eq!(&mem[8..12], &0x05060708u32.to_ne_bytes());
        assert_eq!(&mem[12..16], &0x01020304u32.to_ne_bytes());
        // negative byte stride
        let (p, q, r, s) = lw4(&mem, 40, -8);
        assert_eq!((p, q, r, s), (lw(&mem, 40), lw(&mem, 32), lw(&mem, 24), lw(&mem, 16)));
        sw4(1, 2, 3, 4, &mut mem, 0, 5);
        assert_eq!(lw(&mem, 5), 2);
        assert_eq!(lw(&mem, 15), 4);
    }

    #[test]
    fn store_4x4_blocks_and_addblk() {
        // ST4x4_UB: words idx0, idx1 of in0, idx2, idx3 of in1, one per row
        let in0 = V4i32([10, 11, 12, 13]);
        let in1 = V4i32([20, 21, 22, 23]);
        let mut m = vec![0u8; 64];
        st4x4_ub(in0, in1, 3, 2, 1, 0, &mut m, 0, 16);
        assert_eq!([lw(&m, 0), lw(&m, 16), lw(&m, 32), lw(&m, 48)], [13, 12, 21, 20]);
        st4x8_ub(in0, in1, &mut m, 0, 4);
        assert_eq!((lw(&m, 0), lw(&m, 12), lw(&m, 16), lw(&m, 28)), (10, 13, 20, 23));
        st2x4_ub(V8i16([1, 2, 3, 4, 5, 6, 7, 8]), 2, &mut m, 0, 8);
        assert_eq!((lh(&m, 0), lh(&m, 8), lh(&m, 16), lh(&m, 24)), (3, 4, 5, 6));
        // ADDBLK_ST4x4_UB: block rows 100, 250, 5, 0 plus residuals (row r in the low 4 halfwords of in_r)
        let mut blk = vec![0u8; 16];
        for (r, v) in [100u8, 250, 5, 0].into_iter().enumerate() {
            blk[r * 4..r * 4 + 4].fill(v);
        }
        let r0 = V8i16([10, -10, 300, -300, 0, 0, 0, 0]);
        let r1 = V8i16([10, -10, 300, -300, 0, 0, 0, 0]);
        let r2 = V8i16([1, -10, 300, -300, 0, 0, 0, 0]);
        let r3 = V8i16([1, 0, 255, -1, 0, 0, 0, 0]);
        addblk_st4x4_ub(r0, r1, r2, r3, &mut blk, 0, 4);
        assert_eq!(blk[0..4], [110, 90, 255, 0]);
        assert_eq!(blk[4..8], [255, 240, 255, 0]);
        assert_eq!(blk[8..12], [6, 0, 255, 0]);
        assert_eq!(blk[12..16], [1, 0, 255, 0]);
    }

    #[test]
    fn transposes() {
        let r = |b: i32| V4i32([b, b + 1, b + 2, b + 3]);
        let (o0, o1, o2, o3) = transpose4x4_sw_sw(r(0), r(4), r(8), r(12));
        assert_eq!((o0.0, o1.0, o2.0, o3.0), ([0, 4, 8, 12], [1, 5, 9, 13], [2, 6, 10, 14], [3, 7, 11, 15]));
        // 16x4 byte transpose: row i holds bytes 16*i..16*i+16 -> out_c[i] (c < 4) is byte c of row 4*(i/4).. see C
        let rows: Vec<V16u8> = (0..16).map(|i| V16u8(core::array::from_fn(|j| (i * 16 + j) as u8))).collect();
        let o = transpose16x4_ub_ub(
            rows[0], rows[1], rows[2], rows[3], rows[4], rows[5], rows[6], rows[7], rows[8], rows[9], rows[10], rows[11], rows[12],
            rows[13], rows[14], rows[15],
        );
        // out_c[r] = rows[r].byte[c] for the four columns c = 0..3
        for (c, out) in [o.0, o.1, o.2, o.3].iter().enumerate() {
            for r in 0..16 {
                assert_eq!(out.0[r], rows[r].0[c], "col {c} row {r}");
            }
        }
        let o = transpose16x8_ub_ub(
            rows[0], rows[1], rows[2], rows[3], rows[4], rows[5], rows[6], rows[7], rows[8], rows[9], rows[10], rows[11], rows[12],
            rows[13], rows[14], rows[15],
        );
        for (c, out) in [o.0, o.1, o.2, o.3, o.4, o.5, o.6, o.7].iter().enumerate() {
            for r in 0..16 {
                assert_eq!(out.0[r], rows[r].0[c], "col {c} row {r}");
            }
        }
    }
}
