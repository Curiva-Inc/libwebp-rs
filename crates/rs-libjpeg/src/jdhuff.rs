//! C: jdhuff.c + jdhuff.h (Huffman entropy decoding for sequential JPEG, plus the bit-reader helpers shared with
//! jdphuff.c / jdlhuff.c) and `std_huff_tables` of jstdhuff.c.
//!
//! DEVIATION (suspension): the data source never suspends, so every `return FALSE` that only stood for
//! "input suspended" is dropped. The one remaining `FALSE` of the C, `decode_mcu_fast` giving up when it ran into a
//! marker, is kept (`decode_mcu_fast` returns `Ok(false)` and the caller falls back to `decode_mcu_slow`).
//! DEVIATION (pointers): the C working state holds `next_input_byte`/`bytes_in_buffer` as pointers; here the working
//! copy is the index `pos` into `cinfo.src.data` (`bytes_in_buffer` = `data.len() - pos`). The permanent value is
//! only written back (`BITREAD_SAVE_STATE`) at the same points as in the C.
use crate::msg::*;
use crate::types::*;
use crate::util::*;
use crate::Result;

/// C: `HUFF_LOOKAHEAD`.
pub const HUFF_LOOKAHEAD: i32 = 8;

/// C: `BIT_BUF_SIZE` (`bit_buf_type` = `size_t`, LP64).
pub const BIT_BUF_SIZE: i32 = 64;
/// C: `MIN_GET_BITS`.
pub const MIN_GET_BITS: i32 = BIT_BUF_SIZE - 7;

/// C: `d_derived_tbl`. `pub_huffval` is a copy of the `huffval` of the public table `pub` (C keeps a pointer; the
/// table is only modified by DHT markers, never during a scan, and the derived table is rebuilt at each scan start).
#[derive(Clone)]
pub struct DDerivedTbl {
    pub maxcode: [i64; 18],
    pub valoffset: [i64; 18],
    pub pub_huffval: [u8; 256],
    pub lookup: [i32; 1 << HUFF_LOOKAHEAD],
}

/// C: `bitread_perm_state`.
#[derive(Clone, Copy, Debug, Default)]
pub struct BitreadPerm {
    pub get_buffer: u64,
    pub bits_left: i32,
}

/// C: `bitread_working_state` + the register variables `get_buffer` / `bits_left` of `BITREAD_STATE_VARS`
/// (the C keeps the register copies synchronised with the state struct around every out-of-line call, so one
/// struct is equivalent). `pos` = `next_input_byte` as an index into `cinfo.src.data`.
#[derive(Clone, Copy, Debug)]
pub struct Br {
    pub pos: usize,
    pub get_buffer: u64,
    pub bits_left: i32,
}

impl Br {
    /// C: `BITREAD_LOAD_STATE`.
    #[inline]
    pub fn load(cinfo: &Decompress, perm: &BitreadPerm) -> Br {
        Br {
            pos: cinfo.src.pos,
            get_buffer: perm.get_buffer,
            bits_left: perm.bits_left,
        }
    }

    /// C: `BITREAD_SAVE_STATE`.
    #[inline]
    pub fn save(&self, cinfo: &mut Decompress, perm: &mut BitreadPerm) {
        cinfo.src.pos = self.pos;
        perm.get_buffer = self.get_buffer;
        perm.bits_left = self.bits_left;
    }

    /// C: `CHECK_BIT_BUFFER(state, nbits, ...)`.
    #[inline]
    pub fn check_bit_buffer(&mut self, cinfo: &mut Decompress, nbits: i32) -> Result<()> {
        if self.bits_left < nbits {
            jpeg_fill_bit_buffer(cinfo, self, nbits)?;
        }
        Ok(())
    }

    /// C: `GET_BITS(nbits)`.
    #[inline]
    pub fn get_bits(&mut self, nbits: i32) -> i32 {
        self.bits_left = self.bits_left.wrapping_sub(nbits);
        ((self.get_buffer.wrapping_shr(self.bits_left as u32)) as i32)
            & ((1i32.wrapping_shl(nbits as u32)).wrapping_sub(1))
    }

    /// C: `PEEK_BITS(nbits)`.
    #[inline]
    pub fn peek_bits(&self, nbits: i32) -> i32 {
        ((self
            .get_buffer
            .wrapping_shr(self.bits_left.wrapping_sub(nbits) as u32)) as i32)
            & ((1i32.wrapping_shl(nbits as u32)).wrapping_sub(1))
    }

    /// C: `DROP_BITS(nbits)`.
    #[inline]
    pub fn drop_bits(&mut self, nbits: i32) {
        self.bits_left = self.bits_left.wrapping_sub(nbits);
    }

    /// C: `HUFF_DECODE(result, state, htbl, ...)` (without the suspension actions).
    #[inline]
    pub fn huff_decode(&mut self, cinfo: &mut Decompress, htbl: &DDerivedTbl) -> Result<i32> {
        let mut nb: i32;
        let mut slow = false;
        nb = 1;
        if self.bits_left < HUFF_LOOKAHEAD {
            jpeg_fill_bit_buffer(cinfo, self, 0)?;
            if self.bits_left < HUFF_LOOKAHEAD {
                nb = 1;
                slow = true;
            }
        }
        if !slow {
            let look = self.peek_bits(HUFF_LOOKAHEAD);
            let ent = htbl.lookup[look as usize];
            nb = ent >> HUFF_LOOKAHEAD;
            if nb <= HUFF_LOOKAHEAD {
                self.drop_bits(nb);
                return Ok(ent & ((1 << HUFF_LOOKAHEAD) - 1));
            }
        }
        jpeg_huff_decode(cinfo, self, htbl, nb)
    }
}

