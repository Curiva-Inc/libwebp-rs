//! Compression-scheme dispatch (`tif_codec.c`, `tif_compress.c`) and the simple codecs
//! (`tif_dumpmode.c`, `tif_packbits.c`, `tif_thunder.c`, `tif_next.c`).
use crate::consts::*;
use crate::fax3::{self, FaxDecoder};
use crate::fieldinfo::Field;
use crate::fieldtab::*;
use crate::predict;
use crate::tiff::*;

/// Codec-private decoder state.
#[derive(Default)]
pub(crate) struct CodecState {
    pub lzw: crate::lzw::Lzw,
    pub fax: fax3::FaxState,
    pub fax_dec: Option<FaxDecoder>,
    pub zip: crate::zip::ZipState,
    pub jpeg: crate::jpeg::JpegState,
}

/// `_TIFFBuiltinCODECS` names.
pub(crate) fn codec_name(scheme: u16) -> Option<&'static str> {
    Some(match scheme as u32 {
        COMPRESSION_NONE => "None",
        COMPRESSION_LZW => "LZW",
        COMPRESSION_PACKBITS => "PackBits",
        COMPRESSION_THUNDERSCAN => "ThunderScan",
        COMPRESSION_NEXT => "NeXT",
        COMPRESSION_JPEG => "JPEG",
        COMPRESSION_OJPEG => "Old-style JPEG",
        COMPRESSION_CCITTRLE => "CCITT RLE",
        COMPRESSION_CCITTRLEW => "CCITT RLE/W",
        COMPRESSION_CCITTFAX3 => "CCITT Group 3",
        COMPRESSION_CCITTFAX4 => "CCITT Group 4",
        COMPRESSION_JBIG => "ISO JBIG",
        COMPRESSION_DEFLATE => "Deflate",
        COMPRESSION_ADOBE_DEFLATE => "AdobeDeflate",
        COMPRESSION_PIXARLOG => "PixarLog",
        COMPRESSION_SGILOG => "SGILog",
        COMPRESSION_SGILOG24 => "SGILog24",
        COMPRESSION_LZMA => "LZMA",
        COMPRESSION_ZSTD => "ZSTD",
        COMPRESSION_WEBP => "WEBP",
        COMPRESSION_LERC => "LERC",
        _ => return None,
    })
}

/// `TIFFIsCODECConfigured` for this port's build.
pub(crate) fn is_configured(scheme: u16) -> bool {
    matches!(
        scheme as u32,
        COMPRESSION_NONE
            | COMPRESSION_LZW
            | COMPRESSION_PACKBITS
            | COMPRESSION_THUNDERSCAN
            | COMPRESSION_NEXT
            | COMPRESSION_JPEG
            | COMPRESSION_CCITTRLE
            | COMPRESSION_CCITTRLEW
            | COMPRESSION_CCITTFAX3
            | COMPRESSION_CCITTFAX4
            | COMPRESSION_DEFLATE
            | COMPRESSION_ADOBE_DEFLATE
    )
}

fn merge(t: &mut Tiff, defs: &[crate::fieldinfo::FieldDef]) {
    let v: Vec<Field> = defs.iter().map(Field::from).collect();
    t.merge_fields(&v);
}

