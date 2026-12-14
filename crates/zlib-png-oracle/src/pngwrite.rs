//! Safe wrapper over the original libpng writer for differential tests (see `c/zp_pngwrite.c`).
use std::ffi::c_char;

extern "C" {
    fn zp_png_write(
        w: u32,
        h: u32,
        bit_depth: i32,
        color_type: i32,
        interlace: i32,
        rows: *const u8,
        data_len: usize,
        fail_after: usize,
        out: *mut *mut u8,
        out_len: *mut usize,
        msg: *mut c_char,
        msg_cap: usize,
    ) -> i32;
    fn zp_png_free(p: *mut u8);
}

/// Result of [`write_png`]: success flag, every byte written (also before an error), and the `E:`/`W:` message log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CPngWrite {
    pub ok: bool,
    pub bytes: Vec<u8>,
    /// `"W:<warning>\n"` / `"E:<error>\n"` lines in the order libpng raised them.
    pub messages: String,
}

/// Writes an IHDR-only PNG with the original libpng exactly as `WebPWritePNG` does. `rows` holds all rows back to
/// back (interlaced: pass by pass, non-empty passes only). `fail_after`: the writer reports an I/O error once more
/// than that many bytes would have been written (`usize::MAX` = never).
pub fn write_png(
    w: u32,
    h: u32,
    bit_depth: i32,
    color_type: i32,
    interlace: i32,
    rows: &[u8],
    fail_after: usize,
) -> CPngWrite {
    let mut out: *mut u8 = std::ptr::null_mut();
    let mut n = 0usize;
    let mut msg = vec![0 as c_char; 4096];
    // SAFETY: all pointers are valid for the lengths passed; `out` is freed below with the matching deallocator.
    let ok = unsafe {
        zp_png_write(
            w,
            h,
            bit_depth,
            color_type,
            interlace,
            rows.as_ptr(),
            rows.len(),
            fail_after,
            &mut out,
            &mut n,
            msg.as_mut_ptr(),
            msg.len(),
        )
    };
    let bytes = if out.is_null() {
        Vec::new()
    } else {
        // SAFETY: `out` points to `n` initialised bytes allocated by the shim.
        let v = unsafe { std::slice::from_raw_parts(out, n) }.to_vec();
        // SAFETY: allocated by the shim with malloc/realloc, freed once.
        unsafe { zp_png_free(out) };
        v
    };
    let end = msg.iter().position(|&c| c == 0).unwrap_or(msg.len());
    let messages = String::from_utf8_lossy(&msg[..end].iter().map(|&c| c as u8).collect::<Vec<_>>()).into_owned();
    CPngWrite {
        ok: ok != 0,
        bytes,
        messages,
    }
}