/// C: `jstdhuff.c:add_huff_table` (decompressor case: an existing table is left alone).
fn add_huff_table(
    cinfo: &mut Decompress,
    is_dc: bool,
    idx: usize,
    bits: &[u8; 17],
    val: &[u8],
) -> Result<()> {
    let exists = if is_dc {
        cinfo.dc_huff_tbl_ptrs[idx].is_some()
    } else {
        cinfo.ac_huff_tbl_ptrs[idx].is_some()
    };
    if exists {
        // `else if (cinfo->is_decompressor) return;`
        return Ok(());
    }
    // jpeg_alloc_huff_table: fresh table (contents uninitialised in C, fully written below).
    let mut tbl = JHuffTbl {
        bits: *bits,
        huffval: [0; 256],
        sent_table: false,
    };
    let mut nsymbols: i32 = 0;
    for len in 1..=16 {
        nsymbols += bits[len] as i32;
    }
    if !(1..=256).contains(&nsymbols) {
        return Err(cinfo.errexit(JERR_BAD_HUFF_TABLE, &[]));
    }
    tbl.huffval[..nsymbols as usize].copy_from_slice(&val[..nsymbols as usize]);
    if is_dc {
        cinfo.dc_huff_tbl_ptrs[idx] = Some(Box::new(tbl));
    } else {
        cinfo.ac_huff_tbl_ptrs[idx] = Some(Box::new(tbl));
    }
    Ok(())
}

/// C: `jstdhuff.c:std_huff_tables` (decompressor): install the K.3 standard tables where none is set.
pub fn std_huff_tables(cinfo: &mut Decompress) -> Result<()> {
    const BITS_DC_LUMINANCE: [u8; 17] = [0, 0, 1, 5, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0];
    const VAL_DC_LUMINANCE: [u8; 12] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];
    const BITS_DC_CHROMINANCE: [u8; 17] = [0, 0, 3, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0];
    const VAL_DC_CHROMINANCE: [u8; 12] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];
    const BITS_AC_LUMINANCE: [u8; 17] = [0, 0, 2, 1, 3, 3, 2, 4, 3, 5, 5, 4, 4, 0, 0, 1, 0x7d];
    const VAL_AC_LUMINANCE: [u8; 162] = [
        0x01, 0x02, 0x03, 0x00, 0x04, 0x11, 0x05, 0x12, 0x21, 0x31, 0x41, 0x06, 0x13, 0x51, 0x61,
        0x07, 0x22, 0x71, 0x14, 0x32, 0x81, 0x91, 0xa1, 0x08, 0x23, 0x42, 0xb1, 0xc1, 0x15, 0x52,
        0xd1, 0xf0, 0x24, 0x33, 0x62, 0x72, 0x82, 0x09, 0x0a, 0x16, 0x17, 0x18, 0x19, 0x1a, 0x25,
        0x26, 0x27, 0x28, 0x29, 0x2a, 0x34, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3a, 0x43, 0x44, 0x45,
        0x46, 0x47, 0x48, 0x49, 0x4a, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5a, 0x63, 0x64,
        0x65, 0x66, 0x67, 0x68, 0x69, 0x6a, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7a, 0x83,
        0x84, 0x85, 0x86, 0x87, 0x88, 0x89, 0x8a, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99,
        0x9a, 0xa2, 0xa3, 0xa4, 0xa5, 0xa6, 0xa7, 0xa8, 0xa9, 0xaa, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6,
        0xb7, 0xb8, 0xb9, 0xba, 0xc2, 0xc3, 0xc4, 0xc5, 0xc6, 0xc7, 0xc8, 0xc9, 0xca, 0xd2, 0xd3,
        0xd4, 0xd5, 0xd6, 0xd7, 0xd8, 0xd9, 0xda, 0xe1, 0xe2, 0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8,
        0xe9, 0xea, 0xf1, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8, 0xf9, 0xfa,
    ];
    const BITS_AC_CHROMINANCE: [u8; 17] = [0, 0, 2, 1, 2, 4, 4, 3, 4, 7, 5, 4, 4, 0, 1, 2, 0x77];
    const VAL_AC_CHROMINANCE: [u8; 162] = [
        0x00, 0x01, 0x02, 0x03, 0x11, 0x04, 0x05, 0x21, 0x31, 0x06, 0x12, 0x41, 0x51, 0x07, 0x61,
        0x71, 0x13, 0x22, 0x32, 0x81, 0x08, 0x14, 0x42, 0x91, 0xa1, 0xb1, 0xc1, 0x09, 0x23, 0x33,
        0x52, 0xf0, 0x15, 0x62, 0x72, 0xd1, 0x0a, 0x16, 0x24, 0x34, 0xe1, 0x25, 0xf1, 0x17, 0x18,
        0x19, 0x1a, 0x26, 0x27, 0x28, 0x29, 0x2a, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3a, 0x43, 0x44,
        0x45, 0x46, 0x47, 0x48, 0x49, 0x4a, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5a, 0x63,
        0x64, 0x65, 0x66, 0x67, 0x68, 0x69, 0x6a, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7a,
        0x82, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89, 0x8a, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97,
        0x98, 0x99, 0x9a, 0xa2, 0xa3, 0xa4, 0xa5, 0xa6, 0xa7, 0xa8, 0xa9, 0xaa, 0xb2, 0xb3, 0xb4,
        0xb5, 0xb6, 0xb7, 0xb8, 0xb9, 0xba, 0xc2, 0xc3, 0xc4, 0xc5, 0xc6, 0xc7, 0xc8, 0xc9, 0xca,
        0xd2, 0xd3, 0xd4, 0xd5, 0xd6, 0xd7, 0xd8, 0xd9, 0xda, 0xe2, 0xe3, 0xe4, 0xe5, 0xe6, 0xe7,
        0xe8, 0xe9, 0xea, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8, 0xf9, 0xfa,
    ];

    add_huff_table(cinfo, true, 0, &BITS_DC_LUMINANCE, &VAL_DC_LUMINANCE)?;
    add_huff_table(cinfo, false, 0, &BITS_AC_LUMINANCE, &VAL_AC_LUMINANCE)?;
    add_huff_table(cinfo, true, 1, &BITS_DC_CHROMINANCE, &VAL_DC_CHROMINANCE)?;
    add_huff_table(cinfo, false, 1, &BITS_AC_CHROMINANCE, &VAL_AC_CHROMINANCE)?;
    Ok(())
}

