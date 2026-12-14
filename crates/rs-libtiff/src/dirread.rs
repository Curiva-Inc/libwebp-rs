//! `tif_dirread.c`: reading and interpreting a directory.
use crate::consts::*;
use crate::dir::V;
use crate::fieldinfo::*;
use crate::strip::*;
use crate::tiff::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum DirErr {
    Count,
    Type,
    Io,
    Range,
    Psdif,
    Sizesan,
    Alloc,
}
type R<T> = Result<T, DirErr>;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Tgt {
    U8,
    I8,
    U16,
    I16,
    U32,
    I32,
    U64,
    I64,
    F32,
    F64,
    Ifd8,
}

#[derive(Clone, Copy, Debug)]
enum N {
    U(u64),
    S(i64),
    F(f64),
    /// A DOUBLE source value (range-checked against FLT_MAX for float targets).
    D(f64),
}

/// Converted value.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Out {
    U(u64),
    S(i64),
    F(f64),
}

impl Out {
    fn u(self) -> u64 {
        match self {
            Out::U(x) => x,
            Out::S(x) => x as u64,
            Out::F(x) => x as u64,
        }
    }
    fn s(self) -> i64 {
        match self {
            Out::U(x) => x as i64,
            Out::S(x) => x,
            Out::F(x) => x as i64,
        }
    }
    fn f(self) -> f64 {
        match self {
            Out::U(x) => x as f64,
            Out::S(x) => x as f64,
            Out::F(x) => x,
        }
    }
}

fn dst_size(t: Tgt) -> u32 {
    match t {
        Tgt::U8 | Tgt::I8 => 1,
        Tgt::U16 | Tgt::I16 => 2,
        Tgt::U32 | Tgt::I32 | Tgt::F32 => 4,
        _ => 8,
    }
}

fn allowed(t: Tgt, ft: u16, scalar: bool) -> bool {
    let ints = matches!(
        ft,
        TIFF_BYTE | TIFF_SBYTE | TIFF_SHORT | TIFF_SSHORT | TIFF_LONG | TIFF_SLONG | TIFF_LONG8 | TIFF_SLONG8
    );
    match t {
        Tgt::U8 => ints || ft == TIFF_UNDEFINED || (!scalar && ft == TIFF_ASCII),
        Tgt::I8 => ints || ft == TIFF_UNDEFINED,
        Tgt::U16 | Tgt::I16 | Tgt::I32 | Tgt::I64 => ints,
        Tgt::U32 | Tgt::U64 => ints || ft == TIFF_IFD || ft == TIFF_IFD8,
        Tgt::F32 | Tgt::F64 => {
            ints || matches!(ft, TIFF_RATIONAL | TIFF_SRATIONAL | TIFF_FLOAT | TIFF_DOUBLE)
        }
        Tgt::Ifd8 => matches!(ft, TIFF_LONG | TIFF_LONG8 | TIFF_IFD | TIFF_IFD8),
    }
}

fn convert(t: Tgt, n: N) -> R<Out> {
    let range_u = |max: u64| -> R<Out> {
        match n {
            N::U(x) => {
                if x > max {
                    Err(DirErr::Range)
                } else {
                    Ok(Out::U(x))
                }
            }
            N::S(x) => {
                if x < 0 || x as u64 > max {
                    Err(DirErr::Range)
                } else {
                    Ok(Out::U(x as u64))
                }
            }
            _ => Err(DirErr::Type),
        }
    };
    let range_s = |min: i64, max: i64| -> R<Out> {
        match n {
            N::U(x) => {
                if x > max as u64 {
                    Err(DirErr::Range)
                } else {
                    Ok(Out::S(x as i64))
                }
            }
            N::S(x) => {
                if x < min || x > max {
                    Err(DirErr::Range)
                } else {
                    Ok(Out::S(x))
                }
            }
            _ => Err(DirErr::Type),
        }
    };
    match t {
        Tgt::U8 => range_u(0xFF),
        Tgt::U16 => range_u(0xFFFF),
        Tgt::U32 => range_u(0xFFFF_FFFF),
        Tgt::U64 | Tgt::Ifd8 => range_u(u64::MAX),
        Tgt::I8 => range_s(-128, 127),
        Tgt::I16 => range_s(-32768, 32767),
        Tgt::I32 => range_s(i32::MIN as i64, i32::MAX as i64),
        Tgt::I64 => range_s(i64::MIN, i64::MAX),
        Tgt::F32 => Ok(match n {
            N::U(x) => Out::F(x as f32 as f64),
            N::S(x) => Out::F(x as f32 as f64),
            N::F(x) => Out::F(x as f32 as f64),
            N::D(x) => {
                if x > f32::MAX as f64 || x < -(f32::MAX as f64) {
                    return Err(DirErr::Range);
                }
                Out::F(x as f32 as f64)
            }
        }),
        Tgt::F64 => Ok(match n {
            N::U(x) => Out::F(x as f64),
            N::S(x) => Out::F(x as f64),
            N::F(x) | N::D(x) => Out::F(x),
        }),
    }
}

