//! `tif_dir.c`, `tif_compress.c` (state handling) and the field defaults of `tif_aux.c`.
use crate::consts::*;
use crate::fieldinfo::*;
use crate::tiff::*;

const DATATYPE_VOID: u32 = 0;
const DATATYPE_INT: u32 = 1;
const DATATYPE_UINT: u32 = 2;
const DATATYPE_IEEEFP: u32 = 3;

/// A value passed to `set_field` or returned by `get_field`.
#[derive(Clone, Debug, PartialEq)]
pub enum V {
    U8(u8),
    I8(i8),
    U16(u16),
    I16(i16),
    U32(u32),
    I32(i32),
    U64(u64),
    I64(i64),
    F32(f32),
    F64(f64),
    Pair(u16, u16),
    /// Colour map or transfer function planes (1 to 3 arrays).
    U16Planes(Vec<Vec<u16>>),
    U16s(Vec<u16>),
    F32s(Vec<f32>),
    F64s(Vec<f64>),
    U64s(Vec<u64>),
    /// ExtraSamples: count and per-sample info.
    Extra(u16, Vec<u16>),
    /// Variable-length custom value: element count and the data in native layout.
    Bytes(u32, Vec<u8>),
    /// A NUL-terminated string (ASCII fields without a count).
    Str(Vec<u8>),
    /// InkNames: byte length and data.
    Ink(u32, Vec<u8>),
}

impl V {
    fn u32(&self) -> u32 {
        match self {
            V::U8(x) => *x as u32,
            V::U16(x) => *x as u32,
            V::U32(x) => *x,
            V::I32(x) => *x as u32,
            V::I16(x) => *x as u32,
            V::I8(x) => *x as u32,
            V::U64(x) => *x as u32,
            V::I64(x) => *x as u32,
            _ => 0,
        }
    }
    fn f64(&self) -> f64 {
        match self {
            V::F64(x) => *x,
            V::F32(x) => *x as f64,
            _ => 0.0,
        }
    }
}

pub fn clamp_double_to_float(v: f64) -> f32 {
    if v > f32::MAX as f64 {
        f32::MAX
    } else if v < -(f32::MAX as f64) {
        -f32::MAX
    } else {
        v as f32
    }
}

pub fn is_pseudo_tag(t: u32) -> bool {
    t > 0xffff
}

fn count_ink_names(tif: &Tiff, s: &[u8], slen: u32) -> u16 {
    let mut i: u16 = 0;
    if slen > 0 {
        let ep = (slen as usize).min(s.len());
        let mut cp = 0usize;
        loop {
            while cp < ep && s[cp] != 0 {
                cp += 1;
            }
            if cp >= ep {
                break;
            }
            cp += 1;
            i = i.wrapping_add(1);
            if cp >= ep {
                return i;
            }
        }
    }
    tif.err(
        "TIFFSetField",
        format!(
            "{}: Invalid InkNames value; no null at given buffer end location {}, after {} ink",
            tif.name, slen, i
        ),
    );
    0
}

impl<'a> Tiff<'a> {
    // ---------------------------------------------------------------- state
    /// `_TIFFSetDefaultCompressionState`.
    pub(crate) fn set_default_compression_state(&mut self) {
        self.codec = CodecKind::Unsupported;
        self.flags &= !(F_NOBITREV | F_NOREADRAW);
    }

    /// `TIFFSetCompressionScheme`.
    pub(crate) fn set_compression_scheme(&mut self, scheme: u16) -> bool {
        self.set_default_compression_state();
        crate::codecs::codec_init(self, scheme);
        true
    }

    /// `(*tif->tif_cleanup)(tif)`.
    pub(crate) fn codec_cleanup(&mut self) {
        self.codec_state = Default::default();
        self.pred = Default::default();
        self.ctags.predictor = 0;
    }

    /// `TIFFFreeDirectory`.
    pub(crate) fn free_directory(&mut self) {
        self.codec_cleanup();
        let keep_ctags = false;
        let _ = keep_ctags;
        self.dir = Directory {
            ..Directory::reset()
        };
        self.dir.fieldsset = [0; 4];
        self.ctags = CodecTags::default();
    }

    /// `TIFFDefaultDirectory`.
    pub(crate) fn default_directory(&mut self) {
        self.setup_fields();
        self.dir = Directory::reset();
        let td = &mut self.dir;
        td.fillorder = FILLORDER_MSB2LSB as u16;
        td.bitspersample = 1;
        td.threshholding = THRESHHOLD_BILEVEL as u16;
        td.orientation = ORIENTATION_TOPLEFT as u16;
        td.samplesperpixel = 1;
        td.rowsperstrip = u32::MAX;
        td.tilewidth = 0;
        td.tilelength = 0;
        td.tiledepth = 1;
        td.resolutionunit = RESUNIT_INCH as u16;
        td.sampleformat = SAMPLEFORMAT_UINT as u16;
        td.imagedepth = 1;
        td.ycbcrsubsampling = [2, 2];
        td.ycbcrpositioning = YCBCRPOSITION_CENTERED as u16;
        td.planarconfig = PLANARCONFIG_CONTIG as u16;
        td.compression = COMPRESSION_NONE as u16;
        td.subfiletype = 0;
        td.minsamplevalue = 0;
        td.maxsamplevalue = 1;
        td.extrasamples = 0;
        td.sampleinfo = None;
        self.postdecode = PostDecode::None;
        self.ctags = CodecTags::default();
        self.set_field(TIFFTAG_COMPRESSION, V::U16(COMPRESSION_NONE as u16));
        self.flags &= !F_ISTILED;
    }

    // ------------------------------------------------------------ set field
    /// `TIFFSetField` (including `OkToChangeTag`).
    pub fn set_field(&mut self, tag: u32, v: V) -> bool {
        if self.field(tag).is_none() {
            self.err(
                "TIFFSetField",
                format!(
                    "{}: Unknown {}tag {}",
                    self.name,
                    if is_pseudo_tag(tag) { "pseudo-" } else { "" },
                    tag
                ),
            );
            return false;
        }
        self.vset_field(tag, v)
    }