/// C: `savable_state`.
#[derive(Clone, Copy, Debug, Default)]
struct SavableState {
    last_dc_val: [i32; MAX_COMPS_IN_SCAN],
}

/// C: `huff_entropy_decoder`.
pub struct HuffDecoder {
    bitstate: BitreadPerm,
    saved: SavableState,
    restarts_to_go: u32,
    dc_derived_tbls: [Option<Box<DDerivedTbl>>; NUM_HUFF_TBLS],
    ac_derived_tbls: [Option<Box<DDerivedTbl>>; NUM_HUFF_TBLS],
    /// Table numbers (indices into `*_derived_tbls`) for each block of an MCU (C: `dc_cur_tbls`/`ac_cur_tbls`).
    dc_cur_tbls: [usize; D_MAX_BLOCKS_IN_MCU],
    ac_cur_tbls: [usize; D_MAX_BLOCKS_IN_MCU],
    dc_needed: [bool; D_MAX_BLOCKS_IN_MCU],
    ac_needed: [bool; D_MAX_BLOCKS_IN_MCU],
}

/// C: `jpeg_make_d_derived_tbl` (also used by jdphuff.c and jdlhuff.c). `slots` is the C array of derived-table
/// pointers (`dc_derived_tbls`/`ac_derived_tbls`/`derived_tbls`) and `tblno` the index into it (and into the
/// public table array).
pub fn jpeg_make_d_derived_tbl(
    cinfo: &mut Decompress,
    is_dc: bool,
    tblno: i32,
    slots: &mut [Option<Box<DDerivedTbl>>; NUM_HUFF_TBLS],
) -> Result<()> {
    // Find the input Huffman table.
    if tblno < 0 || tblno >= NUM_HUFF_TBLS as i32 {
        return Err(cinfo.errexit(JERR_NO_HUFF_TABLE, &[tblno]));
    }
    let htbl: JHuffTbl = match if is_dc {
        cinfo.dc_huff_tbl_ptrs[tblno as usize].as_deref()
    } else {
        cinfo.ac_huff_tbl_ptrs[tblno as usize].as_deref()
    } {
        Some(t) => *t,
        None => return Err(cinfo.errexit(JERR_NO_HUFF_TABLE, &[tblno])),
    };

    // Allocate a workspace if we haven't already done so.
    if slots[tblno as usize].is_none() {
        slots[tblno as usize] = Some(Box::new(DDerivedTbl {
            maxcode: [0; 18],
            valoffset: [0; 18],
            pub_huffval: [0; 256],
            lookup: [0; 1 << HUFF_LOOKAHEAD],
        }));
    }
    let dtbl: &mut DDerivedTbl = match slots[tblno as usize].as_mut() {
        Some(d) => d,
        None => return Err(cinfo.errexit(JERR_NO_HUFF_TABLE, &[tblno])), // unreachable
    };
    dtbl.pub_huffval = htbl.huffval; // fill in back link

    let mut huffsize = [0i8; 257];
    let mut huffcode = [0u32; 257];

    // Figure C.1: make table of Huffman code length for each symbol.
    let mut p: usize = 0;
    for l in 1..=16usize {
        let i = htbl.bits[l] as i32;
        if i < 0 || p as i32 + i > 256 {
            return Err(cinfo.errexit(JERR_BAD_HUFF_TABLE, &[]));
        }
        for _ in 0..i {
            huffsize[p] = l as i8;
            p += 1;
        }
    }
    huffsize[p] = 0;
    let numsymbols = p;

    // Figure C.2: generate the codes themselves, validating that they form a legal code tree.
    let mut code: u32 = 0;
    let mut si: i32 = huffsize[0] as i32;
    p = 0;
    while huffsize[p] != 0 {
        while huffsize[p] as i32 == si {
            huffcode[p] = code;
            p += 1;
            code = code.wrapping_add(1);
        }
        if (code as i64) >= (1i64 << si) {
            return Err(cinfo.errexit(JERR_BAD_HUFF_TABLE, &[]));
        }
        code <<= 1;
        si += 1;
    }

    // Figure F.15: generate decoding tables for bit-sequential decoding.
    p = 0;
    for l in 1..=16usize {
        if htbl.bits[l] != 0 {
            dtbl.valoffset[l] = p as i64 - huffcode[p] as i64;
            p += htbl.bits[l] as usize;
            dtbl.maxcode[l] = huffcode[p - 1] as i64;
        } else {
            dtbl.maxcode[l] = -1;
        }
    }
    dtbl.valoffset[17] = 0;
    dtbl.maxcode[17] = 0xFFFFF; // ensures jpeg_huff_decode terminates

    // Compute lookahead tables to speed up decoding.
    for i in 0..(1usize << HUFF_LOOKAHEAD) {
        dtbl.lookup[i] = (HUFF_LOOKAHEAD + 1) << HUFF_LOOKAHEAD;
    }
    p = 0;
    for l in 1..=HUFF_LOOKAHEAD as usize {
        for _ in 1..=htbl.bits[l] as i32 {
            // l = current code's length, p = its index in huffcode[] & huffval[].
            let mut lookbits = (huffcode[p] << (HUFF_LOOKAHEAD as usize - l)) as i32;
            let mut ctr = 1i32 << (HUFF_LOOKAHEAD as usize - l);
            while ctr > 0 {
                dtbl.lookup[lookbits as usize] =
                    ((l as i32) << HUFF_LOOKAHEAD) | htbl.huffval[p] as i32;
                lookbits += 1;
                ctr -= 1;
            }
            p += 1;
        }
    }

    // Validate symbols as being reasonable (DC tables only).
    if is_dc {
        let maxsym = if cinfo.master.lossless { 16 } else { 15 };
        for i in 0..numsymbols {
            let sym = htbl.huffval[i] as i32;
            if sym < 0 || sym > maxsym {
                return Err(cinfo.errexit(JERR_BAD_HUFF_TABLE, &[]));
            }
        }
    }
    Ok(())
}

