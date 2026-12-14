//! C: jdarith.c (arithmetic entropy decoding, sequential and progressive) + `jpeg_aritab` of jaricom.c.
//!
//! DEVIATION (pointers): the statistics areas (`dc_stats[tbl]`, `ac_stats[tbl]`, `fixed_bin`) are one flat
//! `Vec<u8>`; a C `unsigned char *st` into them is an index (`DC_BASE`/`AC_BASE`/`FIXED_BIN` below).
//! DEVIATION (suspension): the C reports `JERR_CANT_SUSPEND` when the source suspends; the source here never does.
use crate::msg::*;
use crate::types::*;
use crate::util::*;
use crate::Result;

/// C: `jpeg_aritab`'s `V(i, a, b, c, d)` packing: `(a << 16) | (c << 8) | (d << 7) | b`, written as
/// `v(Qe_Value, Next_Index_LPS, Next_Index_MPS, Switch_MPS)`.
const fn v(qe: i64, next_lps: i64, next_mps: i64, switch_mps: i64) -> i64 {
    (qe << 16) | (next_mps << 8) | (switch_mps << 7) | next_lps
}

/// C: `jpeg_aritab[113 + 1]` (Table D.2 of T.81; the last entry is the fixed 0.5 estimate).
pub const JPEG_ARITAB: [i64; 114] = [
    v(0x5a1d, 1, 1, 1),     // 0
    v(0x2586, 14, 2, 0),    // 1
    v(0x1114, 16, 3, 0),    // 2
    v(0x080b, 18, 4, 0),    // 3
    v(0x03d8, 20, 5, 0),    // 4
    v(0x01da, 23, 6, 0),    // 5
    v(0x00e5, 25, 7, 0),    // 6
    v(0x006f, 28, 8, 0),    // 7
    v(0x0036, 30, 9, 0),    // 8
    v(0x001a, 33, 10, 0),   // 9
    v(0x000d, 35, 11, 0),   // 10
    v(0x0006, 9, 12, 0),    // 11
    v(0x0003, 10, 13, 0),   // 12
    v(0x0001, 12, 13, 0),   // 13
    v(0x5a7f, 15, 15, 1),   // 14
    v(0x3f25, 36, 16, 0),   // 15
    v(0x2cf2, 38, 17, 0),   // 16
    v(0x207c, 39, 18, 0),   // 17
    v(0x17b9, 40, 19, 0),   // 18
    v(0x1182, 42, 20, 0),   // 19
    v(0x0cef, 43, 21, 0),   // 20
    v(0x09a1, 45, 22, 0),   // 21
    v(0x072f, 46, 23, 0),   // 22
    v(0x055c, 48, 24, 0),   // 23
    v(0x0406, 49, 25, 0),   // 24
    v(0x0303, 51, 26, 0),   // 25
    v(0x0240, 52, 27, 0),   // 26
    v(0x01b1, 54, 28, 0),   // 27
    v(0x0144, 56, 29, 0),   // 28
    v(0x00f5, 57, 30, 0),   // 29
    v(0x00b7, 59, 31, 0),   // 30
    v(0x008a, 60, 32, 0),   // 31
    v(0x0068, 62, 33, 0),   // 32
    v(0x004e, 63, 34, 0),   // 33
    v(0x003b, 32, 35, 0),   // 34
    v(0x002c, 33, 9, 0),    // 35
    v(0x5ae1, 37, 37, 1),   // 36
    v(0x484c, 64, 38, 0),   // 37
    v(0x3a0d, 65, 39, 0),   // 38
    v(0x2ef1, 67, 40, 0),   // 39
    v(0x261f, 68, 41, 0),   // 40
    v(0x1f33, 69, 42, 0),   // 41
    v(0x19a8, 70, 43, 0),   // 42
    v(0x1518, 72, 44, 0),   // 43
    v(0x1177, 73, 45, 0),   // 44
    v(0x0e74, 74, 46, 0),   // 45
    v(0x0bfb, 75, 47, 0),   // 46
    v(0x09f8, 77, 48, 0),   // 47
    v(0x0861, 78, 49, 0),   // 48
    v(0x0706, 79, 50, 0),   // 49
    v(0x05cd, 48, 51, 0),   // 50
    v(0x04de, 50, 52, 0),   // 51
    v(0x040f, 50, 53, 0),   // 52
    v(0x0363, 51, 54, 0),   // 53
    v(0x02d4, 52, 55, 0),   // 54
    v(0x025c, 53, 56, 0),   // 55
    v(0x01f8, 54, 57, 0),   // 56
    v(0x01a4, 55, 58, 0),   // 57
    v(0x0160, 56, 59, 0),   // 58
    v(0x0125, 57, 60, 0),   // 59
    v(0x00f6, 58, 61, 0),   // 60
    v(0x00cb, 59, 62, 0),   // 61
    v(0x00ab, 61, 63, 0),   // 62
    v(0x008f, 61, 32, 0),   // 63
    v(0x5b12, 65, 65, 1),   // 64
    v(0x4d04, 80, 66, 0),   // 65
    v(0x412c, 81, 67, 0),   // 66
    v(0x37d8, 82, 68, 0),   // 67
    v(0x2fe8, 83, 69, 0),   // 68
    v(0x293c, 84, 70, 0),   // 69
    v(0x2379, 86, 71, 0),   // 70
    v(0x1edf, 87, 72, 0),   // 71
    v(0x1aa9, 87, 73, 0),   // 72
    v(0x174e, 72, 74, 0),   // 73
    v(0x1424, 72, 75, 0),   // 74
    v(0x119c, 74, 76, 0),   // 75
    v(0x0f6b, 74, 77, 0),   // 76
    v(0x0d51, 75, 78, 0),   // 77
    v(0x0bb6, 77, 79, 0),   // 78
    v(0x0a40, 77, 48, 0),   // 79
    v(0x5832, 80, 81, 1),   // 80
    v(0x4d1c, 88, 82, 0),   // 81
    v(0x438e, 89, 83, 0),   // 82
    v(0x3bdd, 90, 84, 0),   // 83
    v(0x34ee, 91, 85, 0),   // 84
    v(0x2eae, 92, 86, 0),   // 85
    v(0x299a, 93, 87, 0),   // 86
    v(0x2516, 86, 71, 0),   // 87
    v(0x5570, 88, 89, 1),   // 88
    v(0x4ca9, 95, 90, 0),   // 89
    v(0x44d9, 96, 91, 0),   // 90
    v(0x3e22, 97, 92, 0),   // 91
    v(0x3824, 99, 93, 0),   // 92
    v(0x32b4, 99, 94, 0),   // 93
    v(0x2e17, 93, 86, 0),   // 94
    v(0x56a8, 95, 96, 1),   // 95
    v(0x4f46, 101, 97, 0),  // 96
    v(0x47e5, 102, 98, 0),  // 97
    v(0x41cf, 103, 99, 0),  // 98
    v(0x3c3d, 104, 100, 0), // 99
    v(0x375e, 99, 93, 0),   // 100
    v(0x5231, 105, 102, 0), // 101
    v(0x4c0f, 106, 103, 0), // 102
    v(0x4639, 107, 104, 0), // 103
    v(0x415e, 103, 99, 0),  // 104
    v(0x5627, 105, 106, 1), // 105
    v(0x50e7, 108, 107, 0), // 106
    v(0x4b85, 109, 103, 0), // 107
    v(0x5597, 110, 109, 0), // 108
    v(0x504f, 111, 107, 0), // 109
    v(0x5a10, 110, 111, 1), // 110
    v(0x5522, 112, 109, 0), // 111
    v(0x59eb, 112, 111, 1), // 112
    v(0x5a1d, 113, 113, 0), // 113
];