    /// The `tif_tagmethods.vsetfield` chain: codec layer first, then `_TIFFVSetField`.
    fn vset_field(&mut self, tag: u32, v: V) -> bool {
        match self.codec {
            CodecKind::Fax3 | CodecKind::Fax4 | CodecKind::FaxRle => match tag {
                TIFFTAG_FAXMODE => {
                    self.codec_state.fax.mode = v.u32() as i32;
                    return true;
                }
                TIFFTAG_FAXFILLFUNC => return true,
                TIFFTAG_GROUP3OPTIONS | TIFFTAG_GROUP4OPTIONS | TIFFTAG_BADFAXLINES
                | TIFFTAG_CLEANFAXDATA | TIFFTAG_CONSECUTIVEBADFAXLINES => {
                    match tag {
                        TIFFTAG_GROUP3OPTIONS => {
                            if self.dir.compression == COMPRESSION_CCITTFAX3 as u16 {
                                self.ctags.group3options = v.u32();
                            }
                        }
                        TIFFTAG_GROUP4OPTIONS => {
                            if self.dir.compression == COMPRESSION_CCITTFAX4 as u16 {
                                self.ctags.group3options = v.u32();
                            }
                        }
                        TIFFTAG_BADFAXLINES => self.ctags.badfaxlines = v.u32(),
                        TIFFTAG_CLEANFAXDATA => self.ctags.cleanfaxdata = v.u32() as u16,
                        _ => self.ctags.badfaxrun = v.u32(),
                    }
                    return match self.field_with_tag(tag) {
                        Some(f) => {
                            self.set_field_bit(f.bit as u32);
                            self.flags |= F_DIRTYDIRECT;
                            true
                        }
                        None => false,
                    };
                }
                _ => {}
            },
            CodecKind::Lzw | CodecKind::Zip => {
                if tag == TIFFTAG_PREDICTOR {
                    self.ctags.predictor = v.u32() as u16;
                    self.pred.predictor = self.ctags.predictor;
                    self.set_field_bit(FIELD_PREDICTOR as u32);
                    self.flags |= F_DIRTYDIRECT;
                    return true;
                }
            }
            CodecKind::Jpeg => {
                if tag == TIFFTAG_JPEGCOLORMODE {
                    return crate::jpeg::set_color_mode(self, v.u32() as u16);
                }
                if tag == TIFFTAG_JPEGQUALITY {
                    self.codec_state.jpeg.quality = v.u32() as i32;
                    return true;
                }
                if tag == TIFFTAG_JPEGTABLESMODE {
                    self.codec_state.jpeg.tablesmode = v.u32() as i32;
                    return true;
                }
                if tag == TIFFTAG_YCBCRSUBSAMPLING {
                    // mark the fact that we have a real value for ycbcrsubsampling
                    self.codec_state.jpeg.ycbcrsampling_fetched = true;
                }
                if tag == TIFFTAG_PHOTOMETRIC {
                    let r = self.vset_field_base(tag, v);
                    crate::jpeg::reset_upsampled(self);
                    return r;
                }
                if tag == TIFFTAG_JPEGTABLES {
                    if let V::Bytes(n, d) = &v {
                        if *n == 0 {
                            // JPEGVSetField: `if (v32 == 0) return 0; /* XXX */`
                            return false;
                        }
                        self.ctags.jpegtables = d.clone();
                        let bit = self.field(tag).map(|f| f.bit as u32).unwrap_or(0);
                        self.set_field_bit(bit);
                        self.flags |= F_DIRTYDIRECT;
                        return true;
                    }
                }
            }
            _ => {}
        }
        self.vset_field_base(tag, v)
    }

    fn bad_value(&self, tag: u32, v: u32) -> bool {
        let name = self.field_with_tag(tag).map(|f| f.name.to_string()).unwrap_or("Unknown".into());
        self.err("_TIFFVSetField", format!("{}: Bad value {} for \"{}\" tag", self.name, v, name));
        false
    }