/// C: `jpeg_fill_bit_buffer`: load up the bit buffer to a depth of at least `nbits` (state in `br`, which plays
/// the role of both the `state` struct and the `get_buffer`/`bits_left` parameters).
pub fn jpeg_fill_bit_buffer(cinfo: &mut Decompress, br: &mut Br, nbits: i32) -> Result<()> {
    let mut pos = br.pos;
    let mut get_buffer = br.get_buffer;
    let mut bits_left = br.bits_left;
    let mut no_more_bytes = cinfo.unread_marker != 0;

    if !no_more_bytes {
        while bits_left < MIN_GET_BITS {
            // Attempt to read a byte.
            if pos >= cinfo.src.data.len() {
                cinfo.fill_input_buffer()?;
            }
            let mut c = cinfo.src.data[pos] as i32;
            pos += 1;

            // If it's 0xFF, check and discard stuffed zero byte.
            if c == 0xFF {
                // Loop here to discard any padding FF's on terminating marker.
                loop {
                    if pos >= cinfo.src.data.len() {
                        cinfo.fill_input_buffer()?;
                    }
                    c = cinfo.src.data[pos] as i32;
                    pos += 1;
                    if c != 0xFF {
                        break;
                    }
                }
                if c == 0 {
                    // Found FF/00, which represents an FF data byte.
                    c = 0xFF;
                } else {
                    // It's actually a marker indicating end of compressed data.
                    cinfo.unread_marker = c;
                    no_more_bytes = true;
                    break;
                }
            }

            // OK, load c into get_buffer.
            get_buffer = (get_buffer << 8) | c as u64;
            bits_left += 8;
        }
    }
    if no_more_bytes {
        // We get here if we've read the marker that terminates the compressed data segment.
        if nbits > bits_left {
            // Report corrupted data once per segment and stuff zeroes into the data stream.
            if !cinfo.entropy_insufficient_data {
                cinfo.warn(JWRN_HIT_MARKER, &[]);
                cinfo.entropy_insufficient_data = true;
            }
            get_buffer = get_buffer.wrapping_shl((MIN_GET_BITS - bits_left) as u32);
            bits_left = MIN_GET_BITS;
        }
    }

    br.pos = pos;
    br.get_buffer = get_buffer;
    br.bits_left = bits_left;
    Ok(())
}

/// C: `jpeg_huff_decode`: out-of-line Huffman code decoding. `min_bits` = the number of bits already known to be
/// part of the code.
pub fn jpeg_huff_decode(
    cinfo: &mut Decompress,
    br: &mut Br,
    htbl: &DDerivedTbl,
    min_bits: i32,
) -> Result<i32> {
    let mut l = min_bits;

    // HUFF_DECODE has determined that the code is at least min_bits bits long, so fetch that many in one swoop.
    br.check_bit_buffer(cinfo, l)?;
    let mut code: i64 = br.get_bits(l) as i64;

    // Collect the rest of the Huffman code one bit at a time (Figure F.16).
    while code > htbl.maxcode[l as usize] {
        code <<= 1;
        br.check_bit_buffer(cinfo, 1)?;
        code |= br.get_bits(1) as i64;
        l += 1;
    }

    // With garbage input we may reach the sentinel value l = 17.
    if l > 16 {
        cinfo.warn(JWRN_HUFF_BAD_CODE, &[]);
        return Ok(0); // fake a zero as the safest result
    }

    let idx = (code + htbl.valoffset[l as usize]) as i32;
    Ok(htbl.pub_huffval.get(idx as usize).copied().unwrap_or(0) as i32)
}

/// C: `HUFF_EXTEND` of jdhuff.c / jdlhuff.c (the AVOID_TABLES form, evaluated with C's unsigned wraparound).
#[inline]
pub fn huff_extend(x: i32, s: i32) -> i32 {
    let m = (x.wrapping_sub(1i32.wrapping_shl((s - 1) as u32))) >> 31;
    let off = (u32::MAX.wrapping_shl(s as u32)).wrapping_add(1);
    x.wrapping_add(((m as u32) & off) as i32)
}

#[inline]
fn byte_at(cinfo: &Decompress, i: usize) -> i32 {
    cinfo.src.data.get(i).copied().unwrap_or(0) as i32
}

/// Working state of the "fast" decoder: the C locals `buffer`, `get_buffer`, `bits_left`.
struct Fast {
    buffer: usize,
    get_buffer: u64,
    bits_left: i32,
}

impl Fast {
    /// C: `GET_BYTE`.
    #[inline]
    fn get_byte(&mut self, cinfo: &mut Decompress) {
        let c0 = byte_at(cinfo, self.buffer);
        self.buffer += 1;
        let c1 = byte_at(cinfo, self.buffer);
        // Pre-execute most common case.
        self.get_buffer = (self.get_buffer << 8) | c0 as u64;
        self.bits_left += 8;
        if c0 == 0xFF {
            // Pre-execute case of FF/00, which represents an FF data byte.
            self.buffer += 1;
            if c1 != 0 {
                // Oops, it's actually a marker indicating end of compressed data.
                cinfo.unread_marker = c1;
                // Back out pre-execution and fill the buffer with zero bits.
                self.buffer -= 2;
                self.get_buffer &= !0xFFu64;
            }
        }
    }

