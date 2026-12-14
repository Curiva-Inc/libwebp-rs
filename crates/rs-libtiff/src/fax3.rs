//! `tif_fax3.c`: CCITT RLE, Group 3 and Group 4 decoding.
use crate::consts::*;
use crate::fax3sm::*;
use crate::tiff::*;

pub(crate) const FAXMODE_NORTC: i32 = 0x0001;
pub(crate) const FAXMODE_NOEOL: i32 = 0x0002;
pub(crate) const FAXMODE_BYTEALIGN: i32 = 0x0004;
pub(crate) const FAXMODE_WORDALIGN: i32 = 0x0008;
const GROUP3OPT_2DENCODING: u32 = 0x1;

const S_NULL: u8 = 0;
const S_PASS: u8 = 1;
const S_HORIZ: u8 = 2;
const S_V0: u8 = 3;
const S_VR: u8 = 4;
const S_VL: u8 = 5;
const S_EXT: u8 = 6;
const S_TERMW: u8 = 7;
const S_TERMB: u8 = 8;
const S_MAKEUPW: u8 = 9;
const S_MAKEUPB: u8 = 10;
const S_MAKEUP: u8 = 11;
const S_EOL: u8 = 12;

const EOF_REACHED_COUNT_THRESHOLD: i32 = 8192;

/// `Fax3CodecState` (decode side).
#[derive(Default, Debug)]
pub(crate) struct FaxState {
    pub mode: i32,
    pub rowbytes: i64,
    pub rowpixels: u32,
    pub data: u32,
    pub bit: i32,
    pub eolcnt: i32,
    pub eof_reached: i32,
    pub eol_reached: i32,
    pub unexpected_reached: i32,
    /// Both run arrays plus slack; `cur`/`refb` are offsets into it.
    pub runs: Vec<u32>,
    pub nruns: usize,
    pub has_ref: bool,
    pub cur: usize,
    pub refb: usize,
    pub line: i32,
    pub reversed: bool,
}

/// `Fax3SetupState`.
pub(crate) fn setup_state(t: &mut Tiff) -> bool {
    let module = "Fax3SetupState";
    let td = &t.dir;
    if td.bitspersample != 1 {
        t.err(module, "Bits/sample must be 1 for Group 3/4 encoding/decoding".into());
        return false;
    }
    if td.samplesperpixel != 1 && td.planarconfig != PLANARCONFIG_SEPARATE as u16 {
        t.err(
            module,
            "Samples/pixel shall be 1 for Group 3/4 encoding/decoding, or PlanarConfiguration must be set to Separate.".into(),
        );
        return false;
    }
    let (rowbytes, rowpixels) = if t.is_tiled() {
        (t.tile_row_size(), t.dir.tilewidth)
    } else {
        (t.scanline_size(), t.dir.imagewidth)
    };
    if rowbytes < (rowpixels as i64 + 7) / 8 {
        t.err(
            module,
            format!("Inconsistent number of bytes per row : rowbytes={} rowpixels={}", rowbytes, rowpixels),
        );
        return false;
    }
    let groupoptions = t.ctags.group3options;
    let needs_ref = (groupoptions & GROUP3OPT_2DENCODING) != 0 || t.dir.compression == COMPRESSION_CCITTFAX4 as u16;
    // TIFFroundup_32(rowpixels + 1, 32)
    let rp1 = rowpixels.wrapping_add(1);
    let mut nruns = (crate::strip::howmany_32(rp1, 32) as u64 * 32) as u32;
    if needs_ref {
        nruns = safe_mul(nruns, 2);
    }
    if nruns == 0 || safe_mul(nruns, 2) == 0 {
        t.err(&t.name.clone(), format!("Row pixels integer overflow (rowpixels {})", rowpixels));
        return false;
    }
    if !t.check_malloc(safe_mul(nruns, 2) as u64, 4, "for Group 3/4 run arrays") {
        return false;
    }
    let f = &mut t.codec_state.fax;
    f.rowbytes = rowbytes;
    f.rowpixels = rowpixels;
    f.nruns = nruns as usize;
    f.runs = vec![0u32; nruns as usize * 2 + 4];
    f.cur = 0;
    f.has_ref = needs_ref;
    f.refb = if needs_ref { nruns as usize } else { 0 };
    true
}

