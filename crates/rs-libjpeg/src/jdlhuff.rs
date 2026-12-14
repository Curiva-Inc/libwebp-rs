//! C: jdlhuff.c (Huffman entropy decoding for lossless JPEG).
//!
//! DEVIATION (suspension): see jdhuff.rs; the `return mcu_num` early exits of the C (input suspended) are dropped,
//! so `decode_mcus` always returns `nmcu`.
//! DEVIATION (pointers): the C `JDIFFROW output_ptr[]` pointers into `diff_buf` become `(component, row)` plus a
//! running column index (`output_col`).
use crate::jdhuff::*;
use crate::msg::*;
use crate::types::*;
use crate::util::*;
use crate::Result;

/// C: `lhd_output_ptr_info`.
#[derive(Clone, Copy, Debug, Default)]
struct OutputPtrInfo {
    ci: i32,
    yoffset: i32,
    mcu_width: i32,
}

/// C: `lhuff_entropy_decoder`.
pub struct LHuffDecoder {
    bitstate: BitreadPerm,
    derived_tbls: [Option<Box<DDerivedTbl>>; NUM_HUFF_TBLS],
    /// Table number to use for each data unit of an MCU (C: `cur_tbls`).
    cur_tbls: [usize; D_MAX_BLOCKS_IN_MCU],
    /// Current write position (column) in the output difference row of each output pointer (C: `output_ptr`).
    output_col: [usize; D_MAX_BLOCKS_IN_MCU],
    num_output_ptrs: i32,
    output_ptr_info: [OutputPtrInfo; D_MAX_BLOCKS_IN_MCU],
    /// Index of the proper output pointer for each data unit within an MCU.
    output_ptr_index: [i32; D_MAX_BLOCKS_IN_MCU],
}

impl LHuffDecoder {
    fn new() -> LHuffDecoder {
        LHuffDecoder {
            bitstate: BitreadPerm::default(),
            derived_tbls: [None, None, None, None],
            cur_tbls: [0; D_MAX_BLOCKS_IN_MCU],
            output_col: [0; D_MAX_BLOCKS_IN_MCU],
            num_output_ptrs: 0,
            output_ptr_info: [OutputPtrInfo::default(); D_MAX_BLOCKS_IN_MCU],
            output_ptr_index: [0; D_MAX_BLOCKS_IN_MCU],
        }
    }

    /// C: `start_pass_lhuff_decoder`.
    pub fn start_pass(&mut self, cinfo: &mut Decompress) -> Result<()> {
        for ci in 0..cinfo.comps_in_scan as usize {
            let dctbl = cinfo.comp_info[cinfo.cur_comp_info[ci]].dc_tbl_no;
            // Make sure requested tables are present.
            if dctbl < 0
                || dctbl >= NUM_HUFF_TBLS as i32
                || cinfo.dc_huff_tbl_ptrs[dctbl as usize].is_none()
            {
                return Err(cinfo.errexit(JERR_NO_HUFF_TABLE, &[dctbl]));
            }
            // Compute derived values for Huffman tables.
            jpeg_make_d_derived_tbl(cinfo, true, dctbl, &mut self.derived_tbls)?;
        }

        // Precalculate decoding info for each sample in an MCU of this scan.
        let mut sampn: usize = 0;
        let mut ptrn: usize = 0;
        while (sampn as i32) < cinfo.blocks_in_MCU {
            let compptr =
                &cinfo.comp_info[cinfo.cur_comp_info[cinfo.MCU_membership[sampn] as usize]];
            let ci = compptr.component_index;
            for yoffset in 0..compptr.MCU_height {
                // Precalculate the setup info for each output pointer.
                self.output_ptr_info[ptrn] = OutputPtrInfo {
                    ci,
                    yoffset,
                    mcu_width: compptr.MCU_width,
                };
                for _xoffset in 0..compptr.MCU_width {
                    // Precalculate the output pointer index for each sample.
                    self.output_ptr_index[sampn] = ptrn as i32;
                    // Precalculate which table to use for each sample.
                    self.cur_tbls[sampn] = compptr.dc_tbl_no as usize;
                    sampn += 1;
                }
                ptrn += 1;
            }
        }
        self.num_output_ptrs = ptrn as i32;

        // Initialize bitread state variables.
        self.bitstate.bits_left = 0;
        self.bitstate.get_buffer = 0;
        cinfo.entropy_insufficient_data = false;
        Ok(())
    }

