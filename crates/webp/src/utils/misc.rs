//! Port of `src/utils/utils.c`, `src/utils/utils.h`, `src/utils/endian_inl_utils.h` and the
//! (macro-only, therefore not portable) `src/utils/bounds_safety.h`.
//!
//! STATUS: complete for the pure helpers (size checks, byte (de)serialisation, log2/ctz, stride check,
//! plane/pixel copies, endian helpers, palette forwarding). NOT ported: `WebPDataSet` (operates on the mux
//! `WebPData` pointer pair; Rust callers hold a `&[u8]`), `thread_utils` (see PORTING.md rule 5), and the
//! `PRINT_MEM_INFO` debugging allocator. `WebPMalloc/WebPFree/WebPSafeMalloc/WebPSafeCalloc/WebPSafeFree`
//! become ordinary `Vec` allocation that fails (returns `None`) under exactly the C size rules.

// ---------------------------------------------------------------------------------------------------------
// Memory allocation (utils.h / utils.c)

/// C: src/utils/utils.h `WEBP_MAX_ALLOCABLE_MEMORY` (64-bit branch: `1 << 34`).
pub const WEBP_MAX_ALLOCABLE_MEMORY: u64 = 1u64 << 34;

/// C: src/utils/utils.h `CheckSizeOverflow`: true when `size` survives the cast to `size_t`.
pub fn check_size_overflow(size: u64) -> bool {
    size == (size as usize) as u64
}

/// C: src/utils/utils.c `CheckSizeArgumentsOverflow`. Returns false on overflow of `nmemb * size`, when
/// either factor is zero, or when the product exceeds [`WEBP_MAX_ALLOCABLE_MEMORY`].
pub fn check_size_arguments_overflow(nmemb: u64, size: usize) -> bool {
    let total_size = nmemb.wrapping_mul(size as u64);
    if nmemb == 0 || size == 0 {
        return false;
    }
    if (size as u64) > WEBP_MAX_ALLOCABLE_MEMORY / nmemb {
        return false;
    }
    check_size_overflow(total_size)
}

/// C: src/utils/utils.c `WebPSafeCalloc` (and `WebPSafeMalloc`, whose contents C leaves uninitialised; here they
/// are zero-initialised): a vector of `nmemb` default elements, or `None` when the C size rules reject the
/// request (`nmemb == 0` included) or the allocator refuses.
// DEVIATION: the element type fixes `size`; C passes it separately. A real allocator failure is reported as
// `None` instead of a NULL pointer.
pub fn safe_calloc<T: Copy + Default>(nmemb: u64) -> Option<Vec<T>> {
    if !check_size_arguments_overflow(nmemb, std::mem::size_of::<T>()) {
        return None;
    }
    let n = nmemb as usize;
    let mut v: Vec<T> = Vec::new();
    v.try_reserve_exact(n).ok()?;
    v.resize(n, T::default());
    Some(v)
}

/// C: src/utils/utils.c `WebPSafeMalloc`. See [`safe_calloc`] (contents are zeroed rather than undefined).
pub fn safe_malloc<T: Copy + Default>(nmemb: u64) -> Option<Vec<T>> {
    safe_calloc::<T>(nmemb)
}

/// C: src/utils/utils.c `WebPMalloc`: `WebPSafeMalloc(1, size)`.
pub fn webp_malloc(size: usize) -> Option<Vec<u8>> {
    safe_malloc::<u8>(size as u64)
}

// ---------------------------------------------------------------------------------------------------------
// Alignment (utils.h)

/// C: src/utils/utils.h `WEBP_ALIGN_CST`.
pub const WEBP_ALIGN_CST: usize = 31;

/// C: src/utils/utils.h `WEBP_ALIGN(PTR)` applied to an address.
pub fn webp_align(ptr: usize) -> usize {
    ptr.wrapping_add(WEBP_ALIGN_CST) & !WEBP_ALIGN_CST
}

/// C: src/utils/utils.h `WEBP_IS_ALIGNED(PTR, TYPE)` applied to an address and `size_of::<T>()`.
pub fn webp_is_aligned<T>(ptr: usize) -> bool {
    let s = std::mem::size_of::<T>();
    (s & s.wrapping_sub(1)) == 0 && (ptr & s.wrapping_sub(1)) == 0
}

// ---------------------------------------------------------------------------------------------------------
// Unaligned memory access (utils.h). `memcpy` semantics = native byte order.