/// `TIFFSetCompressionScheme` body after `_TIFFSetDefaultCompressionState`: the codec's init.
pub(crate) fn codec_init(t: &mut Tiff, scheme: u16) {
    t.codec_state = CodecState::default();
    t.pred = predict::PredState::default();
    t.ctags = CodecTags::default();
    let s = scheme as u32;
    t.codec = match s {
        COMPRESSION_NONE => CodecKind::Dump,
        COMPRESSION_LZW => {
            merge(t, &PREDICT_FIELDS);
            CodecKind::Lzw
        }
        COMPRESSION_PACKBITS => CodecKind::PackBits,
        COMPRESSION_THUNDERSCAN => CodecKind::Thunder,
        COMPRESSION_NEXT => CodecKind::Next,
        COMPRESSION_JPEG => {
            merge(t, &JPEG_FIELDS);
            t.flags |= F_NOBITREV;
            crate::jpeg::init(t);
            CodecKind::Jpeg
        }
        COMPRESSION_CCITTRLE | COMPRESSION_CCITTRLEW | COMPRESSION_CCITTFAX3 | COMPRESSION_CCITTFAX4 => {
            merge(t, &FAX_FIELDS);
            t.flags |= F_NOBITREV;
            let (kind, mode, dec) = match s {
                COMPRESSION_CCITTFAX3 => {
                    merge(t, &FAX3_FIELDS);
                    (CodecKind::Fax3, fax3::FAXMODE_NORTC, FaxDecoder::D1)
                }
                COMPRESSION_CCITTFAX4 => {
                    merge(t, &FAX4_FIELDS);
                    (CodecKind::Fax4, fax3::FAXMODE_NORTC, FaxDecoder::G4)
                }
                COMPRESSION_CCITTRLE => (
                    CodecKind::FaxRle,
                    fax3::FAXMODE_NORTC | fax3::FAXMODE_NOEOL | fax3::FAXMODE_BYTEALIGN,
                    FaxDecoder::Rle,
                ),
                _ => (
                    CodecKind::FaxRle,
                    fax3::FAXMODE_NORTC | fax3::FAXMODE_NOEOL | fax3::FAXMODE_WORDALIGN,
                    FaxDecoder::Rle,
                ),
            };
            t.codec_state.fax.mode = mode;
            t.codec_state.fax_dec = Some(dec);
            kind
        }
        COMPRESSION_DEFLATE | COMPRESSION_ADOBE_DEFLATE => {
            merge(t, &ZIP_FIELDS);
            merge(t, &PREDICT_FIELDS);
            CodecKind::Zip
        }
        COMPRESSION_OJPEG | COMPRESSION_JBIG | COMPRESSION_PIXARLOG | COMPRESSION_SGILOG
        | COMPRESSION_SGILOG24 | COMPRESSION_LZMA | COMPRESSION_ZSTD | COMPRESSION_WEBP
        | COMPRESSION_LERC => CodecKind::NotConfigured,
        _ => CodecKind::Unsupported,
    };
}

/// Whether `tif_decodestatus` is true.
pub(crate) fn decode_status(t: &Tiff) -> bool {
    t.codec != CodecKind::NotConfigured
}

/// `tif_getmaxcompressionratio`.
pub(crate) fn max_compression_ratio(t: &Tiff) -> u64 {
    match t.codec {
        CodecKind::Dump => 1,
        CodecKind::Lzw => 1400,
        CodecKind::PackBits => 64,
        CodecKind::Fax3 | CodecKind::FaxRle => 250,
        CodecKind::Fax4 => {
            if t.is_tiled() {
                t.dir.tilewidth as u64
            } else {
                t.dir.imagewidth as u64
            }
        }
        CodecKind::Zip => 1032,
        CodecKind::Jpeg => crate::jpeg::max_compression_ratio(t),
        _ => 0,
    }
}

fn not_configured(t: &Tiff) -> bool {
    let c = t.dir.compression;
    let name = codec_name(c).map(|s| s.to_string()).unwrap_or_else(|| c.to_string());
    t.err(&t.name, format!("{} compression support is not configured", name));
    false
}

/// `tif_fixuptags`.
pub(crate) fn fixup_tags(t: &mut Tiff) -> bool {
    match t.codec {
        CodecKind::NotConfigured => not_configured(t),
        CodecKind::Jpeg => crate::jpeg::fixup_tags(t),
        _ => true,
    }
}

/// `tif_setupdecode` (including the predictor wrapper).
pub(crate) fn setup_decode(t: &mut Tiff) -> bool {
    setup_decode_inner(t)
}

pub(crate) fn setup_decode_inner(t: &mut Tiff) -> bool {
    match t.codec {
        CodecKind::NotConfigured => not_configured(t),
        CodecKind::Thunder => {
            if t.dir.bitspersample != 4 {
                t.err(
                    "ThunderSetupDecode",
                    format!(
                        "Wrong bitspersample value ({}), Thunder decoder only supports 4bits per sample.",
                        t.dir.bitspersample
                    ),
                );
                return false;
            }
            true
        }
        CodecKind::Lzw => crate::lzw::setup_decode(t) && predict::predictor_setup_decode(t),
        CodecKind::Zip => crate::zip::setup_decode(t) && predict::predictor_setup_decode(t),
        CodecKind::Fax3 | CodecKind::Fax4 | CodecKind::FaxRle => {
            if !fax3::setup_state(t) {
                return false;
            }
            if t.dir.compression == COMPRESSION_CCITTFAX3 as u16 && t.ctags.group3options & 1 != 0 {
                t.codec_state.fax_dec = Some(FaxDecoder::D2);
            }
            true
        }
        CodecKind::Jpeg => crate::jpeg::setup_decode(t),
        _ => true,
    }
}

