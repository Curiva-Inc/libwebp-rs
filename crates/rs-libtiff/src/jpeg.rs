//! `tif_jpeg.c` (decoding half): JPEG-in-TIFF on top of [`rs_libjpeg`].
//!
//! Ported: `JPEGSetupDecode` (JPEGTables), `JPEGPreDecode` (strile geometry, sampling-factor and component checks,
//! colour-space override, raw-data mode), `JPEGDecode`, `JPEGDecodeRaw`, `JPEGFixupTags` (the subsampling probe of the
//! first strip), the pseudo-tag hooks (`JPEGCOLORMODE`, `JPEGResetUpsampled`) and `JPEGGetMaxCompressionRatio`.
//! Not ported: the encoder (`JPEGSetupEncode`, ...), `TIFFReadScanline`-only paths (`DecodeRowError`,
//! `TIFFJPEGIsFullStripRequired`) and the 12-bit (dual-mode) reading: the reference build has no
//! `HAVE_JPEGTURBO_DUAL_MODE_8_12`, so a 12-bit strip fails with "Improper JPEG data precision" in both.
//! The libjpeg memory limit check (`max_memory_to_use`) is off in libjpeg-turbo unless `JPEGMEM` is set; it is not
//! ported.
use crate::consts::*;
use crate::tiff::*;
use rs_libjpeg::buf::{RowViewMut, SampArray};
use rs_libjpeg::error::{OutputMode, PROGRESS_ABORT};
use rs_libjpeg::{self as rj, Decompress, EofMode, JpegError, Source};

const DCTSIZE: i32 = 8;

pub(crate) struct JpegState {
    pub colormode: u16,
    pub quality: i32,
    pub tablesmode: i32,
    cinfo: Option<Box<Decompress>>,
    photometric: u16,
    h_sampling: u16,
    v_sampling: u16,
    bytesperline: i64,
    strile_width: u32,
    strile_height: u32,
    ds_buffer: Vec<SampArray>,
    scancount: i32,
    samplesperclump: i32,
    /// `ycbcrsampling_fetched`: the YCbCrSubsampling tag was read from the file.
    pub ycbcrsampling_fetched: bool,
    has_warned_about_progressive_mode: bool,
    max_allowed_scan_number: i32,
    /// `JPEGDecodeRaw` (true) or `JPEGDecode` (false) is installed as the strip/tile decoder.
    raw: bool,
}

impl Default for JpegState {
    fn default() -> Self {
        JpegState {
            colormode: JPEGCOLORMODE_RAW as u16,
            quality: 75,
            tablesmode: (JPEGTABLESMODE_QUANT | JPEGTABLESMODE_HUFF) as i32,
            cinfo: None,
            photometric: 0,
            h_sampling: 0,
            v_sampling: 0,
            bytesperline: 0,
            strile_width: 0,
            strile_height: 0,
            ds_buffer: Vec::new(),
            scancount: 0,
            samplesperclump: 0,
            ycbcrsampling_fetched: false,
            has_warned_about_progressive_mode: false,
            max_allowed_scan_number: 100,
            raw: false,
        }
    }
}

/// `TIFFInitJPEG` (the part that matters for reading: defaults of the codec-private fields).
pub(crate) fn init(t: &mut Tiff) {
    t.codec_state.jpeg = JpegState::default();
}

/// `JPEGGetMaxCompressionRatio`.
pub(crate) fn max_compression_ratio(t: &Tiff) -> u64 {
    let sp = &t.codec_state.jpeg;
    if t.dir.photometric == PHOTOMETRIC_YCBCR as u16
        && t.dir.planarconfig == PLANARCONFIG_CONTIG as u16
        && t.dir.samplesperpixel == 3
    {
        if sp.h_sampling == 2 && sp.v_sampling == 2 {
            return if t.dir.bitspersample == 12 { 768 } else { 512 };
        }
        return 0; // unknown
    }
    if t.dir.bitspersample == 12 {
        384
    } else {
        256
    }
}

