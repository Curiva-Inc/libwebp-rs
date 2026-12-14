//! C: jdarith.c (stub)
use crate::types::Decompress;
use crate::util::Block;
use crate::Result;
pub struct ArithDecoder;
impl ArithDecoder {
    pub fn start_pass(&mut self, _cinfo: &mut Decompress) -> Result<()> { todo!() }
    pub fn decode_mcu(&mut self, _cinfo: &mut Decompress, _mcu: &mut [Block]) -> Result<()> { todo!() }
}
/// C: `jinit_arith_decoder`.
pub fn jinit_arith_decoder(_cinfo: &mut Decompress) -> Result<()> { todo!() }
