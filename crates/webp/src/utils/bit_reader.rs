//! Port of `src/utils/bit_reader_utils.c`, `bit_reader_utils.h` and `bit_reader_inl_utils.h`
//! (the VP8 boolean decoder and the VP8L LSB-first bit reader).
//!
//! STATUS: complete. `BITS` is 56 (the 64-bit branch of `bit_reader_utils.h`, which is what the oracle
//! compiles on x86_64/aarch64); decoded values and `eof`/`eos` flags do not depend on that choice. Not ported:
//! the `BITTRACE` debugging aid. `VP8RemapBitReader` becomes [`VP8BitReader::remap`] (rebase onto a new slice
//! holding the same bytes).

use crate::utils::misc::bits_log2_floor;

/// C: bit_reader_utils.h `BITS` (x86_64 / aarch64 / wasm branch).
pub const BITS: i32 = 56;

/// C: src/utils/bit_reader_utils.c `kVP8Log2Range`.
pub const VP8_LOG2_RANGE: [u8; 128] = [
    7, 6, 6, 5, 5, 5, 5, 4, 4, 4, 4, 4, 4, 4, 4, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 2,
    2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 1,
    1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
    1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0,
];

/// C: src/utils/bit_reader_utils.c `kVP8NewRange`: `range = ((range + 1) << kVP8Log2Range[range]) - 1`.
pub const VP8_NEW_RANGE: [u8; 128] = [
    127, 127, 191, 127, 159, 191, 223, 127, 143, 159, 175, 191, 207, 223, 239, 127, 135, 143, 151,
    159, 167, 175, 183, 191, 199, 207, 215, 223, 231, 239, 247, 127, 131, 135, 139, 143, 147, 151,
    155, 159, 163, 167, 171, 175, 179, 183, 187, 191, 195, 199, 203, 207, 211, 215, 219, 223, 227,
    231, 235, 239, 243, 247, 251, 127, 129, 131, 133, 135, 137, 139, 141, 143, 145, 147, 149, 151,
    153, 155, 157, 159, 161, 163, 165, 167, 169, 171, 173, 175, 177, 179, 181, 183, 185, 187, 189,
    191, 193, 195, 197, 199, 201, 203, 205, 207, 209, 211, 213, 215, 217, 219, 221, 223, 225, 227,
    229, 231, 233, 235, 237, 239, 241, 243, 245, 247, 249, 251, 253, 127,
];

// ---------------------------------------------------------------------------------------------------------
// VP8BitReader

/// C: `VP8BitReader`. `buf` is the whole read buffer and `pos` the offset of the C `br->buf` pointer into
/// it; `buf_end` is `buf.len()`; `buf_max` is stored as an offset.
#[derive(Clone, Debug)]
pub struct VP8BitReader<'a> {
    /// current value (`bit_t`, 64-bit because `BITS == 56`)
    pub value: u64,
    /// current range minus 1. In [127, 254] interval.
    pub range: u32,
    /// number of valid bits left
    pub bits: i32,
    /// read buffer
    pub buf: &'a [u8],
    /// offset of the next byte to be read (C `br->buf`)
    pub pos: usize,
    /// max packed-read position on buffer (C `br->buf_max`, as an offset)
    pub buf_max: usize,
    /// true if input is exhausted (C `eof`)
    pub eof: bool,
}

impl<'a> VP8BitReader<'a> {
    /// C: bit_reader_utils.c `VP8BitReaderSetBuffer`.
    pub fn set_buffer(&mut self, start: &'a [u8]) {
        let size = start.len();
        self.buf = start;
        self.pos = 0;
        self.buf_max = if size >= 8 { size - 8 + 1 } else { 0 };
    }

    /// C: bit_reader_utils.c `VP8InitBitReader`. Returns the reader and the C return value (false when the
    /// first byte makes `value > range`).
    pub fn init(start: &'a [u8]) -> (Self, bool) {
        debug_assert!(start.len() < (1usize << 31));
        let mut br = VP8BitReader {
            value: 0,
            range: 255 - 1,
            bits: -8,
            buf: &[],
            pos: 0,
            buf_max: 0,
            eof: false,
        };
        br.set_buffer(start);
        br.load_new_bytes();
        let ok = (br.value >> br.bits as u32) <= br.range as u64;
        (br, ok)
    }