    /// `_TIFFVSetField`.
    fn vset_field_base(&mut self, tag: u32, val: V) -> bool {
        let module = "_TIFFVSetField";
        let fip = match self.field(tag) {
            Some(f) => f.clone(),
            None => return false,
        };
        let standard_tag = if fip.bit as i32 == FIELD_CUSTOM { 0 } else { tag };
        let mut status = true;
        match standard_tag {
            TIFFTAG_SUBFILETYPE => self.dir.subfiletype = val.u32(),
            TIFFTAG_IMAGEWIDTH => self.dir.imagewidth = val.u32(),
            TIFFTAG_IMAGELENGTH => self.dir.imagelength = val.u32(),
            TIFFTAG_BITSPERSAMPLE => {
                self.dir.bitspersample = val.u32() as u16;
                if self.flags & F_SWAB != 0 {
                    match self.dir.bitspersample {
                        8 => self.postdecode = PostDecode::None,
                        16 => self.postdecode = PostDecode::Swab16,
                        24 => self.postdecode = PostDecode::Swab24,
                        32 => self.postdecode = PostDecode::Swab32,
                        64 | 128 => self.postdecode = PostDecode::Swab64,
                        _ => {}
                    }
                }
            }
            TIFFTAG_COMPRESSION => {
                let v = val.u32() as u16 as u32;
                if self.field_set(FIELD_COMPRESSION as u32) {
                    if self.dir.compression as u32 == v {
                        return true;
                    }
                    self.codec_cleanup();
                    self.flags &= !F_CODERSETUP;
                }
                if self.set_compression_scheme(v as u16) {
                    self.dir.compression = v as u16;
                } else {
                    status = false;
                }
            }
            TIFFTAG_PHOTOMETRIC => self.dir.photometric = val.u32() as u16,
            TIFFTAG_THRESHHOLDING => self.dir.threshholding = val.u32() as u16,
            TIFFTAG_FILLORDER => {
                let v = val.u32() as u16 as u32;
                if v != FILLORDER_LSB2MSB && v != FILLORDER_MSB2LSB {
                    return self.bad_value(tag, v);
                }
                self.dir.fillorder = v as u16;
            }
            TIFFTAG_ORIENTATION => {
                let v = val.u32() as u16 as u32;
                if v < ORIENTATION_TOPLEFT || ORIENTATION_LEFTBOT < v {
                    return self.bad_value(tag, v);
                }
                self.dir.orientation = v as u16;
            }
            TIFFTAG_SAMPLESPERPIXEL => {
                let v = val.u32() as u16 as u32;
                if v == 0 {
                    return self.bad_value(tag, v);
                }
                if v != self.dir.samplesperpixel as u32 {
                    if self.dir.sminsamplevalue.is_some() {
                        self.warn(module, "SamplesPerPixel tag value is changing, but SMinSampleValue tag was read with a different value. Canceling it".into());
                        self.clr_field_bit(FIELD_SMINSAMPLEVALUE as u32);
                        self.dir.sminsamplevalue = None;
                    }
                    if self.dir.smaxsamplevalue.is_some() {
                        self.warn(module, "SamplesPerPixel tag value is changing, but SMaxSampleValue tag was read with a different value. Canceling it".into());
                        self.clr_field_bit(FIELD_SMAXSAMPLEVALUE as u32);
                        self.dir.smaxsamplevalue = None;
                    }
                    if self.dir.transferfunction[0].is_some()
                        && (v as i64 - self.dir.extrasamples as i64 > 1)
                        && !(self.dir.samplesperpixel as i64 - self.dir.extrasamples as i64 > 1)
                    {
                        self.warn(module, "SamplesPerPixel tag value is changing, but TransferFunction was read with a different value. Canceling it".into());
                        self.clr_field_bit(FIELD_TRANSFERFUNCTION as u32);
                        self.dir.transferfunction[0] = None;
                    }
                }
                self.dir.samplesperpixel = v as u16;
            }
            TIFFTAG_ROWSPERSTRIP => {
                let v32 = val.u32();
                if v32 == 0 {
                    return self.bad_value(tag, v32);
                }
                self.dir.rowsperstrip = v32;
                if !self.field_set(FIELD_TILEDIMENSIONS as u32) {
                    self.dir.tilelength = v32;
                    self.dir.tilewidth = self.dir.imagewidth;
                }
            }
            TIFFTAG_MINSAMPLEVALUE => self.dir.minsamplevalue = val.u32() as u16,
            TIFFTAG_MAXSAMPLEVALUE => self.dir.maxsamplevalue = val.u32() as u16,
            TIFFTAG_SMINSAMPLEVALUE | TIFFTAG_SMAXSAMPLEVALUE => {
                let spp = self.dir.samplesperpixel as usize;
                let arr: Vec<f64> = if self.flags & F_PERSAMPLE != 0 {
                    match &val {
                        V::F64s(a) => {
                            let mut a = a.clone();
                            a.resize(spp, 0.0);
                            a
                        }
                        _ => vec![0.0; spp],
                    }
                } else {
                    vec![val.f64(); spp]
                };
                if standard_tag == TIFFTAG_SMINSAMPLEVALUE {
                    self.dir.sminsamplevalue = Some(arr);
                } else {
                    self.dir.smaxsamplevalue = Some(arr);
                }
            }
            TIFFTAG_XRESOLUTION | TIFFTAG_YRESOLUTION => {
                let d = val.f64();
                if d.is_nan() || d < 0.0 {
                    let name = self.field_with_tag(tag).map(|f| f.name.to_string()).unwrap_or("Unknown".into());
                    self.err(module, format!("{}: Bad value {:.6} for \"{}\" tag", self.name, d, name));
                    return false;
                }
                if standard_tag == TIFFTAG_XRESOLUTION {
                    self.dir.xresolution = clamp_double_to_float(d);
                } else {
                    self.dir.yresolution = clamp_double_to_float(d);
                }
            }
            TIFFTAG_PLANARCONFIG => {
                let v = val.u32() as u16 as u32;
                if v != PLANARCONFIG_CONTIG && v != PLANARCONFIG_SEPARATE {
                    return self.bad_value(tag, v);
                }
                self.dir.planarconfig = v as u16;
            }
            TIFFTAG_XPOSITION => self.dir.xposition = clamp_double_to_float(val.f64()),
            TIFFTAG_YPOSITION => self.dir.yposition = clamp_double_to_float(val.f64()),
            TIFFTAG_RESOLUTIONUNIT => {
                let v = val.u32() as u16 as u32;
                if v < RESUNIT_NONE || RESUNIT_CENTIMETER < v {
                    return self.bad_value(tag, v);
                }
                self.dir.resolutionunit = v as u16;
            }
            TIFFTAG_PAGENUMBER => {
                if let V::Pair(a, b) = val {
                    self.dir.pagenumber = [a, b];
                }
            }
            TIFFTAG_HALFTONEHINTS => {
                if let V::Pair(a, b) = val {
                    self.dir.halftonehints = [a, b];
                }
            }
            TIFFTAG_COLORMAP => {
                if self.dir.bitspersample >= 32 {
                    return self.bad_value(tag, self.dir.bitspersample as u32);
                }
                let n = 1usize << self.dir.bitspersample;
                if let V::U16Planes(p) = val {
                    for i in 0..3 {
                        let mut a = p.get(i).cloned().unwrap_or_default();
                        a.resize(n, 0);
                        self.dir.colormap[i] = Some(a);
                    }
                }
            }
            TIFFTAG_EXTRASAMPLES => {
                if let V::Extra(cnt, mut info) = val {
                    let cnt32 = cnt as u32;
                    if cnt > self.dir.samplesperpixel {
                        return self.bad_value(tag, cnt32);
                    }
                    if cnt > 0 && info.len() < cnt as usize {
                        return self.bad_value(tag, cnt32);
                    }
                    for i in 0..cnt as usize {
                        if info[i] as u32 > EXTRASAMPLE_UNASSALPHA {
                            if info[i] == 999 {
                                info[i] = EXTRASAMPLE_UNASSALPHA as u16;
                            } else {
                                return self.bad_value(tag, cnt32);
                            }
                        }
                    }
                    if self.dir.transferfunction[0].is_some()
                        && (self.dir.samplesperpixel as i64 - cnt as i64 > 1)
                        && !(self.dir.samplesperpixel as i64 - self.dir.extrasamples as i64 > 1)
                    {
                        self.warn("setExtraSamples", "ExtraSamples tag value is changing, but TransferFunction was read with a different value. Canceling it".into());
                        self.clr_field_bit(FIELD_TRANSFERFUNCTION as u32);
                        self.dir.transferfunction[0] = None;
                    }
                    self.dir.extrasamples = cnt;
                    info.truncate(cnt as usize);
                    self.dir.sampleinfo = if cnt > 0 { Some(info) } else { None };
                } else {
                    return false;
                }
            }
            TIFFTAG_MATTEING => {
                self.dir.extrasamples = (val.u32() as u16 != 0) as u16;
                if self.dir.extrasamples != 0 {
                    self.dir.sampleinfo = Some(vec![EXTRASAMPLE_ASSOCALPHA as u16]);
                }
            }
            TIFFTAG_TILEWIDTH => {
                let v32 = val.u32();
                if !v32.is_multiple_of(16) {
                    // read-only handle: warning only
                    self.warn(&self.name.clone(), format!("Nonstandard tile width {}, convert file", v32));
                }
                self.dir.tilewidth = v32;
                self.flags |= F_ISTILED;
            }
            TIFFTAG_TILELENGTH => {
                let v32 = val.u32();
                if !v32.is_multiple_of(16) {
                    self.warn(&self.name.clone(), format!("Nonstandard tile length {}, convert file", v32));
                }
                self.dir.tilelength = v32;
                self.flags |= F_ISTILED;
            }
            TIFFTAG_TILEDEPTH => {
                let v32 = val.u32();
                if v32 == 0 {
                    return self.bad_value(tag, v32);
                }
                self.dir.tiledepth = v32;
            }
            TIFFTAG_DATATYPE => {
                let v = val.u32() as u16 as u32;
                let sf = match v {
                    DATATYPE_VOID => SAMPLEFORMAT_VOID,
                    DATATYPE_INT => SAMPLEFORMAT_INT,
                    DATATYPE_UINT => SAMPLEFORMAT_UINT,
                    DATATYPE_IEEEFP => SAMPLEFORMAT_IEEEFP,
                    _ => return self.bad_value(tag, v),
                };
                self.dir.sampleformat = sf as u16;
            }
            TIFFTAG_SAMPLEFORMAT => {
                let v = val.u32() as u16 as u32;
                if v < SAMPLEFORMAT_UINT || SAMPLEFORMAT_COMPLEXIEEEFP < v {
                    return self.bad_value(tag, v);
                }
                self.dir.sampleformat = v as u16;
                if v == SAMPLEFORMAT_COMPLEXINT
                    && self.dir.bitspersample == 32
                    && self.postdecode == PostDecode::Swab32
                {
                    self.postdecode = PostDecode::Swab16;
                } else if (v == SAMPLEFORMAT_COMPLEXINT || v == SAMPLEFORMAT_COMPLEXIEEEFP)
                    && self.dir.bitspersample == 64
                    && self.postdecode == PostDecode::Swab64
                {
                    self.postdecode = PostDecode::Swab32;
                }
            }
            TIFFTAG_IMAGEDEPTH => self.dir.imagedepth = val.u32(),
            TIFFTAG_SUBIFD => {
                if self.flags & F_INSUBIFD == 0 {
                    if let V::Bytes(n, _) | V::Ink(n, _) = &val {
                        let _ = n;
                    }
                    if let V::U64s(a) = &val {
                        self.dir.nsubifd = a.len() as u16;
                        self.dir.subifd = Some(a.clone());
                    }
                } else {
                    self.err(module, format!("{}: Sorry, cannot nest SubIFDs", self.name));
                    status = false;
                }
            }
            TIFFTAG_YCBCRPOSITIONING => self.dir.ycbcrpositioning = val.u32() as u16,
            TIFFTAG_YCBCRSUBSAMPLING => {
                if let V::Pair(a, b) = val {
                    self.dir.ycbcrsubsampling = [a, b];
                }
            }
            TIFFTAG_TRANSFERFUNCTION => {
                if self.dir.bitspersample >= 32 {
                    return self.bad_value(tag, self.dir.bitspersample as u32);
                }
                let count = 1usize << self.dir.bitspersample;
                let v = if (self.dir.samplesperpixel as i32 - self.dir.extrasamples as i32) > 1 { 3 } else { 1 };
                if let V::U16Planes(p) = val {
                    for i in 0..v {
                        let mut a = p.get(i).cloned().unwrap_or_default();
                        a.resize(count, 0);
                        self.dir.transferfunction[i] = Some(a);
                    }
                }
            }
            TIFFTAG_REFERENCEBLACKWHITE => {
                if let V::F32s(a) = val {
                    let mut a = a;
                    a.resize(6, 0.0);
                    self.dir.refblackwhite = Some(a);
                }
            }
            TIFFTAG_INKNAMES => {
                if let V::Ink(len, s) = val {
                    let n = count_ink_names(self, &s, len);
                    status = n > 0;
                    if n > 0 {
                        let mut d = s.clone();
                        d.resize(len as usize, 0);
                        self.dir.inknames = Some(d);
                        self.dir.inknameslen = len as i32;
                        if self.field_set(FIELD_NUMBEROFINKS as u32) {
                            if self.dir.numberofinks != n {
                                self.err(module, format!("Warning {}; Tag {}:\n  Value {} of NumberOfInks is different from the number of inks {}.\n  -> NumberOfInks value adapted to {}", self.name, fip.name, self.dir.numberofinks, n, n));
                                self.dir.numberofinks = n;
                            }
                        } else {
                            self.dir.numberofinks = n;
                            self.set_field_bit(FIELD_NUMBEROFINKS as u32);
                        }
                        if self.field_set(FIELD_SAMPLESPERPIXEL as u32)
                            && self.dir.numberofinks != self.dir.samplesperpixel
                        {
                            self.err(module, format!("Warning {}; Tag {}:\n  Value {} of NumberOfInks is different from the SamplesPerPixel value {}", self.name, fip.name, self.dir.numberofinks, self.dir.samplesperpixel));
                        }
                    }
                }
            }
            TIFFTAG_NUMBEROFINKS => {
                let v = val.u32() as u16 as u32;
                if self.field_set(FIELD_INKNAMES as u32) {
                    if v != self.dir.numberofinks as u32 {
                        self.err(module, format!("Error {}; Tag {}:\n  It is not possible to set the value {} for NumberOfInks\n  which is different from the number of inks in the InkNames tag ({})", self.name, fip.name, v, self.dir.numberofinks));
                        status = false;
                    }
                } else {
                    self.dir.numberofinks = v as u16;
                    if self.field_set(FIELD_SAMPLESPERPIXEL as u32) && self.dir.numberofinks != self.dir.samplesperpixel {
                        self.err(module, format!("Warning {}; Tag {}:\n  Value {} of NumberOfInks is different from the SamplesPerPixel value {}", self.name, fip.name, v, self.dir.samplesperpixel));
                    }
                }
            }
            TIFFTAG_PERSAMPLE => {
                let v = val.u32() as u16 as u32;
                if v == PERSAMPLE_MULTI {
                    self.flags |= F_PERSAMPLE;
                } else {
                    self.flags &= !F_PERSAMPLE;
                }
            }
            _ => {
                if fip.bit as i32 == FIELD_IGNORE {
                    self.err(module, format!("{}: Ignored {}tag \"{}\" (not supported by libtiff)", self.name, if is_pseudo_tag(tag) { "pseudo-" } else { "" }, fip.name));
                    return false;
                }
                if fip.bit as i32 != FIELD_CUSTOM {
                    self.err(module, format!("{}: Invalid {}tag \"{}\" (not supported by codec)", self.name, if is_pseudo_tag(tag) { "pseudo-" } else { "" }, fip.name));
                    return false;
                }
                match self.set_custom(&fip, val) {
                    Some(s) => status = s,
                    None => return false,
                }
            }
        }
        if status {
            if let Some(f2) = self.field_with_tag(tag) {
                self.set_field_bit(f2.bit as u32);
            }
            self.flags |= F_DIRTYDIRECT;
        }
        status
    }

