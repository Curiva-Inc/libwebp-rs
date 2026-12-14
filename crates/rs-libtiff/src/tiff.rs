//! The `TIFF` handle: state, I/O callbacks, message sink and `TIFFClientOpen`.
use std::cell::RefCell;
use std::collections::HashMap;

use crate::fieldinfo::*;
use crate::fieldtab::*;

// ---------------------------------------------------------------------------
// Messages (the equivalent of TIFFError / TIFFWarning handlers).
// ---------------------------------------------------------------------------

/// Where libtiff messages go.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sink {
    /// The libtiff default handlers: `module: msg.` / `module: Warning, msg.` on stderr.
    Stderr,
    /// `TIFFSetErrorHandler(NULL)` / `TIFFSetWarningHandler(NULL)`.
    Quiet,
    /// Messages are collected as `E|module|msg` / `W|module|msg` lines.
    Capture,
}

thread_local! {
    static ERR_SINK: RefCell<Sink> = const { RefCell::new(Sink::Stderr) };
    static WARN_SINK: RefCell<Sink> = const { RefCell::new(Sink::Stderr) };
    static CAPTURED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// Sets the error and warning sink of the current thread, returning the previous pair.
pub fn set_sinks(err: Sink, warn: Sink) -> (Sink, Sink) {
    let e = ERR_SINK.with(|s| std::mem::replace(&mut *s.borrow_mut(), err));
    let w = WARN_SINK.with(|s| std::mem::replace(&mut *s.borrow_mut(), warn));
    (e, w)
}

/// Drains the captured message lines of the current thread.
pub fn take_captured() -> Vec<String> {
    CAPTURED.with(|c| std::mem::take(&mut *c.borrow_mut()))
}

fn emit(is_err: bool, module: Option<&str>, msg: &str) {
    let sink = if is_err {
        ERR_SINK.with(|s| *s.borrow())
    } else {
        WARN_SINK.with(|s| *s.borrow())
    };
    match sink {
        Sink::Quiet => {}
        Sink::Stderr => {
            let mut line = String::new();
            if let Some(m) = module {
                line.push_str(m);
                line.push_str(": ");
            }
            if !is_err {
                line.push_str("Warning, ");
            }
            line.push_str(msg);
            line.push_str(".\n");
            eprint!("{line}");
        }
        Sink::Capture => {
            let l = format!("{}|{}|{}", if is_err { 'E' } else { 'W' }, module.unwrap_or(""), msg);
            CAPTURED.with(|c| c.borrow_mut().push(l));
        }
    }
}

// ---------------------------------------------------------------------------
// I/O
// ---------------------------------------------------------------------------

pub const SEEK_SET: i32 = 0;
pub const SEEK_CUR: i32 = 1;
/// `(toff_t)-1`.
pub const SEEK_FAIL: u64 = u64::MAX;

/// The client callbacks of `TIFFClientOpen` (read-only subset).
pub trait TiffIo {
    /// Reads up to `buf.len()` bytes. Negative on error.
    fn read(&mut self, buf: &mut [u8]) -> isize;
    /// Seeks; returns the new offset or [`SEEK_FAIL`].
    fn seek(&mut self, off: u64, whence: i32) -> u64;
    fn size(&self) -> u64;
}

/// The memory reader of `imageio/tiffdec.c` (`MyData`, `MyRead`, `MySeek`).
pub struct MemIo<'a> {
    pub data: &'a [u8],
    pub pos: u64,
}

impl<'a> MemIo<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        MemIo { data, pos: 0 }
    }
}

impl TiffIo for MemIo<'_> {
    fn read(&mut self, buf: &mut [u8]) -> isize {
        let size = self.data.len() as u64;
        let mut n = buf.len() as u64;
        if self.pos.wrapping_add(n) > size {
            n = size.wrapping_sub(self.pos);
        }
        let n = n as i64;
        if n > 0 {
            let p = self.pos as usize;
            buf[..n as usize].copy_from_slice(&self.data[p..p + n as usize]);
            self.pos += n as u64;
        }
        n as isize
    }
    fn seek(&mut self, off: u64, whence: i32) -> u64 {
        let base = match whence {
            SEEK_CUR => self.pos,
            SEEK_SET => 0,
            _ => self.data.len() as u64,
        };
        let off = off.wrapping_add(base);
        if off > self.data.len() as u64 {
            return SEEK_FAIL;
        }
        self.pos = off;
        off
    }
    fn size(&self) -> u64 {
        self.data.len() as u64
    }
}

