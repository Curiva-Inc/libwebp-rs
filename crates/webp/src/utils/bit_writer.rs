//! Port of `src/utils/bit_writer_utils.c` and `bit_writer_utils.h` (the VP8 boolean encoder and the VP8L
//! LSB-first bit writer).
//!
//! STATUS: complete. The 64-bit branch of `bit_writer_utils.h` is ported (`vp8l_atype_t` = u64, 32-bit
//! writes); the 16-bit `VP8LPutBitsInternal` variant is not compiled in the oracle on x86_64/aarch64 and is
//! not ported. Buffers are `Vec<u8>` whose length is the C `max_pos` / `end - buf`; allocation failure follows
//! the C `WebPSafeMalloc` size rules and sets `error` exactly where C does.

use crate::utils::misc::{check_size_arguments_overflow, check_size_overflow};

/// C: bit_writer_utils.c `kNorm`: `renorm_sizes[i] = 8 - log2(i)`.
const NORM: [u8; 128] = [
    7, 6, 6, 5, 5, 5, 5, 4, 4, 4, 4, 4, 4, 4, 4, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 2,
    2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 1,
    1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
    1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0,
];

/// C: bit_writer_utils.c `kNewRange`.
const NEW_RANGE: [u8; 128] = [
    127, 127, 191, 127, 159, 191, 223, 127, 143, 159, 175, 191, 207, 223, 239, 127, 135, 143, 151,
    159, 167, 175, 183, 191, 199, 207, 215, 223, 231, 239, 247, 127, 131, 135, 139, 143, 147, 151,
    155, 159, 163, 167, 171, 175, 179, 183, 187, 191, 195, 199, 203, 207, 211, 215, 219, 223, 227,
    231, 235, 239, 243, 247, 251, 127, 129, 131, 133, 135, 137, 139, 141, 143, 145, 147, 149, 151,
    153, 155, 157, 159, 161, 163, 165, 167, 169, 171, 173, 175, 177, 179, 181, 183, 185, 187, 189,
    191, 193, 195, 197, 199, 201, 203, 205, 207, 209, 211, 213, 215, 217, 219, 221, 223, 225, 227,
    229, 231, 233, 235, 237, 239, 241, 243, 245, 247, 249, 251, 253, 127,
];

/// Allocate `n` zeroed bytes under the `WebPSafeMalloc(1, n)` rules; `None` on refusal.
fn alloc_bytes(buf: &mut Vec<u8>, new_size: usize) -> bool {
    if !check_size_arguments_overflow(1, new_size) {
        return false;
    }
    if buf
        .try_reserve_exact(new_size.saturating_sub(buf.len()))
        .is_err()
    {
        return false;
    }
    buf.resize(new_size, 0);
    true
}

// ---------------------------------------------------------------------------------------------------------
// VP8BitWriter

/// C: `VP8BitWriter`. `buf.len()` is the C `max_pos`; `buf[..pos]` holds the output.
#[derive(Clone, Debug, Default)]
pub struct VP8BitWriter {
    /// range-1
    pub range: i32,
    pub value: i32,
    /// number of outstanding bits
    pub run: i32,
    /// number of pending bits
    pub nb_bits: i32,
    /// internal buffer; `buf.len() == max_pos`
    pub buf: Vec<u8>,
    pub pos: usize,
    /// true in case of error
    pub error: bool,
}

impl VP8BitWriter {
    /// C: `max_pos`.
    pub fn max_pos(&self) -> usize {
        self.buf.len()
    }

    /// C: bit_writer_utils.c `BitWriterResize`.
    fn resize(&mut self, extra_size: usize) -> bool {
        let needed_size_64b = self.pos as u64 + extra_size as u64;
        if !check_size_overflow(needed_size_64b) {
            self.error = true;
            return false;
        }
        let needed_size = needed_size_64b as usize;
        let max_pos = self.buf.len();
        if needed_size <= max_pos {
            return true;
        }
        // If the following line wraps over 32bit, the test just after will catch it.
        let mut new_size = max_pos.wrapping_mul(2);
        if new_size < needed_size {
            new_size = needed_size;
        }
        if new_size < 1024 {
            new_size = 1024;
        }
        if !alloc_bytes(&mut self.buf, new_size) {
            self.error = true;
            return false;
        }
        true
    }

