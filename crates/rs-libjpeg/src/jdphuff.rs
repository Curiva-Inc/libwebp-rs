//! C: jdphuff.c (Huffman entropy decoding for progressive JPEG).
//!
//! DEVIATION (suspension): see jdhuff.rs. The `undoit` path of `decode_mcu_AC_refine` (re-zeroing the newly
//! nonzero coefficients when input suspends) is therefore unreachable and not ported; `newnz_pos` is dropped.
use crate::jdhuff::*;
use crate::msg::*;
use crate::types::*;
use crate::util::*;
use crate::Result;

/// C: `savable_state`.
#[derive(Clone, Copy, Debug, Default)]
struct SavableState {
    /// Remaining EOBs in EOBRUN.
    eobrun: u32,
    last_dc_val: [i32; MAX_COMPS_IN_SCAN],
}

/// Which of the four C `decode_mcu_*` functions `start_pass` selected (C: `entropy->pub.decode_mcu`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    DcFirst,
    AcFirst,
    DcRefine,
    AcRefine,
}

/// C: `phuff_entropy_decoder`.
pub struct PHuffDecoder {
    mode: Mode,
    bitstate: BitreadPerm,
    saved: SavableState,
    restarts_to_go: u32,
    derived_tbls: [Option<Box<DDerivedTbl>>; NUM_HUFF_TBLS],
    /// Index into `derived_tbls` of the active table during an AC scan (C: `ac_derived_tbl`).
    ac_derived_tbl: usize,
}

/// C: jdphuff.c `HUFF_EXTEND` (AVOID_TABLES form): `x < 2^(s-1) ? x + (((unsigned)-1 << s) + 1) : x`.
#[inline]
fn huff_extend_p(x: i32, s: i32) -> i32 {
    if x < 1i32.wrapping_shl((s - 1) as u32) {
        x.wrapping_add((u32::MAX.wrapping_shl(s as u32)).wrapping_add(1) as i32)
    } else {
        x
    }
}

/// C: `LEFT_SHIFT(a, b)` = `(JLONG)((unsigned long)(a) << (b))`, then truncated to `JCOEF`.
#[inline]
fn left_shift_coef(a: i32, b: i32) -> i16 {
    ((a as i64 as u64).wrapping_shl(b as u32)) as i16
}

impl PHuffDecoder {
    fn new() -> PHuffDecoder {
        PHuffDecoder {
            mode: Mode::DcFirst,
            bitstate: BitreadPerm::default(),
            saved: SavableState::default(),
            restarts_to_go: 0,
            derived_tbls: [None, None, None, None],
            ac_derived_tbl: 0,
        }
    }