/// `tif_predecode`.
pub(crate) fn pre_decode(t: &mut Tiff, s: u16) -> bool {
    let _ = s;
    match t.codec {
        CodecKind::Next => {
            if t.dir.bitspersample != 2 {
                t.err("NeXTPreDecode", format!("Unsupported BitsPerSample = {}", t.dir.bitspersample));
                return false;
            }
            true
        }
        CodecKind::Lzw => crate::lzw::pre_decode(t),
        CodecKind::Zip => crate::zip::pre_decode(t),
        CodecKind::Fax3 | CodecKind::Fax4 | CodecKind::FaxRle => fax3::pre_decode(t),
        CodecKind::Jpeg => crate::jpeg::pre_decode(t, s),
        _ => true,
    }
}

fn no_decode(t: &Tiff, method: &str) -> i32 {
    let c = t.dir.compression;
    match codec_name(c) {
        Some(n) => t.err(&t.name, format!("{} {} decoding is not implemented", n, method)),
        None => t.err(&t.name, format!("Compression scheme {} {} decoding is not implemented", c, method)),
    }
    0
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Chunk {
    Strip,
    Tile,
}

/// The raw decoder (before any predictor wrapper).
fn raw_decode(t: &mut Tiff, buf: &mut [u8], occ: i64, s: u16, which: Chunk) -> i32 {
    match t.codec {
        CodecKind::Dump => dump_decode(t, buf, occ),
        CodecKind::PackBits => packbits_decode(t, buf, occ),
        CodecKind::Lzw => crate::lzw::decode(t, buf, occ),
        CodecKind::Next => next_decode(t, buf, occ),
        CodecKind::Thunder => {
            if which == Chunk::Tile {
                no_decode(t, "tile")
            } else {
                thunder_decode_row(t, buf, occ)
            }
        }
        CodecKind::Fax3 | CodecKind::Fax4 | CodecKind::FaxRle => {
            let d = t.codec_state.fax_dec.unwrap_or(FaxDecoder::D1);
            fax3::decode(t, d, buf, occ)
        }
        CodecKind::Zip => crate::zip::decode(t, buf, occ),
        CodecKind::Jpeg => crate::jpeg::decode(t, buf, occ, s),
        CodecKind::NotConfigured | CodecKind::Unsupported => {
            no_decode(t, if which == Chunk::Strip { "strip" } else { "tile" })
        }
    }
}

fn decode_chunk(t: &mut Tiff, buf: &mut [u8], s: u16, which: Chunk) -> i64 {
    let occ = buf.len() as i64;
    let r = raw_decode(t, buf, occ, s, which);
    if r > 0 && t.pred.wrapped && matches!(t.codec, CodecKind::Lzw | CodecKind::Zip) {
        return if predict::decode_tile_post(t, buf, occ) { 1 } else { 0 };
    }
    r as i64
}

/// `(*tif->tif_decodestrip)`.
pub(crate) fn decode_strip(t: &mut Tiff, buf: &mut [u8], s: u16) -> i64 {
    decode_chunk(t, buf, s, Chunk::Strip)
}

/// `(*tif->tif_decodetile)`.
pub(crate) fn decode_tile(t: &mut Tiff, buf: &mut [u8], s: u16) -> i64 {
    decode_chunk(t, buf, s, Chunk::Tile)
}

// ------------------------------------------------------------------ DumpMode
fn dump_decode(t: &mut Tiff, buf: &mut [u8], cc: i64) -> i32 {
    if t.rawcc < cc {
        t.err(
            "DumpModeDecode",
            format!(
                "Not enough data for scanline {}, expected a request for at most {} bytes, got a request for {} bytes",
                t.dir.row, t.rawcc, cc
            ),
        );
        return 0;
    }
    let n = cc as usize;
    buf[..n].copy_from_slice(&t.rawdata[t.rawcp..t.rawcp + n]);
    t.rawcp += n;
    t.rawcc -= cc;
    1
}

// ------------------------------------------------------------------ PackBits
fn packbits_decode(t: &mut Tiff, out: &mut [u8], occ0: i64) -> i32 {
    let module = "PackBitsDecode";
    let raw = std::mem::take(&mut t.rawdata);
    let mut bp = t.rawcp;
    let mut cc = t.rawcc;
    let mut op = 0usize;
    let mut occ = occ0;
    while cc > 0 && occ > 0 {
        let mut n = raw[bp] as i8 as i64;
        bp += 1;
        cc -= 1;
        if n < 0 {
            if n == -128 {
                continue;
            }
            n = -n + 1;
            if occ < n {
                t.warn(module, format!("Discarding {} bytes to avoid buffer overrun", n - occ));
                n = occ;
            }
            if cc == 0 {
                t.warn(module, "Terminating PackBitsDecode due to lack of data.".into());
                break;
            }
            occ -= n;
            let b = raw[bp];
            bp += 1;
            cc -= 1;
            while n > 0 {
                out[op] = b;
                op += 1;
                n -= 1;
            }
        } else {
            if occ < n + 1 {
                t.warn(module, format!("Discarding {} bytes to avoid buffer overrun", n - occ + 1));
                n = occ - 1;
            }
            if cc < n + 1 {
                t.warn(module, "Terminating PackBitsDecode due to lack of data.".into());
                break;
            }
            n += 1;
            let l = n as usize;
            out[op..op + l].copy_from_slice(&raw[bp..bp + l]);
            op += l;
            occ -= n;
            bp += l;
            cc -= n;
        }
    }
    t.rawdata = raw;
    t.rawcp = bp;
    t.rawcc = cc;
    if occ > 0 {
        for b in &mut out[op..op + occ as usize] {
            *b = 0;
        }
        t.err(module, format!("Not enough data for scanline {}", t.dir.row));
        return 0;
    }
    1
}

// ---------------------------------------------------------------- ThunderScan
const TWOBITDELTAS: [i32; 4] = [0, 1, 0, -1];
const THREEBITDELTAS: [i32; 8] = [0, 1, 2, 3, 0, -3, -2, -1];

fn thunder_decode(t: &mut Tiff, raw: &[u8], out: &mut [u8], maxpixels: i64) -> bool {
    let module = "ThunderDecode";
    let mut bp = t.rawcp;
    let mut cc = t.rawcc;
    let mut lastpixel: u32 = 0;
    let mut npixels: i64 = 0;
    let mut op = 0usize;
    macro_rules! setpixel {
        ($v:expr) => {{
            lastpixel = ($v) & 0xf;
            if npixels < maxpixels {
                let odd = npixels & 1 != 0;
                npixels += 1;
                if odd {
                    out[op] |= lastpixel as u8;
                    op += 1;
                } else {
                    out[op] = (lastpixel << 4) as u8;
                }
            }
        }};
    }
    while cc > 0 && npixels < maxpixels {
        let n = raw[bp] as i32;
        bp += 1;
        cc -= 1;
        match n & 0xc0 {
            0x00 => {
                if n == 0 {
                    continue;
                }
                let mut n = n;
                if npixels & 1 != 0 {
                    out[op] |= lastpixel as u8;
                    lastpixel = out[op] as u32;
                    op += 1;
                    npixels += 1;
                    n -= 1;
                } else {
                    lastpixel |= lastpixel << 4;
                }
                npixels += n as i64;
                if npixels > maxpixels {
                    continue;
                }
                while n > 0 {
                    out[op] = lastpixel as u8;
                    op += 1;
                    n -= 2;
                }
                if n == -1 {
                    op -= 1;
                    out[op] &= 0xf0;
                }
                lastpixel &= 0xf;
            }
            0x40 => {
                let d = (n >> 4) & 3;
                if d != 2 {
                    setpixel!((lastpixel as i32 + TWOBITDELTAS[d as usize]) as u32);
                }
                let d = (n >> 2) & 3;
                if d != 2 {
                    setpixel!((lastpixel as i32 + TWOBITDELTAS[d as usize]) as u32);
                }
                let d = n & 3;
                if d != 2 {
                    setpixel!((lastpixel as i32 + TWOBITDELTAS[d as usize]) as u32);
                }
            }
            0x80 => {
                let d = (n >> 3) & 7;
                if d != 4 {
                    setpixel!((lastpixel as i32 + THREEBITDELTAS[d as usize]) as u32);
                }
                let d = n & 7;
                if d != 4 {
                    setpixel!((lastpixel as i32 + THREEBITDELTAS[d as usize]) as u32);
                }
            }
            _ => {
                setpixel!(n as u32);
            }
        }
    }
    t.rawcp = bp;
    t.rawcc = cc;
    if npixels != maxpixels {
        let op_end = ((maxpixels + 1) / 2) as usize;
        if op_end > op {
            for b in &mut out[op..op_end] {
                *b = 0;
            }
        }
        t.err(
            module,
            format!(
                "{} data at scanline {} ({} != {})",
                if npixels < maxpixels { "Not enough" } else { "Too much" },
                t.dir.row,
                npixels as u64,
                maxpixels as u64
            ),
        );
        return false;
    }
    true
}

fn thunder_decode_row(t: &mut Tiff, buf: &mut [u8], occ0: i64) -> i32 {
    let sl = t.dir.scanlinesize;
    if sl == 0 || occ0 % sl != 0 {
        t.err("ThunderDecodeRow", "Fractional scanlines cannot be read".into());
        return 0;
    }
    let raw = std::mem::take(&mut t.rawdata);
    let mut occ = occ0;
    let mut row = 0usize;
    let mut ok = true;
    while occ > 0 {
        let w = t.dir.imagewidth as i64;
        if !thunder_decode(t, &raw, &mut buf[row..], w) {
            ok = false;
            break;
        }
        occ -= sl;
        row += sl as usize;
    }
    t.rawdata = raw;
    ok as i32
}

// ----------------------------------------------------------------------- NeXT
fn next_decode(t: &mut Tiff, buf: &mut [u8], occ0: i64) -> i32 {
    let module = "NeXTDecode";
    let raw = std::mem::take(&mut t.rawdata);
    let r = next_decode_inner(t, &raw, buf, occ0, module);
    t.rawdata = raw;
    r
}

fn next_decode_inner(t: &mut Tiff, raw: &[u8], buf: &mut [u8], occ0: i64, module: &str) -> i32 {
    for b in buf[..occ0 as usize].iter_mut() {
        *b = 0xff;
    }
    let mut bp = t.rawcp;
    let mut cc = t.rawcc;
    let scanline = t.dir.scanlinesize;
    if scanline == 0 || occ0 % scanline != 0 {
        t.err(module, "Fractional scanlines cannot be read".into());
        return 0;
    }
    let mut occ = occ0;
    let mut row = 0usize;
    let bad = |t: &Tiff| {
        t.err(module, format!("Not enough data for scanline {}", t.dir.row));
        0
    };
    while cc > 0 && occ > 0 {
        let n = raw[bp] as i64;
        bp += 1;
        cc -= 1;
        match n {
            0x00 => {
                if cc < scanline {
                    return bad(t);
                }
                let sl = scanline as usize;
                buf[row..row + sl].copy_from_slice(&raw[bp..bp + sl]);
                bp += sl;
                cc -= scanline;
            }
            0x40 => {
                if cc < 4 {
                    return bad(t);
                }
                let off = raw[bp] as i64 * 256 + raw[bp + 1] as i64;
                let n = raw[bp + 2] as i64 * 256 + raw[bp + 3] as i64;
                if cc < 4 + n || off + n > scanline {
                    return bad(t);
                }
                let (o, l) = (off as usize, n as usize);
                buf[row + o..row + o + l].copy_from_slice(&raw[bp + 4..bp + 4 + l]);
                bp += 4 + l;
                cc -= 4 + n;
            }
            _ => {
                let mut npixels: u32 = 0;
                let mut op_offset: i64 = 0;
                let imagewidth = if t.is_tiled() { t.dir.tilewidth } else { t.dir.imagewidth };
                let mut op = row;
                let mut n = n;
                loop {
                    let grey = ((n >> 6) & 0x3) as u32;
                    n &= 0x3f;
                    while n > 0 && npixels < imagewidth && op_offset < scanline {
                        n -= 1;
                        let sh = match npixels & 3 {
                            0 => {
                                buf[op] = (grey << 6) as u8;
                                None
                            }
                            1 => Some(4),
                            2 => Some(2),
                            _ => Some(0),
                        };
                        if let Some(s) = sh {
                            buf[op] |= (grey << s) as u8;
                            if s == 0 {
                                op += 1;
                                op_offset += 1;
                            }
                        }
                        npixels += 1;
                    }
                    // `n-- > 0` leaves n one lower when the loop stops on its first test
                    if npixels >= imagewidth {
                        break;
                    }
                    if op_offset >= scanline {
                        t.err(module, format!("Invalid data for scanline {}", t.dir.row));
                        return 0;
                    }
                    if cc == 0 {
                        return bad(t);
                    }
                    n = raw[bp] as i64;
                    bp += 1;
                    cc -= 1;
                }
            }
        }
        occ -= scanline;
        row += scanline as usize;
    }
    t.rawcp = bp;
    t.rawcc = cc;
    1
}