    /// C: bit_writer_utils.c `Flush`.
    fn flush(&mut self) {
        let s = 8 + self.nb_bits;
        let bits = self.value >> s;
        debug_assert!(self.nb_bits >= 0);
        self.value = self.value.wrapping_sub(bits << s);
        self.nb_bits -= 8;
        if (bits & 0xff) != 0xff {
            let mut pos = self.pos;
            if !self.resize((self.run + 1) as usize) {
                return;
            }
            if bits & 0x100 != 0 {
                // overflow -> propagate carry over pending 0xff's
                if pos > 0 {
                    self.buf[pos - 1] = self.buf[pos - 1].wrapping_add(1);
                }
            }
            if self.run > 0 {
                let value = if bits & 0x100 != 0 { 0x00 } else { 0xff };
                while self.run > 0 {
                    self.buf[pos] = value;
                    pos += 1;
                    self.run -= 1;
                }
            }
            self.buf[pos] = (bits & 0xff) as u8;
            pos += 1;
            self.pos = pos;
        } else {
            self.run += 1; // delay writing of bytes 0xff, pending eventual carry.
        }
    }

    /// C: bit_writer_utils.c `VP8BitWriterInit`. Returns the writer and the C return value (false on
    /// allocation failure; the writer then has `error` set and no buffer).
    pub fn init(expected_size: usize) -> (Self, bool) {
        let mut bw = VP8BitWriter {
            range: 255 - 1,
            value: 0,
            run: 0,
            nb_bits: -8,
            buf: Vec::new(),
            pos: 0,
            error: false,
        };
        let ok = if expected_size > 0 {
            bw.resize(expected_size)
        } else {
            true
        };
        (bw, ok)
    }

    /// C: bit_writer_utils.c `VP8PutBit`.
    pub fn put_bit(&mut self, bit: i32, prob: i32) -> i32 {
        let split = self.range.wrapping_mul(prob) >> 8;
        if bit != 0 {
            self.value = self.value.wrapping_add(split + 1);
            self.range -= split + 1;
        } else {
            self.range = split;
        }
        if self.range < 127 {
            // emit 'shift' bits out and renormalize
            let shift = NORM[self.range as usize] as i32;
            self.range = NEW_RANGE[self.range as usize] as i32;
            self.value = self.value.wrapping_shl(shift as u32);
            self.nb_bits += shift;
            if self.nb_bits > 0 {
                self.flush();
            }
        }
        bit
    }

    /// C: bit_writer_utils.c `VP8PutBitUniform`.
    pub fn put_bit_uniform(&mut self, bit: i32) -> i32 {
        let split = self.range >> 1;
        if bit != 0 {
            self.value = self.value.wrapping_add(split + 1);
            self.range -= split + 1;
        } else {
            self.range = split;
        }
        if self.range < 127 {
            self.range = NEW_RANGE[self.range as usize] as i32;
            self.value = self.value.wrapping_shl(1);
            self.nb_bits += 1;
            if self.nb_bits > 0 {
                self.flush();
            }
        }
        bit
    }

    /// C: bit_writer_utils.c `VP8PutBits`: `nb_bits` in 1..32, MSB first.
    pub fn put_bits(&mut self, value: u32, nb_bits: i32) {
        debug_assert!(nb_bits > 0 && nb_bits < 32);
        let mut mask = 1u32 << (nb_bits - 1);
        while mask != 0 {
            self.put_bit_uniform((value & mask) as i32);
            mask >>= 1;
        }
    }

    /// C: bit_writer_utils.c `VP8PutSignedBits`.
    pub fn put_signed_bits(&mut self, value: i32, nb_bits: i32) {
        if self.put_bit_uniform((value != 0) as i32) == 0 {
            return;
        }
        if value < 0 {
            self.put_bits(
                (value.wrapping_neg().wrapping_shl(1) | 1) as u32,
                nb_bits + 1,
            );
        } else {
            self.put_bits(value.wrapping_shl(1) as u32, nb_bits + 1);
        }
    }