    /// C: `start_pass_phuff_decoder`.
    pub fn start_pass(&mut self, cinfo: &mut Decompress) -> Result<()> {
        let is_dc_band = cinfo.Ss == 0;

        // Validate scan parameters.
        let mut bad = false;
        if is_dc_band {
            if cinfo.Se != 0 {
                bad = true;
            }
        } else {
            // need not check Ss/Se < 0 since they came from unsigned bytes
            if cinfo.Ss > cinfo.Se || cinfo.Se >= DCTSIZE2 as i32 {
                bad = true;
            }
            // AC scans may have only one component.
            if cinfo.comps_in_scan != 1 {
                bad = true;
            }
        }
        if cinfo.Ah != 0 {
            // Successive approximation refinement scan: must have Al = Ah-1.
            if cinfo.Al != cinfo.Ah - 1 {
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
        // warnings, not fatal errors.
        // (coef_bits is taken out of `cinfo` for the duration so that warnings can be raised in place.)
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
            if !is_dc_band && coef_bits[c][0] < 0 {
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
            if is_dc_band {
                Mode::DcFirst
            } else {
                Mode::AcFirst
            }
        } else if is_dc_band {
            Mode::DcRefine
        } else {
            Mode::AcRefine
        };

        for ci in 0..cinfo.comps_in_scan as usize {
            let (dc_tbl_no, ac_tbl_no) = {
                let compptr = &cinfo.comp_info[cinfo.cur_comp_info[ci]];
                (compptr.dc_tbl_no, compptr.ac_tbl_no)
            };
            // Make sure requested tables are present, and compute derived tables.
            if is_dc_band {
                if cinfo.Ah == 0 {
                    // DC refinement needs no table.
                    jpeg_make_d_derived_tbl(cinfo, true, dc_tbl_no, &mut self.derived_tbls)?;
                }
            } else {
                jpeg_make_d_derived_tbl(cinfo, false, ac_tbl_no, &mut self.derived_tbls)?;
                // Remember the single active table.
                self.ac_derived_tbl = ac_tbl_no as usize;
            }
            // Initialize DC predictions to 0.
            self.saved.last_dc_val[ci] = 0;
        }

        // Initialize bitread state variables.
        self.bitstate.bits_left = 0;
        self.bitstate.get_buffer = 0;
        cinfo.entropy_insufficient_data = false;

        // Initialize private state variables.
        self.saved.eobrun = 0;

        // Initialize restart counter.
        self.restarts_to_go = cinfo.restart_interval;
        Ok(())
    }

    /// C: jdphuff.c:process_restart.
    fn process_restart(&mut self, cinfo: &mut Decompress) -> Result<()> {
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
        // Re-init EOB run count, too.
        self.saved.eobrun = 0;

        // Reset restart counter.
        self.restarts_to_go = cinfo.restart_interval;

        // Reset out-of-data flag, unless read_restart_marker left us smack up against a marker.
        if cinfo.unread_marker == 0 {
            cinfo.entropy_insufficient_data = false;
        }
        Ok(())
    }

    /// C: decode one MCU for the mode chosen by `start_pass` (C: `entropy->pub.decode_mcu`).
    pub fn decode_mcu(&mut self, cinfo: &mut Decompress, mcu: &mut [Block]) -> Result<()> {
        match self.mode {
            Mode::DcFirst => self.decode_mcu_dc_first(cinfo, mcu),
            Mode::AcFirst => self.decode_mcu_ac_first(cinfo, mcu),
            Mode::DcRefine => self.decode_mcu_dc_refine(cinfo, mcu),
            Mode::AcRefine => self.decode_mcu_ac_refine(cinfo, mcu),
        }
    }

    /// C: decode_mcu_DC_first.
    fn decode_mcu_dc_first(&mut self, cinfo: &mut Decompress, mcu: &mut [Block]) -> Result<()> {
        let al = cinfo.Al;

        // Process restart marker if needed.
        if cinfo.restart_interval != 0 && self.restarts_to_go == 0 {
            self.process_restart(cinfo)?;
        }

        // If we've run out of data, just leave the MCU set to zeroes.
        if !cinfo.entropy_insufficient_data {
            // Load up working state.
            let mut br = Br::load(cinfo, &self.bitstate);
            let mut state = self.saved;

            // Outer loop handles each block in the MCU.
            for blkn in 0..cinfo.blocks_in_MCU as usize {
                let block = &mut mcu[blkn];
                let ci = cinfo.MCU_membership[blkn] as usize;
                let dc_tbl_no = cinfo.comp_info[cinfo.cur_comp_info[ci]].dc_tbl_no;
                let tbl = match self
                    .derived_tbls
                    .get(dc_tbl_no as usize)
                    .and_then(|t| t.as_deref())
                {
                    Some(t) => t,
                    None => return Err(cinfo.errexit(JERR_NO_HUFF_TABLE, &[dc_tbl_no])),
                };

                // Section F.2.2.1: decode the DC coefficient difference.
                let mut s = br.huff_decode(cinfo, tbl)?;
                if s != 0 {
                    br.check_bit_buffer(cinfo, s)?;
                    let r = br.get_bits(s);
                    s = huff_extend_p(r, s);
                }

                // Convert DC difference to actual value, update last_dc_val.
                let last = state.last_dc_val[ci];
                if (last >= 0 && s > i32::MAX - last) || (last < 0 && s < i32::MIN - last) {
                    return Err(cinfo.errexit(JERR_BAD_DCT_COEF, &[]));
                }
                s += last;
                state.last_dc_val[ci] = s;
                // Scale and output the coefficient (assumes jpeg_natural_order[0] = 0).
                block[0] = left_shift_coef(s, al);
            }

            // Completed MCU, so update state.
            br.save(cinfo, &mut self.bitstate);
            self.saved = state;
        }

        // Account for restart interval (no-op if not using restarts).
        if cinfo.restart_interval != 0 {
            self.restarts_to_go = self.restarts_to_go.wrapping_sub(1);
        }
        Ok(())
    }

    /// C: decode_mcu_AC_first.
    fn decode_mcu_ac_first(&mut self, cinfo: &mut Decompress, mcu: &mut [Block]) -> Result<()> {
        let se = cinfo.Se;
        let al = cinfo.Al;

        // Process restart marker if needed.
        if cinfo.restart_interval != 0 && self.restarts_to_go == 0 {
            self.process_restart(cinfo)?;
        }

        // If we've run out of data, just leave the MCU set to zeroes.
        if !cinfo.entropy_insufficient_data {
            // Load up working state; we can avoid loading/saving bitread state if in an EOB run.
            let mut eobrun = self.saved.eobrun;

            // There is always only one block per MCU.
            if eobrun > 0 {
                // If it's a band of zeroes, process it now (we do nothing).
                eobrun -= 1;
            } else {
                let mut br = Br::load(cinfo, &self.bitstate);
                let block = &mut mcu[0];
                let tbl = match self
                    .derived_tbls
                    .get(self.ac_derived_tbl)
                    .and_then(|t| t.as_deref())
                {
                    Some(t) => t,
                    None => {
                        return Err(cinfo.errexit(JERR_NO_HUFF_TABLE, &[self.ac_derived_tbl as i32]))
                    }
                };

                let mut k = cinfo.Ss;
                while k <= se {
                    let mut s = br.huff_decode(cinfo, tbl)?;
                    let mut r = s >> 4;
                    s &= 15;
                    if s != 0 {
                        k += r;
                        br.check_bit_buffer(cinfo, s)?;
                        r = br.get_bits(s);
                        s = huff_extend_p(r, s);
                        // Scale and output coefficient in natural (dezigzagged) order.
                        block[JPEG_NATURAL_ORDER[k as usize] as usize] = left_shift_coef(s, al);
                    } else if r == 15 {
                        // ZRL: skip 15 zeroes in band.
                        k += 15;
                    } else {
                        // EOBr, run length is 2^r + appended bits.
                        eobrun = 1u32 << r;
                        if r != 0 {
                            // EOBr, r > 0.
                            br.check_bit_buffer(cinfo, r)?;
                            r = br.get_bits(r);
                            eobrun = eobrun.wrapping_add(r as u32);
                        }
                        eobrun = eobrun.wrapping_sub(1); // this band is processed at this moment
                        break; // force end-of-band
                    }
                    k += 1;
                }

                br.save(cinfo, &mut self.bitstate);
            }

            // Completed MCU, so update state.
            self.saved.eobrun = eobrun;
        }

        // Account for restart interval (no-op if not using restarts).
        if cinfo.restart_interval != 0 {
            self.restarts_to_go = self.restarts_to_go.wrapping_sub(1);
        }
        Ok(())
    }

    /// C: decode_mcu_DC_refine.
    fn decode_mcu_dc_refine(&mut self, cinfo: &mut Decompress, mcu: &mut [Block]) -> Result<()> {
        let p1: i32 = 1i32.wrapping_shl(cinfo.Al as u32); // 1 in the bit position being coded

        // Process restart marker if needed.
        if cinfo.restart_interval != 0 && self.restarts_to_go == 0 {
            self.process_restart(cinfo)?;
        }

        // Load up working state.
        let mut br = Br::load(cinfo, &self.bitstate);

        // Outer loop handles each block in the MCU.
        for blkn in 0..cinfo.blocks_in_MCU as usize {
            let block = &mut mcu[blkn];
            // Encoded data is simply the next bit of the two's-complement DC value.
            br.check_bit_buffer(cinfo, 1)?;
            if br.get_bits(1) != 0 {
                block[0] = (block[0] as i32 | p1) as i16;
            }
        }

        // Completed MCU, so update state.
        br.save(cinfo, &mut self.bitstate);

        // Account for restart interval (no-op if not using restarts).
        if cinfo.restart_interval != 0 {
            self.restarts_to_go = self.restarts_to_go.wrapping_sub(1);
        }
        Ok(())
    }

    /// C: decode_mcu_AC_refine.
    fn decode_mcu_ac_refine(&mut self, cinfo: &mut Decompress, mcu: &mut [Block]) -> Result<()> {
        let se = cinfo.Se;
        let p1: i32 = 1i32.wrapping_shl(cinfo.Al as u32); // 1 in the bit position being coded
        let m1: i32 = (-1i32).wrapping_shl(cinfo.Al as u32); // -1 in the bit position being coded

        // Process restart marker if needed.
        if cinfo.restart_interval != 0 && self.restarts_to_go == 0 {
            self.process_restart(cinfo)?;
        }

        // If we've run out of data, don't modify the MCU.
        if !cinfo.entropy_insufficient_data {
            // Load up working state.
            let mut br = Br::load(cinfo, &self.bitstate);
            let mut eobrun = self.saved.eobrun;

            // There is always only one block per MCU.
            let block = &mut mcu[0];
            let tbl = match self
                .derived_tbls
                .get(self.ac_derived_tbl)
                .and_then(|t| t.as_deref())
            {
                Some(t) => t,
                None => {
                    return Err(cinfo.errexit(JERR_NO_HUFF_TABLE, &[self.ac_derived_tbl as i32]))
                }
            };

            // Initialize coefficient loop counter to start of band.
            let mut k = cinfo.Ss;

            if eobrun == 0 {
                while k <= se {
                    let mut s = br.huff_decode(cinfo, tbl)?;
                    let mut r = s >> 4;
                    s &= 15;
                    if s != 0 {
                        if s != 1 {
                            // size of new coef should always be 1
                            cinfo.warn(JWRN_HUFF_BAD_CODE, &[]);
                        }
                        br.check_bit_buffer(cinfo, 1)?;
                        if br.get_bits(1) != 0 {
                            s = p1; // newly nonzero coef is positive
                        } else {
                            s = m1; // newly nonzero coef is negative
                        }
                    } else if r != 15 {
                        eobrun = 1u32 << r; // EOBr, run length is 2^r + appended bits
                        if r != 0 {
                            br.check_bit_buffer(cinfo, r)?;
                            r = br.get_bits(r);
                            eobrun = eobrun.wrapping_add(r as u32);
                        }
                        break; // rest of block is handled by EOB logic
                    }
                    // (note s = 0 for processing ZRL)

                    // Advance over already-nonzero coefs and r still-zero coefs, appending correction bits to the
                    // nonzeroes. A correction bit is 1 if the absolute value of the coefficient must be increased.
                    loop {
                        let idx = JPEG_NATURAL_ORDER[k as usize] as usize;
                        if block[idx] != 0 {
                            br.check_bit_buffer(cinfo, 1)?;
                            if br.get_bits(1) != 0 && (block[idx] as i32 & p1) == 0 {
                                // do nothing if already set it
                                if block[idx] >= 0 {
                                    block[idx] = block[idx].wrapping_add(p1 as i16);
                                } else {
                                    block[idx] = block[idx].wrapping_add(m1 as i16);
                                }
                            }
                        } else {
                            r -= 1;
                            if r < 0 {
                                break; // reached target zero coefficient
                            }
                        }
                        k += 1;
                        if k > se {
                            break;
                        }
                    }
                    if s != 0 {
                        let pos = JPEG_NATURAL_ORDER[k as usize] as usize;
                        // Output newly nonzero coefficient.
                        block[pos] = s as i16;
                    }
                    k += 1;
                }
            }

            if eobrun > 0 {
                // Scan any remaining coefficient positions after the end-of-band (the last newly nonzero
                // coefficient, if any). Append a correction bit to each already-nonzero coefficient.
                while k <= se {
                    let idx = JPEG_NATURAL_ORDER[k as usize] as usize;
                    if block[idx] != 0 {
                        br.check_bit_buffer(cinfo, 1)?;
                        if br.get_bits(1) != 0 && (block[idx] as i32 & p1) == 0 {
                            // do nothing if already changed it
                            if block[idx] >= 0 {
                                block[idx] = block[idx].wrapping_add(p1 as i16);
                            } else {
                                block[idx] = block[idx].wrapping_add(m1 as i16);
                            }
                        }
                    }
                    k += 1;
                }
                // Count one block completed in EOB run.
                eobrun -= 1;
            }

            // Completed MCU, so update state.
            br.save(cinfo, &mut self.bitstate);
            self.saved.eobrun = eobrun;
        }

        // Account for restart interval (no-op if not using restarts).
        if cinfo.restart_interval != 0 {
            self.restarts_to_go = self.restarts_to_go.wrapping_sub(1);
        }
        Ok(())
    }
}

/// C: `jinit_phuff_decoder`.
pub fn jinit_phuff_decoder(cinfo: &mut Decompress) -> Result<()> {
    cinfo.entropy = Some(crate::entropy::Entropy::PHuff(PHuffDecoder::new()));

    // Create progression status table. DEVIATION: the C allocates `num_components * 2` rows of 64 ints and only
    // initialises the first `num_components` to -1 (the second half, written by start_pass before use, is
    // uninitialised memory); here all rows start at -1.
    cinfo.coef_bits = Some(vec![
        [-1; DCTSIZE2];
        cinfo.num_components.max(0) as usize * 2
    ]);
    Ok(())
}
