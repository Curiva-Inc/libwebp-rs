//! C: `struct jpeg_entropy_decoder` slot. The four entropy decoders (jdhuff.c, jdphuff.c, jdarith.c, jdlhuff.c)
//! are variants of [`Entropy`]; `jinit_*_decoder` stores the right one in `cinfo.entropy`.
use crate::jdarith::ArithDecoder;
use crate::jdhuff::HuffDecoder;
use crate::jdlhuff::LHuffDecoder;
use crate::jdphuff::PHuffDecoder;
use crate::types::{Decompress, DiffImage};
use crate::util::Block;
use crate::Result;

pub enum Entropy {
    Huff(HuffDecoder),
    PHuff(PHuffDecoder),
    Arith(ArithDecoder),
    LHuff(LHuffDecoder),
}

impl Entropy {
    /// C: `entropy->start_pass`.
    pub fn start_pass(&mut self, cinfo: &mut Decompress) -> Result<()> {
        match self {
            Entropy::Huff(e) => e.start_pass(cinfo),
            Entropy::PHuff(e) => e.start_pass(cinfo),
            Entropy::Arith(e) => e.start_pass(cinfo),
            Entropy::LHuff(e) => e.start_pass(cinfo),
        }
    }

    /// C: `entropy->decode_mcu` (lossy): decode one MCU into `mcu[0..blocks_in_MCU]`. The caller has zeroed the
    /// blocks of a first/baseline pass or filled them with the previous scans' coefficients (progressive refine).
    pub fn decode_mcu(&mut self, cinfo: &mut Decompress, mcu: &mut [Block]) -> Result<()> {
        match self {
            Entropy::Huff(e) => e.decode_mcu(cinfo, mcu),
            Entropy::PHuff(e) => e.decode_mcu(cinfo, mcu),
            Entropy::Arith(e) => e.decode_mcu(cinfo, mcu),
            Entropy::LHuff(_) => unreachable!("lossless entropy decoder has no decode_mcu"),
        }
    }

    /// C: `entropy->decode_mcus` (lossless only).
    pub fn decode_mcus(
        &mut self,
        cinfo: &mut Decompress,
        diff_buf: &mut DiffImage,
        mcu_row_num: u32,
        mcu_col_num: u32,
        nmcu: u32,
        losslessd: &mut crate::jdlossls::LosslessDecompressor,
    ) -> Result<u32> {
        match self {
            Entropy::LHuff(e) => e.decode_mcus(cinfo, diff_buf, mcu_row_num, mcu_col_num, nmcu, losslessd),
            _ => unreachable!("lossy entropy decoder has no decode_mcus"),
        }
    }

    /// C: `entropy->process_restart` (lossless only).
    pub fn process_restart(&mut self, cinfo: &mut Decompress) -> Result<()> {
        match self {
            Entropy::LHuff(e) => e.process_restart(cinfo),
            _ => unreachable!("lossy entropy decoder has no process_restart"),
        }
    }
}
