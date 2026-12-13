//! Port of `src/dsp/dec_clip_tables.c`: clipping tables used by the VP8 loop filter and predictors.
//!
//! DEVIATION: the C file ships either static literal tables (`USE_STATIC_TABLES == 1`, the default) or fills them
//! at run time in `VP8InitClipTables()` (`USE_STATIC_TABLES == 0`). Here the run-time generator formulas are
//! evaluated at compile time (`const fn`), so the tables need no initialisation. The differential tests compare
//! every entry against the tables exported by the C library.

/// C: `abs0[255 + 255 + 1]`, index `255 + i` holds `abs(i)` for `i` in `[-255, 255]`.
const fn gen_abs0() -> [u8; 255 + 255 + 1] {
    let mut t = [0u8; 255 + 255 + 1];
    let mut i: i32 = -255;
    while i <= 255 {
        t[(255 + i) as usize] = if i < 0 { -i } else { i } as u8;
        i += 1;
    }
    t
}

/// C: `sclip1[893 + 892 + 1]`, index `893 + i` holds `i` clipped to `[-128, 127]`.
const fn gen_sclip1() -> [i8; 893 + 892 + 1] {
    let mut t = [0i8; 893 + 892 + 1];
    let mut i: i32 = -893;
    while i <= 892 {
        t[(893 + i) as usize] = if i < -128 {
            -128
        } else if i > 127 {
            127
        } else {
            i
        } as i8;
        i += 1;
    }
    t
}

/// C: `sclip2[112 + 112 + 1]`, index `112 + i` holds `i` clipped to `[-16, 15]`.
const fn gen_sclip2() -> [i8; 112 + 112 + 1] {
    let mut t = [0i8; 112 + 112 + 1];
    let mut i: i32 = -112;
    while i <= 112 {
        t[(112 + i) as usize] = if i < -16 {
            -16
        } else if i > 15 {
            15
        } else {
            i
        } as i8;
        i += 1;
    }
    t
}

/// C: `clip1[255 + 511 + 1]`, index `255 + i` holds `i` clipped to `[0, 255]`.
const fn gen_clip1() -> [u8; 255 + 511 + 1] {
    let mut t = [0u8; 255 + 511 + 1];
    let mut i: i32 = -255;
    while i <= 511 {
        t[(255 + i) as usize] = if i < 0 {
            0
        } else if i > 255 {
            255
        } else {
            i
        } as u8;
        i += 1;
    }
    t
}

pub static ABS0: [u8; 255 + 255 + 1] = gen_abs0();
pub static SCLIP1: [i8; 893 + 892 + 1] = gen_sclip1();
pub static SCLIP2: [i8; 112 + 112 + 1] = gen_sclip2();
pub static CLIP1: [u8; 255 + 511 + 1] = gen_clip1();

/// C: `VP8kabs0[i]`, `abs(i)` for `i` in `[-255, 255]`.
#[inline(always)]
pub fn vp8k_abs0(i: i32) -> i32 {
    ABS0[(255 + i) as usize] as i32
}

/// C: `VP8ksclip1[i]`, clips `[-1020, 1020]` (table covers `[-893, 892]`) to `[-128, 127]`.
#[inline(always)]
pub fn vp8k_sclip1(i: i32) -> i32 {
    SCLIP1[(893 + i) as usize] as i32
}

/// C: `VP8ksclip2[i]`, clips `[-112, 112]` to `[-16, 15]`.
#[inline(always)]
pub fn vp8k_sclip2(i: i32) -> i32 {
    SCLIP2[(112 + i) as usize] as i32
}

/// C: `VP8kclip1[i]`, clips `[-255, 511]` to `[0, 255]`.
#[inline(always)]
pub fn vp8k_clip1(i: i32) -> i32 {
    CLIP1[(255 + i) as usize] as i32
}

/// C: `VP8InitClipTables()`. A no-op: the tables are compile-time constants (see module docs).
pub fn vp8_init_clip_tables() {}