/// C: `DC_STAT_BINS`.
const DC_STAT_BINS: usize = 64;
/// C: `AC_STAT_BINS`.
const AC_STAT_BINS: usize = 256;

const DC_BASE: usize = 0;
const AC_BASE: usize = NUM_ARITH_TBLS * DC_STAT_BINS;
/// Index of `fixed_bin[0]`.
const FIXED_BIN: usize = AC_BASE + NUM_ARITH_TBLS * AC_STAT_BINS;
const STATS_LEN: usize = FIXED_BIN + 4;

/// Which `decode_mcu_*` function `start_pass` selected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Sequential,
    DcFirst,
    AcFirst,
    DcRefine,
    AcRefine,
}

/// C: `arith_entropy_decoder`.
pub struct ArithDecoder {
    mode: Mode,
    /// C register, base of coding interval + input bit buffer.
    c: i64,
    /// A register, normalized size of coding interval.
    a: i64,
    /// Bit shift counter (init: -16, run: 0..7, error: -1).
    ct: i32,
    last_dc_val: [i32; MAX_COMPS_IN_SCAN],
    dc_context: [i32; MAX_COMPS_IN_SCAN],
    restarts_to_go: u32,
    stats: Vec<u8>,
}

impl ArithDecoder {
    fn new() -> ArithDecoder {
        let mut stats = vec![0u8; STATS_LEN];
        // Initialize index for fixed probability estimation.
        stats[FIXED_BIN] = 113;
        ArithDecoder {
            mode: Mode::Sequential,
            c: 0,
            a: 0,
            ct: 0,
            last_dc_val: [0; MAX_COMPS_IN_SCAN],
            dc_context: [0; MAX_COMPS_IN_SCAN],
            restarts_to_go: 0,
            stats,
        }
    }

