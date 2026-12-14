//! C: jdhuff.c (stub; to be replaced by the real port)
use crate::types::Decompress;
use crate::util::Block;
use crate::Result;
pub struct HuffDecoder;
impl HuffDecoder {
    pub fn start_pass(&mut self, _cinfo: &mut Decompress) -> Result<()> { todo!() }
    pub fn decode_mcu(&mut self, _cinfo: &mut Decompress, _mcu: &mut [Block]) -> Result<()> { todo!() }
}
/// C: `jinit_huff_decoder`.
pub fn jinit_huff_decoder(_cinfo: &mut Decompress) -> Result<()> { todo!() }