// ---------------------------------------------------------------------------
// Directory state
// ---------------------------------------------------------------------------

pub const NOSTRIP: u32 = u32::MAX;
pub const NOTILE: u32 = u32::MAX;
pub const NON_EXISTENT_DIR: u32 = u32::MAX;
/// `STRIP_SIZE_DEFAULT` of the reference build.
pub const STRIP_SIZE_DEFAULT: u64 = 8192;

// tif_flags
pub const F_CODERSETUP: u32 = 0x20;
pub const F_SWAB: u32 = 0x80;
pub const F_NOBITREV: u32 = 0x100;
pub const F_MYBUFFER: u32 = 0x200;
pub const F_ISTILED: u32 = 0x400;
pub const F_UPSAMPLED: u32 = 0x4000;
pub const F_STRIPCHOP: u32 = 0x8000;
pub const F_NOREADRAW: u32 = 0x20000;
pub const F_BIGTIFF: u32 = 0x80000;
pub const F_PERSAMPLE: u32 = 0x400000;
pub const F_CHOPPEDUPARRAYS: u32 = 0x4000000;
pub const F_INSUBIFD: u32 = 0x2000;
pub const F_DIRTYDIRECT: u32 = 0x8;

/// A raw directory entry (`TIFFDirEntry`). `offset` keeps the 4 (classic) or 8
/// (BigTIFF) raw bytes of the value/offset field exactly as stored in the file.
#[derive(Clone, Copy, Default, Debug)]
pub struct DirEntry {
    pub tag: u16,
    pub ftype: u16,
    pub count: u64,
    pub offset: [u8; 8],
    pub ignore: bool,
}

/// A custom (non-standard) tag value; `value` is in native layout.
#[derive(Clone, Debug)]
pub struct CustomValue {
    pub tag: u32,
    pub count: i32,
    pub value: Vec<u8>,
}

/// `TIFFDirectory`.
#[derive(Clone, Debug)]
pub struct Directory {
    pub fieldsset: [u32; 4],
    pub imagewidth: u32,
    pub imagelength: u32,
    pub imagedepth: u32,
    pub tilewidth: u32,
    pub tilelength: u32,
    pub tiledepth: u32,
    pub subfiletype: u32,
    pub bitspersample: u16,
    pub sampleformat: u16,
    pub compression: u16,
    pub photometric: u16,
    pub threshholding: u16,
    pub fillorder: u16,
    pub orientation: u16,
    pub samplesperpixel: u16,
    pub rowsperstrip: u32,
    pub minsamplevalue: u16,
    pub maxsamplevalue: u16,
    pub sminsamplevalue: Option<Vec<f64>>,
    pub smaxsamplevalue: Option<Vec<f64>>,
    pub xresolution: f32,
    pub yresolution: f32,
    pub resolutionunit: u16,
    pub planarconfig: u16,
    pub xposition: f32,
    pub yposition: f32,
    pub pagenumber: [u16; 2],
    pub colormap: [Option<Vec<u16>>; 3],
    pub halftonehints: [u16; 2],
    pub extrasamples: u16,
    pub sampleinfo: Option<Vec<u16>>,
    pub row: u32,
    pub curstrip: u32,
    pub scanlinesize: i64,
    pub col: u32,
    pub curtile: u32,
    pub tilesize: i64,
    pub stripsperimage: u32,
    pub nstrips: u32,
    pub stripoffset: Option<Vec<u64>>,
    pub stripbytecount: Option<Vec<u64>>,
    pub stripoffset_entry: DirEntry,
    pub stripbytecount_entry: DirEntry,
    pub nsubifd: u16,
    pub subifd: Option<Vec<u64>>,
    pub ycbcrsubsampling: [u16; 2],
    pub ycbcrpositioning: u16,
    pub transferfunction: [Option<Vec<u16>>; 3],
    pub refblackwhite: Option<Vec<f32>>,
    pub inknames: Option<Vec<u8>>,
    pub inknameslen: i32,
    pub numberofinks: u16,
    pub custom: Vec<CustomValue>,
    pub dirdatasize_read: u64,
}