// ------------------------------------------------------------------------------------------------ libjpeg glue

/// `jpeg_create_decompress` with libtiff's error manager and source manager.
fn create(t: &mut Tiff) {
    if t.codec_state.jpeg.cinfo.is_none() {
        let mut c = Box::new(Decompress::new(&[], EofMode::TiffFakeEoi));
        c.err.output = OutputMode::Capture; // TIFFjpeg_output_message hands the text to TIFFWarning
        t.codec_state.jpeg.cinfo = Some(c);
    }
}

/// Hands the libjpeg messages raised by the last call to `TIFFWarningExtR(tif, "JPEGLib", ...)`.
fn flush_warnings(t: &Tiff, c: &mut Decompress) {
    for m in std::mem::take(&mut c.err.captured) {
        t.warn("JPEGLib", m);
    }
}

/// `TIFFjpeg_error_exit` (and the progress monitor's abort): report, then `jpeg_abort`.
fn error_exit(t: &Tiff, c: &mut Decompress, e: JpegError) {
    flush_warnings(t, c);
    if e.code == PROGRESS_ABORT {
        t.err(
            "TIFFjpeg_progress_monitor",
            format!(
                "Scan number {} exceeds maximum scans ({}). This limit can be raised through the LIBTIFF_JPEG_MAX_ALLOWED_SCAN_NUMBER environment variable.",
                c.input_scan_number,
                t.codec_state.jpeg.max_allowed_scan_number
            ),
        );
    } else {
        t.err("JPEGLib", c.err.format_message());
    }
    rj::jpeg_abort_decompress(c);
}

/// `CALLJPEG`: runs a libjpeg call, reporting warnings and routing a failure through `error_exit`.
fn call<R>(t: &Tiff, c: &mut Decompress, f: impl FnOnce(&mut Decompress) -> rj::Result<R>) -> Option<R> {
    let r = f(c);
    match r {
        Ok(v) => {
            flush_warnings(t, c);
            Some(v)
        }
        Err(e) => {
            error_exit(t, c, e);
            None
        }
    }
}

fn set_source(c: &mut Decompress, data: &[u8]) {
    c.src = Source::new(data, EofMode::TiffFakeEoi);
}

/// `atoi`.
fn atoi(s: &str) -> i32 {
    let b = s.trim_start().as_bytes();
    let (neg, mut i) = match b.first() {
        Some(b'-') => (true, 1),
        Some(b'+') => (false, 1),
        _ => (false, 0),
    };
    let mut v: i64 = 0;
    while i < b.len() && b[i].is_ascii_digit() {
        v = (v * 10 + (b[i] - b'0') as i64).min(i64::MAX / 20);
        i += 1;
    }
    let v = if neg { -v } else { v };
    v as i32
}

// ------------------------------------------------------------------------------------------------ fix-ups

/// `JPEGFixupTags` (with `CHECK_JPEG_YCBCR_SUBSAMPLING`).
pub(crate) fn fixup_tags(t: &mut Tiff) -> bool {
    if t.dir.photometric == PHOTOMETRIC_YCBCR as u16
        && t.dir.planarconfig == PLANARCONFIG_CONTIG as u16
        && t.dir.samplesperpixel == 3
        && !t.codec_state.jpeg.ycbcrsampling_fetched
    {
        fixup_tags_subsampling(t);
    }
    true
}

struct FixupData {
    buffer: Vec<u8>,
    cur: usize,
    left: u32,
    fileoffset: u64,
    filebytesleft: u64,
    filepositioned: bool,
}

const BUFFERSIZE: u32 = 2048;