    /// C: bit_reader_utils.c `VP8RemapBitReader`: keep the read position but continue on `new_buf` (which
    /// must hold the same bytes; C displaces the three pointers by a constant offset).
    pub fn remap(&mut self, new_buf: &'a [u8]) {
        debug_assert!(new_buf.len() == self.buf.len());
        self.buf = new_buf;
    }

    /// C: bit_reader_utils.c `VP8LoadFinalBytes`.
    pub fn load_final_bytes(&mut self) {
        if self.pos < self.buf.len() {
            self.bits += 8;
            self.value = (self.buf[self.pos] as u64) | (self.value << 8);
            self.pos += 1;
        } else if !self.eof {
            self.value <<= 8;
            self.bits += 8;
            self.eof = true;
        } else {
            self.bits = 0; // This is to avoid undefined behaviour with shifts.
        }
    }

    /// C: bit_reader_inl_utils.h `VP8LoadNewBytes`.
    #[inline]
    pub fn load_new_bytes(&mut self) {
        if self.pos < self.buf_max {
            // `lbit_t` = u64: read 8 bytes, keep the top BITS bits after the big-endian swap.
            let mut b = [0u8; 8];
            b.copy_from_slice(&self.buf[self.pos..self.pos + 8]);
            self.pos += (BITS >> 3) as usize;
            let bits = u64::from_be_bytes(b) >> (64 - BITS);
            self.value = bits | (self.value << BITS);
            self.bits += BITS;
        } else {
            self.load_final_bytes();
        }
    }

    /// C: bit_reader_inl_utils.h `VP8GetBit`.
    #[inline]
    pub fn get_bit(&mut self, prob: i32) -> i32 {
        let mut range = self.range;
        if self.bits < 0 {
            self.load_new_bytes();
        }
        let pos = self.bits as u32;
        let split = range.wrapping_mul(prob as u32) >> 8;
        let value = (self.value >> pos) as u32;
        let bit = (value > split) as i32;
        if bit != 0 {
            range = range.wrapping_sub(split);
            self.value = self.value.wrapping_sub(((split + 1) as u64) << pos);
        } else {
            range = split + 1;
        }
        let shift = 7 ^ bits_log2_floor(range);
        range <<= shift;
        self.bits -= shift;
        self.range = range - 1;
        bit
    }

    /// C: bit_reader_inl_utils.h `VP8GetSigned`: simplified `VP8GetBit` for prob=0x80, returning `v` or `-v`.
    #[inline]
    pub fn get_signed(&mut self, v: i32) -> i32 {
        if self.bits < 0 {
            self.load_new_bytes();
        }
        let pos = self.bits as u32;
        let split = self.range >> 1;
        let value = (self.value >> pos) as u32;
        let mask = (split.wrapping_sub(value) as i32) >> 31; // -1 or 0
        self.bits -= 1;
        self.range = self.range.wrapping_add(mask as u32);
        self.range |= 1;
        self.value = self
            .value
            .wrapping_sub((((split + 1) & (mask as u32)) as u64) << pos);
        (v ^ mask).wrapping_sub(mask)
    }

    /// C: bit_reader_inl_utils.h `VP8GetBitAlt`.
    #[inline]
    pub fn get_bit_alt(&mut self, prob: i32) -> i32 {
        let mut range = self.range;
        if self.bits < 0 {
            self.load_new_bytes();
        }
        let pos = self.bits as u32;
        let split = range.wrapping_mul(prob as u32) >> 8;
        let value = (self.value >> pos) as u32;
        let bit;
        if value > split {
            range = range.wrapping_sub(split + 1);
            self.value = self.value.wrapping_sub(((split + 1) as u64) << pos);
            bit = 1;
        } else {
            range = split;
            bit = 0;
        }
        if range <= 0x7e {
            let shift = VP8_LOG2_RANGE[range as usize] as i32;
            range = VP8_NEW_RANGE[range as usize] as u32;
            self.bits -= shift;
        }
        self.range = range;
        bit
    }