impl Directory {
    /// `_TIFFResetTifDirAndInitStrileCounters`.
    pub fn reset() -> Directory {
        Directory {
            fieldsset: [0; 4],
            imagewidth: 0,
            imagelength: 0,
            imagedepth: 0,
            tilewidth: 0,
            tilelength: 0,
            tiledepth: 0,
            subfiletype: 0,
            bitspersample: 0,
            sampleformat: 0,
            compression: 0,
            photometric: 0,
            threshholding: 0,
            fillorder: 0,
            orientation: 0,
            samplesperpixel: 0,
            rowsperstrip: 0,
            minsamplevalue: 0,
            maxsamplevalue: 0,
            sminsamplevalue: None,
            smaxsamplevalue: None,
            xresolution: 0.0,
            yresolution: 0.0,
            resolutionunit: 0,
            planarconfig: 0,
            xposition: 0.0,
            yposition: 0.0,
            pagenumber: [0; 2],
            colormap: [None, None, None],
            halftonehints: [0; 2],
            extrasamples: 0,
            sampleinfo: None,
            row: u32::MAX,
            curstrip: NOSTRIP,
            scanlinesize: 0,
            col: u32::MAX,
            curtile: NOTILE,
            tilesize: -1,
            stripsperimage: 0,
            nstrips: 0,
            stripoffset: None,
            stripbytecount: None,
            stripoffset_entry: DirEntry::default(),
            stripbytecount_entry: DirEntry::default(),
            nsubifd: 0,
            subifd: None,
            ycbcrsubsampling: [0; 2],
            ycbcrpositioning: 0,
            transferfunction: [None, None, None],
            refblackwhite: None,
            inknames: None,
            inknameslen: 0,
            numberofinks: 0,
            custom: Vec::new(),
            dirdatasize_read: 0,
        }
    }
}

/// Values of codec-private tags (predictor, fax options, JPEG tables, ...).
#[derive(Clone, Debug, Default)]
pub struct CodecTags {
    pub predictor: u16,
    pub group3options: u32,
    pub badfaxlines: u32,
    pub cleanfaxdata: u16,
    pub badfaxrun: u32,
    pub jpegtables: Vec<u8>,
}

/// Post-decode byte-order fix-up selected by `BitsPerSample`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PostDecode {
    None,
    Swab16,
    Swab24,
    Swab32,
    Swab64,
}

/// Compression scheme implemented by this port (`TIFFFindCODEC`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CodecKind {
    /// `_TIFFSetDefaultCompressionState` (no decoder installed).
    Unsupported,
    Dump,
    PackBits,
    Lzw,
    Fax3,
    Fax4,
    FaxRle,
    Thunder,
    Next,
    Zip,
    Jpeg,
    /// A scheme libtiff knows by name but whose codec is not built in.
    NotConfigured,
}

/// The `TIFF` handle.
pub struct Tiff<'a> {
    pub(crate) io: Box<dyn TiffIo + 'a>,
    pub name: String,
    pub flags: u32,
    pub(crate) hdr_diroff: u64,
    pub(crate) hdr_magic: u16,
    pub(crate) fields: Vec<Field>,
    pub dir: Directory,
    pub(crate) diroff: u64,
    pub(crate) nextdiroff: u64,
    pub(crate) curdir: u32,
    pub(crate) map_off2num: HashMap<u64, u32>,
    pub(crate) map_num2off: HashMap<u32, u64>,
    // raw data buffer
    pub(crate) rawdata: Vec<u8>,
    pub(crate) rawdataoff: i64,
    pub(crate) rawdataloaded: i64,
    pub(crate) rawcp: usize,
    pub(crate) rawcc: i64,
    pub(crate) postdecode: PostDecode,
    pub(crate) codec: CodecKind,
    pub(crate) ctags: CodecTags,
    pub(crate) codec_state: crate::codecs::CodecState,
    pub(crate) pred: crate::predict::PredState,
    /// Optional deflate and JPEG back-ends (see [`crate::traits`]).
    pub(crate) inflater: Option<Box<dyn crate::traits::Inflater>>,
    #[allow(dead_code)] // reserved for the JPEG back-end, which is not wired yet (see traits.rs)
    pub(crate) jpeg: Option<Box<dyn crate::traits::JpegStripDecoder>>,
}