    /// C: `arith_decode`: decode one binary decision with the statistics bin at index `st`.
    fn arith_decode(&mut self, cinfo: &mut Decompress, st: usize) -> Result<i32> {
        // Renormalization & data input per section D.2.6.
        while self.a < 0x8000 {
            self.ct -= 1;
            if self.ct < 0 {
                // Need to fetch next data byte.
                let mut data: i32;
                if cinfo.unread_marker != 0 {
                    data = 0; // stuff zero data
                } else {
                    data = cinfo.input_byte()? as i32; // get_byte
                    if data == 0xFF {
                        // zero stuff or marker code
                        loop {
                            data = cinfo.input_byte()? as i32;
                            if data != 0xFF {
                                break; // swallow extra 0xFF bytes
                            }
                        }
                        if data == 0 {
                            data = 0xFF; // discard stuffed zero byte
                        } else {
                            // Hitting a marker while processing the compressed data segment is legal in
                            // arithmetic coding; supply zero data until decoding is complete.
                            cinfo.unread_marker = data;
                            data = 0;
                        }
                    }
                }
                self.c = self.c.wrapping_shl(8) | data as i64; // insert data into C register
                self.ct += 8; // update bit shift counter
                if self.ct < 0 {
                    // Need more initial bytes.
                    self.ct += 1;
                    if self.ct == 0 {
                        // Got 2 initial bytes -> re-init A and exit loop.
                        self.a = 0x8000; // => a = 0x10000 after loop exit
                    }
                }
            }
            self.a <<= 1;
        }

        // Fetch values from our compact representation of Table D.2.
        let mut sv = self.stats[st] as i32;
        let mut qe: i64 = JPEG_ARITAB.get((sv & 0x7F) as usize).copied().unwrap_or(0); // => Qe_Value
        let nl = (qe & 0xFF) as u8; // Next_Index_LPS + Switch_MPS
        qe >>= 8;
        let nm = (qe & 0xFF) as u8; // Next_Index_MPS
        qe >>= 8;

        // Decode & estimation procedures per sections D.2.4 & D.2.5.
        let mut temp = self.a - qe;
        self.a = temp;
        temp = temp.wrapping_shl(self.ct as u32);
        if self.c >= temp {
            self.c = self.c.wrapping_sub(temp);
            // Conditional LPS (less probable symbol) exchange.
            if self.a < qe {
                self.a = qe;
                self.stats[st] = ((sv & 0x80) ^ nm as i32) as u8; // Estimate_after_MPS
            } else {
                self.a = qe;
                self.stats[st] = ((sv & 0x80) ^ nl as i32) as u8; // Estimate_after_LPS
                sv ^= 0x80; // Exchange LPS/MPS
            }
        } else if self.a < 0x8000 {
            // Conditional MPS (more probable symbol) exchange.
            if self.a < qe {
                self.stats[st] = ((sv & 0x80) ^ nl as i32) as u8; // Estimate_after_LPS
                sv ^= 0x80; // Exchange LPS/MPS
            } else {
                self.stats[st] = ((sv & 0x80) ^ nm as i32) as u8; // Estimate_after_MPS
            }
        }

        Ok(sv >> 7)
    }