fn fx_read_byte(t: &mut Tiff, d: &mut FixupData) -> Option<u8> {
    if d.left == 0 {
        if d.filebytesleft == 0 {
            return None;
        }
        if !d.filepositioned {
            if t.seek_file(d.fileoffset, SEEK_SET) == SEEK_FAIL {
                return None;
            }
            d.filepositioned = true;
        }
        let mut m = BUFFERSIZE;
        if m as u64 > d.filebytesleft {
            m = d.filebytesleft as u32;
        }
        if t.read_file(&mut d.buffer[..m as usize]) != m as isize {
            return None;
        }
        d.cur = 0;
        d.left = m;
        d.fileoffset += m as u64;
        d.filebytesleft -= m as u64;
    }
    let r = d.buffer[d.cur];
    d.cur += 1;
    d.left -= 1;
    Some(r)
}

fn fx_read_word(t: &mut Tiff, d: &mut FixupData) -> Option<u16> {
    let a = fx_read_byte(t, d)?;
    let b = fx_read_byte(t, d)?;
    Some(((a as u16) << 8) | b as u16)
}

fn fx_skip(d: &mut FixupData, skiplength: u16) {
    if skiplength as u32 <= d.left {
        d.cur += skiplength as usize;
        d.left -= skiplength as u32;
    } else {
        let m = (skiplength as u32 - d.left) as u16;
        if m as u64 <= d.filebytesleft {
            d.left = 0;
            d.fileoffset += m as u64;
            d.filebytesleft -= m as u64;
            d.filepositioned = false;
        } else {
            d.left = 0;
            d.filebytesleft = 0;
        }
    }
}

/// `JPEGFixupTagsSubsampling`.
fn fixup_tags_subsampling(t: &mut Tiff) {
    let module = "JPEGFixupTagsSubsampling";
    let fileoffset = t.strile_offset(0);
    if fileoffset == 0 {
        // the first strip/tile does not exist yet
        return;
    }
    let mut d = FixupData {
        buffer: vec![0u8; BUFFERSIZE as usize],
        cur: 0,
        left: 0,
        fileoffset,
        filebytesleft: t.strile_bytecount(0),
        filepositioned: false,
    };
    if !fixup_tags_subsampling_sec(t, &mut d) {
        t.warn(
            module,
            "Unable to auto-correct subsampling values, likely corrupt JPEG compressed data in first strip/tile; auto-correcting skipped".into(),
        );
    }
}

/// `JPEGFixupTagsSubsamplingSec`.
fn fixup_tags_subsampling_sec(t: &mut Tiff, d: &mut FixupData) -> bool {
    let module = "JPEGFixupTagsSubsamplingSec";
    loop {
        loop {
            match fx_read_byte(t, d) {
                None => return false,
                Some(255) => break,
                Some(_) => {}
            }
        }
        let m = loop {
            match fx_read_byte(t, d) {
                None => return false,
                Some(255) => {}
                Some(m) => break m,
            }
        };
        match m {
            0xD8 => {} // SOI
            0xFE | 0xE0..=0xEF | 0xDB | 0xDA | 0xC4 | 0xDD => {
                let Some(n) = fx_read_word(t, d) else { return false };
                if n < 2 {
                    return false;
                }
                let n = n - 2;
                if n > 0 {
                    fx_skip(d, n);
                }
            }
            0xC0 | 0xC1 | 0xC2 | 0xC9 | 0xCA => {
                let Some(n) = fx_read_word(t, d) else { return false };
                if n as u32 != 8 + t.dir.samplesperpixel as u32 * 3 {
                    return false;
                }
                fx_skip(d, 7);
                let Some(p) = fx_read_byte(t, d) else { return false };
                let (ph, pv) = (p >> 4, p & 15);
                fx_skip(d, 1);
                for _ in 1..t.dir.samplesperpixel {
                    fx_skip(d, 1);
                    let Some(p) = fx_read_byte(t, d) else { return false };
                    if p != 0x11 {
                        t.warn(
                            module,
                            "Subsampling values inside JPEG compressed data have no TIFF equivalent, auto-correction of TIFF subsampling values failed".into(),
                        );
                        return true;
                    }
                    fx_skip(d, 1);
                }
                if (ph != 1 && ph != 2 && ph != 4) || (pv != 1 && pv != 2 && pv != 4) {
                    t.warn(
                        module,
                        "Subsampling values inside JPEG compressed data have no TIFF equivalent, auto-correction of TIFF subsampling values failed".into(),
                    );
                    return true;
                }
                if ph as u16 != t.dir.ycbcrsubsampling[0] || pv as u16 != t.dir.ycbcrsubsampling[1] {
                    t.warn(
                        module,
                        format!(
                            "Auto-corrected former TIFF subsampling values [{},{}] to match subsampling values inside JPEG compressed data [{},{}]",
                            t.dir.ycbcrsubsampling[0], t.dir.ycbcrsubsampling[1], ph, pv
                        ),
                    );
                    t.dir.ycbcrsubsampling = [ph as u16, pv as u16];
                }
                return true;
            }
            _ => return false,
        }
    }
}