fn safe_mul(v: u32, m: u32) -> u32 {
    match v.checked_mul(m) {
        Some(x) if m != 0 => x,
        _ => 0,
    }
}

/// `Fax3PreDecode`.
pub(crate) fn pre_decode(t: &mut Tiff) -> bool {
    let rev = t.dir.fillorder != FILLORDER_LSB2MSB as u16;
    let f = &mut t.codec_state.fax;
    f.bit = 0;
    f.data = 0;
    f.eolcnt = 0;
    f.eof_reached = 0;
    f.eol_reached = 0;
    f.unexpected_reached = 0;
    f.reversed = rev;
    f.cur = 0;
    if f.has_ref {
        f.refb = f.nruns;
        let rp = f.rowpixels;
        let rb = f.refb;
        f.runs[rb] = rp;
        f.runs[rb + 1] = 0;
    }
    f.line = 0;
    true
}

/// `_TIFFFax3fillruns`.
fn fillruns(buf: &mut [u8], runs: &mut [u32], erun: usize, lastx: u32) {
    const FILLMASKS: [u8; 9] = [0x00, 0x80, 0xc0, 0xe0, 0xf0, 0xf8, 0xfc, 0xfe, 0xff];
    let mut erun = erun;
    if erun & 1 != 0 {
        runs[erun] = 0;
        erun += 1;
    }
    let mut x: u32 = 0;
    let mut r = 0usize;
    while r < erun {
        let mut run = runs[r];
        if x.wrapping_add(run) > lastx || run > lastx {
            run = lastx.wrapping_sub(x);
            runs[r] = run;
        }
        if run != 0 {
            let mut cp = (x >> 3) as usize;
            let bx = x & 7;
            if run > 8 - bx {
                if bx != 0 {
                    buf[cp] &= (0xffu32 << (8 - bx)) as u8;
                    cp += 1;
                    run -= 8 - bx;
                }
                let n = (run >> 3) as usize;
                if n != 0 {
                    for b in &mut buf[cp..cp + n] {
                        *b = 0;
                    }
                    cp += n;
                    run &= 7;
                }
                if run != 0 {
                    buf[cp] &= (0xffu32 >> run) as u8;
                }
            } else {
                buf[cp] &= !(FILLMASKS[run as usize] >> bx);
            }
            x = x.wrapping_add(runs[r]);
        }
        run = runs[r + 1];
        if x.wrapping_add(run) > lastx || run > lastx {
            run = lastx.wrapping_sub(x);
            runs[r + 1] = run;
        }
        if run != 0 {
            let mut cp = (x >> 3) as usize;
            let bx = x & 7;
            if run > 8 - bx {
                if bx != 0 {
                    buf[cp] |= (0xffu32 >> bx) as u8;
                    cp += 1;
                    run -= 8 - bx;
                }
                let n = (run >> 3) as usize;
                if n != 0 {
                    for b in &mut buf[cp..cp + n] {
                        *b = 0xff;
                    }
                    cp += n;
                    run &= 7;
                }
                if run != 0 {
                    buf[cp] = ((buf[cp] as u32 | (0xff00u32 >> run)) & 0xff) as u8;
                }
            } else {
                buf[cp] |= FILLMASKS[run as usize] >> bx;
            }
            x = x.wrapping_add(runs[r + 1]);
        }
        r += 2;
    }
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum Flow {
    Ok,
    /// Jump to the caller's end-of-data label.
    Eof,
    /// `return (-1)` without saving the decoder state.
    Fatal,
}

struct Dec<'a, 'b> {
    t: &'a Tiff<'b>,
    raw: &'a [u8],
    f: &'a mut FaxState,
    cp: usize,
    ep: usize,
    bitacc: u32,
    bits: i32,
    eolcnt: i32,
    a0: i32,
    lastx: i32,
    runlength: i32,
    pa: usize,
    thisrun: usize,
    pb: usize,
    b1: i32,
    module: &'static str,
}

impl<'a, 'b> Dec<'a, 'b> {
    fn new(t: &'a Tiff<'b>, raw: &'a [u8], f: &'a mut FaxState, module: &'static str) -> Self {
        let lastx = f.rowpixels as i32;
        let mut d = Dec {
            t,
            raw,
            f,
            cp: 0,
            ep: 0,
            bitacc: 0,
            bits: 0,
            eolcnt: 0,
            a0: 0,
            lastx,
            runlength: 0,
            pa: 0,
            thisrun: 0,
            pb: 0,
            b1: 0,
            module,
        };
        d.cache_state();
        d
    }
    fn cache_state(&mut self) {
        self.bitacc = self.f.data;
        self.bits = self.f.bit;
        self.eolcnt = self.f.eolcnt;
        self.cp = self.t.rawcp;
        self.ep = self.cp + self.t.rawcc.max(0) as usize;
    }
    fn tile_or_strip(&self) -> (&'static str, u32) {
        if self.t.is_tiled() {
            ("tile", self.t.dir.curtile)
        } else {
            ("strip", self.t.dir.curstrip)
        }
    }
    fn eod(&self) -> bool {
        self.cp >= self.ep
    }
    fn bitmap(&self, b: u8) -> u32 {
        (if self.f.reversed { b.reverse_bits() } else { b }) as u32
    }
    fn fetch(&mut self) {
        let b = self.raw.get(self.cp).copied().unwrap_or(0);
        self.bitacc |= self.bitmap(b) << (self.bits as u32 & 31);
        self.cp += 1;
        self.bits += 8;
    }
    /// `NeedBits8`; false means "goto eoflab".
    fn need8(&mut self, n: i32) -> bool {
        if self.bits < n {
            if self.eod() {
                if self.bits == 0 {
                    return false;
                }
                self.bits = n;
            } else {
                self.fetch();
            }
        }
        true
    }
    /// `NeedBits16`.
    fn need16(&mut self, n: i32) -> bool {
        if self.bits < n {
            if self.eod() {
                if self.bits == 0 {
                    return false;
                }
                self.bits = n;
            } else {
                self.fetch();
                if self.bits < n {
                    if self.eod() {
                        self.bits = n;
                    } else {
                        self.fetch();
                    }
                }
            }
        }
        true
    }
    fn get_bits(&self, n: i32) -> u32 {
        self.bitacc & ((1u32 << n) - 1)
    }
    fn clr_bits(&mut self, n: i32) {
        self.bits -= n;
        self.bitacc >>= n;
    }
    fn lookup8(&mut self, wid: i32, tab: &'static [(u8, u8, u32)]) -> Option<(u8, u8, u32)> {
        if !self.need8(wid) {
            return None;
        }
        let e = tab[self.get_bits(wid) as usize];
        self.clr_bits(e.1 as i32);
        Some(e)
    }
    fn lookup16(&mut self, wid: i32, tab: &'static [(u8, u8, u32)]) -> Option<(u8, u8, u32)> {
        if !self.need16(wid) {
            return None;
        }
        let e = tab[self.get_bits(wid) as usize];
        self.clr_bits(e.1 as i32);
        Some(e)
    }

    fn buffer_overflow(&self) {
        let (what, n) = self.tile_or_strip();
        self.t.err(self.module, format!("Buffer overflow at line {} of {} {}", self.f.line, what, n));
    }

    fn set_value(&mut self, x: u32) -> Flow {
        if self.pa >= self.thisrun + self.f.nruns {
            self.buffer_overflow();
            return Flow::Fatal;
        }
        let v = (self.runlength as u32).wrapping_add(x);
        self.f.runs[self.pa] = v;
        self.pa += 1;
        self.a0 = self.a0.wrapping_add(x as i32);
        self.runlength = 0;
        Flow::Ok
    }

    fn unexpected(&mut self) {
        let (what, n) = self.tile_or_strip();
        self.t.err(
            self.module,
            format!("Bad code word at line {} of {} {} (x {})", self.f.line as u32, what, n, self.a0 as u32),
        );
        self.f.unexpected_reached += 1;
    }
    fn badlength(&mut self) {
        let (what, n) = self.tile_or_strip();
        let a0 = self.a0 as u32;
        let lastx = self.lastx as u32;
        self.t.warn(
            self.module,
            format!(
                "{} at line {} of {} {} (got {}, expected {})",
                if a0 < lastx { "Premature EOL" } else { "Line length mismatch" },
                self.f.line as u32,
                what,
                n,
                a0,
                lastx
            ),
        );
        self.f.eol_reached += 1;
    }
    fn premature_eof(&mut self) {
        let (what, n) = self.tile_or_strip();
        self.t.warn(
            self.module,
            format!("Premature EOF at line {} of {} {} (x {})", self.f.line as u32, what, n, self.a0 as u32),
        );
        self.f.eof_reached += 1;
    }
    fn extension(&self) {
        let (what, n) = self.tile_or_strip();
        self.t.err(
            self.module,
            format!(
                "Uncompressed data (not supported) at line {} of {} {} (x {})",
                self.f.line as u32, what, n, self.a0 as u32
            ),
        );
    }
    fn try_g3_without_eol(&self) {
        let (what, n) = self.tile_or_strip();
        self.t.warn(
            self.module,
            format!(
                "Try to decode (read) fax Group 3 data without EOL at line {} of {} {} (x {}). Please check result",
                self.f.line as u32, what, n, self.a0 as u32
            ),
        );
    }

    /// `CLEANUP_RUNS`.
    fn cleanup_runs(&mut self) -> Flow {
        if self.runlength != 0 && self.set_value(0) == Flow::Fatal {
            return Flow::Fatal;
        }
        if self.a0 != self.lastx {
            self.badlength();
            while self.a0 > self.lastx && self.pa > self.thisrun {
                self.pa -= 1;
                self.a0 = self.a0.wrapping_sub(self.f.runs[self.pa] as i32);
            }
            if self.a0 < self.lastx {
                if self.a0 < 0 {
                    self.a0 = 0;
                }
                if (self.pa - self.thisrun) & 1 != 0 && self.set_value(0) == Flow::Fatal {
                    return Flow::Fatal;
                }
                if self.set_value((self.lastx - self.a0) as u32) == Flow::Fatal {
                    return Flow::Fatal;
                }
            } else if self.a0 > self.lastx {
                if self.set_value(self.lastx as u32) == Flow::Fatal {
                    return Flow::Fatal;
                }
                if self.set_value(0) == Flow::Fatal {
                    return Flow::Fatal;
                }
            }
        }
        Flow::Ok
    }

    /// `SYNC_EOL`. Returns `Ok` to continue, `Eof` for the eof label,
    /// `Fatal` never; the retry request is reported through `retry`.
    fn sync_eol(&mut self, retry: &mut bool) -> Flow {
        if self.f.mode & FAXMODE_NOEOL == 0 {
            if self.eolcnt == 0 {
                loop {
                    if !self.need16(11) {
                        return Flow::Eof;
                    }
                    if self.get_bits(11) == 0 {
                        break;
                    }
                    self.clr_bits(1);
                }
            }
            let mut no_eol = false;
            loop {
                if !self.need8(8) {
                    no_eol = true;
                    break;
                }
                if self.get_bits(8) != 0 {
                    break;
                }
                self.clr_bits(8);
            }
            if no_eol {
                self.f.mode |= FAXMODE_NOEOL;
                self.try_g3_without_eol();
                *retry = true;
                return Flow::Ok;
            }
            while self.get_bits(1) == 0 {
                self.clr_bits(1);
            }
            self.clr_bits(1);
            self.eolcnt = 0;
        }
        Flow::Ok
    }

    /// `EXPAND1D`.
    fn expand1d(&mut self) -> Flow {
        // 0 = done1d, 1 = eof1d
        let exit = 'x: loop {
            loop {
                let e = match self.lookup16(12, &WHITE_TABLE) {
                    Some(e) => e,
                    None => break 'x 1,
                };
                match e.0 {
                    S_EOL => {
                        self.eolcnt = 1;
                        break 'x 0;
                    }
                    S_TERMW => {
                        if self.set_value(e.2) == Flow::Fatal {
                            return Flow::Fatal;
                        }
                        break;
                    }
                    S_MAKEUPW | S_MAKEUP => {
                        self.a0 = self.a0.wrapping_add(e.2 as i32);
                        self.runlength = self.runlength.wrapping_add(e.2 as i32);
                    }
                    _ => {
                        self.unexpected();
                        break 'x 0;
                    }
                }
            }
            if self.a0 >= self.lastx {
                break 'x 0;
            }
            loop {
                let e = match self.lookup16(13, &BLACK_TABLE) {
                    Some(e) => e,
                    None => break 'x 1,
                };
                match e.0 {
                    S_EOL => {
                        self.eolcnt = 1;
                        break 'x 0;
                    }
                    S_TERMB => {
                        if self.set_value(e.2) == Flow::Fatal {
                            return Flow::Fatal;
                        }
                        break;
                    }
                    S_MAKEUPB | S_MAKEUP => {
                        self.a0 = self.a0.wrapping_add(e.2 as i32);
                        self.runlength = self.runlength.wrapping_add(e.2 as i32);
                    }
                    _ => {
                        self.unexpected();
                        break 'x 0;
                    }
                }
            }
            if self.a0 >= self.lastx {
                break 'x 0;
            }
            if self.f.runs[self.pa - 1] == 0 && self.f.runs[self.pa - 2] == 0 {
                self.pa -= 2;
            }
        };
        if exit == 1 {
            self.premature_eof();
            if self.cleanup_runs() == Flow::Fatal {
                return Flow::Fatal;
            }
            return Flow::Eof;
        }
        if self.cleanup_runs() == Flow::Fatal {
            return Flow::Fatal;
        }
        Flow::Ok
    }

    fn pb_overflow_check(&self, extra: usize) -> bool {
        // pb + extra >= refruns + nruns
        self.pb + extra >= self.f.refb + self.f.nruns
    }

    /// `CHECK_b1`.
    fn check_b1(&mut self) -> Flow {
        if self.pa != self.thisrun {
            while self.b1 <= self.a0 && self.b1 < self.lastx {
                if self.pb_overflow_check(1) {
                    self.buffer_overflow();
                    return Flow::Fatal;
                }
                let s = self.f.runs[self.pb].wrapping_add(self.f.runs[self.pb + 1]);
                self.b1 = self.b1.wrapping_add(s as i32);
                self.pb += 2;
            }
        }
        Flow::Ok
    }

    /// `EXPAND2D`.
    fn expand2d(&mut self) -> Flow {
        // result: 0 = eol2d, 1 = eof2d
        let exit = 'x: {
            while self.a0 < self.lastx {
                if self.pa >= self.thisrun + self.f.nruns {
                    self.buffer_overflow();
                    return Flow::Fatal;
                }
                let e = match self.lookup8(7, &MAIN_TABLE) {
                    Some(e) => e,
                    None => break 'x 1,
                };
                // 0 = fallthrough to next loop iteration, 2 = badMain2d, 3 = badBlack, 4 = badWhite
                let mut bad = 0;
                match e.0 {
                    S_PASS => {
                        if self.check_b1() == Flow::Fatal {
                            return Flow::Fatal;
                        }
                        if self.pb_overflow_check(1) {
                            self.buffer_overflow();
                            return Flow::Fatal;
                        }
                        self.b1 = self.b1.wrapping_add(self.f.runs[self.pb] as i32);
                        self.pb += 1;
                        self.runlength = (self.runlength as u32).wrapping_add(self.b1.wrapping_sub(self.a0) as u32) as i32;
                        self.a0 = self.b1;
                        self.b1 = self.b1.wrapping_add(self.f.runs[self.pb] as i32);
                        self.pb += 1;
                    }
                    S_HORIZ => {
                        let black_first = (self.pa - self.thisrun) & 1 != 0;
                        // two runs
                        let mut first_black = black_first;
                        'h: for _ in 0..2 {
                            loop {
                                let (tab, wid): (&'static [(u8, u8, u32)], i32) =
                                    if first_black { (&BLACK_TABLE, 13) } else { (&WHITE_TABLE, 12) };
                                let ee = match self.lookup16(wid, tab) {
                                    Some(ee) => ee,
                                    None => break 'x 1,
                                };
                                let (term, mk) = if first_black { (S_TERMB, S_MAKEUPB) } else { (S_TERMW, S_MAKEUPW) };
                                if ee.0 == term {
                                    if self.set_value(ee.2) == Flow::Fatal {
                                        return Flow::Fatal;
                                    }
                                    break;
                                } else if ee.0 == mk || ee.0 == S_MAKEUP {
                                    self.a0 = self.a0.wrapping_add(ee.2 as i32);
                                    self.runlength = (self.runlength as u32).wrapping_add(ee.2) as i32;
                                } else {
                                    bad = if first_black { 3 } else { 4 };
                                    break 'h;
                                }
                            }
                            first_black = !first_black;
                        }
                        if bad == 0 && self.check_b1() == Flow::Fatal {
                            return Flow::Fatal;
                        }
                    }
                    S_V0 => {
                        if self.check_b1() == Flow::Fatal {
                            return Flow::Fatal;
                        }
                        if self.set_value(self.b1.wrapping_sub(self.a0) as u32) == Flow::Fatal {
                            return Flow::Fatal;
                        }
                        if self.pb_overflow_check(0) {
                            self.buffer_overflow();
                            return Flow::Fatal;
                        }
                        self.b1 = self.b1.wrapping_add(self.f.runs[self.pb] as i32);
                        self.pb += 1;
                    }
                    S_VR => {
                        if self.check_b1() == Flow::Fatal {
                            return Flow::Fatal;
                        }
                        let v = (self.b1.wrapping_sub(self.a0) as u32).wrapping_add(e.2) as i32;
                        if self.set_value(v as u32) == Flow::Fatal {
                            return Flow::Fatal;
                        }
                        if self.pb_overflow_check(0) {
                            self.buffer_overflow();
                            return Flow::Fatal;
                        }
                        self.b1 = self.b1.wrapping_add(self.f.runs[self.pb] as i32);
                        self.pb += 1;
                    }
                    S_VL => {
                        if self.check_b1() == Flow::Fatal {
                            return Flow::Fatal;
                        }
                        if self.b1 < (self.a0 as u32).wrapping_add(e.2) as i32 {
                            self.unexpected();
                            break 'x 0;
                        }
                        let v = (self.b1.wrapping_sub(self.a0) as u32).wrapping_sub(e.2) as i32;
                        if self.set_value(v as u32) == Flow::Fatal {
                            return Flow::Fatal;
                        }
                        self.pb -= 1;
                        self.b1 = self.b1.wrapping_sub(self.f.runs[self.pb] as i32);
                    }
                    S_EXT => {
                        self.f.runs[self.pa] = (self.lastx.wrapping_sub(self.a0)) as u32;
                        self.pa += 1;
                        self.extension();
                        break 'x 0;
                    }
                    S_EOL => {
                        self.f.runs[self.pa] = (self.lastx.wrapping_sub(self.a0)) as u32;
                        self.pa += 1;
                        if !self.need8(4) {
                            break 'x 1;
                        }
                        if self.get_bits(4) != 0 {
                            self.unexpected();
                        }
                        self.clr_bits(4);
                        self.eolcnt = 1;
                        break 'x 0;
                    }
                    _ => bad = 2,
                }
                if bad != 0 {
                    self.unexpected();
                    break 'x 0;
                }
            }
            if self.runlength != 0 {
                if self.runlength.wrapping_add(self.a0) < self.lastx {
                    if !self.need8(1) {
                        break 'x 1;
                    }
                    if self.get_bits(1) == 0 {
                        // goto badMain2d
                        self.unexpected();
                        break 'x 0;
                    }
                    self.clr_bits(1);
                }
                if self.set_value(0) == Flow::Fatal {
                    return Flow::Fatal;
                }
            }
            0
        };
        if exit == 1 {
            self.premature_eof();
            if self.cleanup_runs() == Flow::Fatal {
                return Flow::Fatal;
            }
            return Flow::Eof;
        }
        if self.cleanup_runs() == Flow::Fatal {
            return Flow::Fatal;
        }
        Flow::Ok
    }

    fn uncache_state(&mut self, t_rawcp: &mut usize, t_rawcc: &mut i64) {
        self.f.bit = self.bits;
        self.f.data = self.bitacc;
        self.f.eolcnt = self.eolcnt;
        *t_rawcc -= (self.cp as i64) - (*t_rawcp as i64);
        *t_rawcp = self.cp;
    }

    fn fill_row(&mut self, buf: &mut [u8]) {
        let (a, b) = (self.thisrun, self.pa);
        let lastx = self.lastx as u32;
        let runs = &mut self.f.runs[a..];
        fillruns(buf, runs, b - a, lastx);
    }
}