    /// C: jdarith.c:process_restart.
    fn process_restart(&mut self, cinfo: &mut Decompress) -> Result<()> {
        // Advance past the RSTn marker.
        crate::jdmarker::read_restart_marker(cinfo)?;

        // Re-initialize statistics areas.
        for ci in 0..cinfo.comps_in_scan as usize {
            let (dc_tbl_no, ac_tbl_no) = {
                let compptr = &cinfo.comp_info[cinfo.cur_comp_info[ci]];
                (compptr.dc_tbl_no, compptr.ac_tbl_no)
            };
            if !cinfo.progressive_mode || (cinfo.Ss == 0 && cinfo.Ah == 0) {
                let b = DC_BASE + dc_tbl_no as usize * DC_STAT_BINS;
                self.stats[b..b + DC_STAT_BINS].fill(0);
                // Reset DC predictions to 0.
                self.last_dc_val[ci] = 0;
                self.dc_context[ci] = 0;
            }
            if !cinfo.progressive_mode || cinfo.Ss != 0 {
                let b = AC_BASE + ac_tbl_no as usize * AC_STAT_BINS;
                self.stats[b..b + AC_STAT_BINS].fill(0);
            }
        }

        // Reset arithmetic decoding variables.
        self.c = 0;
        self.a = 0;
        self.ct = -16; // force reading 2 initial bytes to fill C

        // Reset restart counter.
        self.restarts_to_go = cinfo.restart_interval;
        Ok(())
    }

    /// The restart handling that opens every `decode_mcu_*` of the C.
    #[inline]
    fn restart_prologue(&mut self, cinfo: &mut Decompress) -> Result<()> {
        if cinfo.restart_interval != 0 {
            if self.restarts_to_go == 0 {
                self.process_restart(cinfo)?;
            }
            self.restarts_to_go = self.restarts_to_go.wrapping_sub(1);
        }
        Ok(())
    }

    /// The DC difference decoding shared by `decode_mcu` and `decode_mcu_DC_first` (Figures F.19-F.24).
    /// Returns `Ok(false)` where the C does `return TRUE` after a magnitude overflow (`ct = -1`).
    fn decode_dc(&mut self, cinfo: &mut Decompress, ci: usize, tbl: usize) -> Result<bool> {
        // Table F.4: Point to statistics bin S0 for DC coefficient coding.
        let dc_base = DC_BASE + tbl * DC_STAT_BINS;
        let mut st = dc_base + self.dc_context[ci] as usize;

        // Figure F.19: Decode_DC_DIFF.
        if self.arith_decode(cinfo, st)? == 0 {
            self.dc_context[ci] = 0;
        } else {
            // Figure F.21: Decoding nonzero value v. Figure F.22: Decoding the sign of v.
            let sign = self.arith_decode(cinfo, st + 1)?;
            st += 2;
            st += sign as usize;
            // Figure F.23: Decoding the magnitude category of v.
            let mut m = self.arith_decode(cinfo, st)?;
            if m != 0 {
                st = dc_base + 20; // Table F.4: X1 = 20
                while self.arith_decode(cinfo, st)? != 0 {
                    m <<= 1;
                    if m == 0x8000 {
                        cinfo.warn(JWRN_ARITH_BAD_CODE, &[]);
                        self.ct = -1; // magnitude overflow
                        return Ok(false);
                    }
                    st += 1;
                }
            }
            // Section F.1.4.4.1.2: Establish dc_context conditioning category.
            if m < ((1i64 << cinfo.arith_dc_L[tbl]) >> 1) as i32 {
                self.dc_context[ci] = 0; // zero diff category
            } else if m > ((1i64 << cinfo.arith_dc_U[tbl]) >> 1) as i32 {
                self.dc_context[ci] = 12 + (sign * 4); // large diff category
            } else {
                self.dc_context[ci] = 4 + (sign * 4); // small diff category
            }
            let mut v = m;
            // Figure F.24: Decoding the magnitude bit pattern of v.
            st += 14;
            loop {
                m >>= 1;
                if m == 0 {
                    break;
                }
                if self.arith_decode(cinfo, st)? != 0 {
                    v |= m;
                }
            }
            v += 1;
            if sign != 0 {
                v = -v;
            }
            self.last_dc_val[ci] = self.last_dc_val[ci].wrapping_add(v) & 0xffff;
        }
        Ok(true)
    }

