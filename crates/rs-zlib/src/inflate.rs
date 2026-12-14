// STUB (replaced by the full port of zlib 1.3.1 inflate.c).
pub struct Inflater;
impl Inflater {
    pub fn new(_window_bits: i32) -> Result<Inflater, i32> { todo!() }
    pub fn inflate(&mut self, _input: &[u8], _output: &mut [u8], _flush: i32) -> (i32, usize, usize) { todo!() }
    pub fn set_dictionary(&mut self, _d: &[u8]) -> i32 { todo!() }
    pub fn get_dictionary(&mut self, _cap: usize) -> (i32, Vec<u8>) { todo!() }
    pub fn sync(&mut self, _input: &[u8]) -> (i32, usize) { todo!() }
    pub fn reset(&mut self) -> i32 { todo!() }
    pub fn reset2(&mut self, _wbits: i32) -> i32 { todo!() }
    pub fn prime(&mut self, _bits: i32, _value: i32) -> i32 { todo!() }
    pub fn mark(&mut self) -> i64 { todo!() }
    pub fn validate(&mut self, _check: i32) -> i32 { todo!() }
    pub fn codes_used(&mut self) -> u64 { todo!() }
    pub fn sync_point(&mut self) -> i32 { todo!() }
    pub fn copy(&mut self) -> Result<Inflater, i32> { todo!() }
    pub fn total_in(&self) -> u64 { todo!() }
    pub fn total_out(&self) -> u64 { todo!() }
    pub fn adler(&self) -> u64 { todo!() }
    pub fn data_type(&self) -> i32 { todo!() }
    pub fn msg(&self) -> Option<String> { todo!() }
}