    /// C: `FILL_BIT_BUFFER_FAST` (64-bit register: 6 bytes).
    #[inline]
    fn fill(&mut self, cinfo: &mut Decompress) {
        if self.bits_left <= 16 {
            for _ in 0..6 {
                self.get_byte(cinfo);
            }
        }
    }

    #[inline]
    fn peek_bits(&self, nbits: i32) -> i32 {
        ((self
            .get_buffer
            .wrapping_shr(self.bits_left.wrapping_sub(nbits) as u32)) as i32)
            & ((1i32.wrapping_shl(nbits as u32)).wrapping_sub(1))
    }

    #[inline]
    fn get_bits(&mut self, nbits: i32) -> i32 {
        self.bits_left = self.bits_left.wrapping_sub(nbits);
        ((self.get_buffer.wrapping_shr(self.bits_left as u32)) as i32)
            & ((1i32.wrapping_shl(nbits as u32)).wrapping_sub(1))
    }

    /// C: `HUFF_DECODE_FAST(s, nb, htbl)`.
    #[inline]
    fn huff_decode_fast(&mut self, cinfo: &mut Decompress, htbl: &DDerivedTbl) -> i32 {
        self.fill(cinfo);
        let mut s = self.peek_bits(HUFF_LOOKAHEAD);
        s = htbl.lookup[s as usize];
        let mut nb = s >> HUFF_LOOKAHEAD;
        // Pre-execute the common case of nb <= HUFF_LOOKAHEAD.
        self.bits_left = self.bits_left.wrapping_sub(nb);
        s &= (1 << HUFF_LOOKAHEAD) - 1;
        if nb > HUFF_LOOKAHEAD {
            // Equivalent of jpeg_huff_decode().
            s = ((self.get_buffer.wrapping_shr(self.bits_left as u32)) & ((1u64 << nb) - 1)) as i32;
            while (s as i64) > htbl.maxcode[nb as usize] {
                s <<= 1;
                s |= self.get_bits(1);
                nb += 1;
            }
            if nb > 16 {
                s = 0;
            } else {
                s = htbl.pub_huffval
                    [((s as i64 + htbl.valoffset[nb as usize]) as i32 & 0xFF) as usize]
                    as i32;
            }
        }
        s
    }
}

impl HuffDecoder {
    fn new() -> HuffDecoder {
        HuffDecoder {
            bitstate: BitreadPerm::default(),
            saved: SavableState::default(),
            restarts_to_go: 0,
            dc_derived_tbls: [None, None, None, None],
            ac_derived_tbls: [None, None, None, None],
            dc_cur_tbls: [0; D_MAX_BLOCKS_IN_MCU],
            ac_cur_tbls: [0; D_MAX_BLOCKS_IN_MCU],
            dc_needed: [false; D_MAX_BLOCKS_IN_MCU],
            ac_needed: [false; D_MAX_BLOCKS_IN_MCU],
        }
    }

    /// C: `start_pass_huff_decoder`.
    pub fn start_pass(&mut self, cinfo: &mut Decompress) -> Result<()> {
        // Check that the scan parameters Ss, Se, Ah/Al are OK for sequential JPEG (a warning, not an error).
        if cinfo.Ss != 0 || cinfo.Se != DCTSIZE2 as i32 - 1 || cinfo.Ah != 0 || cinfo.Al != 0 {
            cinfo.warn(JWRN_NOT_SEQUENTIAL, &[]);
        }

        for ci in 0..cinfo.comps_in_scan as usize {
            let (dctbl, actbl) = {
                let compptr = &cinfo.comp_info[cinfo.cur_comp_info[ci]];
                (compptr.dc_tbl_no, compptr.ac_tbl_no)
            };
            // Compute derived values for Huffman tables.
            jpeg_make_d_derived_tbl(cinfo, true, dctbl, &mut self.dc_derived_tbls)?;
            jpeg_make_d_derived_tbl(cinfo, false, actbl, &mut self.ac_derived_tbls)?;
            // Initialize DC predictions to 0.
            self.saved.last_dc_val[ci] = 0;
        }

        // Precalculate decoding info for each block in an MCU of this scan.
        for blkn in 0..cinfo.blocks_in_MCU as usize {
            let ci = cinfo.MCU_membership[blkn] as usize;
            let compptr = &cinfo.comp_info[cinfo.cur_comp_info[ci]];
            // Precalculate which table to use for each block.
            self.dc_cur_tbls[blkn] = compptr.dc_tbl_no as usize;
            self.ac_cur_tbls[blkn] = compptr.ac_tbl_no as usize;
            // Decide whether we really care about the coefficient values.
            if compptr.component_needed {
                self.dc_needed[blkn] = true;
                // We don't need the ACs if producing a 1/8th-size image.
                self.ac_needed[blkn] = compptr.DCT_scaled_size > 1;
            } else {
                self.dc_needed[blkn] = false;
                self.ac_needed[blkn] = false;
            }
        }

        // Initialize bitread state variables.
        self.bitstate.bits_left = 0;
        self.bitstate.get_buffer = 0;
        cinfo.entropy_insufficient_data = false;

        // Initialize restart counter.
        self.restarts_to_go = cinfo.restart_interval;
        Ok(())
    }