pub(crate) fn field_bit_set(d: &Directory, bit: u32) -> bool {
    d.fieldsset[(bit / 32) as usize] & (1u32 << (bit & 31)) != 0
}

impl<'a> Tiff<'a> {
    // ---- messages -------------------------------------------------------
    pub(crate) fn err(&self, module: &str, msg: String) {
        emit(true, Some(module), &msg);
    }
    pub(crate) fn warn(&self, module: &str, msg: String) {
        emit(false, Some(module), &msg);
    }
    pub(crate) fn err_name(&self, msg: String) {
        emit(true, Some(&self.name), &msg);
    }

    // ---- flags / bits ---------------------------------------------------
    pub fn is_tiled(&self) -> bool {
        self.flags & F_ISTILED != 0
    }
    pub fn is_upsampled(&self) -> bool {
        self.flags & F_UPSAMPLED != 0
    }
    pub fn is_byte_swapped(&self) -> bool {
        self.flags & F_SWAB != 0
    }
    /// `TIFFIsBigEndian`: the file header says `MM`.
    pub fn is_big_endian(&self) -> bool {
        self.hdr_magic == 0x4D4D
    }

    pub fn is_bigtiff(&self) -> bool {
        self.flags & F_BIGTIFF != 0
    }
    pub(crate) fn is_fill_order(&self, o: u16) -> bool {
        self.flags & (o as u32) != 0
    }
    pub(crate) fn field_set(&self, bit: u32) -> bool {
        field_bit_set(&self.dir, bit)
    }
    pub(crate) fn set_field_bit(&mut self, bit: u32) {
        self.dir.fieldsset[(bit / 32) as usize] |= 1u32 << (bit & 31);
    }
    pub(crate) fn clr_field_bit(&mut self, bit: u32) {
        self.dir.fieldsset[(bit / 32) as usize] &= !(1u32 << (bit & 31));
    }

    // ---- file access ----------------------------------------------------
    pub(crate) fn read_file(&mut self, buf: &mut [u8]) -> isize {
        self.io.read(buf)
    }
    pub(crate) fn read_ok(&mut self, buf: &mut [u8]) -> bool {
        self.io.read(buf) == buf.len() as isize
    }
    pub(crate) fn seek_ok(&mut self, off: u64) -> bool {
        self.io.seek(off, SEEK_SET) == off
    }
    pub(crate) fn seek_file(&mut self, off: u64, whence: i32) -> u64 {
        self.io.seek(off, whence)
    }
    pub(crate) fn file_size(&self) -> u64 {
        self.io.size()
    }

    // ---- byte order helpers for header/dir data ----------------------------
    pub(crate) fn rd16(&self, b: &[u8]) -> u16 {
        let v = u16::from_le_bytes([b[0], b[1]]);
        if self.flags & F_SWAB != 0 {
            v.swap_bytes()
        } else {
            v
        }
    }
    pub(crate) fn rd32(&self, b: &[u8]) -> u32 {
        let v = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        if self.flags & F_SWAB != 0 {
            v.swap_bytes()
        } else {
            v
        }
    }
    pub(crate) fn rd64(&self, b: &[u8]) -> u64 {
        let v = u64::from_le_bytes(b[..8].try_into().unwrap());
        if self.flags & F_SWAB != 0 {
            v.swap_bytes()
        } else {
            v
        }
    }

    // ---- allocation checks ----------------------------------------------------
    /// `_TIFFCheckMalloc`: returns false (after the libtiff message) when the
    /// request is empty or overflows.
    pub(crate) fn check_malloc(&self, nmemb: u64, elem: u64, what: &str) -> bool {
        let ok = nmemb != 0
            && elem != 0
            && nmemb.checked_mul(elem).map(|b| b / elem == nmemb && b <= i64::MAX as u64).unwrap_or(false);
        if !ok {
            self.err_name(format!(
                "Failed to allocate memory for {} ({} elements of {} bytes each)",
                what, nmemb as i64, elem as i64
            ));
        }
        ok
    }

