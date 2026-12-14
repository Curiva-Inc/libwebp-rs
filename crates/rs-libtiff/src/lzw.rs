//! `tif_lzw.c`: LZW decoding (including the old-style "compat" bit order).
use crate::tiff::*;

const BITS_MIN: i64 = 9;
const BITS_MAX: i64 = 12;
const CODE_CLEAR: i32 = 256;
const CODE_EOI: i32 = 257;
const CODE_FIRST: i32 = 258;
const CSIZE: usize = (((1 << BITS_MAX) - 1) + 1024) as usize;

fn maxcode(n: i64) -> i64 {
    (1 << n) - 1
}

const NONE: i32 = -1;

#[derive(Clone, Copy)]
struct CodeEnt {
    next: i32,
    length: u16,
    firstchar: u8,
    value: u8,
    repeated: bool,
}

const ZERO_ENT: CodeEnt = CodeEnt { next: NONE, length: 0, firstchar: 0, value: 0, repeated: false };

pub(crate) struct Lzw {
    tab: Vec<CodeEnt>,
    nbits: i64,
    maxcode: i64,
    nextdata: u64,
    nextbits: i64,
    nbitsmask: i64,
    restart: i64,
    bitsleft: u64,
    old_rawcc: i64,
    /// `sp->dec_decode`: None, or Some(compat).
    dec_decode: Option<bool>,
    codep: i32,
    oldcodep: i32,
    free_entp: i32,
    maxcodep: i32,
    read_error: bool,
    /// What `tif_decodestrip` points to: false = LZWDecode, true = LZWDecodeCompat.
    pub tif_decode_compat: bool,
    pub table_ready: bool,
}

impl Default for Lzw {
    fn default() -> Self {
        Lzw {
            tab: Vec::new(),
            nbits: 0,
            maxcode: 0,
            nextdata: 0,
            nextbits: 0,
            nbitsmask: 0,
            restart: 0,
            bitsleft: 0,
            old_rawcc: 0,
            dec_decode: None,
            codep: 0,
            oldcodep: 0,
            free_entp: 0,
            maxcodep: 0,
            read_error: false,
            tif_decode_compat: false,
            table_ready: false,
        }
    }
}

/// `LZWSetupDecode` (the allocation part).
pub(crate) fn setup_decode(t: &mut Tiff) -> bool {
    let s = &mut t.codec_state.lzw;
    if !s.table_ready {
        let mut tab = vec![ZERO_ENT; CSIZE];
        for (code, e) in tab.iter_mut().enumerate().take(256) {
            e.firstchar = code as u8;
            e.value = code as u8;
            e.repeated = true;
            e.length = 1;
            e.next = NONE;
        }
        s.tab = tab;
        s.table_ready = true;
    }
    true
}

/// `LZWPreDecode`.
pub(crate) fn pre_decode(t: &mut Tiff) -> bool {
    if !t.codec_state.lzw.table_ready {
        let _ = crate::codecs::setup_decode_inner(t);
        if !t.codec_state.lzw.table_ready {
            return false;
        }
    }
    let old_style = t.rawcc >= 2 && t.rawdata[0] == 0 && (t.rawdata[1] & 0x1) != 0;
    if old_style {
        if t.codec_state.lzw.dec_decode.is_none() {
            t.warn("LZWPreDecode", "Old-style LZW codes, convert file".into());
            t.codec_state.lzw.tif_decode_compat = true;
            let _ = crate::codecs::setup_decode_inner(t);
            t.codec_state.lzw.dec_decode = Some(true);
        }
        t.codec_state.lzw.maxcode = maxcode(BITS_MIN);
    } else {
        t.codec_state.lzw.maxcode = maxcode(BITS_MIN) - 1;
        t.codec_state.lzw.dec_decode = Some(false);
    }
    let s = &mut t.codec_state.lzw;
    s.nbits = BITS_MIN;
    s.nextbits = 0;
    s.nextdata = 0;
    s.restart = 0;
    s.nbitsmask = maxcode(BITS_MIN);
    s.bitsleft = 0;
    s.old_rawcc = 0;
    s.free_entp = -1;
    s.oldcodep = 0;
    s.maxcodep = (s.nbitsmask - 1) as i32;
    s.read_error = false;
    true
}

fn ent(tab: &[CodeEnt], i: i32) -> CodeEnt {
    if i < 0 {
        ZERO_ENT
    } else {
        tab[(i as usize).min(tab.len() - 1)]
    }
}