    /// C: jdhuff.c:process_restart.
    fn process_restart(&mut self, cinfo: &mut Decompress) -> Result<()> {
        // Throw away any unused bits remaining in bit buffer; include any full bytes in next_marker's count of
        // discarded bytes.
        cinfo.marker.discarded_bytes = cinfo
            .marker
            .discarded_bytes
            .wrapping_add((self.bitstate.bits_left / 8) as u32);
        self.bitstate.bits_left = 0;

        // Advance past the RSTn marker.
        crate::jdmarker::read_restart_marker(cinfo)?;

        // Re-initialize DC predictions to 0.
        for ci in 0..cinfo.comps_in_scan as usize {
            self.saved.last_dc_val[ci] = 0;
        }

        // Reset restart counter.
        self.restarts_to_go = cinfo.restart_interval;

        // Reset out-of-data flag, unless read_restart_marker left us smack up against a marker.
        if cinfo.unread_marker == 0 {
            cinfo.entropy_insufficient_data = false;
        }
        Ok(())
    }

    /// C: jdhuff.c:decode_mcu_slow. `mcu = None` is the C `MCU_data == NULL` (discard the coefficients).
    fn decode_mcu_slow(
        &mut self,
        cinfo: &mut Decompress,
        mut mcu: Option<&mut [Block]>,
    ) -> Result<()> {
        // Load up working state.
        let mut br = Br::load(cinfo, &self.bitstate);
        let mut state = self.saved;

        for blkn in 0..cinfo.blocks_in_MCU as usize {
            let mut block: Option<&mut Block> = mcu.as_mut().map(|m| &mut m[blkn]);
            let dctbl = match self.dc_derived_tbls[self.dc_cur_tbls[blkn]].as_deref() {
                Some(t) => t,
                None => {
                    return Err(cinfo.errexit(JERR_NO_HUFF_TABLE, &[self.dc_cur_tbls[blkn] as i32]))
                }
            };
            let actbl = match self.ac_derived_tbls[self.ac_cur_tbls[blkn]].as_deref() {
                Some(t) => t,
                None => {
                    return Err(cinfo.errexit(JERR_NO_HUFF_TABLE, &[self.ac_cur_tbls[blkn] as i32]))
                }
            };

            // Section F.2.2.1: decode the DC coefficient difference.
            let mut s = br.huff_decode(cinfo, dctbl)?;
            if s != 0 {
                br.check_bit_buffer(cinfo, s)?;
                let r = br.get_bits(s);
                s = huff_extend(r, s);
            }

            if self.dc_needed[blkn] {
                // Convert DC difference to actual value, update last_dc_val.
                let ci = cinfo.MCU_membership[blkn] as usize;
                s = s.wrapping_add(state.last_dc_val[ci]);
                state.last_dc_val[ci] = s;
                if let Some(b) = block.as_deref_mut() {
                    // Output the DC coefficient (assumes jpeg_natural_order[0] = 0).
                    b[0] = s as i16;
                }
            }

            if let (true, Some(b)) = (self.ac_needed[blkn], block) {
                // Section F.2.2.2: decode the AC coefficients.
                let mut k: i32 = 1;
                while k < DCTSIZE2 as i32 {
                    let mut s = br.huff_decode(cinfo, actbl)?;
                    let mut r = s >> 4;
                    s &= 15;
                    if s != 0 {
                        k += r;
                        br.check_bit_buffer(cinfo, s)?;
                        r = br.get_bits(s);
                        s = huff_extend(r, s);
                        // The extra entries in jpeg_natural_order[] save us if k >= DCTSIZE2.
                        b[JPEG_NATURAL_ORDER[k as usize] as usize] = s as i16;
                    } else {
                        if r != 15 {
                            break;
                        }
                        k += 15;
                    }
                    k += 1;
                }
            } else {
                // Section F.2.2.2: decode the AC coefficients, discarding the values.
                let mut k: i32 = 1;
                while k < DCTSIZE2 as i32 {
                    let mut s = br.huff_decode(cinfo, actbl)?;
                    let r = s >> 4;
                    s &= 15;
                    if s != 0 {
                        k += r;
                        br.check_bit_buffer(cinfo, s)?;
                        br.drop_bits(s);
                    } else {
                        if r != 15 {
                            break;
                        }
                        k += 15;
                    }
                    k += 1;
                }
            }
        }

        // Completed MCU, so update state.
        br.save(cinfo, &mut self.bitstate);
        self.saved = state;
        Ok(())
    }