fn out_to_bytes(t: Tgt, o: Out, v: &mut Vec<u8>) {
    match t {
        Tgt::U8 => v.push(o.u() as u8),
        Tgt::I8 => v.push(o.s() as i8 as u8),
        Tgt::U16 => v.extend_from_slice(&(o.u() as u16).to_ne_bytes()),
        Tgt::I16 => v.extend_from_slice(&(o.s() as i16).to_ne_bytes()),
        Tgt::U32 => v.extend_from_slice(&(o.u() as u32).to_ne_bytes()),
        Tgt::I32 => v.extend_from_slice(&(o.s() as i32).to_ne_bytes()),
        Tgt::U64 | Tgt::Ifd8 => v.extend_from_slice(&o.u().to_ne_bytes()),
        Tgt::I64 => v.extend_from_slice(&o.s().to_ne_bytes()),
        Tgt::F32 => v.extend_from_slice(&(o.f() as f32).to_ne_bytes()),
        Tgt::F64 => v.extend_from_slice(&o.f().to_ne_bytes()),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Scalar,
    Pair,
    C0,
    C16,
    C32,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Base {
    Ascii,
    T(Tgt),
}

fn sg_info(sg: u8) -> Option<(Kind, Base)> {
    use Base::*;
    use Tgt::*;
    Some(match sg {
        TIFF_SETGET_ASCII => (Kind::Scalar, Ascii),
        TIFF_SETGET_UINT8 => (Kind::Scalar, T(U8)),
        TIFF_SETGET_SINT8 => (Kind::Scalar, T(I8)),
        TIFF_SETGET_UINT16 => (Kind::Scalar, T(U16)),
        TIFF_SETGET_SINT16 => (Kind::Scalar, T(I16)),
        TIFF_SETGET_UINT32 => (Kind::Scalar, T(U32)),
        TIFF_SETGET_SINT32 => (Kind::Scalar, T(I32)),
        TIFF_SETGET_UINT64 => (Kind::Scalar, T(U64)),
        TIFF_SETGET_SINT64 => (Kind::Scalar, T(I64)),
        TIFF_SETGET_FLOAT => (Kind::Scalar, T(F32)),
        TIFF_SETGET_DOUBLE => (Kind::Scalar, T(F64)),
        TIFF_SETGET_IFD8 => (Kind::Scalar, T(Ifd8)),
        TIFF_SETGET_UINT16_PAIR => (Kind::Pair, T(U16)),
        TIFF_SETGET_C0_UINT8 => (Kind::C0, T(U8)),
        TIFF_SETGET_C0_SINT8 => (Kind::C0, T(I8)),
        TIFF_SETGET_C0_UINT16 => (Kind::C0, T(U16)),
        TIFF_SETGET_C0_SINT16 => (Kind::C0, T(I16)),
        TIFF_SETGET_C0_UINT32 => (Kind::C0, T(U32)),
        TIFF_SETGET_C0_SINT32 => (Kind::C0, T(I32)),
        TIFF_SETGET_C0_UINT64 => (Kind::C0, T(U64)),
        TIFF_SETGET_C0_SINT64 => (Kind::C0, T(I64)),
        TIFF_SETGET_C0_FLOAT => (Kind::C0, T(F32)),
        TIFF_SETGET_C0_DOUBLE => (Kind::C0, T(F64)),
        TIFF_SETGET_C0_IFD8 => (Kind::C0, T(Ifd8)),
        TIFF_SETGET_C16_ASCII => (Kind::C16, Ascii),
        TIFF_SETGET_C16_UINT8 => (Kind::C16, T(U8)),
        TIFF_SETGET_C16_SINT8 => (Kind::C16, T(I8)),
        TIFF_SETGET_C16_UINT16 => (Kind::C16, T(U16)),
        TIFF_SETGET_C16_SINT16 => (Kind::C16, T(I16)),
        TIFF_SETGET_C16_UINT32 => (Kind::C16, T(U32)),
        TIFF_SETGET_C16_SINT32 => (Kind::C16, T(I32)),
        TIFF_SETGET_C16_UINT64 => (Kind::C16, T(U64)),
        TIFF_SETGET_C16_SINT64 => (Kind::C16, T(I64)),
        TIFF_SETGET_C16_FLOAT => (Kind::C16, T(F32)),
        TIFF_SETGET_C16_DOUBLE => (Kind::C16, T(F64)),
        TIFF_SETGET_C16_IFD8 => (Kind::C16, T(Ifd8)),
        TIFF_SETGET_C32_ASCII => (Kind::C32, Ascii),
        TIFF_SETGET_C32_UINT8 => (Kind::C32, T(U8)),
        TIFF_SETGET_C32_SINT8 => (Kind::C32, T(I8)),
        TIFF_SETGET_C32_UINT16 => (Kind::C32, T(U16)),
        TIFF_SETGET_C32_SINT16 => (Kind::C32, T(I16)),
        TIFF_SETGET_C32_UINT32 => (Kind::C32, T(U32)),
        TIFF_SETGET_C32_SINT32 => (Kind::C32, T(I32)),
        TIFF_SETGET_C32_UINT64 => (Kind::C32, T(U64)),
        TIFF_SETGET_C32_SINT64 => (Kind::C32, T(I64)),
        TIFF_SETGET_C32_FLOAT => (Kind::C32, T(F32)),
        TIFF_SETGET_C32_DOUBLE => (Kind::C32, T(F64)),
        TIFF_SETGET_C32_IFD8 => (Kind::C32, T(Ifd8)),
        _ => return None,
    })
}

const MAX_SIZE_TAG_DATA: u64 = 2147483647;
const INITIAL_THRESHOLD: usize = 1024 * 1024;
const MAX_THRESHOLD: usize = 1000 * INITIAL_THRESHOLD;

fn color_channels(photometric: u16) -> i32 {
    match photometric as u32 {
        PHOTOMETRIC_PALETTE | PHOTOMETRIC_MINISWHITE | PHOTOMETRIC_MINISBLACK => 1,
        PHOTOMETRIC_YCBCR | PHOTOMETRIC_RGB | PHOTOMETRIC_CIELAB | PHOTOMETRIC_LOGLUV | PHOTOMETRIC_ITULAB
        | PHOTOMETRIC_ICCLAB => 3,
        PHOTOMETRIC_SEPARATED | PHOTOMETRIC_MASK => 4,
        _ => 0,
    }
}

impl<'a> Tiff<'a> {
    // ------------------------------------------------------------------ raw data
    fn read_entry_data(&mut self, offset: u64, size: usize) -> R<Vec<u8>> {
        if !self.seek_ok(offset) {
            return Err(DirErr::Io);
        }
        let mut v = vec![0u8; size];
        if !self.read_ok(&mut v) {
            return Err(DirErr::Io);
        }
        Ok(v)
    }

    /// `TIFFReadDirEntryDataAndRealloc`.
    fn read_data_realloc(&mut self, offset: u64, size: usize) -> R<Vec<u8>> {
        if !self.seek_ok(offset) {
            return Err(DirErr::Io);
        }
        let mut data: Vec<u8> = Vec::new();
        let mut threshold = INITIAL_THRESHOLD;
        let mut already = 0usize;
        while already < size {
            let mut to_read = size - already;
            if to_read >= threshold && threshold < MAX_THRESHOLD {
                to_read = threshold;
                threshold *= 10;
            }
            data.resize(already + to_read, 0);
            let n = self.read_file(&mut data[already..already + to_read]);
            if n < 0 {
                return Err(DirErr::Io);
            }
            already += n as usize;
            if n as usize != to_read {
                return Err(DirErr::Io);
            }
        }
        Ok(data)
    }

    /// `TIFFReadDirEntryArrayWithLimit`: raw (file byte order) element bytes and count.
    fn read_array_raw(&mut self, e: &DirEntry, desttypesize: u32, maxcount: u64) -> R<Option<(Vec<u8>, u32)>> {
        let typesize = data_width(e.ftype) as u64;
        let target = if e.count > maxcount { maxcount } else { e.count };
        if target == 0 || typesize == 0 {
            return Ok(None);
        }
        let orig_clamped = (if e.count > 10 { 10 } else { e.count as i64 }) * typesize as i64;
        if MAX_SIZE_TAG_DATA / typesize < target {
            return Err(DirErr::Sizesan);
        }
        if MAX_SIZE_TAG_DATA / (desttypesize as u64) < target {
            return Err(DirErr::Sizesan);
        }
        let count = target as u32;
        let datasize = count as u64 * typesize;
        if datasize > 100 * 1024 * 1024 {
            let filesize = self.file_size();
            if datasize > filesize {
                self.warn(
                    "ReadDirEntryArray",
                    format!(
                        "Requested memory size for tag {} (0x{:x}) {} is greater than filesize {}. Memory not allocated, tag not read",
                        e.tag, e.tag, datasize, filesize
                    ),
                );
                return Err(DirErr::Alloc);
            }
        }
        let big = self.flags & F_BIGTIFF != 0;
        let inline = if big { 8 } else { 4 };
        if !(datasize > inline) && !self.check_malloc(count as u64, typesize, "ReadDirEntryArray") {
            return Err(DirErr::Alloc);
        }
        if orig_clamped <= inline as i64 && datasize <= inline {
            return Ok(Some((e.offset[..datasize as usize].to_vec(), count)));
        }
        let offset = if big { self.rd64(&e.offset) } else { self.rd32(&e.offset[..4]) as u64 };
        let d = self.read_data_realloc(offset, datasize as usize)?;
        Ok(Some((d, count)))
    }

    fn elem(&self, ft: u16, b: &[u8]) -> N {
        match ft {
            TIFF_BYTE | TIFF_UNDEFINED | TIFF_ASCII => N::U(b[0] as u64),
            TIFF_SBYTE => N::S(b[0] as i8 as i64),
            TIFF_SHORT => N::U(self.rd16(b) as u64),
            TIFF_SSHORT => N::S(self.rd16(b) as i16 as i64),
            TIFF_LONG | TIFF_IFD => N::U(self.rd32(b) as u64),
            TIFF_SLONG => N::S(self.rd32(b) as i32 as i64),
            TIFF_LONG8 | TIFF_IFD8 => N::U(self.rd64(b)),
            TIFF_SLONG8 => N::S(self.rd64(b) as i64),
            TIFF_FLOAT => N::F(f32::from_bits(self.rd32(b)) as f64),
            TIFF_DOUBLE => N::D(f64::from_bits(self.rd64(b))),
            TIFF_RATIONAL => {
                let a = self.rd32(&b[0..4]);
                let c = self.rd32(&b[4..8]);
                N::F(if a == 0 || c == 0 { 0.0 } else { a as f64 / c as f64 })
            }
            TIFF_SRATIONAL => {
                let a = self.rd32(&b[0..4]);
                let c = self.rd32(&b[4..8]);
                N::F(if a as i32 == 0 || c == 0 { 0.0 } else { (a as i32) as f64 / c as f64 })
            }
            _ => N::U(0),
        }
    }

    /// Single-value reader (`TIFFReadDirEntryByte` ... `TIFFReadDirEntryDouble`).
    pub(crate) fn read_scalar(&mut self, e: &DirEntry, t: Tgt) -> R<Out> {
        if e.count != 1 {
            return Err(DirErr::Count);
        }
        if !allowed(t, e.ftype, true) {
            return Err(DirErr::Type);
        }
        let w = data_width(e.ftype);
        let big = self.flags & F_BIGTIFF != 0;
        let inline = if big { 8 } else { 4 };
        let bytes: Vec<u8> = if w <= inline {
            e.offset[..w].to_vec()
        } else {
            let off = if big { self.rd64(&e.offset) } else { self.rd32(&e.offset[..4]) as u64 };
            self.read_entry_data(off, 8)?
        };
        convert(t, self.elem(e.ftype, &bytes))
    }

    /// Array reader; `None` for an empty entry.
    pub(crate) fn read_array(&mut self, e: &DirEntry, t: Tgt, limit: u64) -> R<Option<Vec<Out>>> {
        if !allowed(t, e.ftype, false) {
            return Err(DirErr::Type);
        }
        let raw = self.read_array_raw(e, dst_size(t), limit)?;
        let (data, count) = match raw {
            None => return Ok(None),
            Some(x) => x,
        };
        let w = data_width(e.ftype);
        let mut out = Vec::with_capacity(count as usize);
        for i in 0..count as usize {
            out.push(convert(t, self.elem(e.ftype, &data[i * w..(i + 1) * w]))?);
        }
        Ok(Some(out))
    }

    fn read_bytes_array(&mut self, e: &DirEntry) -> R<Option<Vec<u8>>> {
        Ok(self.read_array(e, Tgt::U8, u64::MAX)?.map(|v| v.into_iter().map(|o| o.u() as u8).collect()))
    }

    /// `TIFFReadDirEntryPersampleShort`.
    fn read_persample_short(&mut self, e: &DirEntry) -> R<u16> {
        let spp = self.dir.samplesperpixel;
        if e.count != spp as u64 {
            let name = self.field_with_tag(e.tag as u32).map(|f| f.name.to_string()).unwrap_or("unknown tagname".into());
            if e.count == 0 {
                return Err(DirErr::Count);
            } else if e.count < spp as u64 {
                self.warn("TIFFReadDirEntryPersampleShort", format!("Tag {} entry count is {} , whereas it should be SamplesPerPixel={}. Assuming that missing entries are all at the value of the first one", name, e.count, spp));
            } else {
                self.warn("TIFFReadDirEntryPersampleShort", format!("Tag {} entry count is {} , whereas it should be SamplesPerPixel={}. Ignoring extra entries", name, e.count, spp));
            }
        }
        let m = self.read_array(e, Tgt::U16, u64::MAX)?;
        let m = match m {
            None => return Err(DirErr::Count), // unreachable in practice (count != 0)
            Some(m) => m,
        };
        let mut nb = spp as u64;
        if e.count < nb {
            nb = e.count;
        }
        let value = m[0].u() as u16;
        for x in m.iter().take(nb as usize).skip(1) {
            if x.u() as u16 != value {
                return Err(DirErr::Psdif);
            }
        }
        Ok(value)
    }

    /// `TIFFReadDirEntryOutputErr`.
    fn output_err(&self, err: DirErr, module: &str, tagname: &str, recover: bool) {
        let (base, what) = match err {
            DirErr::Count => ("Incorrect count for", ""),
            DirErr::Type => ("Incompatible type for", ""),
            DirErr::Io => ("IO error during reading of", ""),
            DirErr::Range => ("Incorrect value for", ""),
            DirErr::Psdif => ("Cannot handle different values per sample for", ""),
            DirErr::Sizesan => ("Sanity check on size of", " value failed"),
            DirErr::Alloc => ("Out of memory reading of", ""),
        };
        let msg = if recover {
            format!("{} \"{}\"{}; tag ignored", base, tagname, what)
        } else {
            format!("{} \"{}\"{}", base, tagname, what)
        };
        if recover {
            self.warn(module, msg);
        } else {
            self.err(module, msg);
        }
    }

    fn eval_datasize(&mut self, e: &DirEntry) -> bool {
        let w = data_width(e.ftype) as u64;
        if w != 0 && e.count > u64::MAX / w {
            self.err("EvaluateIFDdatasizeReading", "Too large IFD data size".into());
            return false;
        }
        let len = e.count.wrapping_mul(w);
        let thr = if self.flags & F_BIGTIFF != 0 { 8 } else { 4 };
        if len > thr {
            if self.dir.dirdatasize_read > u64::MAX - len {
                self.err("EvaluateIFDdatasizeReading", "Too large IFD data size".into());
                return false;
            }
            self.dir.dirdatasize_read += len;
        }
        true
    }

    // ---------------------------------------------------------------- directory
    /// `TIFFFetchDirectory` (non-mapped path).
    fn fetch_directory(&mut self, diroff: u64) -> Option<(Vec<DirEntry>, u64)> {
        let module = "TIFFFetchDirectory";
        self.diroff = diroff;
        if !self.seek_ok(diroff) {
            self.err(module, format!("{}: Seek error accessing TIFF directory", self.name));
            return None;
        }
        let big = self.flags & F_BIGTIFF != 0;
        let (count, dirsize): (u16, usize);
        if !big {
            let mut b = [0u8; 2];
            if !self.read_ok(&mut b) {
                self.err(module, format!("{}: Can not read TIFF directory count", self.name));
                return None;
            }
            let c = self.rd16(&b);
            if c > 4096 {
                self.err(module, "Sanity check on directory count failed, this is probably not a valid IFD offset".into());
                return None;
            }
            count = c;
            dirsize = 12;
        } else {
            let mut b = [0u8; 8];
            if !self.read_ok(&mut b) {
                self.err(module, format!("{}: Can not read TIFF directory count", self.name));
                return None;
            }
            let c = self.rd64(&b);
            if c > 4096 {
                self.err(module, "Sanity check on directory count failed, this is probably not a valid IFD offset".into());
                return None;
            }
            count = c as u16;
            dirsize = 20;
        }
        if !self.check_malloc(count as u64, dirsize as u64, "to read TIFF directory") {
            return None;
        }
        let mut orig = vec![0u8; count as usize * dirsize];
        if !self.read_ok(&mut orig) {
            let n: String = self.name.chars().take(100).collect();
            self.err(module, format!("{}: Can not read TIFF directory", n));
            return None;
        }
        let next = if !big {
            let mut b = [0u8; 4];
            if !self.read_ok(&mut b) {
                0
            } else {
                self.rd32(&b) as u64
            }
        } else {
            let mut b = [0u8; 8];
            if !self.read_ok(&mut b) {
                0
            } else {
                self.rd64(&b)
            }
        };
        if !self.check_malloc(count as u64, std::mem::size_of::<DirEntry>() as u64, "to read TIFF directory") {
            return None;
        }
        let mut dir = Vec::with_capacity(count as usize);
        for n in 0..count as usize {
            let ma = &orig[n * dirsize..(n + 1) * dirsize];
            let mut e = DirEntry { tag: self.rd16(&ma[0..2]), ftype: self.rd16(&ma[2..4]), ..Default::default() };
            if !big {
                e.count = self.rd32(&ma[4..8]) as u64;
                e.offset[..4].copy_from_slice(&ma[8..12]);
            } else {
                e.count = self.rd64(&ma[4..12]);
                e.offset.copy_from_slice(&ma[12..20]);
            }
            dir.push(e);
        }
        Some((dir, next))
    }

    /// `_TIFFCheckDirNumberAndOffset`.
    pub(crate) fn check_dir_number_and_offset(&mut self, dirn: u32, diroff: u64) -> bool {
        if diroff == 0 {
            return false;
        }
        if let Some(&dn) = self.map_off2num.get(&diroff) {
            if dn == dirn {
                return true;
            }
            self.warn(
                "_TIFFCheckDirNumberAndOffset",
                format!(
                    "TIFF directory {} has IFD looping to directory {} at offset 0x{:x} ({})",
                    dirn as i32 - 1,
                    dn,
                    diroff,
                    diroff
                ),
            );
            return false;
        }
        if let Some(&old) = self.map_num2off.get(&dirn) {
            if old != diroff {
                self.map_num2off.remove(&dirn);
                self.map_off2num.remove(&old);
                self.map_off2num.insert(diroff, dirn);
                self.map_num2off.insert(dirn, diroff);
            }
            return true;
        }
        if self.map_off2num.len() >= 1048576 {
            self.err("_TIFFCheckDirNumberAndOffset", "Cannot handle more than 1048576 TIFF directories".into());
            return false;
        }
        self.map_off2num.insert(diroff, dirn);
        self.map_num2off.insert(dirn, diroff);
        true
    }

    fn missing_required(&self, tagname: &str) {
        self.err("MissingRequired", format!("TIFF directory is missing required \"{}\" field", tagname));
    }

    fn check_dir_count(&self, e: &mut DirEntry, count: u32) -> bool {
        if count as u64 > e.count {
            let n = self.field_with_tag(e.tag as u32).map(|f| f.name.to_string()).unwrap_or("unknown tagname".into());
            self.warn(&self.name, format!("incorrect count for field \"{}\" ({}, expecting {}); tag ignored", n, e.count, count));
            false
        } else if (count as u64) < e.count {
            let n = self.field_with_tag(e.tag as u32).map(|f| f.name.to_string()).unwrap_or("unknown tagname".into());
            self.warn(&self.name, format!("incorrect count for field \"{}\" ({}, expecting {}); tag trimmed", n, e.count, count));
            e.count = count as u64;
            true
        } else {
            true
        }
    }

    // ------------------------------------------------------------ normal tags
    /// `TIFFFetchNormalTag`.
    fn fetch_normal_tag(&mut self, dp: &mut DirEntry, recover: bool) -> bool {
        let module = "TIFFFetchNormalTag";
        let fip = match self.field(dp.tag as u32) {
            Some(f) => f.clone(),
            None => {
                self.err(module, format!("No definition found for tag {}", dp.tag));
                return false;
            }
        };
        let tag = dp.tag as u32;
        let (kind, base) = match sg_info(fip.sg) {
            Some(x) => x,
            None => {
                if fip.sg == TIFF_SETGET_UNDEFINED {
                    self.err(
                        module,
                        format!(
                            "Defined set_get_field_type of custom tag {} ({}) is TIFF_SETGET_UNDEFINED and thus tag is not read from file",
                            fip.tag, fip.name
                        ),
                    );
                }
                return true;
            }
        };
        let mut err: Option<DirErr> = None;
        match (kind, base) {
            (Kind::Scalar, Base::Ascii) => match self.read_bytes_array(dp) {
                Err(e) => err = Some(e),
                Ok(data) => {
                    let mut data = data;
                    let mut mb = 0usize;
                    if let Some(d) = &data {
                        if dp.count > 0 && d[(dp.count - 1) as usize] == 0 {
                            mb = d.iter().position(|&b| b == 0).unwrap_or(d.len());
                        } else {
                            while (mb as u32) < dp.count as u32 {
                                if d[mb] == 0 {
                                    break;
                                }
                                mb += 1;
                            }
                        }
                    }
                    if !self.eval_datasize(dp) {
                        return false;
                    }
                    if mb as u64 + 1 < dp.count as u32 as u64 {
                        self.warn(module, format!("ASCII value for tag \"{}\" contains null byte in value; value incorrectly truncated during reading due to implementation limitations", fip.name));
                    } else if mb as u64 + 1 > dp.count as u32 as u64 {
                        self.warn(module, format!("ASCII value for tag \"{}\" does not end in null byte. Forcing it to be null", fip.name));
                        let mut o = data.take().unwrap_or_default();
                        o.resize(dp.count as u32 as usize, 0);
                        o.push(0);
                        data = Some(o);
                    }
                    if !self.set_field(tag, V::Str(data.unwrap_or_default())) {
                        return false;
                    }
                }
            },
            (Kind::Scalar, Base::T(t)) => match self.read_scalar(dp, t) {
                Err(e) => err = Some(e),
                Ok(o) => {
                    let v = match t {
                        Tgt::U8 => V::U8(o.u() as u8),
                        Tgt::I8 => V::I8(o.s() as i8),
                        Tgt::U16 => V::U16(o.u() as u16),
                        Tgt::I16 => V::I16(o.s() as i16),
                        Tgt::U32 => V::U32(o.u() as u32),
                        Tgt::I32 => V::I32(o.s() as i32),
                        Tgt::U64 | Tgt::Ifd8 => V::U64(o.u()),
                        Tgt::I64 => V::I64(o.s()),
                        Tgt::F32 | Tgt::F64 => V::F64(o.f()),
                    };
                    if matches!(t, Tgt::U64 | Tgt::I64 | Tgt::F32 | Tgt::F64 | Tgt::Ifd8) && !self.eval_datasize(dp) {
                        return false;
                    }
                    if !self.set_field(tag, v) {
                        return false;
                    }
                }
            },
            (Kind::Pair, _) => {
                if dp.count != 2 {
                    self.warn(module, format!("incorrect count for field \"{}\", expected 2, got {}", fip.name, dp.count));
                    return false;
                }
                match self.read_array(dp, Tgt::U16, u64::MAX) {
                    Err(e) => err = Some(e),
                    Ok(d) => {
                        let d = d.unwrap();
                        if !self.set_field(tag, V::Pair(d[0].u() as u16, d[1].u() as u16)) {
                            return false;
                        }
                    }
                }
            }
            (Kind::C0, Base::T(t)) => {
                if dp.count != fip.readcount as u64 {
                    self.warn(module, format!("incorrect count for field \"{}\", expected {}, got {}", fip.name, fip.readcount, dp.count));
                    return false;
                }
                match self.read_array(dp, t, u64::MAX) {
                    Err(e) => err = Some(e),
                    Ok(d) => {
                        if !self.eval_datasize(dp) {
                            return false;
                        }
                        let d = d.unwrap_or_default();
                        let v = if tag == TIFFTAG_REFERENCEBLACKWHITE {
                            V::F32s(d.iter().map(|o| o.f() as f32).collect())
                        } else {
                            let mut b = Vec::new();
                            for o in &d {
                                out_to_bytes(t, *o, &mut b);
                            }
                            V::Bytes(d.len() as u32, b)
                        };
                        if !self.set_field(tag, v) {
                            return false;
                        }
                    }
                }
            }
            (Kind::C16, b) | (Kind::C32, b) => {
                let c16 = kind == Kind::C16;
                if c16 && dp.count > 0xFFFF {
                    err = Some(DirErr::Count);
                } else if b == Base::Ascii {
                    match self.read_bytes_array(dp) {
                        Err(e) => err = Some(e),
                        Ok(data) => {
                            if !self.eval_datasize(dp) {
                                return false;
                            }
                            let mut data = data;
                            if let Some(d) = &mut data {
                                if dp.count > 0 && d[(dp.count - 1) as usize] != 0 {
                                    self.warn(module, format!("ASCII value for ASCII array tag \"{}\" does not end in null byte. Forcing it to be null", fip.name));
                                    d.push(0);
                                    dp.count += 1;
                                }
                            }
                            let d = data.unwrap_or_default();
                            let cnt = if c16 { dp.count as u16 as u32 } else { dp.count as u32 };
                            let v = if fip.bit as i32 == FIELD_INKNAMES { V::Ink(cnt, d) } else { V::Bytes(cnt, d) };
                            if !self.set_field(tag, v) {
                                return false;
                            }
                        }
                    }
                } else if let Base::T(t) = b {
                    // RichTIFFIPTC stored as LONG: bytes of the swabbed longs
                    let iptc_long = !c16 && fip.tag == TIFFTAG_RICHTIFFIPTC && dp.ftype == TIFF_LONG && t == Tgt::U8;
                    let res: R<(Vec<u8>, u32)> = if iptc_long {
                        match self.read_array_raw(dp, 4, u64::MAX) {
                            Err(e) => Err(e),
                            Ok(None) => Ok((Vec::new(), 0)),
                            Ok(Some((raw, c))) => {
                                let mut out = Vec::new();
                                for i in 0..c as usize {
                                    out.extend_from_slice(&self.rd32(&raw[i * 4..i * 4 + 4]).to_ne_bytes());
                                }
                                Ok((out, c * 4))
                            }
                        }
                    } else {
                        match self.read_array(dp, t, u64::MAX) {
                            Err(e) => Err(e),
                            Ok(d) => {
                                let d = d.unwrap_or_default();
                                let mut b = Vec::new();
                                for o in &d {
                                    out_to_bytes(t, *o, &mut b);
                                }
                                Ok((b, d.len() as u32))
                            }
                        }
                    };
                    match res {
                        Err(e) => err = Some(e),
                        Ok((bytes, cnt)) => {
                            if !self.eval_datasize(dp) {
                                return false;
                            }
                            let count_arg = if c16 { cnt as u16 as u32 } else { cnt };
                            let v = match tag {
                                TIFFTAG_EXTRASAMPLES => {
                                    let info: Vec<u16> = bytes.chunks(2).map(|c| u16::from_ne_bytes([c[0], c[1]])).collect();
                                    V::Extra(count_arg as u16, info)
                                }
                                TIFFTAG_SUBIFD => {
                                    V::U64s(bytes.chunks(8).map(|c| u64::from_ne_bytes(c.try_into().unwrap())).collect())
                                }
                                _ => V::Bytes(count_arg, bytes),
                            };
                            if !self.set_field(tag, v) {
                                return false;
                            }
                        }
                    }
                }
            }
            _ => {}
        }
        if let Some(e) = err {
            self.output_err(e, module, &fip.name, recover);
            return false;
        }
        true
    }

    // ------------------------------------------------------------- strile arrays
    /// `TIFFFetchStripThing`.
    fn fetch_strip_thing(&mut self, dir: &DirEntry, nstrips: u32) -> Option<Vec<u64>> {
        let module = "TIFFFetchStripThing";
        let data = match self.read_array(dir, Tgt::U64, nstrips as u64) {
            Err(e) => {
                let n = self.field_with_tag(dir.tag as u32).map(|f| f.name.to_string()).unwrap_or("unknown tagname".into());
                self.output_err(e, module, &n, false);
                return None;
            }
            Ok(d) => d.unwrap_or_default().into_iter().map(|o| o.u()).collect::<Vec<u64>>(),
        };
        let mut data = data;
        if dir.count < nstrips as u64 {
            let n = self.field_with_tag(dir.tag as u32).map(|f| f.name.to_string()).unwrap_or("unknown tagname".into());
            let max_nstrips: u32 = match std::env::var("LIBTIFF_STRILE_ARRAY_MAX_RESIZE_COUNT") {
                Ok(s) => atoi(&s) as u32,
                Err(_) => 1_000_000,
            };
            self.output_err(DirErr::Count, module, &n, nstrips <= max_nstrips);
            if nstrips > max_nstrips {
                return None;
            }
            let allocsize = nstrips as u64 * 8;
            if allocsize > 100 * 1024 * 1024 {
                let filesize = self.file_size();
                if allocsize > filesize {
                    self.warn(module, format!("Requested memory size for StripArray of {} is greater than filesize {}. Memory not allocated", allocsize, filesize));
                    return None;
                }
            }
            if !self.check_malloc(nstrips as u64, 8, "for strip array") {
                return None;
            }
            data.resize(nstrips as usize, 0);
        }
        Some(data)
    }

    /// `TIFFGetStrileOffset` / `TIFFGetStrileByteCount` (both report errors as 0).
    pub(crate) fn strile(&mut self, strile: u32, bytecount: bool) -> u64 {
        let td = &self.dir;
        if (td.stripoffset_entry.count <= 4) != (td.stripbytecount_entry.count <= 4) {
            self.err(
                "_TIFFGetStrileOffsetOrByteCountValue",
                "Inconsistent directory count between StripOffsets and StripByteCounts".into(),
            );
            return 0;
        }
        let arr = if bytecount { td.stripbytecount.as_ref() } else { td.stripoffset.as_ref() };
        match arr {
            Some(a) if strile < td.nstrips => a.get(strile as usize).copied().unwrap_or(0),
            _ => 0,
        }
    }
    /// `TIFFGetStrileOffset`.
    pub fn get_strile_offset(&mut self, s: u32) -> u64 {
        self.strile_offset(s)
    }
    /// `TIFFGetStrileByteCount`.
    pub fn get_strile_bytecount(&mut self, s: u32) -> u64 {
        self.strile_bytecount(s)
    }
    pub(crate) fn strile_offset(&mut self, s: u32) -> u64 {
        self.strile(s, false)
    }
    pub(crate) fn strile_bytecount(&mut self, s: u32) -> u64 {
        self.strile(s, true)
    }

    fn byte_count_looks_bad(&mut self) -> bool {
        let bytecount = self.strile_bytecount(0);
        let offset = self.strile_offset(0);
        if offset == 0 {
            return false;
        }
        if bytecount == 0 {
            return true;
        }
        if self.dir.compression != COMPRESSION_NONE as u16 {
            return false;
        }
        let filesize = self.file_size();
        if offset <= filesize && bytecount > filesize - offset {
            return true;
        }
        // read-only
        let scanlinesize = self.scanline_size64();
        let il = self.dir.imagelength as u64;
        if il > 0 && scanlinesize > u64::MAX / il {
            return true;
        }
        bytecount < scanlinesize.wrapping_mul(il)
    }

    /// `EstimateStripByteCounts`; returns false on failure.
    fn estimate_strip_byte_counts(&mut self, dir: &[DirEntry]) -> bool {
        let module = "EstimateStripByteCounts";
        let nstrips = self.dir.nstrips;
        let allocsize = nstrips as u64 * 8;
        let mut filesize = 0u64;
        if allocsize > 100 * 1024 * 1024 {
            filesize = self.file_size();
            if allocsize > filesize {
                self.warn(module, format!("Requested memory size for StripByteCounts of {} is greater than filesize {}. Memory not allocated", allocsize, filesize));
                return false;
            }
        }
        self.dir.stripbytecount = None;
        if !self.check_malloc(nstrips as u64, 8, "for \"StripByteCounts\" array") {
            return false;
        }
        let mut sbc = vec![0u64; nstrips as usize];
        let big = self.flags & F_BIGTIFF != 0;
        if self.dir.compression != COMPRESSION_NONE as u16 {
            let mut space: u64 = if !big { 8 + 2 + dir.len() as u64 * 12 + 4 } else { 16 + 8 + dir.len() as u64 * 20 + 8 };
            for dp in dir {
                let typewidth = data_width(dp.ftype) as u64;
                if typewidth == 0 {
                    self.err(module, format!("Cannot determine size of unknown tag type {}", dp.ftype));
                    return false;
                }
                if dp.count > u64::MAX / typewidth {
                    return false;
                }
                let mut datasize = typewidth * dp.count;
                if (!big && datasize <= 4) || (big && datasize <= 8) {
                    datasize = 0;
                }
                if space > u64::MAX - datasize {
                    return false;
                }
                space += datasize;
            }
            if filesize == 0 {
                filesize = self.file_size();
            }
            if filesize < space {
                space = filesize;
            } else {
                space = filesize - space;
            }
            if self.dir.planarconfig == PLANARCONFIG_SEPARATE as u16 {
                space /= self.dir.samplesperpixel as u64;
            }
            for s in sbc.iter_mut() {
                *s = space;
            }
            let last = (nstrips - 1) as usize;
            let off = self.dir.stripoffset.as_ref().map(|a| a[last]).unwrap_or(0);
            if off > u64::MAX - sbc[last] {
                return false;
            }
            if off + sbc[last] > filesize {
                if off >= filesize {
                    sbc[last] = 0;
                } else {
                    sbc[last] = filesize - off;
                }
            }
        } else if self.is_tiled() {
            let b = self.tile_size64();
            for s in sbc.iter_mut() {
                *s = b;
            }
        } else {
            let rowbytes = self.scanline_size64();
            let rowsperstrip = self.dir.imagelength / self.dir.stripsperimage;
            for s in sbc.iter_mut() {
                if rowbytes > 0 && rowsperstrip as u64 > u64::MAX / rowbytes {
                    return false;
                }
                *s = rowbytes * rowsperstrip as u64;
            }
        }
        self.dir.stripbytecount = Some(sbc);
        self.set_field_bit(FIELD_STRIPBYTECOUNTS as u32);
        if !self.field_set(FIELD_ROWSPERSTRIP as u32) {
            self.dir.rowsperstrip = self.dir.imagelength;
        }
        true
    }

    fn alloc_chopped_up_strip_arrays(&mut self, nstrips: u32, mut stripbytes: u64, rowsperstrip: u32) {
        let offset0 = self.strile_offset(0);
        let last = self.dir.nstrips - 1;
        let last_offset = self.strile_offset(last);
        let last_bytecount = self.strile_bytecount(last);
        if last_offset > u64::MAX - last_bytecount || last_offset + last_bytecount < offset0 {
            return;
        }
        let mut bytecount = last_offset + last_bytecount - offset0;
        let allocsize = nstrips as u64 * 8 * 2;
        if allocsize > 100 * 1024 * 1024 {
            let filesize = self.file_size();
            if allocsize > filesize {
                self.warn("allocChoppedUpStripArrays", format!("Requested memory size for StripByteCount and StripOffsets {} is greater than filesize {}. Memory not allocated", allocsize, filesize));
                return;
            }
        }
        if !self.check_malloc(nstrips as u64, 8, "for chopped \"StripByteCounts\" array") {
            return;
        }
        if !self.check_malloc(nstrips as u64, 8, "for chopped \"StripOffsets\" array") {
            return;
        }
        let mut newcounts = vec![0u64; nstrips as usize];
        let mut newoffsets = vec![0u64; nstrips as usize];
        let mut offset = offset0;
        for i in 0..nstrips as usize {
            if stripbytes > bytecount {
                stripbytes = bytecount;
            }
            newcounts[i] = stripbytes;
            newoffsets[i] = if stripbytes != 0 { offset } else { 0 };
            offset = offset.wrapping_add(stripbytes);
            bytecount -= stripbytes;
        }
        self.dir.stripsperimage = nstrips;
        self.dir.nstrips = nstrips;
        self.set_field(TIFFTAG_ROWSPERSTRIP, V::U32(rowsperstrip));
        self.dir.stripbytecount = Some(newcounts);
        self.dir.stripoffset = Some(newoffsets);
        self.flags |= F_CHOPPEDUPARRAYS;
    }

    fn chop_up_single_uncompressed_strip(&mut self) {
        let bytecount = self.strile_bytecount(0);
        let _ = bytecount;
        let offset = self.strile_offset(0);
        let rowblock = if self.dir.photometric == PHOTOMETRIC_YCBCR as u16 && !self.is_upsampled() {
            self.dir.ycbcrsubsampling[1] as u32
        } else {
            1
        };
        let rowblockbytes = self.vtile_size64(rowblock);
        let (stripbytes, rowsperstrip);
        if rowblockbytes > STRIP_SIZE_DEFAULT {
            stripbytes = rowblockbytes;
            rowsperstrip = rowblock;
        } else if rowblockbytes > 0 {
            let rbps = (STRIP_SIZE_DEFAULT / rowblockbytes) as u32;
            rowsperstrip = rbps.wrapping_mul(rowblock);
            stripbytes = rbps as u64 * rowblockbytes;
        } else {
            return;
        }
        if rowsperstrip >= self.dir.rowsperstrip || rowsperstrip == 0 {
            return;
        }
        let nstrips = howmany_32(self.dir.imagelength, rowsperstrip);
        if nstrips == 0 {
            return;
        }
        if nstrips > 1_000_000 {
            let fs = self.file_size();
            if offset >= fs || stripbytes > (fs - offset) / (nstrips as u64 - 1) {
                return;
            }
        }
        self.alloc_chopped_up_strip_arrays(nstrips, stripbytes, rowsperstrip);
    }

    fn try_chop_up_uncompressed_bigtiff(&mut self) {
        let stripsize = self.strip_size64();
        if self.strile_bytecount(0) == 0 {
            // only returns for non-read-only handles
        }
        let rowblock = if self.dir.photometric == PHOTOMETRIC_YCBCR as u16 && !self.is_upsampled() {
            self.dir.ycbcrsubsampling[1] as u32
        } else {
            1
        };
        let rowblockbytes = self.vstrip_size64(rowblock);
        if rowblockbytes == 0 || rowblockbytes > 0x7FFF_FFFF {
            return;
        }
        for i in 0..self.dir.nstrips {
            if i == self.dir.nstrips - 1 {
                let rows = self.dir.imagelength.wrapping_sub(i.wrapping_mul(self.dir.rowsperstrip));
                let need = self.vstrip_size64(rows);
                if self.strile_bytecount(i) < need {
                    return;
                }
            } else {
                if self.strile_bytecount(i) != stripsize {
                    return;
                }
                if i > 0 {
                    let a = self.strile_offset(i);
                    let b = self.strile_offset(i - 1).wrapping_add(self.strile_bytecount(i - 1));
                    if a != b {
                        return;
                    }
                }
            }
        }
        let mut rbps = (512u64 * 1024 * 1024 / rowblockbytes) as u32;
        if rbps == 0 {
            rbps = 1;
        }
        let rowsperstrip = rbps.wrapping_mul(rowblock);
        let stripbytes = rbps as u64 * rowblockbytes;
        if rowsperstrip == 0 {
            return;
        }
        let nstrips = howmany_32(self.dir.imagelength, rowsperstrip);
        if nstrips == 0 {
            return;
        }
        if nstrips > 1_000_000 {
            let n = self.dir.nstrips - 1;
            let last_offset = self.strile_offset(n);
            let filesize = self.file_size();
            let last_bytecount = self.strile_bytecount(n);
            if last_offset > filesize || last_bytecount > filesize - last_offset {
                return;
            }
        }
        self.alloc_chopped_up_strip_arrays(nstrips, stripbytes, rowsperstrip);
    }

    // ------------------------------------------------------------ the directory
    /// `TIFFReadDirectory`.
    pub(crate) fn read_directory(&mut self) -> bool {
        let module = "TIFFReadDirectory";
        if self.nextdiroff == 0 {
            self.diroff = self.nextdiroff;
            return false;
        }
        let nextdiroff = self.nextdiroff;
        let dirn = if self.curdir == NON_EXISTENT_DIR { 0 } else { self.curdir + 1 };
        if !self.check_dir_number_and_offset(dirn, nextdiroff) {
            return false;
        }
        let (mut dir, next) = match self.fetch_directory(nextdiroff) {
            Some(x) => x,
            None => {
                self.err(module, format!("Failed to read directory at offset {}", nextdiroff));
                return false;
            }
        };
        self.nextdiroff = next;
        if self.curdir == NON_EXISTENT_DIR {
            self.curdir = 0;
        } else {
            self.curdir += 1;
        }
        // check order
        {
            let mut m: u32 = 0;
            for o in &dir {
                if (o.tag as u32) < m {
                    self.warn("TIFFReadDirectoryCheckOrder", "Invalid TIFF directory; tags are not sorted in ascending order".into());
                    break;
                }
                m = o.tag as u32 + 1;
            }
        }
        for i in 0..dir.len() {
            for j in i + 1..dir.len() {
                if dir[i].tag == dir[j].tag {
                    dir[j].ignore = true;
                }
            }
        }
        self.flags &= !F_CHOPPEDUPARRAYS;
        self.free_directory();
        self.default_directory();
        self.set_field(TIFFTAG_PLANARCONFIG, V::U16(PLANARCONFIG_CONTIG as u16));
        let mut bitspersample_read = false;
        let ok = self.read_directory_body(&mut dir, &mut bitspersample_read);
        if !ok {
            return false;
        }
        self.read_directory_tail(&dir)
    }

    fn find_entry(dir: &[DirEntry], tag: u32) -> Option<usize> {
        dir.iter().position(|e| e.tag as u32 == tag)
    }

    fn read_directory_body(&mut self, dir: &mut Vec<DirEntry>, bitspersample_read: &mut bool) -> bool {
        let module = "TIFFReadDirectory";
        if let Some(i) = Self::find_entry(dir, TIFFTAG_SAMPLESPERPIXEL) {
            let mut dp = dir[i];
            let ok = self.fetch_normal_tag(&mut dp, false);
            // the C code works on the array element itself, so count changes persist
            dir[i] = dp;
            if !ok {
                return false;
            }
            dir[i].ignore = true;
        }
        if let Some(i) = Self::find_entry(dir, TIFFTAG_COMPRESSION) {
            let dp = dir[i];
            let mut r = self.read_scalar(&dp, Tgt::U16);
            if r.as_ref().err() == Some(&DirErr::Count) {
                r = self.read_persample_short(&dp).map(|v| Out::U(v as u64));
            }
            match r {
                Err(e) => {
                    self.output_err(e, module, "Compression", false);
                    return false;
                }
                Ok(v) => {
                    if !self.set_field(TIFFTAG_COMPRESSION, V::U16(v.u() as u16)) {
                        return false;
                    }
                }
            }
            dir[i].ignore = true;
        } else if !self.set_field(TIFFTAG_COMPRESSION, V::U16(COMPRESSION_NONE as u16)) {
            return false;
        }
        // first pass: field info lookup and immediate tags
        for di in 0..dir.len() {
            if !dir[di].ignore {
                let tag = dir[di].tag as u32;
                if self.field(tag).is_none() {
                    let fld = anon_field(tag, dir[di].ftype);
                    self.merge_fields(&[fld]);
                }
            }
            if !dir[di].ignore {
                let tag = dir[di].tag as u32;
                let fip = self.field(tag).cloned().unwrap();
                if fip.bit as i32 == FIELD_IGNORE {
                    dir[di].ignore = true;
                } else {
                    match tag {
                        TIFFTAG_STRIPOFFSETS | TIFFTAG_STRIPBYTECOUNTS | TIFFTAG_TILEOFFSETS | TIFFTAG_TILEBYTECOUNTS => {
                            self.set_field_bit(fip.bit as u32);
                        }
                        TIFFTAG_IMAGEWIDTH | TIFFTAG_IMAGELENGTH | TIFFTAG_IMAGEDEPTH | TIFFTAG_TILELENGTH
                        | TIFFTAG_TILEWIDTH | TIFFTAG_TILEDEPTH | TIFFTAG_PLANARCONFIG | TIFFTAG_ROWSPERSTRIP
                        | TIFFTAG_EXTRASAMPLES => {
                            let mut dp = dir[di];
                            let ok = self.fetch_normal_tag(&mut dp, false);
                            dir[di] = dp;
                            if !ok {
                                return false;
                            }
                            dir[di].ignore = true;
                        }
                        _ => {
                            if !self.check_field_valid_for_codec(tag) {
                                dir[di].ignore = true;
                            }
                        }
                    }
                }
            }
        }
        if !self.field_set(FIELD_IMAGEDIMENSIONS as u32) {
            self.missing_required("ImageLength");
            return false;
        }
        // second pass
        for di in 0..dir.len() {
            if dir[di].ignore {
                continue;
            }
            let tag = dir[di].tag as u32;
            let dp = dir[di];
            match tag {
                TIFFTAG_MINSAMPLEVALUE | TIFFTAG_MAXSAMPLEVALUE | TIFFTAG_BITSPERSAMPLE | TIFFTAG_DATATYPE
                | TIFFTAG_SAMPLEFORMAT => {
                    let mut r = self.read_scalar(&dp, Tgt::U16);
                    if !self.eval_datasize(&dp) {
                        return false;
                    }
                    if r.as_ref().err() == Some(&DirErr::Count) {
                        r = self.read_persample_short(&dp).map(|v| Out::U(v as u64));
                    }
                    match r {
                        Err(e) => {
                            let n = self.field_with_tag(tag).map(|f| f.name.to_string()).unwrap_or("unknown tagname".into());
                            self.output_err(e, module, &n, false);
                            return false;
                        }
                        Ok(v) => {
                            if !self.set_field(tag, V::U16(v.u() as u16)) {
                                return false;
                            }
                            if tag == TIFFTAG_BITSPERSAMPLE {
                                *bitspersample_read = true;
                            }
                        }
                    }
                }
                TIFFTAG_SMINSAMPLEVALUE | TIFFTAG_SMAXSAMPLEVALUE => {
                    let r = if dp.count != self.dir.samplesperpixel as u64 {
                        Err(DirErr::Count)
                    } else {
                        self.read_array(&dp, Tgt::F64, u64::MAX)
                    };
                    if !self.eval_datasize(&dp) {
                        return false;
                    }
                    match r {
                        Err(e) => {
                            let n = self.field_with_tag(tag).map(|f| f.name.to_string()).unwrap_or("unknown tagname".into());
                            self.output_err(e, module, &n, false);
                            return false;
                        }
                        Ok(d) => {
                            let d: Vec<f64> = d.unwrap_or_default().into_iter().map(|o| o.f()).collect();
                            let saved = self.flags;
                            self.flags |= F_PERSAMPLE;
                            let m = self.set_field(tag, V::F64s(d));
                            self.flags = saved;
                            if !m {
                                return false;
                            }
                        }
                    }
                }
                TIFFTAG_STRIPOFFSETS | TIFFTAG_TILEOFFSETS | TIFFTAG_STRIPBYTECOUNTS | TIFFTAG_TILEBYTECOUNTS => {
                    match dp.ftype {
                        TIFF_SHORT | TIFF_LONG | TIFF_LONG8 => {}
                        _ => {
                            let n = self.field_with_tag(tag).map(|f| f.name.to_string()).unwrap_or("unknown tagname".into());
                            self.warn(module, format!("Invalid data type for tag {}", n));
                        }
                    }
                    if tag == TIFFTAG_STRIPOFFSETS || tag == TIFFTAG_TILEOFFSETS {
                        self.dir.stripoffset_entry = dp;
                    } else {
                        self.dir.stripbytecount_entry = dp;
                    }
                    if !self.eval_datasize(&dp) {
                        return false;
                    }
                }
                TIFFTAG_COLORMAP | TIFFTAG_TRANSFERFUNCTION => {
                    let nm = |s: &mut Self| s.field_with_tag(tag).map(|f| f.name.to_string()).unwrap_or("unknown tagname".into());
                    if !*bitspersample_read {
                        let n = nm(self);
                        self.warn(module, format!("Ignoring {} since BitsPerSample tag not found", n));
                        continue;
                    }
                    if self.dir.bitspersample > 24 {
                        let n = nm(self);
                        self.warn(module, format!("Ignoring {} because BitsPerSample={}>24", n, self.dir.bitspersample));
                        continue;
                    }
                    let countpersample = 1u32 << self.dir.bitspersample;
                    let (countrequired, inc) = if tag == TIFFTAG_TRANSFERFUNCTION && dp.count == countpersample as u64 {
                        (countpersample, 0usize)
                    } else {
                        (3 * countpersample, countpersample as usize)
                    };
                    let r = if dp.count != countrequired as u64 {
                        Err(DirErr::Count)
                    } else {
                        self.read_array(&dp, Tgt::U16, u64::MAX)
                    };
                    if !self.eval_datasize(&dp) {
                        return false;
                    }
                    match r {
                        Err(e) => {
                            let n = nm(self);
                            self.output_err(e, module, &n, true);
                        }
                        Ok(v) => {
                            let v: Vec<u16> = v.unwrap_or_default().into_iter().map(|o| o.u() as u16).collect();
                            let planes = vec![
                                v[0..].to_vec(),
                                v.get(inc..).map(|s| s.to_vec()).unwrap_or_default(),
                                v.get(2 * inc..).map(|s| s.to_vec()).unwrap_or_default(),
                            ];
                            self.set_field(tag, V::U16Planes(planes));
                        }
                    }
                }
                TIFFTAG_OSUBFILETYPE => {
                    if let Ok(vo) = self.read_scalar(&dp, Tgt::U16) {
                        let value = match vo.u() as u32 {
                            OFILETYPE_REDUCEDIMAGE => FILETYPE_REDUCEDIMAGE,
                            OFILETYPE_PAGE => FILETYPE_PAGE,
                            _ => 0,
                        };
                        if value != 0 {
                            self.set_field(TIFFTAG_SUBFILETYPE, V::U32(value));
                        }
                    }
                }
                _ => {
                    let mut dp2 = dp;
                    self.fetch_normal_tag(&mut dp2, true);
                    dir[di] = dp2;
                }
            }
        }
        true
    }

    fn check_field_valid_for_codec(&self, tag: u32) -> bool {
        match tag {
            TIFFTAG_PREDICTOR | TIFFTAG_JPEGTABLES | TIFFTAG_JPEGIFOFFSET | TIFFTAG_JPEGIFBYTECOUNT
            | TIFFTAG_JPEGQTABLES | TIFFTAG_JPEGDCTABLES | TIFFTAG_JPEGACTABLES | TIFFTAG_JPEGPROC
            | TIFFTAG_JPEGRESTARTINTERVAL | TIFFTAG_BADFAXLINES | TIFFTAG_CLEANFAXDATA
            | TIFFTAG_CONSECUTIVEBADFAXLINES | TIFFTAG_GROUP3OPTIONS | TIFFTAG_GROUP4OPTIONS
            | TIFFTAG_LERC_PARAMETERS => {}
            _ => return true,
        }
        let c = self.dir.compression as u32;
        if !crate::codecs::is_configured(c as u16) {
            return false;
        }
        match c {
            COMPRESSION_LZW | COMPRESSION_DEFLATE | COMPRESSION_ADOBE_DEFLATE | COMPRESSION_PIXARLOG
            | COMPRESSION_LZMA | COMPRESSION_ZSTD => tag == TIFFTAG_PREDICTOR,
            COMPRESSION_JPEG => tag == TIFFTAG_JPEGTABLES,
            COMPRESSION_CCITTRLE | COMPRESSION_CCITTRLEW | COMPRESSION_CCITTFAX3 | COMPRESSION_CCITTFAX4 => match tag {
                TIFFTAG_BADFAXLINES | TIFFTAG_CLEANFAXDATA | TIFFTAG_CONSECUTIVEBADFAXLINES => true,
                TIFFTAG_GROUP3OPTIONS => c == COMPRESSION_CCITTFAX3,
                TIFFTAG_GROUP4OPTIONS => c == COMPRESSION_CCITTFAX4,
                _ => false,
            },
            _ => false,
        }
    }

    fn read_directory_tail(&mut self, dir: &[DirEntry]) -> bool {
        let module = "TIFFReadDirectory";
        if !self.field_set(FIELD_TILEDIMENSIONS as u32) {
            self.dir.nstrips = self.number_of_strips();
            self.dir.tilewidth = self.dir.imagewidth;
            self.dir.tilelength = self.dir.rowsperstrip;
            self.dir.tiledepth = self.dir.imagedepth;
            self.flags &= !F_ISTILED;
        } else {
            self.dir.nstrips = self.number_of_tiles();
            self.flags |= F_ISTILED;
        }
        if self.dir.nstrips == 0 {
            self.err(module, format!("Cannot handle zero number of {}", if self.is_tiled() { "tiles" } else { "strips" }));
            return false;
        }
        self.dir.stripsperimage = self.dir.nstrips;
        if self.dir.planarconfig == PLANARCONFIG_SEPARATE as u16 {
            self.dir.stripsperimage /= self.dir.samplesperpixel as u32;
        }
        if !self.field_set(FIELD_STRIPOFFSETS as u32) {
            self.missing_required(if self.is_tiled() { "TileOffsets" } else { "StripOffsets" });
            return false;
        }
        if self.dir.stripoffset_entry.tag != 0 {
            let e = self.dir.stripoffset_entry;
            match self.fetch_strip_thing(&e, self.dir.nstrips) {
                Some(a) => self.dir.stripoffset = Some(a),
                None => return false,
            }
        }
        if self.dir.stripbytecount_entry.tag != 0 {
            let e = self.dir.stripbytecount_entry;
            match self.fetch_strip_thing(&e, self.dir.nstrips) {
                Some(a) => self.dir.stripbytecount = Some(a),
                None => return false,
            }
        }
        let cc = color_channels(self.dir.photometric);
        if cc != 0 && self.dir.samplesperpixel as i32 - self.dir.extrasamples as i32 > cc {
            self.warn(module, "Sum of Photometric type-related color channels and ExtraSamples doesn't match SamplesPerPixel. Defining non-color channels as ExtraSamples.".into());
            let old = self.dir.extrasamples as usize;
            let new_n = (self.dir.samplesperpixel as i32 - cc) as u16;
            self.dir.extrasamples = new_n;
            let mut ns = vec![0u16; new_n as usize];
            if old > 0 {
                if let Some(si) = &self.dir.sampleinfo {
                    let m = old.min(ns.len()).min(si.len());
                    ns[..m].copy_from_slice(&si[..m]);
                }
            }
            self.dir.sampleinfo = Some(ns);
        }
        if self.dir.photometric == PHOTOMETRIC_PALETTE as u16 && !self.field_set(FIELD_COLORMAP as u32) {
            if self.dir.bitspersample >= 8 && self.dir.samplesperpixel == 3 {
                self.dir.photometric = PHOTOMETRIC_RGB as u16;
            } else if self.dir.bitspersample >= 8 {
                self.dir.photometric = PHOTOMETRIC_MINISBLACK as u16;
            } else {
                self.missing_required("Colormap");
                return false;
            }
        }
        if self.dir.compression != COMPRESSION_OJPEG as u16 {
            if !self.field_set(FIELD_STRIPBYTECOUNTS as u32) {
                if (self.dir.planarconfig == PLANARCONFIG_CONTIG as u16 && self.dir.nstrips > 1)
                    || (self.dir.planarconfig == PLANARCONFIG_SEPARATE as u16
                        && self.dir.nstrips != self.dir.samplesperpixel as u32)
                {
                    self.missing_required("StripByteCounts");
                    return false;
                }
                self.warn(module, "TIFF directory is missing required \"StripByteCounts\" field, calculating from imagelength".into());
                if !self.estimate_strip_byte_counts(dir) {
                    return false;
                }
            } else if self.dir.nstrips == 1 && self.flags & F_ISTILED == 0 && self.byte_count_looks_bad() {
                self.warn(module, "Bogus \"StripByteCounts\" field, ignoring and calculating from imagelength".into());
                if !self.estimate_strip_byte_counts(dir) {
                    return false;
                }
            } else if self.dir.planarconfig == PLANARCONFIG_CONTIG as u16
                && self.dir.nstrips > 2
                && self.dir.compression == COMPRESSION_NONE as u16
                && self.strile_bytecount(0) != self.strile_bytecount(1)
                && self.strile_bytecount(0) != 0
                && self.strile_bytecount(1) != 0
            {
                self.warn(module, "Wrong \"StripByteCounts\" field, ignoring and calculating from imagelength".into());
                if !self.estimate_strip_byte_counts(dir) {
                    return false;
                }
            }
        }
        if !self.field_set(FIELD_MAXSAMPLEVALUE as u32) {
            if self.dir.bitspersample >= 16 {
                self.dir.maxsamplevalue = 0xFFFF;
            } else {
                self.dir.maxsamplevalue = ((1u32 << self.dir.bitspersample) - 1) as u16;
            }
        }
        crate::codecs::fixup_tags(self);
        if self.dir.planarconfig == PLANARCONFIG_CONTIG as u16
            && self.dir.nstrips == 1
            && self.dir.compression == COMPRESSION_NONE as u16
            && (self.flags & (F_STRIPCHOP | F_ISTILED)) == F_STRIPCHOP
        {
            self.chop_up_single_uncompressed_strip();
        }
        if self.dir.planarconfig == PLANARCONFIG_CONTIG as u16
            && self.dir.compression == COMPRESSION_NONE as u16
            && (self.flags & (F_STRIPCHOP | F_ISTILED)) == F_STRIPCHOP
            && self.strip_size64() > 0x7FFF_FFFF
        {
            self.try_chop_up_uncompressed_bigtiff();
        }
        self.flags &= !F_DIRTYDIRECT;
        self.dir.scanlinesize = self.scanline_size();
        if self.dir.scanlinesize == 0 {
            self.err(module, "Cannot handle zero scanline size".into());
            return false;
        }
        if self.is_tiled() {
            self.dir.tilesize = self.tile_size();
            if self.dir.tilesize == 0 {
                self.err(module, "Cannot handle zero tile size".into());
                return false;
            }
        } else if self.strip_size() == 0 {
            self.err(module, "Cannot handle zero strip size".into());
            return false;
        }
        true
    }

    // ------------------------------------------------------ directory counting
    /// `TIFFAdvanceDirectory` (non-mapped path).
    fn advance_directory(&mut self, nextdiroff: &mut u64, nextdirnum: &mut u32) -> bool {
        let module = "TIFFAdvanceDirectory";
        if !self.check_dir_number_and_offset(*nextdirnum, *nextdiroff) {
            self.err(
                module,
                format!(
                    "Starting directory {} at offset 0x{:x} ({}) might cause an IFD loop",
                    *nextdirnum, *nextdiroff, *nextdiroff
                ),
            );
            *nextdiroff = 0;
            *nextdirnum = 0;
            return false;
        }
        let big = self.flags & F_BIGTIFF != 0;
        let loc = |line: u32| format!("tif_dir.c:{}", line);
        if !big {
            let mut b = [0u8; 2];
            if !self.seek_ok(*nextdiroff) || !self.read_ok(&mut b) {
                self.err(module, format!("{}: {}: Error fetching directory count", loc(1993), self.name));
                return false;
            }
            let dircount = self.rd16(&b);
            let _ = self.seek_file(dircount as u64 * 12, SEEK_CUR);
            let mut b4 = [0u8; 4];
            if !self.read_ok(&mut b4) {
                self.err(module, format!("{}: Error fetching directory link", self.name));
                return false;
            }
            *nextdiroff = self.rd32(&b4) as u64;
        } else {
            let mut b = [0u8; 8];
            if !self.seek_ok(*nextdiroff) || !self.read_ok(&mut b) {
                self.err(module, format!("{}: {}: Error fetching directory count", loc(2020), self.name));
                return false;
            }
            let dircount = self.rd64(&b);
            if dircount > 0xFFFF {
                self.err(module, format!("{}: {}: Error fetching directory count", loc(2029), self.name));
                return false;
            }
            let _ = self.seek_file(dircount * 20, SEEK_CUR);
            let mut b8 = [0u8; 8];
            if !self.read_ok(&mut b8) {
                self.err(module, format!("{}: Error fetching directory link", self.name));
                return false;
            }
            *nextdiroff = self.rd64(&b8);
        }
        if *nextdiroff != 0 {
            *nextdirnum += 1;
            if !self.check_dir_number_and_offset(*nextdirnum, *nextdiroff) {
                self.warn(
                    module,
                    format!(
                        "the next directory {} at offset 0x{:x} ({}) might be an IFD loop. Treating directory {} as last directory",
                        *nextdirnum, *nextdiroff, *nextdiroff, *nextdirnum as i32 - 1
                    ),
                );
                *nextdiroff = 0;
                *nextdirnum -= 1;
            }
        }
        true
    }

    /// `TIFFNumberOfDirectories`.
    pub fn number_of_directories(&mut self) -> u32 {
        let mut nextdiroff = self.hdr_diroff;
        let mut nextdirnum = 0u32;
        let mut n = 0u32;
        while nextdiroff != 0 && self.advance_directory(&mut nextdiroff, &mut nextdirnum) {
            n += 1;
        }
        n
    }
}

fn atoi(s: &str) -> i32 {
    let t = s.trim_start();
    let mut chars = t.chars().peekable();
    let mut neg = false;
    if let Some(&c) = chars.peek() {
        if c == '-' || c == '+' {
            neg = c == '-';
            chars.next();
        }
    }
    let mut v: i64 = 0;
    for c in chars {
        if let Some(d) = c.to_digit(10) {
            v = (v * 10 + d as i64).min(i32::MAX as i64 + 1);
        } else {
            break;
        }
    }
    (if neg { -v } else { v }) as i32
}