pub(crate) fn decode(t: &mut Tiff, buf: &mut [u8], occ0: i64) -> i32 {
    if t.codec_state.lzw.tif_decode_compat {
        decode_compat(t, buf, occ0)
    } else {
        decode_normal(t, buf, occ0)
    }
}

/// The `GetNextCodeLZW` macro; `Err(())` stands for `goto no_eoi`.
struct Bits {
    nbits: i64,
    nextbits: i64,
    nextdata: u64,
    nbitsmask: i64,
    bitsleft: u64,
    bp: usize,
}

impl Bits {
    fn next(&mut self, raw: &[u8]) -> Result<u32, ()> {
        self.nextbits -= self.nbits;
        if self.nextbits < 0 {
            if self.bitsleft >= 64 {
                let codetmp = (self.nextdata << ((-self.nextbits) as u32)) as u32;
                self.nextdata = u64::from_be_bytes(raw[self.bp..self.bp + 8].try_into().unwrap());
                self.bp += 8;
                self.nextbits += 64;
                self.bitsleft -= 64;
                let code = ((codetmp as u64 | (self.nextdata >> (self.nextbits as u32))) & self.nbitsmask as u64) as u32;
                return Ok(code);
            } else {
                if self.bitsleft < 8 {
                    return Err(());
                }
                self.nextdata = (self.nextdata << 8) | raw[self.bp] as u64;
                self.bp += 1;
                self.nextbits += 8;
                self.bitsleft -= 8;
                if self.nextbits < 0 {
                    if self.bitsleft < 8 {
                        return Err(());
                    }
                    self.nextdata = (self.nextdata << 8) | raw[self.bp] as u64;
                    self.bp += 1;
                    self.nextbits += 8;
                    self.bitsleft -= 8;
                }
            }
        }
        Ok(((self.nextdata >> (self.nextbits as u32)) & self.nbitsmask as u64) as u32)
    }
}

enum Exit {
    AfterLoop,
    TooShort,
    NoEoi,
    ErrorCode,
}

fn decode_normal(t: &mut Tiff, out: &mut [u8], occ0: i64) -> i32 {
    let module = "LZWDecode";
    let mut s = std::mem::take(&mut t.codec_state.lzw);
    let raw = std::mem::take(&mut t.rawdata);
    let r = decode_normal_inner(t, &mut s, &raw, out, occ0, module);
    t.rawdata = raw;
    t.codec_state.lzw = s;
    r
}