    /// The `default:` branch of `_TIFFVSetField`: custom-tag storage. Returns
    /// `None` for the paths that `return 0` directly (no field bit update).
    fn set_custom(&mut self, fip: &Field, val: V) -> Option<bool> {
        let module = "_TIFFVSetField";
        let tag = fip.tag;
        let tv_size = setget_size(fip.sg);
        // find / create the slot
        let idx = match self.dir.custom.iter().position(|c| c.tag == tag) {
            Some(i) => {
                self.dir.custom[i].value = Vec::new();
                i
            }
            None => {
                self.dir.custom.push(CustomValue { tag, count: 0, value: Vec::new() });
                self.dir.custom.len() - 1
            }
        };
        if tv_size == 0 {
            self.err(module, format!("{}: Bad field type {} for \"{}\"", self.name, fip.ftype, fip.name));
            return Some(false);
        }
        if fip.ftype == TIFF_ASCII {
            let (ma, data): (u32, Vec<u8>) = if fip.passcount {
                match val {
                    V::Bytes(c, d) => (c, d),
                    _ => (0, Vec::new()),
                }
            } else {
                match val {
                    V::Str(mut d) => {
                        let len = d.iter().position(|&b| b == 0).unwrap_or(d.len()) + 1;
                        if len >= 0x8000_0000 {
                            self.err(module, format!("{}: Too long string value for \"{}\". Maximum supported is 2147483647 bytes", self.name, fip.name));
                            return Some(false);
                        }
                        d.truncate(len - 1);
                        d.push(0);
                        (len as u32, d)
                    }
                    _ => (0, Vec::new()),
                }
            };
            self.dir.custom[idx].count = ma as i32;
            let mut d = data;
            d.resize(ma as usize, 0);
            if ma > 0 {
                self.dir.custom[idx].value = d;
            }
            return Some(true);
        }
        // numeric
        let (count, mut bytes): (i32, Vec<u8>) = if fip.passcount {
            match val {
                V::Bytes(c, ref d) => (c as i32, d.clone()),
                _ => (0, Vec::new()),
            }
        } else if fip.writecount == TIFF_VARIABLE || fip.writecount == TIFF_VARIABLE2 {
            (1, Vec::new())
        } else if fip.writecount == TIFF_SPP {
            (self.dir.samplesperpixel as i32, Vec::new())
        } else {
            (fip.writecount, Vec::new())
        };
        self.dir.custom[idx].count = count;
        if count == 0 {
            self.warn(
                module,
                format!(
                    "{}: Null count for \"{}\" (type {}, writecount {}, passcount {})",
                    self.name, fip.name, fip.ftype, fip.writecount, fip.passcount as i32
                ),
            );
            return Some(true);
        }
        if !self.check_malloc(count as u64, tv_size as u64, "custom tag binary object") {
            return Some(false);
        }
        let total = count as usize * tv_size;
        let is_array = fip.passcount
            || fip.writecount == TIFF_VARIABLE
            || fip.writecount == TIFF_VARIABLE2
            || fip.writecount == TIFF_SPP
            || count > 1;
        if is_array {
            bytes.resize(total, 0);
            // Classic TIFF: LONG8 values must fit in 32 bits
            if self.flags & F_BIGTIFF == 0 {
                if fip.ftype == TIFF_LONG8 || fip.ftype == TIFF_IFD8 {
                    for i in 0..count as usize {
                        let x = u64::from_ne_bytes(bytes[i * 8..i * 8 + 8].try_into().unwrap());
                        if x > 0xffff_ffff {
                            self.err(module, format!("{}: Bad {} value {} at {}. array position for \"{}\" tag {} in ClassicTIFF. Tag won't be written to file", self.name, if fip.ftype == TIFF_LONG8 { "LONG8" } else { "IFD8" }, x, i, fip.name, tag));
                            self.dir.custom.remove(idx);
                            return None;
                        }
                    }
                } else if fip.ftype == TIFF_SLONG8 {
                    for i in 0..count as usize {
                        let x = i64::from_ne_bytes(bytes[i * 8..i * 8 + 8].try_into().unwrap());
                        if x > 2147483647 || x < -2147483648 {
                            self.err(module, format!("{}: Bad SLONG8 value {} at {}. array position for \"{}\" tag {} in ClassicTIFF. Tag won't be written to file", self.name, x, i, fip.name, tag));
                            self.dir.custom.remove(idx);
                            return None;
                        }
                    }
                }
            }
            self.dir.custom[idx].value = bytes;
            return Some(true);
        }
        // single value; scalar V in `val`
        let mut out = vec![0u8; tv_size];
        let mut ok = true;
        match fip.ftype {
            TIFF_BYTE | TIFF_UNDEFINED | TIFF_SBYTE => out[0] = val.u32() as u8,
            TIFF_SHORT | TIFF_SSHORT => out.copy_from_slice(&(val.u32() as u16).to_ne_bytes()),
            TIFF_LONG | TIFF_IFD | TIFF_SLONG => out.copy_from_slice(&val.u32().to_ne_bytes()),
            TIFF_LONG8 | TIFF_IFD8 => {
                let x = if let V::U64(x) = val { x } else { val.u32() as u64 };
                out.copy_from_slice(&x.to_ne_bytes());
                if self.flags & F_BIGTIFF == 0 && x > 0xffff_ffff {
                    self.err(module, format!("{}: Bad LONG8 or IFD8 value {} for \"{}\" tag {} in ClassicTIFF. Tag won't be written to file", self.name, x, fip.name, tag));
                    self.dir.custom.remove(idx);
                    return None;
                }
            }
            TIFF_SLONG8 => {
                let x = if let V::I64(x) = val { x } else { val.u32() as i32 as i64 };
                out.copy_from_slice(&x.to_ne_bytes());
                if self.flags & F_BIGTIFF == 0 && !(-2147483648..=2147483647).contains(&x) {
                    self.err(module, format!("{}: Bad SLONG8 value {} for \"{}\" tag {} in ClassicTIFF. Tag won't be written to file", self.name, x, fip.name, tag));
                    self.dir.custom.remove(idx);
                    return None;
                }
            }
            TIFF_RATIONAL | TIFF_SRATIONAL => {
                if tv_size == 8 {
                    out.copy_from_slice(&val.f64().to_ne_bytes());
                } else {
                    out.copy_from_slice(&(val.f64() as f32).to_ne_bytes());
                }
            }
            TIFF_FLOAT => out.copy_from_slice(&clamp_double_to_float(val.f64()).to_ne_bytes()),
            TIFF_DOUBLE => out.copy_from_slice(&val.f64().to_ne_bytes()),
            _ => {
                ok = false;
            }
        }
        self.dir.custom[idx].value = out;
        Some(ok)
    }