    /// C: bit_reader_utils.c `VP8GetValue`: next value made of `bits` bits (MSB first, prob 0x80).
    pub fn get_value(&mut self, mut bits: i32) -> u32 {
        let mut v = 0u32;
        while bits > 0 {
            bits -= 1;
            v |= (self.get_bit(0x80) as u32) << bits;
        }
        v
    }

    /// C: bit_reader_utils.c `VP8GetSignedValue`: `bits`-bit magnitude followed by a sign bit.
    pub fn get_signed_value(&mut self, bits: i32) -> i32 {
        let value = self.get_value(bits) as i32;
        if self.get_bit(0x80) != 0 {
            value.wrapping_neg()
        } else {
            value
        }
    }
}

// ---------------------------------------------------------------------------------------------------------
// VP8LBitReader

/// C: bit_reader_utils.h `VP8L_MAX_NUM_BIT_READ`.
pub const VP8L_MAX_NUM_BIT_READ: i32 = 24;
/// C: bit_reader_utils.h `VP8L_LBITS`: number of bits prefetched (= bit-size of `vp8l_val_t`).
pub const VP8L_LBITS: i32 = 64;
/// C: bit_reader_utils.h `VP8L_WBITS`: minimum number of bits ready after `VP8LFillBitWindow`.
pub const VP8L_WBITS: i32 = 32;
/// C: bit_reader_utils.h `VP8L_LOG8_WBITS`: number of bytes needed to store `VP8L_WBITS` bits.
pub const VP8L_LOG8_WBITS: usize = 4;

/// C: bit_reader_utils.c `kBitMask`.
const BIT_MASK: [u32; (VP8L_MAX_NUM_BIT_READ + 1) as usize] = [
    0, 0x000001, 0x000003, 0x000007, 0x00000f, 0x00001f, 0x00003f, 0x00007f, 0x0000ff, 0x0001ff,
    0x0003ff, 0x0007ff, 0x000fff, 0x001fff, 0x003fff, 0x007fff, 0x00ffff, 0x01ffff, 0x03ffff,
    0x07ffff, 0x0fffff, 0x1fffff, 0x3fffff, 0x7fffff, 0xffffff,
];

/// C: `VP8LBitReader`. `len` is `buf.len()`.
#[derive(Clone, Debug)]
pub struct VP8LBitReader<'a> {
    /// pre-fetched bits
    pub val: u64,
    /// input byte buffer
    pub buf: &'a [u8],
    /// byte position in buf
    pub pos: usize,
    /// current bit-reading position in val
    pub bit_pos: i32,
    /// true if a bit was read past the end of buffer (C `eos`, an `int` there)
    pub eos: bool,
}

/// C: bit_reader_utils.h `VP8LPrefetchBitsFast`.
#[inline]
pub fn vp8l_prefetch_bits_fast(val: u64, bit_pos: i32) -> u32 {
    (val >> ((bit_pos & (VP8L_LBITS - 1)) as u32)) as u32
}

impl<'a> VP8LBitReader<'a> {
    /// C: bit_reader_utils.c `VP8LInitBitReader`.
    pub fn init(start: &'a [u8]) -> Self {
        debug_assert!((start.len() as u64) < 0xffff_fff8);
        let mut length = start.len();
        let mut value = 0u64;
        if length > 8 {
            length = 8;
        }
        for (i, &b) in start.iter().take(length).enumerate() {
            value |= (b as u64) << (8 * i);
        }
        VP8LBitReader {
            val: value,
            buf: start,
            pos: length,
            bit_pos: 0,
            eos: false,
        }
    }

    /// C: bit_reader_utils.c `VP8LBitReaderSetBuffer`: install a (typically longer) buffer, keeping `pos`.
    pub fn set_buffer(&mut self, buf: &'a [u8]) {
        debug_assert!((buf.len() as u64) < 0xffff_fff8);
        self.buf = buf;
        // 'pos' > 'len' should be considered a param error.
        self.eos = self.pos > self.buf.len() || self.is_end_of_stream();
    }

    /// C: bit_reader_utils.h `VP8LPrefetchBits`.
    #[inline]
    pub fn prefetch_bits(&self) -> u32 {
        vp8l_prefetch_bits_fast(self.val, self.bit_pos)
    }