    /// C: jdhuff.c:decode_mcu_fast. Returns `Ok(false)` when a marker was hit (C: `return FALSE`, state untouched,
    /// `unread_marker` cleared again).
    fn decode_mcu_fast(
        &mut self,
        cinfo: &mut Decompress,
        mut mcu: Option<&mut [Block]>,
    ) -> Result<bool> {
        // Load up working state.
        let br0 = Br::load(cinfo, &self.bitstate);
        let mut f = Fast {
            buffer: br0.pos,
            get_buffer: br0.get_buffer,
            bits_left: br0.bits_left,
        };
        let mut state = self.saved;

        for blkn in 0..cinfo.blocks_in_MCU as usize {
            let mut block: Option<&mut Block> = mcu.as_mut().map(|m| &mut m[blkn]);
            let dctbl = match self.dc_derived_tbls[self.dc_cur_tbls[blkn]].as_deref() {
                Some(t) => t,
                None => {
                    return Err(cinfo.errexit(JERR_NO_HUFF_TABLE, &[self.dc_cur_tbls[blkn] as i32]))
                }
            };
            let actbl = match self.ac_derived_tbls[self.ac_cur_tbls[blkn]].as_deref() {
                Some(t) => t,
                None => {
                    return Err(cinfo.errexit(JERR_NO_HUFF_TABLE, &[self.ac_cur_tbls[blkn] as i32]))
                }
            };

            let mut s = f.huff_decode_fast(cinfo, dctbl);
            if s != 0 {
                f.fill(cinfo);
                let r = f.get_bits(s);
                s = huff_extend(r, s);
            }

            if self.dc_needed[blkn] {
                let ci = cinfo.MCU_membership[blkn] as usize;
                s = s.wrapping_add(state.last_dc_val[ci]);
                state.last_dc_val[ci] = s;
                if let Some(b) = block.as_deref_mut() {
                    b[0] = s as i16;
                }
            }

            if let (true, Some(b)) = (self.ac_needed[blkn], block) {
                let mut k: i32 = 1;
                while k < DCTSIZE2 as i32 {
                    let mut s = f.huff_decode_fast(cinfo, actbl);
                    let mut r = s >> 4;
                    s &= 15;
                    if s != 0 {
                        k += r;
                        f.fill(cinfo);
                        r = f.get_bits(s);
                        s = huff_extend(r, s);
                        b[JPEG_NATURAL_ORDER[k as usize] as usize] = s as i16;
                    } else {
                        if r != 15 {
                            break;
                        }
                        k += 15;
                    }
                    k += 1;
                }
            } else {
                let mut k: i32 = 1;
                while k < DCTSIZE2 as i32 {
                    let mut s = f.huff_decode_fast(cinfo, actbl);
                    let r = s >> 4;
                    s &= 15;
                    if s != 0 {
                        k += r;
                        f.fill(cinfo);
                        f.bits_left = f.bits_left.wrapping_sub(s);
                    } else {
                        if r != 15 {
                            break;
                        }
                        k += 15;
                    }
                    k += 1;
                }
            }
        }

        if cinfo.unread_marker != 0 {
            cinfo.unread_marker = 0;
            return Ok(false);
        }

        let br = Br {
            pos: f.buffer,
            get_buffer: f.get_buffer,
            bits_left: f.bits_left,
        };
        br.save(cinfo, &mut self.bitstate);
        self.saved = state;
        Ok(true)
    }

    /// C: jdhuff.c:decode_mcu. Decode one MCU into `mcu[0..blocks_in_MCU]` (zeroed by the caller).
    pub fn decode_mcu(&mut self, cinfo: &mut Decompress, mcu: &mut [Block]) -> Result<()> {
        self.decode_mcu_opt(cinfo, Some(mcu))
    }

    /// `decode_mcu` with the C's `MCU_data == NULL` option (`None`: decode and discard the coefficients, as used
    /// by `jpeg_skip_scanlines`).
    pub fn decode_mcu_opt(
        &mut self,
        cinfo: &mut Decompress,
        mut mcu: Option<&mut [Block]>,
    ) -> Result<()> {
        let mut usefast = true;

        // Process restart marker if needed.
        if cinfo.restart_interval != 0 {
            if self.restarts_to_go == 0 {
                self.process_restart(cinfo)?;
            }
            usefast = false;
        }

        if cinfo.bytes_in_buffer() < BUFSIZE * cinfo.blocks_in_MCU as usize
            || cinfo.unread_marker != 0
        {
            usefast = false;
        }

        // If we've run out of data, just leave the MCU set to zeroes.
        if !cinfo.entropy_insufficient_data {
            if usefast {
                if !self.decode_mcu_fast(cinfo, mcu.as_deref_mut())? {
                    self.decode_mcu_slow(cinfo, mcu)?;
                }
            } else {
                self.decode_mcu_slow(cinfo, mcu)?;
            }
        }

        // Account for restart interval (no-op if not using restarts).
        if cinfo.restart_interval != 0 {
            self.restarts_to_go = self.restarts_to_go.wrapping_sub(1);
        }
        Ok(())
    }
}

/// C: jdhuff.c `BUFSIZE`.
const BUFSIZE: usize = DCTSIZE2 * 8;