    /// The AC coefficient decoding shared by `decode_mcu` (k = 1..63, no shift) and `decode_mcu_AC_first`
    /// (k = Ss..Se, shift Al): Figures F.20-F.24. `block = None` discards the values. Returns `Ok(false)` where the
    /// C does `return TRUE` after an overflow (`ct = -1`).
    fn decode_ac(
        &mut self,
        cinfo: &mut Decompress,
        tbl: usize,
        ss: i32,
        se: i32,
        al: i32,
        mut block: Option<&mut Block>,
    ) -> Result<bool> {
        let ac_base = AC_BASE + tbl * AC_STAT_BINS;
        let mut k = ss;
        while k <= se {
            let mut st = ac_base + 3 * (k - 1) as usize;
            if self.arith_decode(cinfo, st)? != 0 {
                break; // EOB flag
            }
            while self.arith_decode(cinfo, st + 1)? == 0 {
                st += 3;
                k += 1;
                if k > se {
                    cinfo.warn(JWRN_ARITH_BAD_CODE, &[]);
                    self.ct = -1; // spectral overflow
                    return Ok(false);
                }
            }
            // Figure F.21: Decoding nonzero value v. Figure F.22: Decoding the sign of v.
            let sign = self.arith_decode(cinfo, FIXED_BIN)?;
            st += 2;
            // Figure F.23: Decoding the magnitude category of v.
            let mut m = self.arith_decode(cinfo, st)?;
            if m != 0 && self.arith_decode(cinfo, st)? != 0 {
                m <<= 1;
                st = ac_base
                    + if k <= cinfo.arith_ac_K[tbl] as i32 {
                        189
                    } else {
                        217
                    };
                while self.arith_decode(cinfo, st)? != 0 {
                    m <<= 1;
                    if m == 0x8000 {
                        cinfo.warn(JWRN_ARITH_BAD_CODE, &[]);
                        self.ct = -1; // magnitude overflow
                        return Ok(false);
                    }
                    st += 1;
                }
            }
            let mut v = m;
            // Figure F.24: Decoding the magnitude bit pattern of v.
            st += 14;
            loop {
                m >>= 1;
                if m == 0 {
                    break;
                }
                if self.arith_decode(cinfo, st)? != 0 {
                    v |= m;
                }
            }
            v += 1;
            if sign != 0 {
                v = -v;
            }
            // Scale and output coefficient in natural (dezigzagged) order.
            if let Some(b) = block.as_deref_mut() {
                b[JPEG_NATURAL_ORDER[k as usize] as usize] =
                    ((v as u32).wrapping_shl(al as u32)) as i16;
            }
            k += 1;
        }
        Ok(true)
    }

    /// C: decode_mcu_DC_first.
    fn decode_mcu_dc_first(&mut self, cinfo: &mut Decompress, mcu: &mut [Block]) -> Result<()> {
        // Process restart marker if needed.
        self.restart_prologue(cinfo)?;

        if self.ct == -1 {
            return Ok(()); // if error do nothing
        }

        // Outer loop handles each block in the MCU.
        for blkn in 0..cinfo.blocks_in_MCU as usize {
            let ci = cinfo.MCU_membership[blkn] as usize;
            let tbl = cinfo.comp_info[cinfo.cur_comp_info[ci]].dc_tbl_no as usize;

            // Sections F.2.4.1 & F.1.4.4.1: Decoding of DC coefficients.
            if !self.decode_dc(cinfo, ci, tbl)? {
                return Ok(());
            }

            // Scale and output the DC coefficient (assumes jpeg_natural_order[0] = 0).
            mcu[blkn][0] =
                ((self.last_dc_val[ci] as i64 as u64).wrapping_shl(cinfo.Al as u32)) as i16;
        }
        Ok(())
    }

    /// C: decode_mcu_AC_first.
    fn decode_mcu_ac_first(&mut self, cinfo: &mut Decompress, mcu: &mut [Block]) -> Result<()> {
        // Process restart marker if needed.
        self.restart_prologue(cinfo)?;

        if self.ct == -1 {
            return Ok(()); // if error do nothing
        }

        // There is always only one block per MCU.
        let tbl = cinfo.comp_info[cinfo.cur_comp_info[0]].ac_tbl_no as usize;

        // Sections F.2.4.2 & F.1.4.4.2: Decoding of AC coefficients.
        let (ss, se, al) = (cinfo.Ss, cinfo.Se, cinfo.Al);
        self.decode_ac(cinfo, tbl, ss, se, al, Some(&mut mcu[0]))?;
        Ok(())
    }

