//! C: jdphuff.c (stub)
use crate::types::Decompress;
use crate::util::Block;
use crate::Result;
pub struct PHuffDecoder;
impl PHuffDecoder {
    pub fn start_pass(&mut self, _cinfo: &mut Decompress) -> Result<()> { todo!() }
    pub fn decode_mcu(&mut self, _cinfo: &mut Decompress, _mcu: &mut [Block]) -> Result<()> { todo!() }
}
/// C: `jinit_phuff_decoder`.
pub fn jinit_phuff_decoder(_cinfo: &mut Decompress) -> Result<()> { todo!() }
