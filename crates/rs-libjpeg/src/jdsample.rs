//! C: jdsample.c (stub)
use crate::buf::RowView;
use crate::types::Decompress;
use crate::Result;
pub struct Upsampler;
impl Upsampler {
    pub fn start_pass(&mut self, _cinfo: &mut Decompress) -> Result<()> { todo!() }
    pub fn need_context_rows(&self) -> bool { todo!() }
    pub fn upsample(&mut self, _cinfo: &mut Decompress, _input: &[RowView], _in_row_group_ctr: &mut u32, _in_row_groups_avail: u32, _output: &mut [&mut [u8]], _out_row_ctr: &mut u32, _out_rows_avail: u32) -> Result<()> { todo!() }
}
/// C: `jinit_upsampler`.
pub fn jinit_upsampler(_cinfo: &mut Decompress) -> Result<()> { todo!() }