    /// C: decode_mcu_DC_refine.
    fn decode_mcu_dc_refine(&mut self, cinfo: &mut Decompress, mcu: &mut [Block]) -> Result<()> {
        // Process restart marker if needed.
        self.restart_prologue(cinfo)?;

        let st = FIXED_BIN; // use fixed probability estimation
        let p1: i32 = 1i32.wrapping_shl(cinfo.Al as u32); // 1 in the bit position being coded

        // Outer loop handles each block in the MCU.
        for blkn in 0..cinfo.blocks_in_MCU as usize {
            // Encoded data is simply the next bit of the two's-complement DC value.
            if self.arith_decode(cinfo, st)? != 0 {
                mcu[blkn][0] = (mcu[blkn][0] as i32 | p1) as i16;
            }
        }
        Ok(())
    }

    /// C: decode_mcu_AC_refine.
    fn decode_mcu_ac_refine(&mut self, cinfo: &mut Decompress, mcu: &mut [Block]) -> Result<()> {
        // Process restart marker if needed.
        self.restart_prologue(cinfo)?;

        if self.ct == -1 {
            return Ok(()); // if error do nothing
        }

        // There is always only one block per MCU.
        let block = &mut mcu[0];
        let tbl = cinfo.comp_info[cinfo.cur_comp_info[0]].ac_tbl_no as usize;
        let ac_base = AC_BASE + tbl * AC_STAT_BINS;

        let p1: i32 = 1i32.wrapping_shl(cinfo.Al as u32); // 1 in the bit position being coded
        let m1: i32 = (-1i32).wrapping_shl(cinfo.Al as u32); // -1 in the bit position being coded
        let se = cinfo.Se;

        // Establish EOBx (previous stage end-of-block) index.
        let mut kex = se;
        while kex > 0 {
            if block[JPEG_NATURAL_ORDER[kex as usize] as usize] != 0 {
                break;
            }
            kex -= 1;
        }

        let mut k = cinfo.Ss;
        while k <= se {
            let mut st = ac_base + 3 * (k - 1) as usize;
            if k > kex && self.arith_decode(cinfo, st)? != 0 {
                break; // EOB flag
            }
            loop {
                let idx = JPEG_NATURAL_ORDER[k as usize] as usize;
                if block[idx] != 0 {
                    // previously nonzero coef
                    if self.arith_decode(cinfo, st + 2)? != 0 {
                        if block[idx] < 0 {
                            block[idx] = block[idx].wrapping_add(m1 as i16);
                        } else {
                            block[idx] = block[idx].wrapping_add(p1 as i16);
                        }
                    }
                    break;
                }
                if self.arith_decode(cinfo, st + 1)? != 0 {
                    // newly nonzero coef
                    if self.arith_decode(cinfo, FIXED_BIN)? != 0 {
                        block[idx] = m1 as i16;
                    } else {
                        block[idx] = p1 as i16;
                    }
                    break;
                }
                st += 3;
                k += 1;
                if k > se {
                    cinfo.warn(JWRN_ARITH_BAD_CODE, &[]);
                    self.ct = -1; // spectral overflow
                    return Ok(());
                }
            }
            k += 1;
        }
        Ok(())
    }

    /// C: jdarith.c:decode_mcu (sequential). `mcu = None` is the C `MCU_data == NULL`.
    fn decode_mcu_sequential(
        &mut self,
        cinfo: &mut Decompress,
        mut mcu: Option<&mut [Block]>,
    ) -> Result<()> {
        // Process restart marker if needed.
        self.restart_prologue(cinfo)?;

        if self.ct == -1 {
            return Ok(()); // if error do nothing
        }

        // Outer loop handles each block in the MCU.
        for blkn in 0..cinfo.blocks_in_MCU as usize {
            let ci = cinfo.MCU_membership[blkn] as usize;
            let (dc_tbl_no, ac_tbl_no) = {
                let compptr = &cinfo.comp_info[cinfo.cur_comp_info[ci]];
                (compptr.dc_tbl_no as usize, compptr.ac_tbl_no as usize)
            };

            // Sections F.2.4.1 & F.1.4.4.1: Decoding of DC coefficients.
            if !self.decode_dc(cinfo, ci, dc_tbl_no)? {
                return Ok(());
            }

            if let Some(m) = mcu.as_mut() {
                m[blkn][0] = self.last_dc_val[ci] as i16;
            }

            // Sections F.2.4.2 & F.1.4.4.2: Decoding of AC coefficients.
            let block: Option<&mut Block> = mcu.as_mut().map(|m| &mut m[blkn]);
            if !self.decode_ac(cinfo, ac_tbl_no, 1, DCTSIZE2 as i32 - 1, 0, block)? {
                return Ok(());
            }
        }
        Ok(())
    }