    /// C: jdlhuff.c:process_restart.
    pub fn process_restart(&mut self, cinfo: &mut Decompress) -> Result<()> {
        // Throw away any unused bits remaining in bit buffer; include any full bytes in next_marker's count of
        // discarded bytes.
        cinfo.marker.discarded_bytes = cinfo
            .marker
            .discarded_bytes
            .wrapping_add((self.bitstate.bits_left / 8) as u32);
        self.bitstate.bits_left = 0;

        // Advance past the RSTn marker.
        crate::jdmarker::read_restart_marker(cinfo)?;

        // Reset out-of-data flag, unless read_restart_marker left us smack up against a marker.
        if cinfo.unread_marker == 0 {
            cinfo.entropy_insufficient_data = false;
        }
        Ok(())
    }

    /// C: jdlhuff.c:decode_mcus. Decode `nmcu` MCUs' worth of differences into `diff_buf`, starting at MCU column
    /// `mcu_col_num` of MCU row `mcu_row_num`. Returns the number of MCUs decoded.
    pub fn decode_mcus(
        &mut self,
        cinfo: &mut Decompress,
        diff_buf: &mut DiffImage,
        mcu_row_num: u32,
        mcu_col_num: u32,
        nmcu: u32,
        losslessd: &mut crate::jdlossls::LosslessDecompressor,
    ) -> Result<u32> {
        // Set output pointer locations based on MCU_col_num.
        for ptrn in 0..self.num_output_ptrs as usize {
            let mcu_width = self.output_ptr_info[ptrn].mcu_width;
            self.output_col[ptrn] = (mcu_col_num as usize).wrapping_mul(mcu_width as usize);
        }

        // If we've run out of data, zero out the buffers and return. By resetting the undifferencer, the output
        // samples will be CENTERJSAMPLE.
        if cinfo.entropy_insufficient_data {
            for ptrn in 0..self.num_output_ptrs as usize {
                let info = self.output_ptr_info[ptrn];
                let row = (mcu_row_num as usize) + info.yoffset as usize;
                let start = self.output_col[ptrn];
                let n = (nmcu as usize) * info.mcu_width as usize;
                for v in &mut diff_buf[info.ci as usize][row][start..start + n] {
                    *v = 0;
                }
            }

            // C: (*cinfo->idct->start_pass) (cinfo): the lossless undifferencer hitches a ride on the IDCT slot. The
            // caller (jddiffct) has taken it out of `cinfo`, so it hands the decompressor in.
            losslessd.start_pass(cinfo)?;
        } else {
            // Load up working state.
            let mut br = Br::load(cinfo, &self.bitstate);

            // Outer loop handles the number of MCUs requested.
            for _mcu_num in 0..nmcu {
                // Inner loop handles the samples in the MCU.
                for sampn in 0..cinfo.blocks_in_MCU as usize {
                    let dctbl = match self.derived_tbls[self.cur_tbls[sampn]].as_deref() {
                        Some(t) => t,
                        None => {
                            return Err(
                                cinfo.errexit(JERR_NO_HUFF_TABLE, &[self.cur_tbls[sampn] as i32])
                            )
                        }
                    };

                    // Section H.2.2: decode the sample difference.
                    let mut s = br.huff_decode(cinfo, dctbl)?;
                    if s != 0 {
                        if s == 16 {
                            // special case: always output 32768
                            s = 32768;
                        } else {
                            // normal case: fetch subsequent bits
                            br.check_bit_buffer(cinfo, s)?;
                            let r = br.get_bits(s);
                            s = huff_extend(r, s);
                        }
                    }

                    // Output the sample difference.
                    let ptrn = self.output_ptr_index[sampn] as usize;
                    let info = self.output_ptr_info[ptrn];
                    let row = (mcu_row_num as usize) + info.yoffset as usize;
                    diff_buf[info.ci as usize][row][self.output_col[ptrn]] = s;
                    self.output_col[ptrn] += 1;
                }

                // Completed MCU, so update state.
                br.save(cinfo, &mut self.bitstate);
            }
        }

        Ok(nmcu)
    }
}

/// C: `jinit_lhuff_decoder`.
pub fn jinit_lhuff_decoder(cinfo: &mut Decompress) -> Result<()> {
    cinfo.entropy = Some(crate::entropy::Entropy::LHuff(LHuffDecoder::new()));
    Ok(())
}
