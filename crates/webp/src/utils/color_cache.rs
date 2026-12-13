//! Port of `src/utils/color_cache_utils.c` and `color_cache_utils.h` (the VP8L color cache).
//!
//! STATUS: complete.

use crate::utils::misc::safe_calloc;

/// C: color_cache_utils.h `kHashMul`.
pub const HASH_MUL: u32 = 0x1e35_a7bd;

/// C: color_cache_utils.h `VP8LHashPix`. `shift` must be in 0..32 (C: undefined otherwise; the shift is
/// masked here instead of panicking).
#[inline]
pub fn vp8l_hash_pix(argb: u32, shift: i32) -> i32 {
    (argb.wrapping_mul(HASH_MUL).wrapping_shr(shift as u32)) as i32
}

/// C: `VP8LColorCache`. `colors.len() == 1 << hash_bits`.
#[derive(Clone, Debug, Default)]
pub struct VP8LColorCache {
    /// color entries
    pub colors: Vec<u32>,
    /// Hash shift: 32 - `hash_bits`.
    pub hash_shift: i32,
    pub hash_bits: i32,
}

impl VP8LColorCache {
    /// C: color_cache_utils.c `VP8LColorCacheInit`. `None` in case of memory error (C returns 0 and leaves
    /// `colors == NULL`).
    pub fn init(hash_bits: i32) -> Option<Self> {
        debug_assert!(hash_bits > 0);
        let hash_size = 1i32.wrapping_shl(hash_bits as u32);
        let colors = safe_calloc::<u32>(hash_size as i64 as u64)?;
        Some(VP8LColorCache {
            colors,
            hash_shift: 32 - hash_bits,
            hash_bits,
        })
    }

    /// C: color_cache_utils.h `VP8LColorCacheLookup`.
    #[inline]
    pub fn lookup(&self, key: u32) -> u32 {
        debug_assert!((key >> self.hash_bits) == 0);
        self.colors[key as usize]
    }

    /// C: color_cache_utils.h `VP8LColorCacheSet`.
    #[inline]
    pub fn set(&mut self, key: u32, argb: u32) {
        debug_assert!((key >> self.hash_bits) == 0);
        self.colors[key as usize] = argb;
    }

    /// C: color_cache_utils.h `VP8LColorCacheInsert` (the `[argb, end)` range is a slice here).
    #[inline]
    pub fn insert(&mut self, argb: &[u32]) {
        let hash_shift = self.hash_shift;
        for &a in argb {
            self.colors[vp8l_hash_pix(a, hash_shift) as usize] = a;
        }
    }

    /// C: color_cache_utils.h `VP8LColorCacheGetIndex`.
    #[inline]
    pub fn get_index(&self, argb: u32) -> i32 {
        vp8l_hash_pix(argb, self.hash_shift)
    }

    /// C: color_cache_utils.h `VP8LColorCacheContains`: the key if the cache contains `argb`, -1 otherwise.
    #[inline]
    pub fn contains(&self, argb: u32) -> i32 {
        let key = vp8l_hash_pix(argb, self.hash_shift);
        if self.colors[key as usize] == argb {
            key
        } else {
            -1
        }
    }

    /// C: color_cache_utils.c `VP8LColorCacheCopy` (`self` is `src`; both caches must use the same `hash_bits`).
    pub fn copy_into(&self, dst: &mut VP8LColorCache) {
        debug_assert!(self.hash_bits == dst.hash_bits);
        let n = 1usize << dst.hash_bits;
        dst.colors[..n].copy_from_slice(&self.colors[..n]);
    }

    /// C: color_cache_utils.c `VP8LColorCacheClear`: free the table.
    pub fn clear(&mut self) {
        self.colors = Vec::new();
    }
}