    /// C: `entropy->decode_mcu` as selected by `start_pass`.
    pub fn decode_mcu(&mut self, cinfo: &mut Decompress, mcu: &mut [Block]) -> Result<()> {
        match self.mode {
            Mode::Sequential => self.decode_mcu_sequential(cinfo, Some(mcu)),
            Mode::DcFirst => self.decode_mcu_dc_first(cinfo, mcu),
            Mode::AcFirst => self.decode_mcu_ac_first(cinfo, mcu),
            Mode::DcRefine => self.decode_mcu_dc_refine(cinfo, mcu),
            Mode::AcRefine => self.decode_mcu_ac_refine(cinfo, mcu),
        }
    }

    /// `decode_mcu` with the C's `MCU_data == NULL` option (sequential scans only, as in the C: the progressive
    /// routines dereference `MCU_data`).
    pub fn decode_mcu_opt(
        &mut self,
        cinfo: &mut Decompress,
        mcu: Option<&mut [Block]>,
    ) -> Result<()> {
        match (self.mode, mcu) {
            (Mode::Sequential, m) => self.decode_mcu_sequential(cinfo, m),
            (_, Some(m)) => self.decode_mcu(cinfo, m),
            (_, None) => Err(cinfo.errexit(JERR_BAD_STATE, &[cinfo.global_state])),
        }
    }

    /// C: jdarith.c:start_pass.
    pub fn start_pass(&mut self, cinfo: &mut Decompress) -> Result<()> {
        if cinfo.progressive_mode {
            // Validate progressive scan parameters.
            let mut bad = false;
            if cinfo.Ss == 0 {
                if cinfo.Se != 0 {
                    bad = true;
                }
            } else {
                // need not check Ss/Se < 0 since they came from unsigned bytes
                if cinfo.Se < cinfo.Ss || cinfo.Se > DCTSIZE2 as i32 - 1 {
                    bad = true;
                }
                // AC scans may have only one component.
                if cinfo.comps_in_scan != 1 {
                    bad = true;
                }
            }
            if cinfo.Ah != 0 {
                // Successive approximation refinement scan: must have Al = Ah-1.
                if cinfo.Ah - 1 != cinfo.Al {
                    bad = true;
                }
            }
            if cinfo.Al > 13 {
                // need not check for < 0
                bad = true;
            }
            if bad {
                return Err(cinfo.errexit(
                    JERR_BAD_PROGRESSION,
                    &[cinfo.Ss, cinfo.Se, cinfo.Ah, cinfo.Al],
                ));
            }
            // Update progression status, and verify that scan order is legal. Inter-scan inconsistencies are
            // warnings, not fatal errors. (coef_bits is taken out of `cinfo` so warnings can be raised in place.)
            let mut coef_bits = match cinfo.coef_bits.take() {
                Some(c) => c,
                None => {
                    return Err(cinfo.errexit(
                        JERR_BAD_PROGRESSION,
                        &[cinfo.Ss, cinfo.Se, cinfo.Ah, cinfo.Al],
                    ))
                } // unreachable
            };
            for ci in 0..cinfo.comps_in_scan as usize {
                let cindex = cinfo.comp_info[cinfo.cur_comp_info[ci]].component_index;
                let c = cindex as usize;
                let prev = c + cinfo.num_components as usize;
                if cinfo.Ss != 0 && coef_bits[c][0] < 0 {
                    // AC without prior DC scan.
                    cinfo.warn(JWRN_BOGUS_PROGRESSION, &[cindex, 0]);
                }
                let mut coefi = cinfo.Ss.min(1);
                while coefi <= cinfo.Se.max(9) {
                    if cinfo.input_scan_number > 1 {
                        coef_bits[prev][coefi as usize] = coef_bits[c][coefi as usize];
                    } else {
                        coef_bits[prev][coefi as usize] = 0;
                    }
                    coefi += 1;
                }
                let mut coefi = cinfo.Ss;
                while coefi <= cinfo.Se {
                    let expected = if coef_bits[c][coefi as usize] < 0 {
                        0
                    } else {
                        coef_bits[c][coefi as usize]
                    };
                    if cinfo.Ah != expected {
                        cinfo.warn(JWRN_BOGUS_PROGRESSION, &[cindex, coefi]);
                    }
                    coef_bits[c][coefi as usize] = cinfo.Al;
                    coefi += 1;
                }
            }
            cinfo.coef_bits = Some(coef_bits);
            // Select MCU decoding routine.
            self.mode = if cinfo.Ah == 0 {
                if cinfo.Ss == 0 {
                    Mode::DcFirst
                } else {
                    Mode::AcFirst
                }
            } else if cinfo.Ss == 0 {
                Mode::DcRefine
            } else {
                Mode::AcRefine
            };
        } else {
            // Check that the scan parameters Ss, Se, Ah/Al are OK for sequential JPEG (a warning, not an error).
            if cinfo.Ss != 0 || cinfo.Se != DCTSIZE2 as i32 - 1 || cinfo.Ah != 0 || cinfo.Al != 0 {
                cinfo.warn(JWRN_NOT_SEQUENTIAL, &[]);
            }
            // Select MCU decoding routine.
            self.mode = Mode::Sequential;
        }

        // Allocate & initialize requested statistics areas.
        for ci in 0..cinfo.comps_in_scan as usize {
            let (dc_tbl_no, ac_tbl_no) = {
                let compptr = &cinfo.comp_info[cinfo.cur_comp_info[ci]];
                (compptr.dc_tbl_no, compptr.ac_tbl_no)
            };
            if !cinfo.progressive_mode || (cinfo.Ss == 0 && cinfo.Ah == 0) {
                let tbl = dc_tbl_no;
                if tbl < 0 || tbl >= NUM_ARITH_TBLS as i32 {
                    return Err(cinfo.errexit(JERR_NO_ARITH_TABLE, &[tbl]));
                }
                let b = DC_BASE + tbl as usize * DC_STAT_BINS;
                self.stats[b..b + DC_STAT_BINS].fill(0);
                // Initialize DC predictions to 0.
                self.last_dc_val[ci] = 0;
                self.dc_context[ci] = 0;
            }
            if !cinfo.progressive_mode || cinfo.Ss != 0 {
                let tbl = ac_tbl_no;
                if tbl < 0 || tbl >= NUM_ARITH_TBLS as i32 {
                    return Err(cinfo.errexit(JERR_NO_ARITH_TABLE, &[tbl]));
                }
                let b = AC_BASE + tbl as usize * AC_STAT_BINS;
                self.stats[b..b + AC_STAT_BINS].fill(0);
            }
        }

        // Initialize arithmetic decoding variables.
        self.c = 0;
        self.a = 0;
        self.ct = -16; // force reading 2 initial bytes to fill C
        cinfo.entropy_insufficient_data = false;

        // Initialize restart counter.
        self.restarts_to_go = cinfo.restart_interval;
        Ok(())
    }
}