// ------------------------------------------------------------------------------------------------ decode setup

/// `JPEGSetupDecode`.
pub(crate) fn setup_decode(t: &mut Tiff) -> bool {
    create(t); // JPEGInitializeLibJPEG(tif, TRUE)
    let mut c = t.codec_state.jpeg.cinfo.take().expect("created above");
    let ok = setup_decode_inner(t, &mut c);
    t.codec_state.jpeg.cinfo = Some(c);
    ok
}

fn setup_decode_inner(t: &mut Tiff, c: &mut Decompress) -> bool {
    // Read JPEGTables if it is present
    if t.field_set(FIELD_JPEGTABLES as u32) {
        let tables = t.ctags.jpegtables.clone();
        set_source(c, &tables); // TIFFjpeg_tables_src
        match call(t, c, |c| rj::jpeg_read_header(c, false)) {
            Some(rj::JPEG_HEADER_TABLES_ONLY) => {}
            _ => {
                t.err("JPEGSetupDecode", "Bogus JPEGTables field".into());
                return false;
            }
        }
    }
    // Grab parameters that are same for all strips/tiles
    let sp = &mut t.codec_state.jpeg;
    sp.photometric = t.dir.photometric;
    if sp.photometric == PHOTOMETRIC_YCBCR as u16 {
        sp.h_sampling = t.dir.ycbcrsubsampling[0];
        sp.v_sampling = t.dir.ycbcrsubsampling[1];
    } else {
        // TIFF 6.0 forbids subsampling of all other color spaces
        sp.h_sampling = 1;
        sp.v_sampling = 1;
    }
    // Set up for reading normal data (the data source is installed per strip/tile)
    t.postdecode = PostDecode::None; // override byte swapping
    true
}

/// `JPEGComputeStrileWidthHeightBytesPerLine`.
fn compute_strile(t: &mut Tiff, s: u16) -> bool {
    if t.is_tiled() {
        t.codec_state.jpeg.strile_width = t.dir.tilewidth;
        t.codec_state.jpeg.strile_height = t.dir.tilelength;
        t.codec_state.jpeg.bytesperline = t.tile_row_size();
    } else {
        t.codec_state.jpeg.strile_width = t.dir.imagewidth;
        let mut h = t.dir.imagelength.wrapping_sub(t.dir.row);
        if h > t.dir.rowsperstrip {
            h = t.dir.rowsperstrip;
        }
        t.codec_state.jpeg.strile_height = h;
        t.codec_state.jpeg.bytesperline = t.scanline_size();
    }
    if t.dir.planarconfig == PLANARCONFIG_SEPARATE as u16 && s > 0 {
        // For PC 2, scale down the expected strip/tile size to match a downsampled component
        let (hs, vs) = (t.codec_state.jpeg.h_sampling, t.codec_state.jpeg.v_sampling);
        if hs == 0 || vs == 0 {
            t.err("JPEGComputeStrileWidthHeightBytesPerLine", "JPEG horizontal or vertical sampling is zero".into());
            return false;
        }
        let sp = &mut t.codec_state.jpeg;
        sp.strile_width = crate::strip::howmany_32(sp.strile_width, hs as u32);
        sp.strile_height = crate::strip::howmany_32(sp.strile_height, vs as u32);
    }
    true
}