fn check_reached_counters(t: &Tiff, module: &str, f: &FaxState) -> bool {
    let w = if t.is_tiled() { "tile" } else { "strip" };
    if f.eof_reached >= EOF_REACHED_COUNT_THRESHOLD {
        t.err(module, format!("End of file (EOF) has already been reached {} times within that {}.", f.eof_reached, w));
        return true;
    }
    if f.eol_reached >= EOF_REACHED_COUNT_THRESHOLD {
        t.err(
            module,
            format!("Bad line length (EOL) has already been reached {} times within that {}", f.eol_reached, w),
        );
        return true;
    }
    if f.unexpected_reached >= EOF_REACHED_COUNT_THRESHOLD {
        t.err(
            module,
            format!("Bad code word (unexpected) has already been reached {} times within that {}", f.unexpected_reached, w),
        );
        return true;
    }
    false
}

/// Which fax decoder `tif_decodestrip` currently points to.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum FaxDecoder {
    D1,
    D2,
    G4,
    Rle,
}

/// Runs one of the fax decoders. Returns 1 or -1 like libtiff.
pub(crate) fn decode(t: &mut Tiff, which: FaxDecoder, buf: &mut [u8], occ0: i64) -> i32 {
    let module = match which {
        FaxDecoder::D1 => "Fax3Decode1D",
        FaxDecoder::D2 => "Fax3Decode2D",
        FaxDecoder::G4 => "Fax4Decode",
        FaxDecoder::Rle => "Fax3DecodeRLE",
    };
    let mut f = std::mem::take(&mut t.codec_state.fax);
    let raw = std::mem::take(&mut t.rawdata);
    let mut rawcp = t.rawcp;
    let mut rawcc = t.rawcc;
    let rc = decode_inner(t, which, module, &raw, &mut f, buf, occ0, &mut rawcp, &mut rawcc);
    t.rawdata = raw;
    t.codec_state.fax = f;
    t.rawcp = rawcp;
    t.rawcc = rawcc;
    rc
}