    // ------------------------------------------------------------ get field
    /// `TIFFGetField`.
    pub fn get_field(&mut self, tag: u32) -> Option<V> {
        let fip = self.field(tag)?.clone();
        if is_pseudo_tag(tag) || self.field_set(fip.bit as u32) {
            self.vget_field(tag, &fip)
        } else {
            None
        }
    }

    fn vget_field(&mut self, tag: u32, fip: &Field) -> Option<V> {
        match self.codec {
            CodecKind::Fax3 | CodecKind::Fax4 | CodecKind::FaxRle => match tag {
                TIFFTAG_GROUP3OPTIONS | TIFFTAG_GROUP4OPTIONS => {
                    return Some(V::U32(self.ctags.group3options))
                }
                TIFFTAG_BADFAXLINES => return Some(V::U32(self.ctags.badfaxlines)),
                TIFFTAG_CLEANFAXDATA => return Some(V::U16(self.ctags.cleanfaxdata)),
                TIFFTAG_CONSECUTIVEBADFAXLINES => return Some(V::U32(self.ctags.badfaxrun)),
                _ => {}
            },
            CodecKind::Lzw | CodecKind::Zip => {
                if tag == TIFFTAG_PREDICTOR {
                    return Some(V::U16(self.pred.predictor));
                }
            }
            CodecKind::Jpeg => {
                if tag == TIFFTAG_JPEGCOLORMODE {
                    return Some(V::U16(self.codec_state.jpeg.colormode));
                }
                if tag == TIFFTAG_JPEGQUALITY {
                    return Some(V::U32(self.codec_state.jpeg.quality as u32));
                }
                if tag == TIFFTAG_JPEGTABLESMODE {
                    return Some(V::U32(self.codec_state.jpeg.tablesmode as u32));
                }
                if tag == TIFFTAG_JPEGTABLES {
                    let d = self.ctags.jpegtables.clone();
                    return Some(V::Bytes(d.len() as u32, d));
                }
            }
            _ => {}
        }
        let td = &self.dir;
        Some(match tag {
            TIFFTAG_SUBFILETYPE => V::U32(td.subfiletype),
            TIFFTAG_IMAGEWIDTH => V::U32(td.imagewidth),
            TIFFTAG_IMAGELENGTH => V::U32(td.imagelength),
            TIFFTAG_BITSPERSAMPLE => V::U16(td.bitspersample),
            TIFFTAG_COMPRESSION => V::U16(td.compression),
            TIFFTAG_PHOTOMETRIC => V::U16(td.photometric),
            TIFFTAG_THRESHHOLDING => V::U16(td.threshholding),
            TIFFTAG_FILLORDER => V::U16(td.fillorder),
            TIFFTAG_ORIENTATION => V::U16(td.orientation),
            TIFFTAG_SAMPLESPERPIXEL => V::U16(td.samplesperpixel),
            TIFFTAG_ROWSPERSTRIP => V::U32(td.rowsperstrip),
            TIFFTAG_MINSAMPLEVALUE => V::U16(td.minsamplevalue),
            TIFFTAG_MAXSAMPLEVALUE => V::U16(td.maxsamplevalue),
            TIFFTAG_SMINSAMPLEVALUE | TIFFTAG_SMAXSAMPLEVALUE => {
                let a = if tag == TIFFTAG_SMINSAMPLEVALUE { td.sminsamplevalue.as_ref() } else { td.smaxsamplevalue.as_ref() };
                let a = a?;
                if self.flags & F_PERSAMPLE != 0 {
                    V::F64s(a.clone())
                } else {
                    let mut v = a[0];
                    for i in 1..td.samplesperpixel as usize {
                        if tag == TIFFTAG_SMINSAMPLEVALUE {
                            if a[i] < v {
                                v = a[i];
                            }
                        } else if a[i] > v {
                            v = a[i];
                        }
                    }
                    V::F64(v)
                }
            }
            TIFFTAG_XRESOLUTION => V::F32(td.xresolution),
            TIFFTAG_YRESOLUTION => V::F32(td.yresolution),
            TIFFTAG_PLANARCONFIG => V::U16(td.planarconfig),
            TIFFTAG_XPOSITION => V::F32(td.xposition),
            TIFFTAG_YPOSITION => V::F32(td.yposition),
            TIFFTAG_RESOLUTIONUNIT => V::U16(td.resolutionunit),
            TIFFTAG_PAGENUMBER => V::Pair(td.pagenumber[0], td.pagenumber[1]),
            TIFFTAG_HALFTONEHINTS => V::Pair(td.halftonehints[0], td.halftonehints[1]),
            TIFFTAG_COLORMAP => V::U16Planes(
                (0..3).map(|i| td.colormap[i].clone().unwrap_or_default()).collect(),
            ),
            TIFFTAG_STRIPOFFSETS | TIFFTAG_TILEOFFSETS => V::U64s(td.stripoffset.clone()?),
            TIFFTAG_STRIPBYTECOUNTS | TIFFTAG_TILEBYTECOUNTS => V::U64s(td.stripbytecount.clone()?),
            TIFFTAG_MATTEING => V::U16(
                (td.extrasamples == 1
                    && td.sampleinfo.as_ref().map(|s| s[0] == EXTRASAMPLE_ASSOCALPHA as u16).unwrap_or(false))
                    as u16,
            ),
            TIFFTAG_EXTRASAMPLES => V::Extra(td.extrasamples, td.sampleinfo.clone().unwrap_or_default()),
            TIFFTAG_TILEWIDTH => V::U32(td.tilewidth),
            TIFFTAG_TILELENGTH => V::U32(td.tilelength),
            TIFFTAG_TILEDEPTH => V::U32(td.tiledepth),
            TIFFTAG_DATATYPE => match td.sampleformat as u32 {
                SAMPLEFORMAT_UINT => V::U16(DATATYPE_UINT as u16),
                SAMPLEFORMAT_INT => V::U16(DATATYPE_INT as u16),
                SAMPLEFORMAT_IEEEFP => V::U16(DATATYPE_IEEEFP as u16),
                SAMPLEFORMAT_VOID => V::U16(DATATYPE_VOID as u16),
                _ => return Some(V::U16(0)),
            },
            TIFFTAG_SAMPLEFORMAT => V::U16(td.sampleformat),
            TIFFTAG_IMAGEDEPTH => V::U32(td.imagedepth),
            TIFFTAG_SUBIFD => V::U64s(td.subifd.clone().unwrap_or_default()),
            TIFFTAG_YCBCRPOSITIONING => V::U16(td.ycbcrpositioning),
            TIFFTAG_YCBCRSUBSAMPLING => V::Pair(td.ycbcrsubsampling[0], td.ycbcrsubsampling[1]),
            TIFFTAG_TRANSFERFUNCTION => {
                let n = if td.samplesperpixel as i32 - td.extrasamples as i32 > 1 { 3 } else { 1 };
                V::U16Planes((0..n).map(|i| td.transferfunction[i].clone().unwrap_or_default()).collect())
            }
            TIFFTAG_REFERENCEBLACKWHITE => V::F32s(td.refblackwhite.clone()?),
            TIFFTAG_INKNAMES => V::Ink(td.inknameslen as u32, td.inknames.clone().unwrap_or_default()),
            TIFFTAG_NUMBEROFINKS => V::U16(td.numberofinks),
            _ => return self.get_custom(tag, fip),
        })
    }