/// `JPEGPreDecode`.
pub(crate) fn pre_decode(t: &mut Tiff, s: u16) -> bool {
    if t.codec_state.jpeg.cinfo.is_none() {
        let _ = crate::codecs::setup_decode_inner(t); // tif_setupdecode
        if t.codec_state.jpeg.cinfo.is_none() {
            return false;
        }
    }
    let mut c = t.codec_state.jpeg.cinfo.take().expect("checked above");
    let ok = pre_decode_inner(t, &mut c, s);
    t.codec_state.jpeg.cinfo = Some(c);
    ok
}

fn pre_decode_inner(t: &mut Tiff, c: &mut Decompress, s: u16) -> bool {
    let module = "JPEGPreDecode";
    // Reset decoder state from any previous strip/tile, in case application didn't read the whole strip.
    rj::jpeg_abort_decompress(c);
    // Read the header for this strip/tile.
    let n = (t.rawcc.max(0) as usize).min(t.rawdata.len());
    set_source(c, &t.rawdata[..n]);
    if call(t, c, |c| rj::jpeg_read_header(c, true)) != Some(rj::JPEG_HEADER_OK) {
        return false;
    }
    t.rawcp = c.src.pos.min(t.rawdata.len());
    t.rawcc = c.bytes_in_buffer() as i64;

    if !compute_strile(t, s) {
        return false;
    }
    let (sw, sh) = (t.codec_state.jpeg.strile_width, t.codec_state.jpeg.strile_height);
    let (iw, ih) = (c.image_width, c.image_height);
    if iw < sw || ih < sh {
        t.warn(module, format!("Improper JPEG strip/tile size, expected {}x{}, got {}x{}", sw, sh, iw, ih));
    }
    if iw == sw && ih > sh && t.dir.row.wrapping_add(sh) == t.dir.imagelength && !t.is_tiled() {
        // Some files have a last strip that should be truncated, but their JPEG codestream has still the maximum
        // strip height. Warn about this as this is non compliant, but we can safely recover from that.
        t.warn(module, format!("JPEG strip size exceeds expected dimensions, expected {}x{}, got {}x{}", sw, sh, iw, ih));
    } else if iw > sw || ih > sh {
        // This case could be dangerous, if the strip or tile size has been reported as less than the amount of
        // data jpeg will return, some potential security issues arise. Catch this case and error out.
        t.err(module, format!("JPEG strip/tile size exceeds expected dimensions, expected {}x{}, got {}x{}", sw, sh, iw, ih));
        return false;
    }
    let expect_comps = if t.dir.planarconfig == PLANARCONFIG_CONTIG as u16 { t.dir.samplesperpixel as i32 } else { 1 };
    if c.num_components != expect_comps {
        t.err(module, "Improper JPEG component count".into());
        return false;
    }
    // BITS_IN_JSAMPLE is 8 in the reference build
    if t.dir.bitspersample != 8 || c.data_precision != t.dir.bitspersample as i32 {
        t.err(module, "Improper JPEG data precision".into());
        return false;
    }
    if c.progressive_mode && !t.codec_state.jpeg.has_warned_about_progressive_mode {
        t.warn(
            module,
            "The JPEG strip/tile is encoded with progressive mode, which is normally not legal for JPEG-in-TIFF.\nlibtiff should be able to decode it, but it might cause compatibility issues with other readers".into(),
        );
        t.codec_state.jpeg.has_warned_about_progressive_mode = true;
    }
    // (the "libjpeg needs to allocate a lot of memory" check is a no-op without a JPEGMEM limit)
    let (hs, vs) = (t.codec_state.jpeg.h_sampling, t.codec_state.jpeg.v_sampling);
    if t.dir.planarconfig == PLANARCONFIG_CONTIG as u16 {
        // Component 0 should have expected sampling factors
        if c.comp_info[0].h_samp_factor != hs as i32 || c.comp_info[0].v_samp_factor != vs as i32 {
            t.err(
                module,
                format!(
                    "Improper JPEG sampling factors {},{}\nApparently should be {},{}.",
                    c.comp_info[0].h_samp_factor, c.comp_info[0].v_samp_factor, hs, vs
                ),
            );
            return false;
        }
        // Rest should have sampling factors 1,1
        for ci in 1..c.num_components as usize {
            if c.comp_info[ci].h_samp_factor != 1 || c.comp_info[ci].v_samp_factor != 1 {
                t.err(module, "Improper JPEG sampling factors".into());
                return false;
            }
        }
    } else if c.comp_info[0].h_samp_factor != 1 || c.comp_info[0].v_samp_factor != 1 {
        // PC 2's single component should have sampling factors 1,1
        t.err(module, "Improper JPEG sampling factors".into());
        return false;
    }
    let mut downsampled_output = false;
    if t.dir.planarconfig == PLANARCONFIG_CONTIG as u16
        && t.codec_state.jpeg.photometric == PHOTOMETRIC_YCBCR as u16
        && t.codec_state.jpeg.colormode as u32 == JPEGCOLORMODE_RGB
    {
        // Convert YCbCr to RGB
        c.jpeg_color_space = rj::JCS_YCbCr;
        c.out_color_space = rj::JCS_RGB;
    } else {
        // Suppress colorspace handling
        c.jpeg_color_space = rj::JCS_UNKNOWN;
        c.out_color_space = rj::JCS_UNKNOWN;
        if t.dir.planarconfig == PLANARCONFIG_CONTIG as u16 && (hs != 1 || vs != 1) {
            downsampled_output = true;
        }
    }
    // downsampled output needs the raw-data interface of libjpeg (JPEG_LIB_VERSION is 62: no do_fancy_upsampling reset)
    c.raw_data_out = downsampled_output;
    t.codec_state.jpeg.raw = downsampled_output;
    // Start JPEG decompressor (TIFFjpeg_start_decompress installs the progress monitor)
    let lim = match std::env::var("LIBTIFF_JPEG_MAX_ALLOWED_SCAN_NUMBER") {
        Ok(v) => atoi(&v),
        Err(_) => 100,
    };
    t.codec_state.jpeg.max_allowed_scan_number = lim;
    c.progress_scan_limit = Some(lim);
    if call(t, c, rj::jpeg_start_decompress).is_none() {
        return false;
    }
    // Allocate downsampled-data buffers if needed
    if downsampled_output {
        let mut bufs = Vec::new();
        let mut spc = 0;
        for ci in 0..c.num_components as usize {
            let comp = &c.comp_info[ci];
            spc += comp.h_samp_factor * comp.v_samp_factor;
            bufs.push(SampArray::new(comp.width_in_blocks as usize * DCTSIZE as usize, (comp.v_samp_factor * DCTSIZE) as usize));
        }
        t.codec_state.jpeg.ds_buffer = bufs;
        t.codec_state.jpeg.samplesperclump = spc;
        t.codec_state.jpeg.scancount = DCTSIZE; // mark buffer empty
    }
    true
}