#[allow(clippy::too_many_arguments)]
fn decode_inner(
    t: &Tiff,
    which: FaxDecoder,
    module: &'static str,
    raw: &[u8],
    f: &mut FaxState,
    buf: &mut [u8],
    occ0: i64,
    rawcp: &mut usize,
    rawcc: &mut i64,
) -> i32 {
    if f.rowbytes == 0 || occ0 % f.rowbytes != 0 {
        t.err(module, "Fractional scanlines cannot be read".into());
        return -1;
    }
    if check_reached_counters(t, module, f) {
        return -1;
    }
    // The decoder state is cached from `t.rawcp`/`t.rawcc`; Dec::new reads them from t.
    // Because uncache writes back into locals, reflect the local values into a view.
    let rowbytes = f.rowbytes as usize;
    let mut occ = occ0;
    let mut bufpos = 0usize;
    let start_line = f.line;
    let mode_rle = f.mode;
    // Dec holds `t` immutably, which still carries the entry rawcp/rawcc.
    let mut d = Dec::new(t, raw, f, module);
    match which {
        FaxDecoder::D1 => {
            'retry: loop {
                d.cache_state();
                d.thisrun = d.f.cur;
                while occ > 0 {
                    d.a0 = 0;
                    d.runlength = 0;
                    d.pa = d.thisrun;
                    let mut retry = false;
                    let fl = d.sync_eol(&mut retry);
                    if retry {
                        continue 'retry;
                    }
                    let mut res = fl;
                    if res == Flow::Eof {
                        // EOF1D: CLEANUP_RUNS then EOF1Da
                        res = d.cleanup_runs();
                        if res == Flow::Fatal {
                            return -1;
                        }
                        res = Flow::Eof;
                    } else {
                        res = d.expand1d();
                        if res == Flow::Fatal {
                            return -1;
                        }
                    }
                    if res == Flow::Eof {
                        d.fill_row(&mut buf[bufpos..]);
                        d.uncache_state(rawcp, rawcc);
                        return -1;
                    }
                    d.fill_row(&mut buf[bufpos..]);
                    bufpos += rowbytes;
                    occ -= rowbytes as i64;
                    d.f.line += 1;
                }
                d.uncache_state(rawcp, rawcc);
                return 1;
            }
        }
        FaxDecoder::D2 => {
            'retry2: loop {
                d.cache_state();
                while occ > 0 {
                    d.a0 = 0;
                    d.runlength = 0;
                    d.thisrun = d.f.cur;
                    d.pa = d.thisrun;
                    let mut retry = false;
                    let mut res = d.sync_eol(&mut retry);
                    if retry {
                        continue 'retry2;
                    }
                    let mut eof_label = res == Flow::Eof; // EOF2D
                    if !eof_label && !d.need8(1) {
                        eof_label = true;
                    }
                    if eof_label {
                        res = d.cleanup_runs();
                        if res == Flow::Fatal {
                            return -1;
                        }
                        d.fill_row(&mut buf[bufpos..]);
                        d.uncache_state(rawcp, rawcc);
                        return -1;
                    }
                    let is1d = d.get_bits(1);
                    d.clr_bits(1);
                    d.pb = d.f.refb;
                    d.b1 = d.f.runs[d.pb] as i32;
                    d.pb += 1;
                    res = if is1d != 0 { d.expand1d() } else { d.expand2d() };
                    if res == Flow::Fatal {
                        return -1;
                    }
                    d.fill_row(&mut buf[bufpos..]);
                    if res == Flow::Eof {
                        d.uncache_state(rawcp, rawcc);
                        return -1;
                    }
                    if d.pa < d.thisrun + d.f.nruns && d.set_value(0) == Flow::Fatal {
                        return -1;
                    }
                    std::mem::swap(&mut d.f.cur, &mut d.f.refb);
                    bufpos += rowbytes;
                    occ -= rowbytes as i64;
                    d.f.line += 1;
                }
                d.uncache_state(rawcp, rawcc);
                return 1;
            }
        }
        FaxDecoder::G4 => {
            while occ > 0 {
                d.a0 = 0;
                d.runlength = 0;
                d.thisrun = d.f.cur;
                d.pa = d.thisrun;
                d.pb = d.f.refb;
                d.b1 = d.f.runs[d.pb] as i32;
                d.pb += 1;
                let res = d.expand2d();
                if res == Flow::Fatal {
                    return -1;
                }
                let goto_eofg4 = res == Flow::Eof || d.eolcnt != 0;
                if !goto_eofg4 {
                    if ((d.lastx + 7) >> 3) as i64 > occ {
                        t.err(module, format!("Buffer overrun detected : {} bytes available, {} bits needed", occ, d.lastx));
                        return -1;
                    }
                    d.fill_row(&mut buf[bufpos..]);
                    if d.set_value(0) == Flow::Fatal {
                        return -1;
                    }
                    std::mem::swap(&mut d.f.cur, &mut d.f.refb);
                    bufpos += rowbytes;
                    occ -= rowbytes as i64;
                    d.f.line += 1;
                    continue;
                }
                // EOFG4
                let _ = d.need16(13);
                d.clr_bits(13);
                if ((d.lastx + 7) >> 3) as i64 > occ {
                    t.err(module, format!("Buffer overrun detected : {} bytes available, {} bits needed", occ, d.lastx));
                    return -1;
                }
                d.fill_row(&mut buf[bufpos..]);
                d.uncache_state(rawcp, rawcc);
                return if d.f.line != start_line { 1 } else { -1 };
            }
            d.uncache_state(rawcp, rawcc);
            1
        }
        FaxDecoder::Rle => {
            d.thisrun = d.f.cur;
            while occ > 0 {
                d.a0 = 0;
                d.runlength = 0;
                d.pa = d.thisrun;
                let res = d.expand1d();
                if res == Flow::Fatal {
                    return -1;
                }
                d.fill_row(&mut buf[bufpos..]);
                if res == Flow::Eof {
                    d.uncache_state(rawcp, rawcc);
                    return -1;
                }
                if mode_rle & FAXMODE_BYTEALIGN != 0 {
                    let n = d.bits - (d.bits & !7);
                    d.clr_bits(n);
                } else if mode_rle & FAXMODE_WORDALIGN != 0 {
                    let n = d.bits - (d.bits & !15);
                    d.clr_bits(n);
                    if d.bits == 0 && d.cp & 1 != 0 {
                        d.cp += 1;
                    }
                }
                bufpos += rowbytes;
                occ -= rowbytes as i64;
                d.f.line += 1;
            }
            d.uncache_state(rawcp, rawcc);
            1
        }
    }
}