/// C: src/utils/utils.h `WebPMemToUint32`. `ptr` must hold at least 4 bytes.
pub fn webp_mem_to_uint32(ptr: &[u8]) -> u32 {
    u32::from_ne_bytes([ptr[0], ptr[1], ptr[2], ptr[3]])
}

/// C: src/utils/utils.h `WebPMemToInt32`.
pub fn webp_mem_to_int32(ptr: &[u8]) -> i32 {
    webp_mem_to_uint32(ptr) as i32
}

/// C: src/utils/utils.h `WebPUint32ToMem`. `ptr` must hold at least 4 bytes.
pub fn webp_uint32_to_mem(ptr: &mut [u8], val: u32) {
    ptr[..4].copy_from_slice(&val.to_ne_bytes());
}

/// C: src/utils/utils.h `WebPInt32ToMem`.
pub fn webp_int32_to_mem(ptr: &mut [u8], val: i32) {
    webp_uint32_to_mem(ptr, val as u32);
}

// ---------------------------------------------------------------------------------------------------------
// Little-endian helpers (utils.h)

/// C: src/utils/utils.h `GetLE16`.
pub fn get_le16(data: &[u8]) -> i32 {
    (data[0] as i32) | ((data[1] as i32) << 8)
}

/// C: src/utils/utils.h `GetLE24`.
pub fn get_le24(data: &[u8]) -> i32 {
    get_le16(data) | ((data[2] as i32) << 16)
}

/// C: src/utils/utils.h `GetLE32`.
pub fn get_le32(data: &[u8]) -> u32 {
    (get_le16(data) as u32) | ((get_le16(&data[2..]) as u32) << 16)
}

/// C: src/utils/utils.h `PutLE16`.
pub fn put_le16(data: &mut [u8], val: i32) {
    debug_assert!((0..(1 << 16)).contains(&val));
    data[0] = (val & 0xff) as u8;
    data[1] = ((val >> 8) & 0xff) as u8;
}

/// C: src/utils/utils.h `PutLE24`.
pub fn put_le24(data: &mut [u8], val: i32) {
    debug_assert!((0..(1 << 24)).contains(&val));
    put_le16(data, val & 0xffff);
    data[2] = ((val >> 16) & 0xff) as u8;
}

/// C: src/utils/utils.h `PutLE32`.
pub fn put_le32(data: &mut [u8], val: u32) {
    put_le16(data, (val & 0xffff) as i32);
    put_le16(&mut data[2..], (val >> 16) as i32);
}

// ---------------------------------------------------------------------------------------------------------
// Bit tricks (utils.h)

/// C: src/utils/utils.h `BitsLog2Floor` (GCC branch: `31 ^ __builtin_clz(n)`); `n` must be non-zero.
/// For `n == 0` the C builtin is undefined; this returns the value `31 ^ 32 = 63`.
pub fn bits_log2_floor(n: u32) -> i32 {
    debug_assert!(n != 0);
    (31 ^ n.leading_zeros()) as i32
}

/// C: src/utils/utils.h `BitsCtz` (GCC branch `__builtin_ctz`); `n` must be non-zero. Returns 32 for 0.
pub fn bits_ctz(n: u32) -> i32 {
    debug_assert!(n != 0);
    n.trailing_zeros() as i32
}

/// C: src/utils/utils.c `WebPLogTable8bit` (only compiled in C when the GCC builtins are unavailable).
pub const WEBP_LOG_TABLE_8BIT: [u8; 256] = {
    let mut t = [0u8; 256];
    let mut i = 2usize;
    while i < 256 {
        let mut l = 0u8;
        let mut v = i;
        while v > 1 {
            v >>= 1;
            l += 1;
        }
        t[i] = l;
        i += 1;
    }
    t
};

/// C: src/utils/utils.h `WebPLog2FloorC` (portable fallback of `BitsLog2Floor`); `n` must be non-zero.
pub fn webp_log2_floor_c(mut n: u32) -> i32 {
    let mut log_value = 0i32;
    debug_assert!(n != 0);
    while n >= 256 {
        log_value += 8;
        n >>= 8;
    }
    log_value + WEBP_LOG_TABLE_8BIT[n as usize] as i32
}

// ---------------------------------------------------------------------------------------------------------
// Pixel copying (utils.h / utils.c)

/// C: src/utils/utils.h `CheckStride`: `|stride| >= step * width`, rejecting `INT_MIN` and non-positive
/// `width`/`step`.
pub fn check_stride(stride: i32, step: i32, width: i32) -> bool {
    if width <= 0 || step <= 0 || stride == i32::MIN {
        return false;
    }
    let min_stride = (step as u64) * (width as u64);
    let abs_stride = stride.unsigned_abs() as u64;
    abs_stride >= min_stride
}