/// C: `jinit_arith_decoder`.
pub fn jinit_arith_decoder(cinfo: &mut Decompress) -> Result<()> {
    cinfo.entropy = Some(crate::entropy::Entropy::Arith(ArithDecoder::new()));

    if cinfo.progressive_mode {
        // Create progression status table. DEVIATION: see jdphuff.rs (all `2 * num_components` rows start at -1).
        cinfo.coef_bits = Some(vec![
            [-1; DCTSIZE2];
            cinfo.num_components.max(0) as usize * 2
        ]);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Unpack `jpeg_aritab` entry `i` into (Qe, Next_Index_LPS, Next_Index_MPS, Switch_MPS).
    fn unpack(i: usize) -> (i64, i64, i64, i64) {
        let e = JPEG_ARITAB[i];
        (e >> 16, e & 0x7F, (e >> 8) & 0xFF, (e >> 7) & 1)
    }

    #[test]
    fn aritab_entries_match_table_d2() {
        // Hand-checked against T.81 Table D.2.
        assert_eq!(unpack(0), (0x5a1d, 1, 1, 1));
        assert_eq!(unpack(1), (0x2586, 14, 2, 0));
        assert_eq!(unpack(13), (0x0001, 12, 13, 0));
        assert_eq!(unpack(14), (0x5a7f, 15, 15, 1));
        assert_eq!(unpack(112), (0x59eb, 112, 111, 1));
        // fixed 0.5 estimate (T.851 Table 5)
        assert_eq!(unpack(113), (0x5a1d, 113, 113, 0));
        for i in 0..113 {
            let (qe, lps, mps, _) = unpack(i);
            assert!(qe > 0 && qe <= 0x5a7f + 0x5000);
            assert!(lps <= 113 && mps <= 113, "entry {i}");
        }
    }
}