    /// C: bit_writer_utils.c `VP8BitWriterFinish`. Returns the output (`buf[..pos]`; C returns the buffer
    /// pointer and the caller reads `VP8BitWriterSize`).
    pub fn finish(&mut self) -> &[u8] {
        self.put_bits(0, 9 - self.nb_bits);
        self.nb_bits = 0; // pad with zeroes
        self.flush();
        &self.buf[..self.pos]
    }

    /// C: bit_writer_utils.c `VP8BitWriterAppend`: copies `data` to the output. Returns false when bits are
    /// still pending (`Flush()` must have been called) or on allocation failure.
    pub fn append(&mut self, data: &[u8]) -> bool {
        if self.nb_bits != -8 {
            return false;
        }
        if !self.resize(data.len()) {
            return false;
        }
        self.buf[self.pos..self.pos + data.len()].copy_from_slice(data);
        self.pos += data.len();
        true
    }

    /// C: bit_writer_utils.c `VP8BitWriterWipeOut`: release the buffer and zero the object.
    pub fn wipe_out(&mut self) {
        *self = VP8BitWriter {
            range: 0,
            value: 0,
            run: 0,
            nb_bits: 0,
            buf: Vec::new(),
            pos: 0,
            error: false,
        };
    }

    /// C: bit_writer_utils.h `VP8BitWriterPos`: approximate write position, in bits.
    pub fn bit_pos(&self) -> u64 {
        let nb_bits = (8 + self.nb_bits) as i64 as u64; // nb_bits is <= 0, note
        (self.pos as u64)
            .wrapping_add(self.run as i64 as u64)
            .wrapping_mul(8)
            .wrapping_add(nb_bits)
    }

    /// C: bit_writer_utils.h `VP8BitWriterBuf`.
    pub fn buf(&self) -> &[u8] {
        &self.buf
    }

    /// C: bit_writer_utils.h `VP8BitWriterSize`.
    pub fn size(&self) -> usize {
        self.pos
    }
}

// ---------------------------------------------------------------------------------------------------------
// VP8LBitWriter

/// C: bit_writer_utils.h `VP8L_WRITER_BYTES` (64-bit branch).
pub const VP8L_WRITER_BYTES: usize = 4;
/// C: bit_writer_utils.h `VP8L_WRITER_BITS`.
pub const VP8L_WRITER_BITS: i32 = 32;
/// C: bit_writer_utils.h `VP8L_WRITER_MAX_BITS`.
pub const VP8L_WRITER_MAX_BITS: i32 = 64;

/// C: bit_writer_utils.c `MIN_EXTRA_SIZE`: minimum growth when extra space is needed.
const MIN_EXTRA_SIZE: u64 = 32768;

/// C: `VP8LBitWriter`. `buf.len()` is `end - buf`; `cur` is the write offset.
#[derive(Clone, Debug, Default)]
pub struct VP8LBitWriter {
    /// bit accumulator (`vp8l_atype_t`)
    pub bits: u64,
    /// number of bits used in accumulator
    pub used: i32,
    /// start of buffer; `buf.len()` is its capacity
    pub buf: Vec<u8>,
    /// current write position
    pub cur: usize,
    /// 1 indicates that a memory allocation failure has happened during bit writing
    pub error: bool,
}

impl VP8LBitWriter {
    /// C: bit_writer_utils.h `VP8LBitWriterNumBytes`.
    pub fn num_bytes(&self) -> usize {
        self.cur + ((self.used + 7) >> 3) as usize
    }

    /// C: bit_writer_utils.c `VP8LBitWriterResize`. Returns true on success.
    fn resize(&mut self, extra_size: usize) -> bool {
        let max_bytes = self.buf.len();
        let current_size = self.cur;
        let size_required_64b = current_size as u64 + extra_size as u64;
        if !check_size_overflow(size_required_64b) {
            self.error = true;
            return false;
        }
        let size_required = size_required_64b as usize;
        if max_bytes > 0 && size_required <= max_bytes {
            return true;
        }
        let mut allocated_size = max_bytes.wrapping_mul(3) >> 1;
        if allocated_size < size_required {
            allocated_size = size_required;
        }
        // make allocated size multiple of 1k
        allocated_size = ((allocated_size >> 10) + 1) << 10;
        if !alloc_bytes(&mut self.buf, allocated_size) {
            self.error = true;
            return false;
        }
        true
    }