/// C: `jinit_huff_decoder`.
pub fn jinit_huff_decoder(cinfo: &mut Decompress) -> Result<()> {
    // Set the standard Huffman tables if the application did not provide any (Motion JPEG).
    std_huff_tables(cinfo)?;
    cinfo.entropy = Some(crate::entropy::Entropy::Huff(HuffDecoder::new()));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn new_cinfo(data: &[u8]) -> Decompress {
        let mut c = Decompress::new(data, EofMode::FakeEoi);
        c.err.output = crate::error::OutputMode::Silent;
        c
    }

    /// Standard DC luminance table (T.81 K.3): codes 00 (sym 0), 010..110 (syms 1..5), 1110 (6), 11110 (7),
    /// 111110 (8), 1111110 (9), 11111110 (10), 111111110 (11); standard AC luminance: 00 -> 0x01, 01 -> 0x02,
    /// 100 -> 0x03, 1010 -> 0x00 (EOB), ...
    #[test]
    fn derived_standard_tables_lookup() {
        let mut c = new_cinfo(&[]);
        std_huff_tables(&mut c).unwrap();
        let mut dc: [Option<Box<DDerivedTbl>>; NUM_HUFF_TBLS] = [None, None, None, None];
        let mut ac: [Option<Box<DDerivedTbl>>; NUM_HUFF_TBLS] = [None, None, None, None];
        jpeg_make_d_derived_tbl(&mut c, true, 0, &mut dc).unwrap();
        jpeg_make_d_derived_tbl(&mut c, false, 0, &mut ac).unwrap();
        let d = dc[0].as_ref().unwrap();
        assert_eq!(d.lookup[0b0000_0000], 2 << 8);
        assert_eq!(d.lookup[0b0011_1111], 2 << 8);
        assert_eq!(d.lookup[0b0100_0000], (3 << 8) | 1);
        assert_eq!(d.lookup[0b1100_0000], (3 << 8) | 5);
        assert_eq!(d.lookup[0b1110_0000], (4 << 8) | 6);
        assert_eq!(d.lookup[0b1111_1110], (8 << 8) | 10);
        // 111111110 is 9 bits: longer than the lookahead
        assert_eq!(
            d.lookup[0b1111_1111],
            (HUFF_LOOKAHEAD + 1) << HUFF_LOOKAHEAD
        );
        assert_eq!(d.maxcode[2], 0);
        assert_eq!(d.maxcode[3], 6);
        assert_eq!(d.maxcode[9], 510);
        assert_eq!(d.maxcode[10], -1);
        assert_eq!(d.maxcode[17], 0xFFFFF);
        let a = ac[0].as_ref().unwrap();
        assert_eq!(a.lookup[0b0000_0000], (2 << 8) | 1);
        assert_eq!(a.lookup[0b0100_0000], (2 << 8) | 2);
        assert_eq!(a.lookup[0b1000_0000], (3 << 8) | 3);
        assert_eq!(a.lookup[0b1010_0000], 4 << 8);
    }

    #[test]
    fn derived_table_validation() {
        let mut c = new_cinfo(&[]);
        let mut slots: [Option<Box<DDerivedTbl>>; NUM_HUFF_TBLS] = [None, None, None, None];
        // missing table / bad index
        assert!(jpeg_make_d_derived_tbl(&mut c, true, 2, &mut slots).is_err());
        assert_eq!(c.err.msg_code, JERR_NO_HUFF_TABLE);
        assert!(jpeg_make_d_derived_tbl(&mut c, true, 4, &mut slots).is_err());
        // over-subscribed code: three 1-bit codes
        let mut t = JHuffTbl {
            bits: [0; 17],
            huffval: [0; 256],
            sent_table: false,
        };
        t.bits[1] = 3;
        c.dc_huff_tbl_ptrs[2] = Some(Box::new(t));
        assert!(jpeg_make_d_derived_tbl(&mut c, true, 2, &mut slots).is_err());
        assert_eq!(c.err.msg_code, JERR_BAD_HUFF_TABLE);
        // DC symbol 16 is only legal in lossless mode
        let mut t = JHuffTbl {
            bits: [0; 17],
            huffval: [0; 256],
            sent_table: false,
        };
        t.bits[2] = 1;
        t.huffval[0] = 16;
        c.dc_huff_tbl_ptrs[3] = Some(Box::new(t));
        assert!(jpeg_make_d_derived_tbl(&mut c, true, 3, &mut slots).is_err());
        c.master.lossless = true;
        assert!(jpeg_make_d_derived_tbl(&mut c, true, 3, &mut slots).is_ok());
    }

    /// Pack a bit string (MSB first) into bytes, padding with 1 bits and stuffing 0x00 after 0xFF.
    fn pack(bits: &str) -> Vec<u8> {
        let mut out = Vec::new();
        let mut cur = 0u8;
        let mut n = 0;
        let pad = (8 - bits.len() % 8) % 8;
        for ch in bits.chars().chain(std::iter::repeat_n('1', pad)) {
            cur = (cur << 1) | (ch == '1') as u8;
            n += 1;
            if n == 8 {
                out.push(cur);
                if cur == 0xFF {
                    out.push(0);
                }
                cur = 0;
                n = 0;
            }
        }
        out
    }

    #[test]
    fn huff_decode_bitstream_and_marker() {
        // symbols 0, 5, 11, 10, 2 with the standard DC luminance codes
        let bits = "00".to_string() + "110" + "111111110" + "11111110" + "011";
        let mut data = pack(&bits);
        data.extend_from_slice(&[0xFF, 0xD9]);
        let mut c = new_cinfo(&data);
        std_huff_tables(&mut c).unwrap();
        let mut dc: [Option<Box<DDerivedTbl>>; NUM_HUFF_TBLS] = [None, None, None, None];
        jpeg_make_d_derived_tbl(&mut c, true, 0, &mut dc).unwrap();
        let t = dc[0].as_ref().unwrap();
        let mut br = Br::load(&c, &BitreadPerm::default());
        let got: Vec<i32> = (0..5).map(|_| br.huff_decode(&mut c, t).unwrap()).collect();
        assert_eq!(got, vec![0, 5, 11, 10, 2]);
        // the padding bits are 1s; the marker was hit while prefetching, with enough bits left: no warning yet
        assert_eq!(c.unread_marker, 0xD9);
        assert!(c.err.warnings.is_empty());
        // running past the end of the segment stuffs zero bits and warns exactly once
        for _ in 0..40 {
            br.huff_decode(&mut c, t).unwrap();
        }
        let hits = c
            .err
            .warnings
            .iter()
            .filter(|w| w.code == JWRN_HIT_MARKER)
            .count();
        assert_eq!(hits, 1);
        assert!(c.entropy_insufficient_data);
    }

    #[test]
    fn fill_bit_buffer_unstuffs_ff00() {
        let mut c = new_cinfo(&[0xFF, 0x00, 0xAB, 0xFF, 0xD9]);
        let mut br = Br::load(&c, &BitreadPerm::default());
        br.check_bit_buffer(&mut c, 8).unwrap();
        assert_eq!(c.unread_marker, 0xD9);
        assert_eq!(br.bits_left, 16);
        assert_eq!(br.get_bits(8), 0xFF);
        assert_eq!(br.get_bits(8), 0xAB);
    }

    #[test]
    fn huff_extend_matches_t81_f12() {
        // EXTEND: x < 2^(s-1) -> x - (2^s - 1)
        for s in 1..=15 {
            for x in [0, 1, (1 << (s - 1)) - 1, 1 << (s - 1), (1 << s) - 1] {
                if x >= 1 << s {
                    continue;
                }
                let want = if x < (1 << (s - 1)) {
                    x - ((1 << s) - 1)
                } else {
                    x
                };
                assert_eq!(huff_extend(x, s), want, "x={x} s={s}");
            }
        }
    }
}