// ------------------------------------------------------------------------------------------------ decode

/// `(*tif->tif_decodestrip)` / `(*tif->tif_decodetile)`: `JPEGDecode` or `JPEGDecodeRaw`.
pub(crate) fn decode(t: &mut Tiff, buf: &mut [u8], occ: i64, _s: u16) -> i32 {
    let Some(mut c) = t.codec_state.jpeg.cinfo.take() else {
        t.err("JPEGDecode", "JPEG decoder is not set up".into());
        return 0;
    };
    let r = if t.codec_state.jpeg.raw { decode_raw(t, &mut c, buf, occ) } else { decode_std(t, &mut c, buf, occ) };
    t.codec_state.jpeg.cinfo = Some(c);
    r
}

/// `JPEGDecode`.
fn decode_std(t: &mut Tiff, c: &mut Decompress, buf: &mut [u8], cc0: i64) -> i32 {
    let bytesperline = t.codec_state.jpeg.bytesperline;
    let cc = cc0.max(0).min(buf.len() as i64);
    if bytesperline == 0 {
        buf[..cc as usize].fill(0);
        return 0;
    }
    let mut nrows = cc / bytesperline;
    if cc % bytesperline != 0 {
        t.warn(&t.name, "fractional scanline not read".into());
    }
    if nrows > c.image_height as i64 {
        // Initialize the output buffer if the JPEG image is smaller than the strile height.
        buf[..cc as usize].fill(0);
        nrows = c.image_height as i64;
    } else if t.codec_state.jpeg.strile_width > c.image_width {
        // Initialize the output buffer if the JPEG image is smaller than the strile width.
        buf[..cc as usize].fill(0);
    }
    // data is expected to be read in multiples of a scanline
    let mut pos = 0usize;
    if nrows != 0 {
        let mut row: Vec<u8> = Vec::new();
        loop {
            // In the libjpeg6b-9a 8bit case we read directly into the TIFF buffer (here through a row buffer, so a
            // codestream row longer than the TIFF row cannot overrun the caller's buffer).
            row.clear();
            row.resize((c.output_width as usize * c.output_components.max(0) as usize).max(1), 0);
            let n = call(t, c, |c| {
                let mut rows: [&mut [u8]; 1] = [&mut row[..]];
                rj::jpeg_read_scanlines(c, &mut rows, 1)
            });
            if n != Some(1) {
                let end = cc0.max(0).min(buf.len() as i64) as usize;
                buf[pos.min(end)..end].fill(0);
                return 0;
            }
            let m = row.len().min(buf.len() - pos);
            buf[pos..pos + m].copy_from_slice(&row[..m]);
            t.dir.row = t.dir.row.wrapping_add(1);
            pos += bytesperline as usize;
            nrows -= 1;
            if nrows <= 0 {
                break;
            }
        }
    }
    // Update information on consumed data
    t.rawcp = c.src.pos.min(t.rawdata.len());
    t.rawcc = c.bytes_in_buffer() as i64;
    // Close down the decompressor if we've finished the strip or tile.
    if c.output_scanline < c.output_height {
        return 1;
    }
    // `TIFFjpeg_finish_decompress` returns -1 on a libjpeg error, and `a || -1` is true in C: a failure while closing
    // down (a bad marker after the last scanline, ...) is reported through the message sink but the strip still
    // counts as decoded.
    let _ = call(t, c, rj::jpeg_finish_decompress);
    1
}

