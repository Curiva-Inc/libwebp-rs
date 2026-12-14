//! C: jdcolor.c (stub)
use crate::buf::RowView;
use crate::types::Decompress;
use crate::Result;
pub struct ColorDeconverter;
impl ColorDeconverter {
    pub fn start_pass(&mut self, _cinfo: &mut Decompress) -> Result<()> { todo!() }
    pub fn color_convert(&self, _cinfo: &Decompress, _input: &[RowView], _input_row: u32, _output: &mut [&mut [u8]], _num_rows: i32) { todo!() }
}
/// C: `jinit_color_deconverter`.
pub fn jinit_color_deconverter(_cinfo: &mut Decompress) -> Result<()> { todo!() }
