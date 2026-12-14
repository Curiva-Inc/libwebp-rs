//! The `z_stream` embedded in `png_struct`, on top of `rs_zlib::Inflater` (whose `inflate` takes slices).
// C: pngstruct.h:png_struct_def.zstream, pngrutil.c:png_zlib_inflate

use rs_zlib::Inflater;

/// `z_stream` as libpng drives it: `input[in_pos..]` is `next_in/avail_in`; output is handed in per call.
#[derive(Default)]
pub(crate) struct ZStream {
    inf: Option<Inflater>,
    /// `zstream.msg`
    pub msg: Option<String>,
    pub input: Vec<u8>,
    pub in_pos: usize,
    /// `png_ptr->zstream_start`
    pub start: bool,
}

impl ZStream {
    pub fn avail_in(&self) -> usize {
        self.input.len() - self.in_pos
    }

    /// `png_inflate_detach_buffers` (input part; the output is per call here).
    pub fn detach(&mut self) {
        self.input.clear();
        self.in_pos = 0;
    }

    /// `inflateInit2(&zstream, window_bits)`
    pub fn init(&mut self, window_bits: i32) -> i32 {
        match Inflater::new(window_bits) {
            Ok(i) => {
                self.inf = Some(i);
                self.msg = None;
                0
            }
            Err(e) => e,
        }
    }

    /// `inflateReset2(&zstream, window_bits)`
    pub fn reset2(&mut self, window_bits: i32) -> i32 {
        match self.inf.as_mut() {
            Some(i) => {
                let r = i.reset2(window_bits);
                self.msg = i.msg();
                r
            }
            None => rs_zlib::Z_STREAM_ERROR,
        }
    }

    /// `inflateReset(&zstream)`
    pub fn reset(&mut self) -> i32 {
        match self.inf.as_mut() {
            Some(i) => {
                let r = i.reset();
                self.msg = i.msg();
                r
            }
            None => rs_zlib::Z_STREAM_ERROR,
        }
    }

    /// `png_zlib_inflate`: `inflate()` over `input[in_pos..]` into `out`, returning `(ret, bytes_written)`.
    // C: pngrutil.c:png_zlib_inflate
    pub fn inflate(&mut self, out: &mut [u8], flush: i32) -> (i32, usize) {
        if self.start && self.avail_in() > 0 {
            if (self.input[self.in_pos] >> 4) > 7 {
                self.msg = Some("invalid window size (libpng)".to_string());
                return (rs_zlib::Z_DATA_ERROR, 0);
            }
            self.start = false;
        }
        let Some(inf) = self.inf.as_mut() else {
            return (rs_zlib::Z_STREAM_ERROR, 0);
        };
        let (ret, used_in, used_out) = inf.inflate(&self.input[self.in_pos..], out, flush);
        self.in_pos += used_in;
        self.msg = inf.msg();
        (ret, used_out)
    }
}