/// `JPEGDecodeRaw`.
fn decode_raw(t: &mut Tiff, c: &mut Decompress, buf: &mut [u8], cc0: i64) -> i32 {
    let module = "JPEGDecodeRaw";
    let mut nrows = c.image_height as i64;
    // For last strip, limit number of rows to its truncated height even if the codestream height is larger
    if nrows as u32 > t.dir.imagelength.wrapping_sub(t.dir.row) && !t.is_tiled() {
        nrows = t.dir.imagelength.wrapping_sub(t.dir.row) as i64;
    }
    let mut cc = cc0.max(0).min(buf.len() as i64);
    // Zero the whole buffer so no uninitialised data is ever returned.
    buf[..cc as usize].fill(0);
    if nrows != 0 {
        // Cb,Cr both have sampling factors 1, so this is correct
        let clumps_per_line = c.comp_info.get(1).map_or(0, |x| x.downsampled_width);
        let samples_per_clump = t.codec_state.jpeg.samplesperclump;
        let bytesperline = t.codec_state.jpeg.bytesperline;
        let v_sampling = t.codec_state.jpeg.v_sampling as i64;
        let mut pos = 0usize;
        loop {
            if cc < bytesperline {
                t.err(module, "application buffer not large enough for all data.".into());
                return 0;
            }
            // Reload downsampled-data buffer if needed
            if t.codec_state.jpeg.scancount >= DCTSIZE {
                let n = c.max_v_samp_factor * DCTSIZE;
                let mut bufs = std::mem::take(&mut t.codec_state.jpeg.ds_buffer);
                let got = call(t, c, |c| {
                    let mut views: Vec<RowViewMut> = bufs
                        .iter_mut()
                        .map(|p| RowViewMut { stride: p.stride, data: &mut p.data, ptrs: &p.ptrs, origin: 0 })
                        .collect();
                    rj::jpeg_read_raw_data(c, &mut views, n as u32)
                });
                t.codec_state.jpeg.ds_buffer = bufs;
                if got != Some(n as u32) {
                    return 0;
                }
                t.codec_state.jpeg.scancount = 0;
            }
            // Fastest way to unseparate data is to make one pass over the scanline for each row of each component.
            let mut clumpoffset: i64 = 0; // first sample in clump
            for ci in 0..c.num_components as usize {
                let hsamp = c.comp_info[ci].h_samp_factor as i64;
                let vsamp = c.comp_info[ci].v_samp_factor as i64;
                for ypos in 0..vsamp {
                    let scancount = t.codec_state.jpeg.scancount as i64;
                    let inrow = t.codec_state.jpeg.ds_buffer[ci].row((scancount * vsamp + ypos) as usize);
                    if cc < clumpoffset + samples_per_clump as i64 * (clumps_per_line.wrapping_sub(1)) as i64 + hsamp {
                        t.err(module, "application buffer not large enough for all data, possible subsampling issue".into());
                        return 0;
                    }
                    let out = &mut buf[pos..];
                    let mut inp = 0usize;
                    let mut o = clumpoffset as usize;
                    // (a codestream whose rows are shorter than the clumps read zeros instead of the C's neighbouring memory)
                    for _ in 0..clumps_per_line {
                        for xpos in 0..hsamp as usize {
                            if let Some(d) = out.get_mut(o + xpos) {
                                *d = inrow.get(inp).copied().unwrap_or(0);
                            }
                            inp += 1;
                        }
                        o += samples_per_clump as usize;
                    }
                    clumpoffset += hsamp;
                }
            }
            t.codec_state.jpeg.scancount += 1;
            t.dir.row = t.dir.row.wrapping_add(v_sampling as u32);
            pos += bytesperline as usize;
            cc -= bytesperline;
            nrows -= v_sampling;
            if nrows <= 0 {
                break;
            }
        }
    }
    // Close down the decompressor if done.
    if c.output_scanline < c.output_height {
        return 1;
    }
    // `TIFFjpeg_finish_decompress` returns -1 on a libjpeg error, and `a || -1` is true in C: a failure while closing
    // down (a bad marker after the last scanline, ...) is reported through the message sink but the strip still
    // counts as decoded.
    let _ = call(t, c, rj::jpeg_finish_decompress);
    1
}

// ------------------------------------------------------------------------------------------------ tag hooks

/// `JPEGResetUpsampled`.
pub(crate) fn reset_upsampled(t: &mut Tiff) {
    // Mark whether returned data is up-sampled or not so TIFFStripSize and TIFFTileSize return values that reflect
    // the true amount of data.
    t.flags &= !F_UPSAMPLED;
    if t.dir.planarconfig == PLANARCONFIG_CONTIG as u16
        && t.dir.photometric == PHOTOMETRIC_YCBCR as u16
        && t.codec_state.jpeg.colormode as u32 == JPEGCOLORMODE_RGB
    {
        t.flags |= F_UPSAMPLED;
    }
    // Must recalculate cached tile size in case sampling state changed.
    if t.dir.tilesize > 0 {
        t.dir.tilesize = if t.is_tiled() { t.tile_size() } else { -1 };
    }
    if t.dir.scanlinesize > 0 {
        t.dir.scanlinesize = t.scanline_size();
    }
}

/// `JPEGVSetField(TIFFTAG_JPEGCOLORMODE)`.
pub(crate) fn set_color_mode(t: &mut Tiff, mode: u16) -> bool {
    t.codec_state.jpeg.colormode = mode;
    reset_upsampled(t);
    true // pseudo tag
}