    fn get_custom(&self, tag: u32, fip: &Field) -> Option<V> {
        if fip.bit as i32 != FIELD_CUSTOM {
            self.err(
                "_TIFFVGetField",
                format!(
                    "{}: Invalid {}tag \"{}\" (not supported by codec)",
                    self.name,
                    if is_pseudo_tag(tag) { "pseudo-" } else { "" },
                    fip.name
                ),
            );
            return None;
        }
        let tv = self.dir.custom.iter().find(|c| c.tag == tag)?;
        if fip.passcount {
            return Some(V::Bytes(tv.count as u32, tv.value.clone()));
        }
        if fip.tag == TIFFTAG_DOTRANGE && fip.name == "DotRange" {
            let a = u16::from_ne_bytes([tv.value[0], tv.value[1]]);
            let b = u16::from_ne_bytes([tv.value[2], tv.value[3]]);
            return Some(V::Pair(a, b));
        }
        if fip.ftype == TIFF_ASCII
            || fip.readcount == TIFF_VARIABLE
            || fip.readcount == TIFF_VARIABLE2
            || fip.readcount == TIFF_SPP
            || tv.count > 1
        {
            return Some(V::Bytes(tv.count as u32, tv.value.clone()));
        }
        let b = &tv.value;
        let sz = setget_size(fip.sg);
        Some(match fip.ftype {
            TIFF_BYTE | TIFF_UNDEFINED => V::U8(b[0]),
            TIFF_SBYTE => V::I8(b[0] as i8),
            TIFF_SHORT => V::U16(u16::from_ne_bytes([b[0], b[1]])),
            TIFF_SSHORT => V::I16(i16::from_ne_bytes([b[0], b[1]])),
            TIFF_LONG | TIFF_IFD => V::U32(u32::from_ne_bytes(b[..4].try_into().unwrap())),
            TIFF_SLONG => V::I32(i32::from_ne_bytes(b[..4].try_into().unwrap())),
            TIFF_LONG8 | TIFF_IFD8 => V::U64(u64::from_ne_bytes(b[..8].try_into().unwrap())),
            TIFF_SLONG8 => V::I64(i64::from_ne_bytes(b[..8].try_into().unwrap())),
            TIFF_RATIONAL | TIFF_SRATIONAL => {
                if sz == 8 {
                    V::F64(f64::from_ne_bytes(b[..8].try_into().unwrap()))
                } else {
                    V::F32(f32::from_ne_bytes(b[..4].try_into().unwrap()))
                }
            }
            TIFF_FLOAT => V::F32(f32::from_ne_bytes(b[..4].try_into().unwrap())),
            TIFF_DOUBLE => V::F64(f64::from_ne_bytes(b[..8].try_into().unwrap())),
            _ => return None,
        })
    }