    // ---- fields --------------------------------------------------------------
    pub(crate) fn find_field_idx(&self, tag: u32) -> Option<usize> {
        self.fields.binary_search_by(|f| f.tag.cmp(&tag)).ok()
    }
    pub fn field(&self, tag: u32) -> Option<&Field> {
        self.find_field_idx(tag).map(|i| &self.fields[i])
    }
    /// `TIFFFieldWithTag` (warns about unknown tags).
    pub(crate) fn field_with_tag(&self, tag: u32) -> Option<Field> {
        let f = self.field(tag).cloned();
        if f.is_none() {
            self.warn("TIFFFieldWithTag", format!("Warning, unknown tag 0x{:x}", tag));
        }
        f
    }
    pub(crate) fn merge_fields(&mut self, info: &[Field]) {
        for f in info {
            if self.find_field_idx(f.tag).is_none() {
                self.fields.push(f.clone());
                // keep the array sorted so that later lookups succeed
                self.fields.sort_by_key(|x| x.tag);
            }
        }
    }
    pub(crate) fn setup_fields(&mut self) {
        self.fields = TIFF_FIELDS.iter().map(Field::from).collect();
        self.fields.sort_by_key(|x| x.tag);
    }

    // ---- open ------------------------------------------------------------------
    /// `TIFFClientOpen(name, "r", ...)`.
    pub fn client_open(name: &str, io: Box<dyn TiffIo + 'a>) -> Option<Tiff<'a>> {
        let mut t = Tiff {
            io,
            name: name.to_string(),
            flags: 1 | F_STRIPCHOP, // FILLORDER_MSB2LSB | STRIPCHOP_DEFAULT
            hdr_diroff: 0,
            hdr_magic: 0,
            fields: Vec::new(),
            dir: Directory::reset(),
            diroff: 0,
            nextdiroff: 0,
            curdir: NON_EXISTENT_DIR,
            map_off2num: HashMap::new(),
            map_num2off: HashMap::new(),
            rawdata: Vec::new(),
            rawdataoff: 0,
            rawdataloaded: 0,
            rawcp: 0,
            rawcc: 0,
            postdecode: PostDecode::None,
            codec: CodecKind::Unsupported,
            ctags: CodecTags::default(),
            codec_state: Default::default(),
            pred: Default::default(),
            inflater: None,
            jpeg: None,
        };
        t.set_default_compression_state();
        let mut hdr = [0u8; 8];
        if !t.read_ok(&mut hdr) {
            t.err(name, "Cannot read TIFF header".into());
            return None;
        }
        let magic = u16::from_le_bytes([hdr[0], hdr[1]]);
        t.hdr_magic = magic;
        if magic != 0x4949 && magic != 0x4D4D {
            t.err(name, format!("Not a TIFF or MDI file, bad magic number {} (0x{:x})", magic, magic));
            return None;
        }
        if magic == 0x4D4D {
            t.flags |= F_SWAB;
        }
        let version = t.rd16(&hdr[2..4]);
        if version != 42 && version != 43 {
            t.err(name, format!("Not a TIFF file, bad version number {} (0x{:x})", version, version));
            return None;
        }
        if version == 42 {
            t.hdr_diroff = t.rd32(&hdr[4..8]) as u64;
        } else {
            let mut rest = [0u8; 8];
            // the C code reads the remaining 8 bytes of the BigTIFF header, which
            // overlap the classic `tiff_diroff` field: offsetsize(2) unused(2) diroff(8)
            // are laid out as bytes 4..16.
            if !t.read_ok(&mut rest) {
                t.err(name, "Cannot read TIFF header".into());
                return None;
            }
            let offsetsize = t.rd16(&hdr[4..6]);
            let unused = u16::from_le_bytes([hdr[6], hdr[7]]);
            t.hdr_diroff = t.rd64(&rest);
            if offsetsize != 8 {
                t.err(
                    name,
                    format!("Not a TIFF file, bad BigTIFF offsetsize {} (0x{:x})", offsetsize, offsetsize),
                );
                return None;
            }
            if unused != 0 {
                t.err(name, format!("Not a TIFF file, bad BigTIFF unused {} (0x{:x})", unused, unused));
                return None;
            }
            t.flags |= F_BIGTIFF;
        }
        t.flags |= F_MYBUFFER;
        t.nextdiroff = t.hdr_diroff;
        if t.read_directory() {
            Some(t)
        } else {
            None
        }
    }

    /// Opens a TIFF held in memory the way `tiffdec.c` does.
    pub fn open_mem(data: &'a [u8]) -> Option<Tiff<'a>> {
        Tiff::client_open("Memory", Box::new(MemIo::new(data)))
    }
}
