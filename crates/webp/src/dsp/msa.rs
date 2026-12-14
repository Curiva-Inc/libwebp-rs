// Software model of the MIPS SIMD Architecture (MSA): the vector types and `__msa_*` intrinsics used by the libwebp
// `*_msa.c` files. Copyright Google Inc. (libwebp); BSD-3-Clause, see LICENSE.libwebp
//
// This is plain safe Rust: it computes what the MSA instructions compute, so that the ports of `dec_msa.c`,
// `enc_msa.c`, ... can be written (and tested) on every host. Every intrinsic is checked instruction by instruction
// against the real MSA hardware model (qemu-user, CPU P5600) by `crates/webp-difftest/tests/mips_msa_core.rs`.
//
// # Conventions
//
// * A vector is a 128-bit register. The types [`V16i8`], [`V16u8`], [`V8i16`], [`V8u16`], [`V4i32`], [`V4u32`],
//   [`V2i64`], [`V2u64`] are newtypes over a lane array `.0`; lane 0 is the LEAST significant lane. Lane `k` of a
//   wider vector occupies register bytes `k*size .. (k+1)*size` in little-endian order (byte lane `i` of a `V8i16`
//   lane `k` is register byte `2k+i`), so a bitcast between vector types ([`Vector::cast`], `.sb()`, `.uh()`, ...)
//   is the C `(v8i16)x` cast on a little-endian MIPS target (the oracle is built for mipsel). Register-level
//   conversions are therefore always little-endian, independent of the host.
// * Memory loads/stores of vectors and scalars (see [`load_bytes`], [`store_bytes`], and the macro layer in
//   `msa_macro.rs`) go through the memory image of the C element type with NATIVE endianness (`from_ne_bytes`), like
//   the C pointer casts do. On the little-endian MIPS targets and on the usual hosts this is the same thing.
// * C operators on vectors (GCC vector extensions): `+ - *` wrap per lane, `& | ^ !` are bitwise, `<<`/`>>` take a
//   scalar `i32` count and shift every lane (arithmetic for signed lanes, logical for unsigned lanes; the count is
//   reduced modulo the lane width, which in C would be undefined behaviour). Both operands must have the same type
//   (use `.cast()` / `.sw()` etc. where the C relies on implicit vector conversions).
// * Intrinsics are free functions named like the C intrinsic without the leading `__` (`msa_adds_s_b`). Vector
//   operands are generic over [`Vector`] and are bit-cast to the intrinsic's operand type (the C code relies on
//   clang's lax vector conversions in places); the result has the intrinsic's declared C return type. Operands keep
//   the C order. Immediates are plain `i32`; GP-register operands are `impl Gp32` (any C integer type of up to 32 bits, `impl Gp64` for the double-word insert); only the
//   bits the instruction uses are used (e.g. a shift immediate is reduced modulo the lane width, an element index
//   modulo the lane count), exactly like the hardware.
#![allow(
    clippy::too_many_arguments,
    clippy::many_single_char_names,
    clippy::needless_range_loop
)]

use core::ops::{Add, AddAssign, BitAnd, BitOr, BitXor, Mul, Neg, Not, Shl, Shr, Sub, SubAssign};

/// A 128-bit MSA register viewed as some lane type. `cast` is the register-level (little-endian) bitcast.
pub trait Vector: Copy {
    /// The 16 register bytes, byte 0 = least significant.
    fn to_bytes(self) -> [u8; 16];
    fn from_bytes(b: [u8; 16]) -> Self;
    /// The 16 bytes of the MEMORY image of this vector (lane by lane, native endianness: what a C vector store
    /// `*(v8i16*)p = x` writes).
    fn to_mem(self) -> [u8; 16];
    /// Inverse of [`Vector::to_mem`] (what a C vector load `*(v8i16*)p` reads).
    fn from_mem(b: [u8; 16]) -> Self;
    /// Bitcast to another vector type (the C cast `(v8i16)x`).
    #[inline]
    fn cast<T: Vector>(self) -> T {
        T::from_bytes(self.to_bytes())
    }
    #[inline]
    fn sb(self) -> V16i8 {
        self.cast()
    }
    #[inline]
    fn ub(self) -> V16u8 {
        self.cast()
    }
    #[inline]
    fn sh(self) -> V8i16 {
        self.cast()
    }
    #[inline]
    fn uh(self) -> V8u16 {
        self.cast()
    }
    #[inline]
    fn sw(self) -> V4i32 {
        self.cast()
    }
    #[inline]
    fn uw(self) -> V4u32 {
        self.cast()
    }
    #[inline]
    fn sd(self) -> V2i64 {
        self.cast()
    }
    #[inline]
    fn ud(self) -> V2u64 {
        self.cast()
    }
}

