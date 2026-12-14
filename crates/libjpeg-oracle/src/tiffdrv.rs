//! A libtiff-style decode driver over the C libjpeg API (`c/oracle_tiff.c`): JPEGTables stream, abort + header,
//! colour-space override, raw-data or scanline reading, libtiff's source manager and progress monitor.

use std::os::raw::{c_char, c_int, c_long, c_uint};

use crate::ffi::OJ_MSG_LEN;

const OT_MAX_WARNINGS: usize = 64;

#[repr(C)]
struct Opts {
    mode: c_int,
    max_scan: c_int,
    tables: *const u8,
    tables_len: usize,
}

#[repr(C)]
struct Raw {
    ok: c_int,
    stage: c_int,
    has_error: c_int,
    error_code: c_int,
    error_message: [c_char; OJ_MSG_LEN],
    progress_abort: c_int,
    bogus_tables: c_int,
    tables_result: c_int,
    header_result: c_int,
    n_warnings: usize,
    warn_code: [c_int; OT_MAX_WARNINGS],
    warn_parm: [c_int; OT_MAX_WARNINGS],
    num_warnings: c_long,
    n_printed: c_int,
    printed: [[c_char; OJ_MSG_LEN]; 8],
    image_width: c_uint,
    image_height: c_uint,
    ncomp: c_int,
    prec: c_int,
    progressive: c_int,
    multiscan: c_int,
    max_h: c_int,
    max_v: c_int,
    h: [c_int; 4],
    v: [c_int; 4],
    wib: [c_uint; 4],
    hib: [c_uint; 4],
    out_w: c_uint,
    out_h: c_uint,
    out_comps: c_int,
    rows_read: c_uint,
    finish_result: c_int,
    consumed: usize,
    bytes_left: usize,
    data: *mut u8,
    data_len: usize,
}

extern "C" {
    fn ot_decode(data: *const u8, size: usize, o: *const Opts) -> *mut Raw;
    fn ot_result_free(r: *mut Raw);
    fn ot_sizeof_opts() -> usize;
    fn ot_sizeof_result() -> usize;
}

/// What to do after the header: scanlines with `JCS_UNKNOWN` on both sides, scanlines with YCbCr -> RGB, or raw data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TiffMode {
    Unknown,
    YcbcrToRgb,
    Raw,
}

/// Everything observable about one libtiff-style decode.
#[derive(Clone, Debug, Default)]
pub struct TiffDecode {
    pub ok: bool,
    /// 0 tables, 1 header, 2 start_decompress, 3 reading, 4 finish, 5 done.
    pub stage: i32,
    pub error_code: Option<i32>,
    pub error_message: String,
    pub progress_abort: bool,
    pub bogus_tables: bool,
    pub header_result: i32,
    /// `(code, parm[0])` of every warning, in order.
    pub warnings: Vec<(i32, i32)>,
    pub num_warnings: i64,
    /// The messages that reached `output_message` (only the first warning of the error manager does).
    pub printed: Vec<String>,
    pub image_width: u32,
    pub image_height: u32,
    pub ncomp: i32,
    pub prec: i32,
    pub progressive: bool,
    pub multiscan: bool,
    pub max_h: i32,
    pub max_v: i32,
    pub samp: Vec<(i32, i32)>,
    pub wib: Vec<u32>,
    pub hib: Vec<u32>,
    pub out_w: u32,
    pub out_h: u32,
    pub out_comps: i32,
    pub rows_read: u32,
    pub finish_result: i32,
    pub consumed: usize,
    pub bytes_left: usize,
    pub data: Vec<u8>,
}

fn cstr(a: &[c_char]) -> String {
    let b: Vec<u8> = a.iter().take_while(|&&c| c != 0).map(|&c| c.to_ne_bytes()[0]).collect();
    String::from_utf8_lossy(&b).into_owned()
}

/// Runs the driver. `max_scan`: progress-monitor limit (`None`: no monitor); `tables`: JPEGTables stream.
pub fn tiff_decode(data: &[u8], mode: TiffMode, max_scan: Option<i32>, tables: Option<&[u8]>) -> TiffDecode {
    // SAFETY: the sizeof helpers have no arguments or side effects.
    unsafe {
        assert_eq!(std::mem::size_of::<Opts>(), ot_sizeof_opts(), "ot_opts layout");
        assert_eq!(std::mem::size_of::<Raw>(), ot_sizeof_result(), "ot_result layout");
    }
    let o = Opts {
        mode: match mode {
            TiffMode::Unknown => 0,
            TiffMode::YcbcrToRgb => 1,
            TiffMode::Raw => 2,
        },
        max_scan: max_scan.unwrap_or(-1),
        tables: tables.map_or(std::ptr::null(), |t| t.as_ptr()),
        tables_len: tables.map_or(0, |t| t.len()),
    };
    // SAFETY: `data` and `tables` outlive the call; the result is freed below and only read before that.
    unsafe {
        let p = ot_decode(data.as_ptr(), data.len(), &o);
        assert!(!p.is_null());
        let r = &*p;
        let nc = (r.ncomp.clamp(0, 4)) as usize;
        let out = TiffDecode {
            ok: r.ok != 0,
            stage: r.stage,
            error_code: (r.has_error != 0).then_some(r.error_code),
            error_message: cstr(&r.error_message),
            progress_abort: r.progress_abort != 0,
            bogus_tables: r.bogus_tables != 0,
            header_result: r.header_result,
            warnings: (0..r.n_warnings).map(|i| (r.warn_code[i], r.warn_parm[i])).collect(),
            num_warnings: r.num_warnings as i64,
            printed: (0..r.n_printed as usize).map(|i| cstr(&r.printed[i])).collect(),
            image_width: r.image_width,
            image_height: r.image_height,
            ncomp: r.ncomp,
            prec: r.prec,
            progressive: r.progressive != 0,
            multiscan: r.multiscan != 0,
            max_h: r.max_h,
            max_v: r.max_v,
            samp: (0..nc).map(|i| (r.h[i], r.v[i])).collect(),
            wib: r.wib[..nc].to_vec(),
            hib: r.hib[..nc].to_vec(),
            out_w: r.out_w,
            out_h: r.out_h,
            out_comps: r.out_comps,
            rows_read: r.rows_read,
            finish_result: r.finish_result,
            consumed: r.consumed,
            bytes_left: r.bytes_left,
            data: if r.data.is_null() { Vec::new() } else { std::slice::from_raw_parts(r.data, r.data_len).to_vec() },
        };
        ot_result_free(p);
        out
    }
}