    /// `TIFFGetFieldDefaulted`.
    pub fn get_field_defaulted(&mut self, tag: u32) -> Option<V> {
        if let Some(v) = self.get_field(tag) {
            return Some(v);
        }
        let td = &self.dir;
        Some(match tag {
            TIFFTAG_SUBFILETYPE => V::U32(td.subfiletype),
            TIFFTAG_BITSPERSAMPLE => V::U16(td.bitspersample),
            TIFFTAG_THRESHHOLDING => V::U16(td.threshholding),
            TIFFTAG_FILLORDER => V::U16(td.fillorder),
            TIFFTAG_ORIENTATION => V::U16(td.orientation),
            TIFFTAG_SAMPLESPERPIXEL => V::U16(td.samplesperpixel),
            TIFFTAG_ROWSPERSTRIP => V::U32(td.rowsperstrip),
            TIFFTAG_MINSAMPLEVALUE => V::U16(td.minsamplevalue),
            TIFFTAG_MAXSAMPLEVALUE => V::U16(if td.bitspersample > 0 {
                if td.bitspersample <= 16 {
                    ((1u32 << td.bitspersample) - 1) as u16
                } else {
                    65535
                }
            } else {
                0
            }),
            TIFFTAG_PLANARCONFIG => V::U16(td.planarconfig),
            TIFFTAG_RESOLUTIONUNIT => V::U16(td.resolutionunit),
            TIFFTAG_PREDICTOR => {
                if matches!(self.codec, CodecKind::Lzw | CodecKind::Zip) {
                    V::U16(self.pred.predictor)
                } else {
                    self.err(
                        &self.name,
                        "Cannot get \"Predictor\" tag as plugin is not configured".into(),
                    );
                    return None;
                }
            }
            TIFFTAG_DOTRANGE => V::Pair(
                0,
                if td.bitspersample <= 16 { ((1u32 << td.bitspersample) - 1) as u16 } else { 65535 },
            ),
            TIFFTAG_INKSET => V::U16(INKSET_CMYK as u16),
            TIFFTAG_NUMBEROFINKS => V::U16(4),
            TIFFTAG_EXTRASAMPLES => V::Extra(td.extrasamples, td.sampleinfo.clone().unwrap_or_default()),
            TIFFTAG_MATTEING => V::U16(
                (td.extrasamples == 1
                    && td.sampleinfo.as_ref().map(|s| s[0] == EXTRASAMPLE_ASSOCALPHA as u16).unwrap_or(false))
                    as u16,
            ),
            TIFFTAG_TILEDEPTH => V::U32(td.tiledepth),
            TIFFTAG_DATATYPE => V::U16(td.sampleformat.wrapping_sub(1)),
            TIFFTAG_SAMPLEFORMAT => V::U16(td.sampleformat),
            TIFFTAG_IMAGEDEPTH => V::U32(td.imagedepth),
            TIFFTAG_YCBCRCOEFFICIENTS => V::F32s(vec![0.299, 0.587, 0.114]),
            TIFFTAG_YCBCRSUBSAMPLING => V::Pair(td.ycbcrsubsampling[0], td.ycbcrsubsampling[1]),
            TIFFTAG_YCBCRPOSITIONING => V::U16(td.ycbcrpositioning),
            TIFFTAG_WHITEPOINT => {
                let (x0, y0, z0) = (96.4250f32, 100.0f32, 82.468f32);
                V::F32s(vec![x0 / (x0 + y0 + z0), y0 / (x0 + y0 + z0)])
            }
            TIFFTAG_TRANSFERFUNCTION => {
                if self.dir.transferfunction[0].is_none() && !self.default_transfer_function() {
                    self.err(&self.name, "No space for \"TransferFunction\" tag".into());
                    return None;
                }
                let td = &self.dir;
                let n = if td.samplesperpixel as i32 - td.extrasamples as i32 > 1 { 3 } else { 1 };
                V::U16Planes((0..n).map(|i| td.transferfunction[i].clone().unwrap_or_default()).collect())
            }
            TIFFTAG_REFERENCEBLACKWHITE => {
                if self.dir.refblackwhite.is_none() {
                    self.default_ref_black_white();
                }
                V::F32s(self.dir.refblackwhite.clone().unwrap())
            }
            _ => return None,
        })
    }