    /// C: bit_writer_utils.c `VP8LBitWriterInit`. Returns the writer and false on allocation failure.
    pub fn init(expected_size: usize) -> (Self, bool) {
        let mut bw = VP8LBitWriter::default();
        let ok = bw.resize(expected_size);
        (bw, ok)
    }

    /// C: bit_writer_utils.c `VP8LBitWriterClone`: copy `self` into `dst`. Returns false on allocation failure.
    pub fn clone_into_writer(&self, dst: &mut VP8LBitWriter) -> bool {
        let current_size = self.cur;
        debug_assert!(self.cur <= self.buf.len());
        dst.cur = 0;
        if !dst.resize(current_size) {
            return false;
        }
        dst.buf[..current_size].copy_from_slice(&self.buf[..current_size]);
        dst.bits = self.bits;
        dst.used = self.used;
        dst.error = self.error;
        dst.cur = current_size;
        true
    }

    /// C: bit_writer_utils.c `VP8LBitWriterWipeOut`: release the buffer and zero the object.
    pub fn wipe_out(&mut self) {
        *self = VP8LBitWriter::default();
    }

    /// C: bit_writer_utils.c `VP8LBitWriterReset`: reset the cursor of `self` to where `bw_init` was.
    pub fn reset(&mut self, bw_init: &VP8LBitWriter) {
        self.bits = bw_init.bits;
        self.used = bw_init.used;
        self.cur = bw_init.cur;
        debug_assert!(self.cur <= self.buf.len());
        self.error = bw_init.error;
    }

    /// C: bit_writer_utils.c `VP8LBitWriterSwap`.
    pub fn swap(src: &mut VP8LBitWriter, dst: &mut VP8LBitWriter) {
        std::mem::swap(src, dst);
    }

    /// C: bit_writer_utils.c `VP8LPutBitsFlushBits`: flush `VP8L_WRITER_BITS` bits of the accumulator.
    pub fn put_bits_flush_bits(&mut self) {
        // If needed, make some room by flushing some bits out.
        if self.buf.len().saturating_sub(self.cur) < VP8L_WRITER_BYTES {
            let extra_size = self.buf.len() as u64 + MIN_EXTRA_SIZE;
            if !check_size_overflow(extra_size) || !self.resize(extra_size as usize) {
                self.cur = 0;
                self.error = true;
                return;
            }
        }
        let w = (self.bits as u32).to_le_bytes();
        self.buf[self.cur..self.cur + VP8L_WRITER_BYTES].copy_from_slice(&w);
        self.cur += VP8L_WRITER_BYTES;
        self.bits >>= VP8L_WRITER_BITS as u32;
        self.used -= VP8L_WRITER_BITS;
    }

    /// C: bit_writer_utils.h `VP8LPutBits`: writes bits LSB first into increasing byte addresses.
    #[inline]
    pub fn put_bits(&mut self, bits: u32, n_bits: i32) {
        if n_bits == 0 {
            return;
        }
        if self.used >= VP8L_WRITER_BITS {
            self.put_bits_flush_bits();
        }
        self.bits |= (bits as u64).wrapping_shl(self.used as u32);
        self.used += n_bits;
    }

    /// C: bit_writer_utils.c `VP8LBitWriterFinish`. Returns the output bytes (`buf[..cur]`; C returns the
    /// buffer pointer and the caller reads `VP8LBitWriterNumBytes`).
    pub fn finish(&mut self) -> &[u8] {
        // flush leftover bits
        if self.resize(((self.used + 7) >> 3) as usize) {
            while self.used > 0 {
                self.buf[self.cur] = self.bits as u8;
                self.cur += 1;
                self.bits >>= 8;
                self.used -= 8;
            }
            self.used = 0;
        }
        &self.buf[..self.cur]
    }
}
