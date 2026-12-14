//! Error manager (C: jerror.c, jerror.h macros).
//!
//! C raises an error with `ERREXIT*` (store code/params in `cinfo->err`, call `error_exit`, which longjmps).
//! Here `Decompress::errexit*` stores the code/params in [`ErrorMgr`] and *returns* a [`JpegError`] which the caller
//! propagates with `return Err(..)`/`?`. Warnings (`WARNMS*`) go through [`Decompress::warn`] and never abort
//! (the stock `emit_message` only counts and prints them). Trace messages (`TRACEMS*`) at levels >= 1 are never
//! shown with the default `trace_level` of 0 and have no other effect, so they are not ported.
use crate::jerror_table::{LAST_MESSAGE_CODE, MESSAGE_TABLE};
use crate::types::Decompress;

/// Marker value for "the C code would have longjmp'd"; the details live in [`ErrorMgr`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JpegError {
    /// `msg_code` at the time of the error (`JERR_*` from [`crate::msg`]).
    pub code: i32,
}

/// `JpegError::code` of an abort requested by the client's progress monitor (see
/// [`crate::types::Decompress::progress_scan_limit`]); it is not a libjpeg message code.
pub const PROGRESS_ABORT: i32 = -2;

pub type Result<T> = std::result::Result<T, JpegError>;

/// Where `output_message` writes (C: `err->output_message`; default prints to stderr).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputMode {
    /// The stock `output_message`: `fprintf(stderr, "%s\n", msg)`.
    Stderr,
    /// No output (jpegdec.c's `my_output_message_silent`).
    Silent,
    /// The formatted message is appended to [`ErrorMgr::captured`] (an `output_message` that hands the text to
    /// the client, like libtiff's `TIFFjpeg_output_message`).
    Capture,
}

/// One warning, as passed to `emit_message(cinfo, -1)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Warning {
    pub code: i32,
    pub parm: [i32; 8],
}

/// C: `struct jpeg_error_mgr`.
#[derive(Debug, Clone)]
pub struct ErrorMgr {
    pub msg_code: i32,
    pub msg_parm: [i32; 8],
    pub msg_parm_str: String,
    pub trace_level: i32,
    pub num_warnings: i64,
    pub output: OutputMode,
    /// Every warning passed to `emit_message(-1)`, in order (test hook; the C only keeps the count).
    pub warnings: Vec<Warning>,
    /// Messages produced by `output_message` in [`OutputMode::Capture`] mode, in order (drained by the client).
    pub captured: Vec<String>,
}

impl Default for ErrorMgr {
    fn default() -> Self {
        ErrorMgr {
            msg_code: 0,
            msg_parm: [0; 8],
            msg_parm_str: String::new(),
            trace_level: 0,
            num_warnings: 0,
            output: OutputMode::Stderr,
            warnings: Vec::new(),
            captured: Vec::new(),
        }
    }
}

// Minimal printf for the conversions used in jerror.h: %d %u %x (with optional 0 flag and width), %c, %s.
fn format_c(fmt: &str, ints: &[i32; 8], s: &str) -> String {
    let b = fmt.as_bytes();
    let mut out = String::new();
    let mut i = 0;
    let mut arg = 0usize;
    while i < b.len() {
        if b[i] != b'%' {
            out.push(b[i] as char);
            i += 1;
            continue;
        }
        i += 1;
        if i < b.len() && b[i] == b'%' {
            out.push('%');
            i += 1;
            continue;
        }
        let zero = i < b.len() && b[i] == b'0';
        if zero {
            i += 1;
        }
        let mut width = 0usize;
        while i < b.len() && b[i].is_ascii_digit() {
            width = width * 10 + (b[i] - b'0') as usize;
            i += 1;
        }
        let conv = b[i];
        i += 1;
        let text = match conv {
            b'd' => {
                let v = ints[arg.min(7)];
                arg += 1;
                v.to_string()
            }
            b'u' => {
                let v = ints[arg.min(7)] as u32;
                arg += 1;
                v.to_string()
            }
            b'x' => {
                let v = ints[arg.min(7)] as u32;
                arg += 1;
                format!("{v:x}")
            }
            b'c' => {
                let v = ints[arg.min(7)];
                arg += 1;
                ((v as u8) as char).to_string()
            }
            b's' => s.to_string(),
            _ => String::new(),
        };
        if text.len() < width {
            let pad = width - text.len();
            let fill = if zero { '0' } else { ' ' };
            for _ in 0..pad {
                out.push(fill);
            }
        }
        out.push_str(&text);
    }
    out
}

impl ErrorMgr {
    /// C: `format_message`.
    pub fn format_message(&self) -> String {
        let code = self.msg_code;
        let mut parm = self.msg_parm;
        let text = if code > 0 && code < LAST_MESSAGE_CODE {
            MESSAGE_TABLE[code as usize]
        } else {
            parm[0] = code;
            MESSAGE_TABLE[0]
        };
        let mut s = format_c(text, &parm, &self.msg_parm_str);
        // SNPRINTF into a JMSG_LENGTH_MAX (200) buffer truncates to 199 characters.
        s.truncate(199);
        s
    }
}

impl Decompress {
    fn set_msg(&mut self, code: i32, parms: &[i32]) {
        self.err.msg_code = code;
        for (k, &p) in parms.iter().enumerate().take(8) {
            self.err.msg_parm[k] = p;
        }
    }

    /// C: `ERREXIT`/`ERREXIT1..6`: record the message and return the error to propagate.
    #[must_use]
    pub fn errexit(&mut self, code: i32, parms: &[i32]) -> JpegError {
        self.set_msg(code, parms);
        JpegError { code }
    }

    /// C: `WARNMS`/`WARNMS1..2` (`emit_message(cinfo, -1)` of the stock error manager).
    pub fn warn(&mut self, code: i32, parms: &[i32]) {
        self.set_msg(code, parms);
        let w = Warning {
            code,
            parm: self.err.msg_parm,
        };
        self.err.warnings.push(w);
        if self.err.num_warnings == 0 || self.err.trace_level >= 3 {
            self.output_message();
        }
        self.err.num_warnings += 1;
    }

    /// C: `err->output_message`.
    pub fn output_message(&mut self) {
        match self.err.output {
            OutputMode::Stderr => eprintln!("{}", self.err.format_message()),
            OutputMode::Silent => {}
            OutputMode::Capture => {
                let m = self.err.format_message();
                self.err.captured.push(m);
            }
        }
    }
}
