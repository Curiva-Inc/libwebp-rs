//! C: jdlhuff.c (stub)
use crate::types::{Decompress, DiffImage};
use crate::Result;
pub struct LHuffDecoder;
impl LHuffDecoder {
    pub fn start_pass(&mut self, _cinfo: &mut Decompress) -> Result<()> { todo!() }
    pub fn decode_mcus(&mut self, _cinfo: &mut Decompress, _diff: &mut DiffImage, _row: u32, _col: u32, _n: u32) -> Result<u32> { todo!() }
    pub fn process_restart(&mut self, _cinfo: &mut Decompress) -> Result<()> { todo!() }
}
/// C: `jinit_lhuff_decoder`.
pub fn jinit_lhuff_decoder(_cinfo: &mut Decompress) -> Result<()> { todo!() }