/// C: src/utils/utils.c `WebPCopyPlane`. Row `k` of the source starts at index
/// `src_off + k * src_stride` of `src` (strides may be negative, as `WebPFlipBuffer` produces), likewise for
/// the destination. Returns `false` and copies nothing when a row would fall outside a slice (C: out-of-bounds
/// access); `width`/`height` <= 0 copy nothing and return `true` (C `memcpy` of 0 bytes / no rows).
// DEVIATION: explicit `*_off` base offsets replace the C pointers so negative strides stay expressible; the
// two `CheckStride` asserts are `debug_assert!`s.
#[allow(clippy::too_many_arguments)]
pub fn webp_copy_plane(
    src: &[u8],
    src_off: usize,
    src_stride: i32,
    dst: &mut [u8],
    dst_off: usize,
    dst_stride: i32,
    width: i32,
    height: i32,
) -> bool {
    if height <= 0 || width <= 0 {
        return true;
    }
    debug_assert!(check_stride(src_stride, 1, width) && check_stride(dst_stride, 1, width));
    let w = width as usize;
    let row_start = |off: usize, stride: i32, k: i64| -> Option<usize> {
        let s = off as i64 + k * stride as i64;
        if s < 0 {
            None
        } else {
            Some(s as usize)
        }
    };
    // Validate every row first so a failure leaves the destination untouched.
    for k in 0..height as i64 {
        let (Some(s), Some(d)) = (
            row_start(src_off, src_stride, k),
            row_start(dst_off, dst_stride, k),
        ) else {
            return false;
        };
        if s.checked_add(w).is_none_or(|e| e > src.len())
            || d.checked_add(w).is_none_or(|e| e > dst.len())
        {
            return false;
        }
    }
    for k in 0..height as i64 {
        let s = row_start(src_off, src_stride, k).unwrap();
        let d = row_start(dst_off, dst_stride, k).unwrap();
        dst[d..d + w].copy_from_slice(&src[s..s + w]);
    }
    true
}

/// C: src/utils/utils.c `WebPCopyPixels`: copies `width` x `height` ARGB pixels; strides are in pixels
/// (`argb_stride`; C passes `4 * argb_stride` bytes to `WebPCopyPlane`). Returns `false` (nothing copied) when
/// a row falls outside a slice.
// DEVIATION: takes the argb planes and geometry instead of two `WebPPicture`s.
pub fn webp_copy_pixels(
    src: &[u32],
    src_stride: i32,
    dst: &mut [u32],
    dst_stride: i32,
    width: i32,
    height: i32,
) -> bool {
    if height <= 0 || width <= 0 {
        return true;
    }
    debug_assert!(check_stride(src_stride, 1, width) && check_stride(dst_stride, 1, width));
    let w = width as usize;
    for k in 0..height as i64 {
        let s = k * src_stride as i64;
        let d = k * dst_stride as i64;
        if s < 0 || d < 0 || (s as usize) + w > src.len() || (d as usize) + w > dst.len() {
            return false;
        }
    }
    for k in 0..height as i64 {
        let s = (k * src_stride as i64) as usize;
        let d = (k * dst_stride as i64) as usize;
        dst[d..d + w].copy_from_slice(&src[s..s + w]);
    }
    true
}

/// C: src/utils/utils.c `WebPGetColorPalette` (forwards to `GetColorPalette`).
pub fn webp_get_color_palette(
    pic: &crate::utils::palette::PaletteImage,
    palette: Option<&mut [u32]>,
) -> i32 {
    crate::utils::palette::get_color_palette(pic, palette)
}

// ---------------------------------------------------------------------------------------------------------
// Endianness (endian_inl_utils.h)

/// C: src/utils/endian_inl_utils.h `BSwap16`.
pub fn bswap16(x: u16) -> u16 {
    x.swap_bytes()
}

/// C: src/utils/endian_inl_utils.h `BSwap32`.
pub fn bswap32(x: u32) -> u32 {
    x.swap_bytes()
}

/// C: src/utils/endian_inl_utils.h `BSwap64`.
pub fn bswap64(x: u64) -> u64 {
    x.swap_bytes()
}

/// C: src/utils/endian_inl_utils.h `HToLE32` (identity on little-endian hosts, byte swap on big-endian).
pub fn h_to_le32(x: u32) -> u32 {
    x.to_le()
}

/// C: src/utils/endian_inl_utils.h `HToLE16`.
pub fn h_to_le16(x: u16) -> u16 {
    x.to_le()
}