    /// C: bit_reader_utils.h `VP8LIsEndOfStreamFast`.
    #[inline]
    pub fn is_end_of_stream_fast(&self, bit_pos: i32) -> bool {
        debug_assert!(self.pos <= self.buf.len());
        self.eos || (bit_pos > VP8L_LBITS && self.pos == self.buf.len())
    }

    /// C: bit_reader_utils.h `VP8LIsEndOfStream`.
    #[inline]
    pub fn is_end_of_stream(&self) -> bool {
        self.is_end_of_stream_fast(self.bit_pos)
    }

    /// C: bit_reader_utils.h `VP8LSetBitPos`. Does *not* set `eos`.
    #[inline]
    pub fn set_bit_pos(&mut self, val: i32) {
        self.bit_pos = val;
    }

    /// C: bit_reader_utils.c `VP8LSetEndOfStream`.
    fn set_end_of_stream(&mut self) {
        self.eos = true;
        self.bit_pos = 0; // To avoid undefined behaviour with shifts.
    }

    /// C: bit_reader_utils.c `ShiftBytes`: if not at EOS, reload up to `VP8L_LBITS` byte-by-byte.
    fn shift_bytes(&mut self) {
        while self.bit_pos >= 8 && self.pos < self.buf.len() {
            self.val >>= 8;
            self.val |= (self.buf[self.pos] as u64) << (VP8L_LBITS - 8);
            self.pos += 1;
            self.bit_pos -= 8;
        }
        if self.is_end_of_stream() {
            self.set_end_of_stream();
        }
    }

    /// C: bit_reader_utils.c `VP8LDoFillBitWindow` (`VP8L_USE_FAST_LOAD` branch, as on x86/ARM/wasm).
    pub fn do_fill_bit_window(&mut self) {
        debug_assert!(self.bit_pos >= VP8L_WBITS);
        if self.pos + 8 < self.buf.len() {
            self.val >>= VP8L_WBITS as u32;
            self.bit_pos -= VP8L_WBITS;
            let w = u32::from_le_bytes([
                self.buf[self.pos],
                self.buf[self.pos + 1],
                self.buf[self.pos + 2],
                self.buf[self.pos + 3],
            ]);
            self.val |= (w as u64) << (VP8L_LBITS - VP8L_WBITS);
            self.pos += VP8L_LOG8_WBITS;
            return;
        }
        self.shift_bytes(); // Slow path.
    }

    /// C: bit_reader_utils.h `VP8LFillBitWindowFast`, with the working copies `val`/`bit_pos` held by the
    /// caller (the decoder's hot loops keep them in locals).
    #[inline]
    pub fn fill_bit_window_fast(&mut self, val: &mut u64, bit_pos: &mut i32) {
        if *bit_pos >= VP8L_WBITS {
            if self.pos + 8 < self.buf.len() {
                let p = self.pos;
                let w = u32::from_le_bytes([
                    self.buf[p],
                    self.buf[p + 1],
                    self.buf[p + 2],
                    self.buf[p + 3],
                ]);
                *val = (*val >> VP8L_WBITS as u32) | ((w as u64) << (VP8L_LBITS - VP8L_WBITS));
                *bit_pos -= VP8L_WBITS;
                self.pos = p + VP8L_LOG8_WBITS;
                return;
            }
            self.val = *val;
            self.bit_pos = *bit_pos;
            self.do_fill_bit_window();
            *val = self.val;
            *bit_pos = self.bit_pos;
        }
    }

    /// C: bit_reader_utils.h `VP8LFillBitWindow`.
    #[inline]
    pub fn fill_bit_window(&mut self) {
        if self.bit_pos >= VP8L_WBITS {
            self.do_fill_bit_window();
        }
    }

    /// C: bit_reader_utils.c `VP8LReadBits`: reads `n_bits` (<= 24); flags `eos` when the read crosses the end
    /// of the buffer or `n_bits` is out of range, returning 0 then.
    pub fn read_bits(&mut self, n_bits: i32) -> u32 {
        debug_assert!(n_bits >= 0);
        if !self.eos && (0..=VP8L_MAX_NUM_BIT_READ).contains(&n_bits) {
            let val = self.prefetch_bits() & BIT_MASK[n_bits as usize];
            self.bit_pos += n_bits;
            self.shift_bytes();
            val
        } else {
            self.set_end_of_stream();
            0
        }
    }
}