/// A C integer expression passed as a 32-bit GP-register operand (`int` after promotion: `i32`, `u32`, `u8`, ...).
pub trait Gp32: Copy {
    fn gp(self) -> i32;
}
/// A C integer expression passed as a 64-bit GP-register operand (`long long`).
pub trait Gp64: Copy {
    fn gp(self) -> i64;
}
macro_rules! gp_impl {
    ($tr:ident, $r:ty; $($t:ty),*) => {$(impl $tr for $t { #[inline] fn gp(self) -> $r { self as $r } })*};
}
gp_impl!(Gp32, i32; i8, u8, i16, u16, i32, u32);
gp_impl!(Gp64, i64; i8, u8, i16, u16, i32, u32, i64, u64);

macro_rules! vec_type {
    ($(#[$m:meta])* $name:ident, $t:ty, $n:expr, $sz:expr) => {
        $(#[$m])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub struct $name(pub [$t; $n]);

        impl Default for $name {
            fn default() -> Self {
                Self([0; $n])
            }
        }
        impl $name {
            /// Number of lanes.
            pub const LANES: usize = $n;
            /// All lanes set to `v`.
            #[inline]
            pub fn splat(v: $t) -> Self {
                Self([v; $n])
            }
        }
        impl Vector for $name {
            #[inline]
            fn to_bytes(self) -> [u8; 16] {
                let mut o = [0u8; 16];
                for (i, v) in self.0.iter().enumerate() {
                    o[i * $sz..(i + 1) * $sz].copy_from_slice(&v.to_le_bytes());
                }
                o
            }
            #[inline]
            fn from_bytes(b: [u8; 16]) -> Self {
                Self(core::array::from_fn(|i| {
                    let mut t = [0u8; $sz];
                    t.copy_from_slice(&b[i * $sz..(i + 1) * $sz]);
                    <$t>::from_le_bytes(t)
                }))
            }
            #[inline]
            fn to_mem(self) -> [u8; 16] {
                let mut o = [0u8; 16];
                for (i, v) in self.0.iter().enumerate() {
                    o[i * $sz..(i + 1) * $sz].copy_from_slice(&v.to_ne_bytes());
                }
                o
            }
            #[inline]
            fn from_mem(b: [u8; 16]) -> Self {
                Self(core::array::from_fn(|i| {
                    let mut t = [0u8; $sz];
                    t.copy_from_slice(&b[i * $sz..(i + 1) * $sz]);
                    <$t>::from_ne_bytes(t)
                }))
            }
        }
        impl Add for $name {
            type Output = Self;
            #[inline]
            fn add(self, o: Self) -> Self {
                Self(core::array::from_fn(|i| self.0[i].wrapping_add(o.0[i])))
            }
        }
        impl Sub for $name {
            type Output = Self;
            #[inline]
            fn sub(self, o: Self) -> Self {
                Self(core::array::from_fn(|i| self.0[i].wrapping_sub(o.0[i])))
            }
        }
        impl Mul for $name {
            type Output = Self;
            #[inline]
            fn mul(self, o: Self) -> Self {
                Self(core::array::from_fn(|i| self.0[i].wrapping_mul(o.0[i])))
            }
        }
        impl BitAnd for $name {
            type Output = Self;
            #[inline]
            fn bitand(self, o: Self) -> Self {
                Self(core::array::from_fn(|i| self.0[i] & o.0[i]))
            }
        }
        impl BitOr for $name {
            type Output = Self;
            #[inline]
            fn bitor(self, o: Self) -> Self {
                Self(core::array::from_fn(|i| self.0[i] | o.0[i]))
            }
        }
        impl BitXor for $name {
            type Output = Self;
            #[inline]
            fn bitxor(self, o: Self) -> Self {
                Self(core::array::from_fn(|i| self.0[i] ^ o.0[i]))
            }
        }
        impl Not for $name {
            type Output = Self;
            #[inline]
            fn not(self) -> Self {
                Self(core::array::from_fn(|i| !self.0[i]))
            }
        }
        impl Neg for $name {
            type Output = Self;
            #[inline]
            fn neg(self) -> Self {
                Self(core::array::from_fn(|i| self.0[i].wrapping_neg()))
            }
        }
        impl Shl<i32> for $name {
            type Output = Self;
            #[inline]
            fn shl(self, n: i32) -> Self {
                Self(core::array::from_fn(|i| self.0[i].wrapping_shl(n as u32)))
            }
        }
        impl Shr<i32> for $name {
            type Output = Self;
            #[inline]
            fn shr(self, n: i32) -> Self {
                Self(core::array::from_fn(|i| self.0[i].wrapping_shr(n as u32)))
            }
        }
        impl AddAssign for $name {
            #[inline]
            fn add_assign(&mut self, o: Self) {
                *self = *self + o;
            }
        }
        impl SubAssign for $name {
            #[inline]
            fn sub_assign(&mut self, o: Self) {
                *self = *self - o;
            }
        }
    };
}

vec_type!(
    /// `v16i8`: 16 signed byte lanes.
    V16i8,
    i8,
    16,
    1
);
vec_type!(
    /// `v16u8`: 16 unsigned byte lanes.
    V16u8,
    u8,
    16,
    1
);
vec_type!(
    /// `v8i16`: 8 signed halfword lanes.
    V8i16,
    i16,
    8,
    2
);
vec_type!(
    /// `v8u16`: 8 unsigned halfword lanes.
    V8u16,
    u16,
    8,
    2
);
vec_type!(
    /// `v4i32`: 4 signed word lanes.
    V4i32,
    i32,
    4,
    4
);
vec_type!(
    /// `v4u32`: 4 unsigned word lanes.
    V4u32,
    u32,
    4,
    4
);
vec_type!(
    /// `v2i64`: 2 signed doubleword lanes.
    V2i64,
    i64,
    2,
    8
);
vec_type!(
    /// `v2u64`: 2 unsigned doubleword lanes.
    V2u64,
    u64,
    2,
    8
);

// ---------------------------------------------------------------------------------------------------------------
// Memory images (native endianness), used by the load/store macros of msa_macro.rs.

/// Element types the C code points at (`uint8_t*`, `int16_t*`, `uint32_t*`, ...): their memory image is the native
/// byte order of the element.
pub trait MsaMem: Copy {
    const SIZE: usize;
    fn mem_byte(self, k: usize) -> u8;
    fn with_mem_byte(self, k: usize, b: u8) -> Self;
}

macro_rules! mem_elem {
    ($($t:ty),*) => {$(
        impl MsaMem for $t {
            const SIZE: usize = core::mem::size_of::<$t>();
            #[inline]
            fn mem_byte(self, k: usize) -> u8 {
                self.to_ne_bytes()[k]
            }
            #[inline]
            fn with_mem_byte(self, k: usize, b: u8) -> Self {
                let mut a = self.to_ne_bytes();
                a[k] = b;
                <$t>::from_ne_bytes(a)
            }
        }
    )*};
}
mem_elem!(u8, i8, u16, i16, u32, i32, u64, i64);

/// Reads `N` bytes of the memory image of `src` starting at BYTE offset `boff`. Panics if out of bounds.
#[inline]
pub fn load_bytes_at<T: MsaMem, const N: usize>(src: &[T], boff: usize) -> [u8; N] {
    // DEVIATION: a full 16-byte vector load (`ld.b`) that runs past the end of the slice zero-fills the missing bytes
    // instead of panicking. The C loads 16 bytes where it only uses the low 4 or 8 (e.g. the 4-pixel rows of the
    // transforms/predictors at the end of a work buffer) and relies on the memory after the row being mapped; those
    // lanes never reach the output. Narrower loads and all stores still panic when out of bounds.
    let total = src.len() * T::SIZE;
    core::array::from_fn(|j| {
        let p = boff + j;
        if N == 16 && p >= total {
            return 0;
        }
        src[p / T::SIZE].mem_byte(p % T::SIZE)
    })
}

/// Writes `bytes` into the memory image of `dst` starting at BYTE offset `boff` (partial elements are updated
/// byte-wise). Panics if out of bounds.
#[inline]
pub fn store_bytes_at<T: MsaMem>(dst: &mut [T], boff: usize, bytes: &[u8]) {
    for (j, &b) in bytes.iter().enumerate() {
        let p = boff + j;
        let e = &mut dst[p / T::SIZE];
        *e = e.with_mem_byte(p % T::SIZE, b);
    }
}

/// Reads `N` bytes at ELEMENT offset `off` of `src` (C: pointer `src + off`).
#[inline]
pub fn load_bytes<T: MsaMem, const N: usize>(src: &[T], off: usize) -> [u8; N] {
    load_bytes_at(src, off * T::SIZE)
}

/// Writes `bytes` at ELEMENT offset `off` of `dst` (C: pointer `dst + off`).
#[inline]
pub fn store_bytes<T: MsaMem>(dst: &mut [T], off: usize, bytes: &[u8]) {
    store_bytes_at(dst, off * T::SIZE, bytes)
}

// ---------------------------------------------------------------------------------------------------------------
// Lane-size generic helpers on the register bytes (`w` = lane width in bytes).

#[inline]
fn lane_bytes(b: &[u8; 16], w: usize, i: usize) -> &[u8] {
    &b[i * w..(i + 1) * w]
}

/// Interleave right: result lane 2i = wt lane i, lane 2i+1 = ws lane i, for i in the low half.
fn ilvr_bytes(ws: [u8; 16], wt: [u8; 16], w: usize) -> [u8; 16] {
    let n = 16 / w;
    let mut o = [0u8; 16];
    for i in 0..n / 2 {
        o[(2 * i) * w..(2 * i + 1) * w].copy_from_slice(lane_bytes(&wt, w, i));
        o[(2 * i + 1) * w..(2 * i + 2) * w].copy_from_slice(lane_bytes(&ws, w, i));
    }
    o
}

/// Interleave left: same with the high half lanes.
fn ilvl_bytes(ws: [u8; 16], wt: [u8; 16], w: usize) -> [u8; 16] {
    let n = 16 / w;
    let mut o = [0u8; 16];
    for i in 0..n / 2 {
        o[(2 * i) * w..(2 * i + 1) * w].copy_from_slice(lane_bytes(&wt, w, n / 2 + i));
        o[(2 * i + 1) * w..(2 * i + 2) * w].copy_from_slice(lane_bytes(&ws, w, n / 2 + i));
    }
    o
}

/// Interleave even: result lane 2i = wt lane 2i, lane 2i+1 = ws lane 2i.
fn ilvev_bytes(ws: [u8; 16], wt: [u8; 16], w: usize) -> [u8; 16] {
    let n = 16 / w;
    let mut o = [0u8; 16];
    for i in 0..n / 2 {
        o[(2 * i) * w..(2 * i + 1) * w].copy_from_slice(lane_bytes(&wt, w, 2 * i));
        o[(2 * i + 1) * w..(2 * i + 2) * w].copy_from_slice(lane_bytes(&ws, w, 2 * i));
    }
    o
}

/// Interleave odd: result lane 2i = wt lane 2i+1, lane 2i+1 = ws lane 2i+1.
fn ilvod_bytes(ws: [u8; 16], wt: [u8; 16], w: usize) -> [u8; 16] {
    let n = 16 / w;
    let mut o = [0u8; 16];
    for i in 0..n / 2 {
        o[(2 * i) * w..(2 * i + 1) * w].copy_from_slice(lane_bytes(&wt, w, 2 * i + 1));
        o[(2 * i + 1) * w..(2 * i + 2) * w].copy_from_slice(lane_bytes(&ws, w, 2 * i + 1));
    }
    o
}

/// Pack even: low half lanes = wt even lanes, high half lanes = ws even lanes.
fn pckev_bytes(ws: [u8; 16], wt: [u8; 16], w: usize) -> [u8; 16] {
    let n = 16 / w;
    let mut o = [0u8; 16];
    for i in 0..n / 2 {
        o[i * w..(i + 1) * w].copy_from_slice(lane_bytes(&wt, w, 2 * i));
        o[(n / 2 + i) * w..(n / 2 + i + 1) * w].copy_from_slice(lane_bytes(&ws, w, 2 * i));
    }
    o
}

/// Pack odd: low half lanes = wt odd lanes, high half lanes = ws odd lanes.
fn pckod_bytes(ws: [u8; 16], wt: [u8; 16], w: usize) -> [u8; 16] {
    let n = 16 / w;
    let mut o = [0u8; 16];
    for i in 0..n / 2 {
        o[i * w..(i + 1) * w].copy_from_slice(lane_bytes(&wt, w, 2 * i + 1));
        o[(n / 2 + i) * w..(n / 2 + i + 1) * w].copy_from_slice(lane_bytes(&ws, w, 2 * i + 1));
    }
    o
}

/// VSHF: `wd` holds the control lanes; control bits 7..6 set -> 0, else index `(c & 63) % (2n)`: < n selects wt,
/// otherwise ws.
fn vshf_bytes(wd: [u8; 16], ws: [u8; 16], wt: [u8; 16], w: usize) -> [u8; 16] {
    let n = 16 / w;
    let mut o = [0u8; 16];
    for i in 0..n {
        let c = wd[i * w] as usize; // bits 7..0 of the control lane are all the instruction looks at
        if c & 0xc0 != 0 {
            continue;
        }
        let k = (c & 0x3f) % (2 * n);
        let src = if k < n {
            lane_bytes(&wt, w, k)
        } else {
            lane_bytes(&ws, w, k - n)
        };
        o[i * w..(i + 1) * w].copy_from_slice(src);
    }
    o
}

// ---------------------------------------------------------------------------------------------------------------
// Intrinsics.

/// Declares a lane-wise binary intrinsic `name(a, b) -> Out`, with operands bit-cast to `In`.
macro_rules! op2 {
    ($(#[$m:meta])* $name:ident, $in:ident, $out:ident, |$x:ident, $y:ident| $e:expr) => {
        $(#[$m])*
        #[inline]
        pub fn $name(a: impl Vector, b: impl Vector) -> $out {
            let a: $in = a.cast();
            let b: $in = b.cast();
            $out(core::array::from_fn(|i| {
                let ($x, $y) = (a.0[i], b.0[i]);
                $e
            }))
        }
    };
}

/// Declares a lane-wise unary-with-immediate intrinsic `name(a, imm) -> Out`.
macro_rules! op1i {
    ($(#[$m:meta])* $name:ident, $in:ident, $out:ident, |$x:ident, $m_:ident| $e:expr) => {
        $(#[$m])*
        #[inline]
        pub fn $name(a: impl Vector, imm: i32) -> $out {
            let a: $in = a.cast();
            let $m_ = imm;
            $out(core::array::from_fn(|i| {
                let $x = a.0[i];
                $e
            }))
        }
    };
}

/// Pairwise widening: `o[i] = f(a[2i+1], b[2i])` (odd lane of the FIRST operand, even lane of the SECOND).
macro_rules! op2pair {
    ($(#[$m:meta])* $name:ident, $in:ident, $out:ident, |$x:ident, $y:ident| $e:expr) => {
        $(#[$m])*
        #[inline]
        pub fn $name(a: impl Vector, b: impl Vector) -> $out {
            let a: $in = a.cast();
            let b: $in = b.cast();
            $out(core::array::from_fn(|i| {
                let ($x, $y) = (a.0[2 * i + 1], b.0[2 * i]);
                $e
            }))
        }
    };
}

// ---- fill / copy / insert / ldi ----

/// `__msa_fill_b`: every byte lane = low 8 bits of `v`.
#[inline]
pub fn msa_fill_b(v: impl Gp32) -> V16i8 {
    V16i8::splat(v.gp() as i8)
}
/// `__msa_fill_h`.
#[inline]
pub fn msa_fill_h(v: impl Gp32) -> V8i16 {
    V8i16::splat(v.gp() as i16)
}
/// `__msa_fill_w`.
#[inline]
pub fn msa_fill_w(v: impl Gp32) -> V4i32 {
    V4i32::splat(v.gp())
}

/// `__msa_copy_s_b`: sign-extended byte lane `idx % 16`.
#[inline]
pub fn msa_copy_s_b(a: impl Vector, idx: i32) -> i32 {
    a.sb().0[(idx as usize) & 15] as i32
}
/// `__msa_copy_s_h`: sign-extended halfword lane `idx % 8`.
#[inline]
pub fn msa_copy_s_h(a: impl Vector, idx: i32) -> i32 {
    a.sh().0[(idx as usize) & 7] as i32
}
/// `__msa_copy_s_w`: word lane `idx % 4`.
#[inline]
pub fn msa_copy_s_w(a: impl Vector, idx: i32) -> i32 {
    a.sw().0[(idx as usize) & 3]
}
/// `__msa_copy_s_d`: doubleword lane `idx % 2`.
#[inline]
pub fn msa_copy_s_d(a: impl Vector, idx: i32) -> i64 {
    a.sd().0[(idx as usize) & 1]
}
/// `__msa_copy_u_b`: zero-extended byte lane.
#[inline]
pub fn msa_copy_u_b(a: impl Vector, idx: i32) -> u32 {
    a.ub().0[(idx as usize) & 15] as u32
}
/// `__msa_copy_u_h`: zero-extended halfword lane.
#[inline]
pub fn msa_copy_u_h(a: impl Vector, idx: i32) -> u32 {
    a.uh().0[(idx as usize) & 7] as u32
}
/// `__msa_copy_u_w`: word lane as unsigned.
#[inline]
pub fn msa_copy_u_w(a: impl Vector, idx: i32) -> u32 {
    a.uw().0[(idx as usize) & 3]
}

/// `__msa_insert_b(v, idx, val)`: byte lane `idx % 16` := low 8 bits of `val`.
#[inline]
pub fn msa_insert_b(a: impl Vector, idx: i32, val: impl Gp32) -> V16i8 {
    let mut v = a.sb();
    v.0[(idx as usize) & 15] = val.gp() as i8;
    v
}
/// `__msa_insert_h`.
#[inline]
pub fn msa_insert_h(a: impl Vector, idx: i32, val: impl Gp32) -> V8i16 {
    let mut v = a.sh();
    v.0[(idx as usize) & 7] = val.gp() as i16;
    v
}
/// `__msa_insert_w`.
#[inline]
pub fn msa_insert_w(a: impl Vector, idx: i32, val: impl Gp32) -> V4i32 {
    let mut v = a.sw();
    v.0[(idx as usize) & 3] = val.gp();
    v
}
/// `__msa_insert_d` (64-bit value).
#[inline]
pub fn msa_insert_d(a: impl Vector, idx: i32, val: impl Gp64) -> V2i64 {
    let mut v = a.sd();
    v.0[(idx as usize) & 1] = val.gp();
    v
}

/// `__msa_ldi_b(imm)`: the low 8 bits of the (10-bit signed) immediate in every byte lane.
#[inline]
pub fn msa_ldi_b(imm: i32) -> V16i8 {
    V16i8::splat(imm as i8)
}
/// `__msa_ldi_h(imm)`: the sign-extended 10-bit immediate in every halfword lane.
#[inline]
pub fn msa_ldi_h(imm: i32) -> V8i16 {
    V8i16::splat(sext10(imm) as i16)
}
/// `__msa_ldi_w(imm)`.
#[inline]
pub fn msa_ldi_w(imm: i32) -> V4i32 {
    V4i32::splat(sext10(imm))
}
#[inline]
fn sext10(v: i32) -> i32 {
    (v << 22) >> 22
}

// ---- saturating add/sub ----

op2!(
    /** `__msa_adds_s_b`: signed saturating byte add. */
    msa_adds_s_b,
    V16i8,
    V16i8,
    |x, y| x.saturating_add(y)
);
op2!(
    /** `__msa_adds_s_h`. */
    msa_adds_s_h,
    V8i16,
    V8i16,
    |x, y| x.saturating_add(y)
);
op2!(
    /** `__msa_adds_u_b`: unsigned saturating byte add. */
    msa_adds_u_b,
    V16u8,
    V16u8,
    |x, y| x.saturating_add(y)
);
op2!(
    /** `__msa_adds_u_h`. */
    msa_adds_u_h,
    V8u16,
    V8u16,
    |x, y| x.saturating_add(y)
);
op2!(
    /** `__msa_subs_s_b`: signed saturating byte subtract `a - b`. */
    msa_subs_s_b,
    V16i8,
    V16i8,
    |x, y| x.saturating_sub(y)
);
op2!(
    /** `__msa_subs_s_h`. */
    msa_subs_s_h,
    V8i16,
    V8i16,
    |x, y| x.saturating_sub(y)
);
op2!(
    /** `__msa_subs_u_b`: unsigned saturating byte subtract. */
    msa_subs_u_b,
    V16u8,
    V16u8,
    |x, y| x.saturating_sub(y)
);
op2!(
    /** `__msa_subs_u_h`. */
    msa_subs_u_h,
    V8u16,
    V8u16,
    |x, y| x.saturating_sub(y)
);

// ---- modular add/sub, add absolute ----

op2!(
    /** `__msa_addv_h`: wrapping add. */
    msa_addv_h,
    V8i16,
    V8i16,
    |x, y| x.wrapping_add(y)
);
op2!(
    /** `__msa_subv_h`: wrapping subtract `a - b`. */
    msa_subv_h,
    V8i16,
    V8i16,
    |x, y| x.wrapping_sub(y)
);
op2!(
    /** `__msa_add_a_h`: `|a| + |b|` per lane, wrapping (|-32768| is 0x8000). */
    msa_add_a_h,
    V8i16,
    V8i16,
    |x, y| ((x as i32).unsigned_abs() as u16).wrapping_add((y as i32).unsigned_abs() as u16) as i16
);
op1i!(
    /** `__msa_addvi_h(a, imm)`: add the 5-bit unsigned immediate. */
    msa_addvi_h,
    V8i16,
    V8i16,
    |x, m| x.wrapping_add((m & 31) as i16)
);
op1i!(
    /** `__msa_addvi_w`. */
    msa_addvi_w,
    V4i32,
    V4i32,
    |x, m| x.wrapping_add(m & 31)
);

// ---- bitwise ----

op1i!(
    /** `__msa_andi_b(a, imm)`: and with the 8-bit immediate. */
    msa_andi_b,
    V16u8,
    V16u8,
    |x, m| x & (m as u8)
);
op1i!(
    /** `__msa_ori_b`. */
    msa_ori_b,
    V16u8,
    V16u8,
    |x, m| x | (m as u8)
);
op1i!(
    /** `__msa_xori_b`. */
    msa_xori_b,
    V16u8,
    V16u8,
    |x, m| x ^ (m as u8)
);
op2!(
    /** `__msa_and_v`. */
    msa_and_v,
    V16u8,
    V16u8,
    |x, y| x & y
);
op2!(
    /** `__msa_nor_v`: `!(a | b)`. */
    msa_nor_v,
    V16u8,
    V16u8,
    |x, y| !(x | y)
);

/// `__msa_bmnz_v(wd, ws, wt)`: bits of `ws` where `wt` is 1, bits of `wd` where `wt` is 0.
#[inline]
pub fn msa_bmnz_v(wd: impl Vector, ws: impl Vector, wt: impl Vector) -> V16u8 {
    let (d, s, t) = (wd.ub(), ws.ub(), wt.ub());
    V16u8(core::array::from_fn(|i| {
        (s.0[i] & t.0[i]) | (d.0[i] & !t.0[i])
    }))
}

// ---- average / absolute difference / min / max ----

op2!(
    /** `__msa_ave_u_b`: `(a + b) >> 1` (unsigned, no overflow). */
    msa_ave_u_b,
    V16u8,
    V16u8,
    |x, y| ((x as u16 + y as u16) >> 1) as u8
);
op2!(
    /** `__msa_aver_u_b`: `(a + b + 1) >> 1`. */
    msa_aver_u_b,
    V16u8,
    V16u8,
    |x, y| ((x as u16 + y as u16 + 1) >> 1) as u8
);
op2!(
    /** `__msa_asub_u_b`: `|a - b|` (unsigned). */
    msa_asub_u_b,
    V16u8,
    V16u8,
    |x, y| x.abs_diff(y)
);
op2!(
    /** `__msa_max_u_b`. */
    msa_max_u_b,
    V16u8,
    V16u8,
    |x, y| x.max(y)
);
op2!(
    /** `__msa_min_s_h`. */
    msa_min_s_h,
    V8i16,
    V8i16,
    |x, y| x.min(y)
);
op2!(
    /** `__msa_min_s_w`. */
    msa_min_s_w,
    V4i32,
    V4i32,
    |x, y| x.min(y)
);
op2!(
    /** `__msa_min_u_h`. */
    msa_min_u_h,
    V8u16,
    V8u16,
    |x, y| x.min(y)
);
op1i!(
    /** `__msa_maxi_s_h(a, imm)`: max with the 5-bit signed immediate. */
    msa_maxi_s_h,
    V8i16,
    V8i16,
    |x, m| x.max(sext5(m) as i16)
);
op1i!(
    /** `__msa_maxi_s_w`. */
    msa_maxi_s_w,
    V4i32,
    V4i32,
    |x, m| x.max(sext5(m))
);
op1i!(
    /** `__msa_maxi_u_h(a, imm)`: max with the 5-bit unsigned immediate. */
    msa_maxi_u_h,
    V8u16,
    V8u16,
    |x, m| x.max((m & 31) as u16)
);
#[inline]
fn sext5(v: i32) -> i32 {
    (v << 27) >> 27
}

// ---- compare ----

op1i!(
    /** `__msa_clti_s_b(a, imm)`: all-ones lane where `a < imm` (5-bit signed immediate). */
    msa_clti_s_b,
    V16i8,
    V16i8,
    |x, m| if (x as i32) < sext5(m) { -1 } else { 0 }
);
op1i!(
    /** `__msa_clti_s_h`. */
    msa_clti_s_h,
    V8i16,
    V8i16,
    |x, m| if (x as i32) < sext5(m) { -1 } else { 0 }
);
op1i!(
    /** `__msa_ceqi_w(a, imm)`: all-ones lane where `a == imm` (5-bit signed immediate). */
    msa_ceqi_w,
    V4i32,
    V4i32,
    |x, m| if x == sext5(m) { -1 } else { 0 }
);

// ---- horizontal add / sub (widening, odd lane of the first operand with the even lane of the second) ----

op2pair!(
    /** `__msa_hadd_u_h(a, b)`: `zext(a[2i+1]) + zext(b[2i])` as halfwords. */
    msa_hadd_u_h,
    V16u8,
    V8u16,
    |x, y| x as u16 + y as u16
);
op2pair!(
    /** `__msa_hadd_u_w`. */
    msa_hadd_u_w,
    V8u16,
    V4u32,
    |x, y| x as u32 + y as u32
);
op2pair!(
    /** `__msa_hadd_u_d`. */
    msa_hadd_u_d,
    V4u32,
    V2u64,
    |x, y| x as u64 + y as u64
);
op2pair!(
    /** `__msa_hadd_s_w`: `sext(a[2i+1]) + sext(b[2i])` as words. */
    msa_hadd_s_w,
    V8i16,
    V4i32,
    |x, y| x as i32 + y as i32
);
op2pair!(
    /** `__msa_hadd_s_d`. */
    msa_hadd_s_d,
    V4i32,
    V2i64,
    |x, y| x as i64 + y as i64
);
op2pair!(
    /** `__msa_hsub_u_h(a, b)`: `zext(a[2i+1]) - zext(b[2i])` as (signed) halfwords. */
    msa_hsub_u_h,
    V16u8,
    V8i16,
    |x, y| x as i16 - y as i16
);
op2pair!(
    /** `__msa_hsub_s_w`: `sext(a[2i+1]) - sext(b[2i])`. */
    msa_hsub_s_w,
    V8i16,
    V4i32,
    |x, y| x as i32 - y as i32
);

// ---- dot product ----

/// `__msa_dotp_s_h(a, b)`: `a[2i]*b[2i] + a[2i+1]*b[2i+1]` (signed bytes -> halfwords).
#[inline]
pub fn msa_dotp_s_h(a: impl Vector, b: impl Vector) -> V8i16 {
    let (a, b) = (a.sb(), b.sb());
    V8i16(core::array::from_fn(|i| {
        (a.0[2 * i] as i16 * b.0[2 * i] as i16)
            .wrapping_add(a.0[2 * i + 1] as i16 * b.0[2 * i + 1] as i16)
    }))
}
/// `__msa_dotp_s_w(a, b)`: signed halfwords -> words (the sum wraps).
#[inline]
pub fn msa_dotp_s_w(a: impl Vector, b: impl Vector) -> V4i32 {
    let (a, b) = (a.sh(), b.sh());
    V4i32(core::array::from_fn(|i| {
        (a.0[2 * i] as i32 * b.0[2 * i] as i32)
            .wrapping_add(a.0[2 * i + 1] as i32 * b.0[2 * i + 1] as i32)
    }))
}
/// `__msa_dotp_u_d(a, b)`: unsigned words -> doublewords (the sum wraps).
#[inline]
pub fn msa_dotp_u_d(a: impl Vector, b: impl Vector) -> V2u64 {
    let (a, b) = (a.uw(), b.uw());
    V2u64(core::array::from_fn(|i| {
        (a.0[2 * i] as u64 * b.0[2 * i] as u64)
            .wrapping_add(a.0[2 * i + 1] as u64 * b.0[2 * i + 1] as u64)
    }))
}
/// `__msa_dpadd_s_w(acc, a, b)`: `acc + dotp_s_w(a, b)` (wrapping).
#[inline]
pub fn msa_dpadd_s_w(acc: impl Vector, a: impl Vector, b: impl Vector) -> V4i32 {
    acc.sw() + msa_dotp_s_w(a, b)
}

// ---- shifts ----

op1i!(
    /** `__msa_slli_b(a, imm)`: shift left, count `imm % 8`. */
    msa_slli_b,
    V16i8,
    V16i8,
    |x, m| x.wrapping_shl((m & 7) as u32)
);
op1i!(
    /** `__msa_slli_h`. */
    msa_slli_h,
    V8i16,
    V8i16,
    |x, m| x.wrapping_shl((m & 15) as u32)
);
op1i!(
    /** `__msa_srai_b`: arithmetic shift right. */
    msa_srai_b,
    V16i8,
    V16i8,
    |x, m| x >> (m & 7)
);
op1i!(
    /** `__msa_srai_h`. */
    msa_srai_h,
    V8i16,
    V8i16,
    |x, m| x >> (m & 15)
);
op1i!(
    /** `__msa_srai_w`. */
    msa_srai_w,
    V4i32,
    V4i32,
    |x, m| x >> (m & 31)
);
op1i!(
    /** `__msa_srli_b`: LOGICAL shift right (operand and result are the same-width signed type in the C prototype). */
    msa_srli_b,
    V16u8,
    V16i8,
    |x, m| (x >> (m & 7)) as i8
);
op1i!(
    /** `__msa_srli_w`. */
    msa_srli_w,
    V4u32,
    V4i32,
    |x, m| (x >> (m & 31)) as i32
);
op1i!(
    /** `__msa_srari_b`: arithmetic shift right, rounded: `(a >> m) + ((a >> (m-1)) & 1)` for `m > 0`. */
    msa_srari_b,
    V16i8,
    V16i8,
    |x, m| srar_i64(x as i64, (m & 7) as u32) as i8
);
op1i!(
    /** `__msa_srari_w`. */
    msa_srari_w,
    V4i32,
    V4i32,
    |x, m| srar_i64(x as i64, (m & 31) as u32) as i32
);
op1i!(
    /** `__msa_srari_d`. */
    msa_srari_d,
    V2i64,
    V2i64,
    |x, m| srar_i64(x, (m & 63) as u32)
);
op2!(
    /** `__msa_srar_d(a, b)`: arithmetic rounded shift right by `b % 64` per lane. */
    msa_srar_d,
    V2i64,
    V2i64,
    |x, y| srar_i64(x, (y & 63) as u32)
);
#[inline]
fn srar_i64(x: i64, m: u32) -> i64 {
    if m == 0 {
        x
    } else {
        (x >> m).wrapping_add((x >> (m - 1)) & 1)
    }
}

/// `__msa_sat_s_h(a, imm)`: saturate each lane to a signed `imm % 16 + 1`-bit value.
#[inline]
pub fn msa_sat_s_h(a: impl Vector, imm: i32) -> V8i16 {
    let m = (imm & 15) as u32;
    let (lo, hi) = (-(1i32 << m), (1i32 << m) - 1);
    let a = a.sh();
    V8i16(core::array::from_fn(|i| {
        (a.0[i] as i32).clamp(lo, hi) as i16
    }))
}

// ---- splat / slide / shuffle ----

/// `__msa_splati_b(a, idx)`: every lane = byte lane `idx % 16` of `a`.
#[inline]
pub fn msa_splati_b(a: impl Vector, idx: i32) -> V16i8 {
    V16i8::splat(a.sb().0[(idx as usize) & 15])
}
/// `__msa_splati_d(a, idx)`.
#[inline]
pub fn msa_splati_d(a: impl Vector, idx: i32) -> V2i64 {
    V2i64::splat(a.sd().0[(idx as usize) & 1])
}

/// `__msa_sldi_b(wd, ws, n)`: result byte `i` = byte `i+n` of the 32-byte sequence `ws[0..16] ++ wd[0..16]`
/// (`n % 16`); i.e. bytes of `ws` slide down and the low bytes of `wd` enter at the top.
#[inline]
pub fn msa_sldi_b(wd: impl Vector, ws: impl Vector, n: i32) -> V16i8 {
    let (d, s) = (wd.to_bytes(), ws.to_bytes());
    let n = (n as usize) & 15;
    V16i8(core::array::from_fn(|i| {
        let k = i + n;
        (if k < 16 { s[k] } else { d[k - 16] }) as i8
    }))
}

/// `__msa_vshf_b(ctl, ws, wt)`: byte shuffle; control byte `c` with bits 7..6 clear selects `wt[c % 32]` when
/// `(c & 63) % 32 < 16`, else `ws[(c & 63) % 32 - 16]`; with bit 7 or 6 set the result byte is 0.
#[inline]
pub fn msa_vshf_b(ctl: impl Vector, ws: impl Vector, wt: impl Vector) -> V16i8 {
    V16i8::from_bytes(vshf_bytes(ctl.to_bytes(), ws.to_bytes(), wt.to_bytes(), 1))
}
/// `__msa_vshf_h(ctl, ws, wt)`: halfword shuffle (`(c & 63) % 16` over `wt ++ ws`; bits 7..6 of a control lane set -> 0).
#[inline]
pub fn msa_vshf_h(ctl: impl Vector, ws: impl Vector, wt: impl Vector) -> V8i16 {
    V8i16::from_bytes(vshf_bytes(ctl.to_bytes(), ws.to_bytes(), wt.to_bytes(), 2))
}
/// `__msa_vshf_w`.
#[inline]
pub fn msa_vshf_w(ctl: impl Vector, ws: impl Vector, wt: impl Vector) -> V4i32 {
    V4i32::from_bytes(vshf_bytes(ctl.to_bytes(), ws.to_bytes(), wt.to_bytes(), 4))
}

// ---- interleave / pack ----

macro_rules! lane_mix {
    ($($(#[$m:meta])* $name:ident, $f:ident, $w:expr, $out:ident;)*) => {$(
        $(#[$m])*
        #[inline]
        pub fn $name(ws: impl Vector, wt: impl Vector) -> $out {
            $out::from_bytes($f(ws.to_bytes(), wt.to_bytes(), $w))
        }
    )*};
}
lane_mix! {
    /** `__msa_ilvr_b(ws, wt)`: right-half interleave, `wt` lanes at even, `ws` lanes at odd positions. */
    msa_ilvr_b, ilvr_bytes, 1, V16i8;
    /** `__msa_ilvr_h`. */
    msa_ilvr_h, ilvr_bytes, 2, V8i16;
    /** `__msa_ilvr_w`. */
    msa_ilvr_w, ilvr_bytes, 4, V4i32;
    /** `__msa_ilvr_d`. */
    msa_ilvr_d, ilvr_bytes, 8, V2i64;
    /** `__msa_ilvl_b(ws, wt)`: left-half interleave. */
    msa_ilvl_b, ilvl_bytes, 1, V16i8;
    /** `__msa_ilvl_h`. */
    msa_ilvl_h, ilvl_bytes, 2, V8i16;
    /** `__msa_ilvl_w`. */
    msa_ilvl_w, ilvl_bytes, 4, V4i32;
    /** `__msa_ilvl_d`. */
    msa_ilvl_d, ilvl_bytes, 8, V2i64;
    /** `__msa_ilvev_b(ws, wt)`: interleave even lanes, `wt` first. */
    msa_ilvev_b, ilvev_bytes, 1, V16i8;
    /** `__msa_ilvev_h`. */
    msa_ilvev_h, ilvev_bytes, 2, V8i16;
    /** `__msa_ilvev_w`. */
    msa_ilvev_w, ilvev_bytes, 4, V4i32;
    /** `__msa_ilvev_d`. */
    msa_ilvev_d, ilvev_bytes, 8, V2i64;
    /** `__msa_ilvod_b(ws, wt)`: interleave odd lanes, `wt` first. */
    msa_ilvod_b, ilvod_bytes, 1, V16i8;
    /** `__msa_ilvod_h`. */
    msa_ilvod_h, ilvod_bytes, 2, V8i16;
    /** `__msa_ilvod_w`. */
    msa_ilvod_w, ilvod_bytes, 4, V4i32;
    /** `__msa_ilvod_d`. */
    msa_ilvod_d, ilvod_bytes, 8, V2i64;
    /** `__msa_pckev_b(ws, wt)`: even lanes of `wt` in the low half, even lanes of `ws` in the high half. */
    msa_pckev_b, pckev_bytes, 1, V16i8;
    /** `__msa_pckev_h`. */
    msa_pckev_h, pckev_bytes, 2, V8i16;
    /** `__msa_pckev_w`. */
    msa_pckev_w, pckev_bytes, 4, V4i32;
    /** `__msa_pckev_d`. */
    msa_pckev_d, pckev_bytes, 8, V2i64;
    /** `__msa_pckod_b(ws, wt)`: odd lanes of `wt` in the low half, odd lanes of `ws` in the high half. */
    msa_pckod_b, pckod_bytes, 1, V16i8;
    /** `__msa_pckod_h`. */
    msa_pckod_h, pckod_bytes, 2, V8i16;
    /** `__msa_pckod_w`. */
    msa_pckod_w, pckod_bytes, 4, V4i32;
    /** `__msa_pckod_d`. */
    msa_pckod_d, pckod_bytes, 8, V2i64;
}

// ---------------------------------------------------------------------------------------------------------------
// Always-on unit tests: hand-computed values per instruction family (no qemu needed). The same intrinsics are
// compared lane by lane with the real instructions in crates/webp-difftest/tests/mips_msa_core.rs.

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vector_load_past_the_end_zero_fills() {
        let src: Vec<u8> = (1..=10).collect();
        let v: [u8; 16] = load_bytes(&src, 4);
        assert_eq!(&v[..6], &[5, 6, 7, 8, 9, 10]);
        assert!(v[6..].iter().all(|&b| b == 0));
    }

    #[test]
    #[should_panic]
    fn narrow_load_past_the_end_panics() {
        let src = [0u8; 4];
        let _: [u8; 8] = load_bytes(&src, 0);
    }

    fn seq8(base: u8) -> V16u8 {
        V16u8(core::array::from_fn(|i| base + i as u8))
    }

    #[test]
    fn register_layout_is_little_endian() {
        let v = V8i16([
            0x0201, 0x0403, 0x0605, 0x0807, 0x0a09, 0x0c0b, 0x0e0d, 0x100f,
        ]);
        let b = v.ub();
        assert_eq!(b.0, [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16]);
        let w = b.sw();
        assert_eq!(w.0, [0x04030201, 0x08070605, 0x0c0b0a09, 0x100f0e0d]);
        assert_eq!(w.ud().0, [0x0807060504030201, 0x100f0e0d0c0b0a09]);
        // arithmetic shift is signed, logical for unsigned
        assert_eq!((V8i16::splat(-4) >> 1).0, [-2; 8]);
        assert_eq!((V8u16::splat(0xfffc) >> 1).0, [0x7ffe; 8]);
        assert_eq!((V4i32::splat(0x4000_0000) * V4i32::splat(4)).0, [0; 4]);
    }

    #[test]
    fn saturating_add_sub() {
        let a = V16i8::splat(100);
        assert_eq!(msa_adds_s_b(a, a).0, [127; 16]);
        assert_eq!(msa_subs_s_b(V16i8::splat(-100), a).0, [-128; 16]);
        assert_eq!(
            msa_adds_u_b(V16u8::splat(200), V16u8::splat(100)).0,
            [255; 16]
        );
        assert_eq!(msa_subs_u_b(V16u8::splat(3), V16u8::splat(9)).0, [0; 16]);
        assert_eq!(
            msa_adds_s_h(V8i16::splat(32000), V8i16::splat(1000)).0,
            [32767; 8]
        );
        assert_eq!(
            msa_subs_s_h(V8i16::splat(-32000), V8i16::splat(1000)).0,
            [-32768; 8]
        );
        assert_eq!(
            msa_adds_u_h(V8u16::splat(65000), V8u16::splat(1000)).0,
            [65535; 8]
        );
        assert_eq!(msa_subs_u_h(V8u16::splat(5), V8u16::splat(7)).0, [0; 8]);
        assert_eq!(
            msa_add_a_h(V8i16::splat(-32768), V8i16::splat(-3)).0,
            [-32765; 8]
        ); // 0x8000 + 3 wraps to 0x8003
        assert_eq!(msa_add_a_h(V8i16::splat(-5), V8i16::splat(3)).0, [8; 8]);
    }

    #[test]
    fn average_and_abs_diff() {
        assert_eq!(
            msa_ave_u_b(V16u8::splat(255), V16u8::splat(254)).0,
            [254; 16]
        );
        assert_eq!(
            msa_aver_u_b(V16u8::splat(255), V16u8::splat(254)).0,
            [255; 16]
        );
        assert_eq!(
            msa_asub_u_b(V16u8::splat(3), V16u8::splat(250)).0,
            [247; 16]
        );
    }

    #[test]
    fn widening_hadd_hsub() {
        // a = 0..16, b = 100..116: hadd_u_h[i] = a[2i+1] + b[2i]
        let (a, b) = (seq8(0), seq8(100));
        let h = msa_hadd_u_h(a, b);
        assert_eq!(
            h.0,
            [
                1 + 100,
                3 + 102,
                5 + 104,
                7 + 106,
                9 + 108,
                11 + 110,
                13 + 112,
                15 + 114
            ]
        );
        let s = msa_hsub_u_h(a, b);
        assert_eq!(
            s.0,
            [
                1 - 100,
                3 - 102,
                5 - 104,
                7 - 106,
                9 - 108,
                11 - 110,
                13 - 112,
                15 - 114
            ]
        );
        let x = V8i16([-1, 2, -3, 4, -5, 6, -7, 8]);
        assert_eq!(msa_hadd_s_w(x, x).0, [2 - 1, 4 - 3, 6 - 5, 8 - 7]);
        assert_eq!(msa_hsub_s_w(x, x).0, [3, 7, 11, 15]);
        let w = V4i32([-1, i32::MAX, 5, 6]);
        assert_eq!(msa_hadd_s_d(w, w).0, [i32::MAX as i64 - 1, 11]);
        let u = V4u32([u32::MAX, u32::MAX, 1, 2]);
        assert_eq!(msa_hadd_u_d(u, u).0, [2 * u32::MAX as u64, 3]);
        let uh = V8u16::splat(65535);
        assert_eq!(msa_hadd_u_w(uh, uh).0, [131070; 4]);
    }

    #[test]
    fn dot_products() {
        let a = V16i8([1, 2, 3, 4, 5, 6, 7, 8, -1, -2, -3, -4, -128, -128, 127, 127]);
        let b = V16i8([
            10, 20, 30, 40, 50, 60, 70, 80, 1, 1, 1, 1, -128, -128, 127, 127,
        ]);
        assert_eq!(
            msa_dotp_s_h(a, b).0,
            [50, 250, 610, 1130, -3, -7, i16::MIN, 2 * 16129]
        );
        let h = V8i16([1, 2, 3, 4, 5, 6, -32768, -32768]);
        assert_eq!(msa_dotp_s_w(h, h).0, [5, 25, 61, i32::MIN]); // 2 * 2^30 wraps
        let u = V4u32([0xffff_ffff, 0xffff_ffff, 3, 4]);
        assert_eq!(
            msa_dotp_u_d(u, u).0,
            [2u64.wrapping_mul(0xffff_ffff * 0xffff_ffff), 25]
        );
        assert_eq!(
            msa_dpadd_s_w(V4i32::splat(10), h, h).0,
            [15, 35, 71, i32::MIN + 10]
        );
    }

    #[test]
    fn interleave_and_pack_lane_order() {
        let a = seq8(0); // 0..15
        let b = seq8(16); // 16..31
                          // ilvr_b(ws, wt): wt first (even), ws second (odd)
        assert_eq!(
            msa_ilvr_b(a, b).0,
            [16, 0, 17, 1, 18, 2, 19, 3, 20, 4, 21, 5, 22, 6, 23, 7]
        );
        assert_eq!(
            msa_ilvl_b(a, b).0,
            [24, 8, 25, 9, 26, 10, 27, 11, 28, 12, 29, 13, 30, 14, 31, 15]
        );
        assert_eq!(
            msa_ilvev_b(a, b).0,
            [16, 0, 18, 2, 20, 4, 22, 6, 24, 8, 26, 10, 28, 12, 30, 14]
        );
        assert_eq!(
            msa_ilvod_b(a, b).0,
            [17, 1, 19, 3, 21, 5, 23, 7, 25, 9, 27, 11, 29, 13, 31, 15]
        );
        assert_eq!(
            msa_pckev_b(a, b).0,
            [16, 18, 20, 22, 24, 26, 28, 30, 0, 2, 4, 6, 8, 10, 12, 14]
        );
        assert_eq!(
            msa_pckod_b(a, b).0,
            [17, 19, 21, 23, 25, 27, 29, 31, 1, 3, 5, 7, 9, 11, 13, 15]
        );
        let x = V8i16([0, 1, 2, 3, 4, 5, 6, 7]);
        let y = V8i16([10, 11, 12, 13, 14, 15, 16, 17]);
        assert_eq!(msa_ilvr_h(x, y).0, [10, 0, 11, 1, 12, 2, 13, 3]);
        assert_eq!(msa_ilvl_h(x, y).0, [14, 4, 15, 5, 16, 6, 17, 7]);
        assert_eq!(msa_pckev_h(x, y).0, [10, 12, 14, 16, 0, 2, 4, 6]);
        assert_eq!(msa_pckod_h(x, y).0, [11, 13, 15, 17, 1, 3, 5, 7]);
        let p = V4i32([0, 1, 2, 3]);
        let q = V4i32([10, 11, 12, 13]);
        assert_eq!(msa_ilvr_w(p, q).0, [10, 0, 11, 1]);
        assert_eq!(msa_ilvl_w(p, q).0, [12, 2, 13, 3]);
        assert_eq!(msa_ilvev_w(p, q).0, [10, 0, 12, 2]);
        assert_eq!(msa_ilvod_w(p, q).0, [11, 1, 13, 3]);
        assert_eq!(msa_pckev_w(p, q).0, [10, 12, 0, 2]);
        let m = V2i64([1, 2]);
        let n = V2i64([3, 4]);
        assert_eq!(msa_ilvr_d(m, n).0, [3, 1]);
        assert_eq!(msa_ilvl_d(m, n).0, [4, 2]);
        assert_eq!(msa_ilvev_d(m, n).0, [3, 1]);
    }

    #[test]
    fn shuffle_and_slide() {
        let ws = seq8(16);
        let wt = seq8(0);
        // control: lane c < 16 selects wt[c], 16.. selects ws[c-16], bit 6/7 gives 0
        let ctl = V16u8([0, 16, 1, 17, 15, 31, 32, 64, 128, 255, 33, 47, 5, 5, 5, 5]);
        let r = msa_vshf_b(ctl, ws, wt).0;
        assert_eq!(
            r,
            [0, 16, 1, 17, 15, 31, 0, 0, 0, 0, 1, 15, 5, 5, 5, 5].map(|v: u8| v as i8)
        );
        let c16 = V8i16([0, 8, 7, 15, 3, 3, 20, 1]);
        let w16 = V8i16([100, 101, 102, 103, 104, 105, 106, 107]);
        let s16 = V8i16([200, 201, 202, 203, 204, 205, 206, 207]);
        // lane 6: control 20 % 16 = 4 -> wt[4]; selection uses (c & 63) % 16 over wt ++ ws
        assert_eq!(
            msa_vshf_h(c16, s16, w16).0,
            [100, 200, 107, 207, 103, 103, 104, 101]
        );
        // sldi: result byte i = (ws ++ wd)[i + n]
        let wd = seq8(0);
        let ws = seq8(16);
        assert_eq!(
            msa_sldi_b(wd, ws, 3).0,
            [19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 0, 1, 2]
        );
        assert_eq!(msa_sldi_b(wd, ws, 0).0, ws.sb().0);
        assert_eq!(msa_splati_b(wd, 5).0, [5; 16]);
        assert_eq!(msa_splati_d(V2i64([7, 9]), 1).0, [9, 9]);
    }

    #[test]
    fn shifts_and_rounding() {
        // srari: (a >> m) + bit (m-1): 5 >> 1 = 2 + 0b1 = 3 ; -5 >> 1 = -3 + ((-5 >> 0) & 1 = 1) = -2
        assert_eq!(
            msa_srari_w(V4i32([5, -5, 4, i32::MIN]), 1).0,
            [3, -2, 2, i32::MIN / 2]
        );
        assert_eq!(msa_srari_w(V4i32([7, 7, 7, 7]), 0).0, [7; 4]);
        assert_eq!(msa_srari_b(V16i8::splat(-128), 3).0, [-16; 16]);
        assert_eq!(msa_srari_b(V16i8::splat(127), 3).0, [16; 16]);
        assert_eq!(msa_srari_d(V2i64([1 << 40 | 1 << 39, -3]), 40).0, [2, 0]);
        assert_eq!(msa_srar_d(V2i64([1000, 1001]), V2i64([2, 3])).0, [250, 125]);
        assert_eq!(msa_srli_w(V4i32::splat(-1), 28).0, [15; 4]);
        assert_eq!(msa_srli_b(V16i8::splat(-1), 1).0, [127; 16]);
        assert_eq!(msa_srai_b(V16i8::splat(-128), 7).0, [-1; 16]);
        assert_eq!(msa_srai_h(V8i16::splat(-1), 15).0, [-1; 8]);
        assert_eq!(msa_srai_w(V4i32::splat(i32::MIN), 31).0, [-1; 4]);
        assert_eq!(msa_slli_h(V8i16::splat(0x4001), 1).0, [-32766; 8]);
        assert_eq!(msa_slli_b(V16i8::splat(0x41), 1).0, [-126; 16]);
    }

    #[test]
    fn saturate_min_max_compare() {
        assert_eq!(
            msa_sat_s_h(V8i16([300, -300, 127, -128, 128, -129, 0, 5]), 7).0,
            [127, -128, 127, -128, 127, -128, 0, 5]
        );
        assert_eq!(
            msa_maxi_s_h(V8i16([-5, 3, 0, -32768, 7, 7, 7, 7]), 0).0,
            [0, 3, 0, 0, 7, 7, 7, 7]
        );
        assert_eq!(msa_maxi_s_w(V4i32([-5, 3, 0, -1]), 0).0, [0, 3, 0, 0]);
        assert_eq!(
            msa_maxi_u_h(V8u16([0, 3, 31, 40, 0, 0, 0, 0]), 5).0,
            [5, 5, 31, 40, 5, 5, 5, 5]
        );
        assert_eq!(
            msa_min_s_h(V8i16::splat(255), V8i16([-1, 300, 255, 0, 0, 0, 0, 0])).0,
            [-1, 255, 255, 0, 0, 0, 0, 0]
        );
        assert_eq!(
            msa_min_u_h(V8u16::splat(255), V8u16([65535, 300, 255, 0, 0, 0, 0, 0])).0,
            [255, 255, 255, 0, 0, 0, 0, 0]
        );
        assert_eq!(
            msa_clti_s_h(V8i16([-1, 0, 1, -32768, 0, 0, 0, 0]), 0).0,
            [-1, 0, 0, -1, 0, 0, 0, 0]
        );
        assert_eq!(msa_clti_s_b(V16i8::splat(-17), -16).0, [-1; 16]);
        assert_eq!(msa_ceqi_w(V4i32([0, 1, -1, 0]), 0).0, [-1, 0, 0, -1]);
        assert_eq!(msa_ldi_h(255).0, [255; 8]);
        assert_eq!(msa_ldi_h(-1).0, [-1; 8]);
        assert_eq!(msa_ldi_b(0xff).0, [-1; 16]);
        assert_eq!(msa_max_u_b(V16u8::splat(5), V16u8::splat(200)).0, [200; 16]);
    }

    #[test]
    fn bitwise_fill_copy_insert() {
        assert_eq!(msa_xori_b(V16u8::splat(0x0f), 0xff).0, [0xf0; 16]);
        assert_eq!(msa_andi_b(V16u8::splat(0xff), 0x3c).0, [0x3c; 16]);
        assert_eq!(msa_ori_b(V16u8::splat(0x01), 0x80).0, [0x81; 16]);
        assert_eq!(
            msa_nor_v(V16u8::splat(0xf0), V16u8::splat(0x0c)).0,
            [0x03; 16]
        );
        assert_eq!(
            msa_and_v(V16u8::splat(0xf0), V16u8::splat(0x3c)).0,
            [0x30; 16]
        );
        // bmnz(wd, ws, wt): ws where wt=1, wd where wt=0
        assert_eq!(
            msa_bmnz_v(V16u8::splat(0xaa), V16u8::splat(0x55), V16u8::splat(0x0f)).0,
            [0xa5; 16]
        );
        assert_eq!(msa_fill_h(0x12345).0, [0x2345; 8]);
        assert_eq!(msa_fill_b(-1).0, [-1; 16]);
        let v = V4i32([1, -2, 3, -4]);
        assert_eq!(msa_copy_s_w(v, 1), -2);
        assert_eq!(msa_copy_s_w(v, 5), -2); // index modulo lane count
        assert_eq!(msa_copy_s_h(V8i16([0, 0, -7, 0, 0, 0, 0, 0]), 2), -7);
        assert_eq!(msa_copy_u_h(V8i16([0, 0, -7, 0, 0, 0, 0, 0]), 2), 0xfff9);
        assert_eq!(msa_copy_s_d(V2i64([5, -6]), 1), -6);
        assert_eq!(msa_insert_w(v, 2, 99).0, [1, -2, 99, -4]);
        assert_eq!(msa_insert_d(V2i64([1, 2]), 0, -1).0, [-1, 2]);
        assert_eq!(msa_insert_b(V16u8::splat(0), 15, 0x1ff).0[15], -1);
        assert_eq!(msa_insert_h(V8i16::splat(0), 7, 0x1_8000).0[7], i16::MIN);
        assert_eq!(msa_addvi_h(V8i16::splat(i16::MAX), 3).0, [i16::MIN + 2; 8]);
        assert_eq!(msa_addvi_w(V4i32::splat(1), 31).0, [32; 4]);
        assert_eq!(
            msa_addv_h(V8i16::splat(i16::MAX), V8i16::splat(1)).0,
            [i16::MIN; 8]
        );
        assert_eq!(
            msa_subv_h(V8i16::splat(i16::MIN), V8i16::splat(1)).0,
            [i16::MAX; 8]
        );
    }

    #[test]
    fn memory_images_are_native_endian() {
        let mut buf = [0u16; 4];
        store_bytes(&mut buf, 1, &[0x11, 0x22, 0x33]);
        assert_eq!(buf[1].to_ne_bytes(), [0x11, 0x22]);
        assert_eq!(buf[2].to_ne_bytes()[0], 0x33);
        let r: [u8; 4] = load_bytes(&buf, 1);
        assert_eq!(r, [0x11, 0x22, 0x33, 0]);
    }
}