    fn default_transfer_function(&mut self) -> bool {
        let td = &mut self.dir;
        td.transferfunction = [None, None, None];
        if td.bitspersample > 24 {
            return false;
        }
        let n = 1usize << td.bitspersample;
        let mut t0 = vec![0u16; n];
        for i in 1..n {
            let t = i as f64 / (n as f64 - 1.0);
            t0[i] = (65535.0 * t.powf(2.2) + 0.5).floor() as u16;
        }
        if td.samplesperpixel as i32 - td.extrasamples as i32 > 1 {
            td.transferfunction[1] = Some(t0.clone());
            td.transferfunction[2] = Some(t0.clone());
        }
        td.transferfunction[0] = Some(t0);
        true
    }

    fn default_ref_black_white(&mut self) {
        let td = &mut self.dir;
        let mut r = vec![0f32; 6];
        if td.photometric == PHOTOMETRIC_YCBCR as u16 {
            r[0] = 0.0;
            r[1] = 255.0;
            r[3] = 255.0;
            r[5] = 255.0;
            r[2] = 128.0;
            r[4] = 128.0;
        } else {
            for i in 0..3 {
                r[2 * i] = 0.0;
                r[2 * i + 1] = if td.bitspersample < 64 {
                    ((1u64 << td.bitspersample) - 1) as f32
                } else {
                    u64::MAX as f32
                };
            }
        }
        td.refblackwhite = Some(r);
    }

    // convenient typed accessors (defaulted)
    pub fn get_u16_defaulted(&mut self, tag: u32) -> Option<u16> {
        match self.get_field_defaulted(tag)? {
            V::U16(x) => Some(x),
            _ => None,
        }
    }
}