fn decode_normal_inner(t: &mut Tiff, sp: &mut Lzw, raw: &[u8], out: &mut [u8], occ0: i64, module: &str) -> i32 {
    let mut op = 0usize;
    let mut occ = occ0;
    if sp.read_error {
        for b in out[..occ as usize].iter_mut() {
            *b = 0;
        }
        t.err(
            module,
            format!("LZWDecode: Scanline {} cannot be read due to previous error", t.dir.row),
        );
        return 0;
    }
    if sp.restart != 0 {
        let mut codep = sp.codep;
        let mut residue = ent(&sp.tab, codep).length as i64 - sp.restart;
        if residue > occ {
            sp.restart += occ;
            loop {
                codep = ent(&sp.tab, codep).next;
                residue -= 1;
                if !(residue > occ && codep != NONE) {
                    break;
                }
            }
            if codep != NONE {
                let mut tp = op + occ as usize;
                loop {
                    tp -= 1;
                    out[tp] = ent(&sp.tab, codep).value;
                    codep = ent(&sp.tab, codep).next;
                    occ -= 1;
                    if !(occ != 0 && codep != NONE) {
                        break;
                    }
                }
            }
            return 1;
        }
        op += residue as usize;
        occ -= residue;
        let mut tp = op;
        loop {
            tp -= 1;
            out[tp] = ent(&sp.tab, codep).value;
            codep = ent(&sp.tab, codep).next;
            residue -= 1;
            if !(residue != 0 && codep != NONE) {
                break;
            }
        }
        sp.restart = 0;
    }
    let mut bits = Bits {
        nbits: sp.nbits,
        nextbits: sp.nextbits,
        nextdata: sp.nextdata,
        nbitsmask: sp.nbitsmask,
        bitsleft: sp.bitsleft.wrapping_add(((t.rawcc - sp.old_rawcc) as u64) << 3),
        bp: t.rawcp,
    };
    let mut oldcodep = sp.oldcodep;
    let mut free_entp = sp.free_entp;
    let mut maxcodep = sp.maxcodep;
    let mut codep: i32 = 0;
    let tab = &mut sp.tab;

    let exit = 'main: loop {
        if occ == 0 {
            break Exit::AfterLoop;
        }
        let code = match bits.next(raw) {
            Ok(c) => c as i32,
            Err(()) => break Exit::NoEoi,
        };
        codep = code;
        if code >= CODE_FIRST {
            // code_above_or_equal_to_258
            if codep >= free_entp {
                if codep != free_entp {
                    break Exit::ErrorCode;
                }
                let v = tab[oldcodep as usize].firstchar;
                tab[free_entp as usize].value = v;
            } else {
                let v = tab[codep as usize].firstchar;
                tab[free_entp as usize].value = v;
            }
            let old = tab[oldcodep as usize];
            let fe = free_entp as usize;
            tab[fe].repeated = old.repeated & (old.value == tab[fe].value);
            tab[fe].next = oldcodep;
            tab[fe].firstchar = old.firstchar;
            tab[fe].length = old.length.wrapping_add(1);
            free_entp += 1;
            if free_entp > maxcodep {
                bits.nbits += 1;
                if bits.nbits > BITS_MAX {
                    bits.nbits = BITS_MAX;
                }
                bits.nbitsmask = maxcode(bits.nbits);
                maxcodep = (bits.nbitsmask - 1) as i32;
                if free_entp as usize >= CSIZE {
                    free_entp = -1;
                }
            }
            oldcodep = codep;
            let c = tab[codep as usize];
            let len = c.length as i64;
            if len < 3 {
                if occ <= 2 {
                    if occ == 2 {
                        out[op] = c.firstchar;
                        out[op + 1] = c.value;
                        op += 2;
                        occ -= 2;
                        break Exit::AfterLoop;
                    }
                    break Exit::TooShort;
                }
                out[op] = c.firstchar;
                out[op + 1] = c.value;
                op += 2;
                occ -= 2;
                continue 'main;
            }
            if len == 3 {
                if occ <= 3 {
                    if occ == 3 {
                        out[op] = c.firstchar;
                        out[op + 1] = ent(tab, c.next).value;
                        out[op + 2] = c.value;
                        op += 3;
                        occ -= 3;
                        break Exit::AfterLoop;
                    }
                    break Exit::TooShort;
                }
                out[op] = c.firstchar;
                out[op + 1] = ent(tab, c.next).value;
                out[op + 2] = c.value;
                op += 3;
                occ -= 3;
                continue 'main;
            }
            if len > occ {
                break Exit::TooShort;
            }
            let l = len as usize;
            if c.repeated {
                for b in &mut out[op..op + l] {
                    *b = c.value;
                }
                op += l;
                occ -= len;
                continue 'main;
            }
            let mut tp = op + l;
            let mut cp = codep;
            for _ in 0..3 {
                tp -= 1;
                out[tp] = ent(tab, cp).value;
                cp = ent(tab, cp).next;
            }
            tp -= 1;
            out[tp] = ent(tab, cp).value;
            if tp > op {
                loop {
                    cp = ent(tab, cp).next;
                    tp -= 1;
                    out[tp] = ent(tab, cp).value;
                    if tp <= op {
                        break;
                    }
                }
            }
            op += l;
            occ -= len;
            continue 'main;
        } else if code < 256 {
            // code_below_256
            if codep > free_entp {
                break Exit::ErrorCode;
            }
            let old = tab[oldcodep as usize];
            let fe = free_entp as usize;
            tab[fe].next = oldcodep;
            tab[fe].firstchar = old.firstchar;
            tab[fe].length = old.length.wrapping_add(1);
            tab[fe].value = code as u8;
            tab[fe].repeated = old.repeated & (old.value as i32 == code);
            free_entp += 1;
            if free_entp > maxcodep {
                bits.nbits += 1;
                if bits.nbits > BITS_MAX {
                    bits.nbits = BITS_MAX;
                }
                bits.nbitsmask = maxcode(bits.nbits);
                maxcodep = (bits.nbitsmask - 1) as i32;
                if free_entp as usize >= CSIZE {
                    free_entp = -1;
                }
            }
            oldcodep = codep;
            out[op] = code as u8;
            op += 1;
            occ -= 1;
            continue 'main;
        } else if code == CODE_EOI {
            break Exit::AfterLoop;
        } else {
            // code_clear
            free_entp = CODE_FIRST;
            bits.nbits = BITS_MIN;
            bits.nbitsmask = maxcode(BITS_MIN);
            maxcodep = (bits.nbitsmask - 1) as i32;
            let mut c;
            loop {
                c = match bits.next(raw) {
                    Ok(c) => c as i32,
                    Err(()) => break 'main Exit::NoEoi,
                };
                if c != CODE_CLEAR {
                    break;
                }
            }
            if c == CODE_EOI {
                break Exit::AfterLoop;
            }
            if c > CODE_EOI {
                break Exit::ErrorCode;
            }
            out[op] = c as u8;
            op += 1;
            occ -= 1;
            oldcodep = c;
            continue 'main;
        }
    };

    match exit {
        Exit::NoEoi => {
            for b in &mut out[op..op + occ as usize] {
                *b = 0;
            }
            sp.read_error = true;
            t.err(
                module,
                format!("LZWDecode: Strip {} not terminated with EOI code", t.dir.curstrip),
            );
            return 0;
        }
        Exit::ErrorCode => {
            for b in &mut out[op..op + occ as usize] {
                *b = 0;
            }
            sp.read_error = true;
            t.err(&t.name.clone(), "Using code not yet in table".into());
            return 0;
        }
        Exit::TooShort => {
            sp.codep = codep;
            let mut cp = codep;
            loop {
                cp = ent(tab, cp).next;
                if ent(tab, cp).length as i64 <= occ {
                    break;
                }
            }
            sp.restart = occ;
            let mut tp = op + occ as usize;
            loop {
                tp -= 1;
                out[tp] = ent(tab, cp).value;
                cp = ent(tab, cp).next;
                occ -= 1;
                if occ == 0 {
                    break;
                }
            }
        }
        Exit::AfterLoop => {}
    }
    // after_loop
    t.rawcc -= (bits.bp as i64) - (t.rawcp as i64);
    t.rawcp = bits.bp;
    sp.old_rawcc = t.rawcc;
    sp.bitsleft = bits.bitsleft;
    sp.nbits = bits.nbits;
    sp.nextdata = bits.nextdata;
    sp.nextbits = bits.nextbits;
    sp.nbitsmask = bits.nbitsmask;
    sp.oldcodep = oldcodep;
    sp.free_entp = free_entp;
    sp.maxcodep = maxcodep;
    if occ > 0 {
        for b in &mut out[op..op + occ as usize] {
            *b = 0;
        }
        sp.read_error = true;
        t.err(
            module,
            format!("Not enough data at scanline {} (short {} bytes)", t.dir.row, occ as u64),
        );
        return 0;
    }
    1
}

fn decode_compat(t: &mut Tiff, out: &mut [u8], occ0: i64) -> i32 {
    let mut s = std::mem::take(&mut t.codec_state.lzw);
    let raw = std::mem::take(&mut t.rawdata);
    let r = decode_compat_inner(t, &mut s, &raw, out, occ0);
    t.rawdata = raw;
    t.codec_state.lzw = s;
    r
}

fn decode_compat_inner(t: &mut Tiff, sp: &mut Lzw, raw: &[u8], out: &mut [u8], occ0: i64) -> i32 {
    let module = "LZWDecodeCompat";
    let mut op = 0usize;
    let mut occ = occ0;
    if sp.restart != 0 {
        let mut codep = sp.codep;
        let mut residue = ent(&sp.tab, codep).length as i64 - sp.restart;
        if residue > occ {
            sp.restart += occ;
            loop {
                codep = ent(&sp.tab, codep).next;
                residue -= 1;
                if residue <= occ {
                    break;
                }
            }
            let mut tp = op + occ as usize;
            loop {
                tp -= 1;
                out[tp] = ent(&sp.tab, codep).value;
                codep = ent(&sp.tab, codep).next;
                occ -= 1;
                if occ == 0 {
                    break;
                }
            }
            return 1;
        }
        op += residue as usize;
        occ -= residue;
        let mut tp = op;
        loop {
            tp -= 1;
            out[tp] = ent(&sp.tab, codep).value;
            codep = ent(&sp.tab, codep).next;
            residue -= 1;
            if residue == 0 {
                break;
            }
        }
        sp.restart = 0;
    }
    let mut bp = t.rawcp;
    sp.bitsleft = sp.bitsleft.wrapping_add(((t.rawcc - sp.old_rawcc) as u64) << 3);
    let mut bitsleft = sp.bitsleft;
    let mut nbits = sp.nbits;
    let mut nextdata = sp.nextdata;
    let mut nextbits = sp.nextbits;
    let mut nbitsmask = sp.nbitsmask;
    let mut oldcodep = sp.oldcodep;
    let mut free_entp = sp.free_entp;
    let mut maxcodep = sp.maxcodep;
    let tab = &mut sp.tab;

    macro_rules! next_code {
        () => {{
            if bitsleft < nbits as u64 {
                t.warn(
                    module,
                    format!("LZWDecode: Strip {} not terminated with EOI code", t.dir.curstrip),
                );
                CODE_EOI
            } else {
                nextdata |= (raw[bp] as u64) << (nextbits as u32);
                bp += 1;
                nextbits += 8;
                if nextbits < nbits {
                    nextdata |= (raw[bp] as u64) << (nextbits as u32);
                    bp += 1;
                    nextbits += 8;
                }
                let c = (nextdata & nbitsmask as u64) as i32;
                nextdata >>= nbits as u32;
                nextbits -= nbits;
                bitsleft -= nbits as u64;
                c
            }
        }};
    }

    let mut result: Option<i32> = None;
    'w: while occ > 0 {
        let mut code = next_code!();
        if code == CODE_EOI {
            break;
        }
        if code == CODE_CLEAR {
            loop {
                free_entp = CODE_FIRST;
                for e in tab[CODE_FIRST as usize..].iter_mut() {
                    *e = ZERO_ENT;
                }
                nbits = BITS_MIN;
                nbitsmask = maxcode(BITS_MIN);
                maxcodep = nbitsmask as i32;
                code = next_code!();
                if code != CODE_CLEAR {
                    break;
                }
            }
            if code == CODE_EOI {
                break;
            }
            if code > CODE_CLEAR {
                t.err(
                    &t.name.clone(),
                    format!("LZWDecode: Corrupted LZW table at scanline {}", t.dir.row),
                );
                result = Some(0);
                break 'w;
            }
            out[op] = code as u8;
            op += 1;
            occ -= 1;
            oldcodep = code;
            continue;
        }
        let mut codep = code;
        if free_entp < 0 || free_entp as usize >= CSIZE {
            t.err(module, format!("Corrupted LZW table at scanline {}", t.dir.row));
            result = Some(0);
            break;
        }
        tab[free_entp as usize].next = oldcodep;
        if oldcodep < 0 || oldcodep as usize >= CSIZE {
            t.err(module, format!("Corrupted LZW table at scanline {}", t.dir.row));
            result = Some(0);
            break;
        }
        let nx = tab[oldcodep as usize];
        let fe = free_entp as usize;
        tab[fe].firstchar = nx.firstchar;
        tab[fe].length = nx.length.wrapping_add(1);
        tab[fe].value = if codep < free_entp { tab[codep as usize].firstchar } else { tab[fe].firstchar };
        free_entp += 1;
        if free_entp > maxcodep {
            nbits += 1;
            if nbits > BITS_MAX {
                nbits = BITS_MAX;
            }
            nbitsmask = maxcode(nbits);
            maxcodep = nbitsmask as i32;
        }
        oldcodep = codep;
        if code >= 256 {
            let c = tab[codep as usize];
            if c.length == 0 {
                t.err(
                    module,
                    format!("Wrong length of decoded string: data probably corrupted at scanline {}", t.dir.row),
                );
                result = Some(0);
                break;
            }
            if c.length as i64 > occ {
                sp.codep = codep;
                loop {
                    codep = tab[codep as usize].next;
                    if tab[codep as usize].length as i64 <= occ {
                        break;
                    }
                }
                sp.restart = occ;
                let mut tp = op + occ as usize;
                loop {
                    tp -= 1;
                    out[tp] = tab[codep as usize].value;
                    codep = tab[codep as usize].next;
                    occ -= 1;
                    if occ == 0 {
                        break;
                    }
                }
                break;
            }
            let len = c.length as usize;
            let mut tp = op + len;
            loop {
                tp -= 1;
                out[tp] = ent(tab, codep).value;
                codep = ent(tab, codep).next;
                if !(codep != NONE && tp > op) {
                    break;
                }
            }
            op += len;
            occ -= len as i64;
        } else {
            out[op] = code as u8;
            op += 1;
            occ -= 1;
        }
    }
    if let Some(r) = result {
        return r;
    }
    t.rawcc -= (bp as i64) - (t.rawcp as i64);
    t.rawcp = bp;
    sp.old_rawcc = t.rawcc;
    sp.bitsleft = bitsleft;
    sp.nbits = nbits;
    sp.nextdata = nextdata;
    sp.nextbits = nextbits;
    sp.nbitsmask = nbitsmask;
    sp.oldcodep = oldcodep;
    sp.free_entp = free_entp;
    sp.maxcodep = maxcodep;
    if occ > 0 {
        t.err(
            module,
            format!("Not enough data at scanline {} (short {} bytes)", t.dir.row, occ as u64),
        );
        return 0;
    }
    1
}
