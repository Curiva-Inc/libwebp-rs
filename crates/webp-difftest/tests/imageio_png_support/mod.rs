//! Shared support of the PNG reader differential tests (`imageio_png_matrix`, `imageio_png_cwriter`,
//! `imageio_png_corrupt`, `imageio_png_files`): stderr capture, the Rust counterpart of the C `zp_png_read` report,
//! the comparison driver, chunk surgery / mutation helpers and a tag-list description of a libpng writer call.
#![allow(dead_code)]
use super::imageio_common::{crc32, describe_diff, png_chunk, rust_read, zlib_stored};
use rs_libpng::{Info, PngError, PngRead, PNG_INFO_PLTE, PNG_INFO_TRNS};
use std::fmt::Write as _;
use std::io::Read;
use std::sync::{Mutex, MutexGuard};
use webp_difftest::Rng;
use webp_imageio::oracle::read_image;
use webp_imageio::pngdec::read_png_dimensions;
use zlib_png_oracle::libpng as cpng;

// ---------------------------------------------------------------------------------------------------------------
// stderr capture. The C reader prints `libpng warning/error: ...` with `fprintf(stderr, ...)`, the Rust port writes
// the same text to the process stderr; both go to file descriptor 2, so the comparison redirects fd 2 into a pipe.
// Every test that calls a reader holds `IO_LOCK`, so no other thread writes to fd 2 while it is redirected.

pub static IO_LOCK: Mutex<()> = Mutex::new(());

pub fn lock() -> MutexGuard<'static, ()> {
    IO_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

extern "C" {
    fn pipe(fds: *mut i32) -> i32;
    fn dup(fd: i32) -> i32;
    fn dup2(old: i32, new: i32) -> i32;
    fn close(fd: i32) -> i32;
}

struct Redirect {
    saved: i32,
}
impl Drop for Redirect {
    fn drop(&mut self) {
        // SAFETY: `saved` is a descriptor returned by dup(2); restoring fd 2 and closing the copy is always valid.
        unsafe {
            dup2(self.saved, 2);
            close(self.saved);
        }
    }
}

/// Runs `f` with fd 2 redirected into a pipe and returns its result and everything written to fd 2.
pub fn capture_stderr<R>(_guard: &MutexGuard<'static, ()>, f: impl FnOnce() -> R) -> (R, Vec<u8>) {
    use std::os::fd::FromRawFd;
    let mut fds = [0i32; 2];
    // SAFETY: `fds` has room for two descriptors; the descriptors created here are closed or handed to `File`.
    let (saved, rd) = unsafe {
        assert_eq!(pipe(fds.as_mut_ptr()), 0, "pipe");
        let saved = dup(2);
        assert!(saved >= 0, "dup");
        assert!(dup2(fds[1], 2) >= 0, "dup2");
        close(fds[1]);
        (saved, fds[0])
    };
    let reader = std::thread::spawn(move || {
        // SAFETY: `rd` is the read end of the pipe created above and is owned by this thread only.
        let mut file = unsafe { std::fs::File::from_raw_fd(rd) };
        let mut v = Vec::new();
        let _ = file.read_to_end(&mut v);
        v
    });
    let r = {
        let _restore = Redirect { saved };
        f()
    };
    let out = reader.join().expect("stderr reader");
    (r, out)
}

// ---------------------------------------------------------------------------------------------------------------
// Rust counterpart of `zp_png_read` (c/zp_shim.c): same options, same report text.

fn hex(out: &mut String, d: &[u8]) {
    for b in d {
        let _ = write!(out, "{b:02x}");
    }
}

fn cstr(d: &[u8]) -> &[u8] {
    &d[..d.iter().position(|&b| b == 0).unwrap_or(d.len())]
}

fn dump_info(out: &mut String, png: &mut PngRead, info: &Info, tag: &str) -> Result<(), PngError> {
    let _ = writeln!(out, "[{tag}]");
    let _ = writeln!(
        out,
        "valid={:08x} trnsvalid={:08x}",
        png.get_valid(info, 0xffff_ffff),
        png.get_valid(info, PNG_INFO_TRNS)
    );
    if tag != "end" {
        let (w, h, bd, ct, il, cm, ft) = png.get_ihdr(info)?;
        let _ = writeln!(
            out,
            "ihdr={w},{h},{bd},{ct},{il},{cm},{ft} ch={} rowbytes={}",
            png.get_channels(info),
            info.rowbytes
        );
    }
    let mut npal = 0usize;
    if info.valid & PNG_INFO_PLTE != 0 {
        npal = usize::from(info.num_palette);
        let _ = write!(out, "plte={npal}:");
        for c in info.palette.iter().take(npal) {
            hex(out, &[c.red, c.green, c.blue]);
        }
        out.push('\n');
    }
    if info.valid & PNG_INFO_TRNS != 0 {
        let _ = write!(out, "trns={} n={} alpha=", 0x10, info.num_trans);
        if info.color_type == 3 {
            hex(out, &info.trans_alpha[..usize::from(info.num_trans).min(info.trans_alpha.len())]);
        }
        let c = info.trans_color;
        let _ = writeln!(out, " color={},{},{},{},{}", c.index, c.red, c.green, c.blue, c.gray);
    }
    if info.valid & 0x1 != 0 {
        let _ = writeln!(out, "gama={}", info.gamma);
    }
    if info.valid & 0x800 != 0 {
        let _ = writeln!(out, "srgb={}", info.rendering_intent);
    }
    if info.valid & 0x4 != 0 {
        let c = info.chrm;
        let _ = writeln!(
            out,
            "chrm={},{},{},{},{},{},{},{}",
            c.whitex, c.whitey, c.redx, c.redy, c.greenx, c.greeny, c.bluex, c.bluey
        );
    }
    if info.valid & 0x2 != 0 {
        let s = info.sig_bit;
        let _ = writeln!(out, "sbit={},{},{},{},{}", s.red, s.green, s.blue, s.gray, s.alpha);
    }
    if info.valid & 0x20 != 0 {
        let b = info.background;
        let _ = writeln!(out, "bkgd={},{},{},{},{}", b.index, b.red, b.green, b.blue, b.gray);
    }
    if info.valid & 0x40 != 0 {
        out.push_str("hist=");
        for i in 0..npal {
            let _ = write!(out, "{:04x}", info.hist.get(i).copied().unwrap_or(0));
        }
        out.push('\n');
    }
    if info.valid & 0x80 != 0 {
        let _ = writeln!(out, "phys={},{},{}", info.x_pixels_per_unit, info.y_pixels_per_unit, info.phys_unit_type);
    }
    if info.valid & 0x100 != 0 {
        let _ = writeln!(out, "offs={},{},{}", info.x_offset, info.y_offset, info.offset_unit_type);
    }
    if info.valid & 0x200 != 0 {
        let t = info.mod_time;
        let _ = writeln!(out, "time={},{},{},{},{},{}", t.year, t.month, t.day, t.hour, t.minute, t.second);
    }
    if info.valid & 0x400 != 0 {
        out.push_str("pcal=");
        hex(out, cstr(&info.pcal_purpose));
        let _ = write!(out, ",{},{},{},{},", info.pcal_x0, info.pcal_x1, info.pcal_type, info.pcal_nparams);
        hex(out, cstr(&info.pcal_units));
        for p in info.pcal_params.iter().take(usize::from(info.pcal_nparams)) {
            out.push(',');
            hex(out, cstr(p));
        }
        out.push('\n');
    }
    if info.valid & 0x4000 != 0 {
        let _ = write!(out, "scal={},", info.scal_unit);
        hex(out, cstr(&info.scal_s_width));
        out.push(',');
        hex(out, cstr(&info.scal_s_height));
        out.push('\n');
    }
    for sp in &info.splt_palettes {
        out.push_str("splt=");
        hex(out, cstr(&sp.name));
        let _ = write!(out, ",{},{}:", sp.depth, sp.entries.len());
        for e in &sp.entries {
            let _ = write!(out, "{}/{}/{}/{}/{};", e.red, e.green, e.blue, e.alpha, e.frequency);
        }
        out.push('\n');
    }
    for t in png.get_text(info) {
        let _ = write!(out, "text={},", t.compression);
        hex(out, cstr(&t.key));
        let _ = write!(out, ",{},{},", t.text_length, t.itxt_length);
        let len = if t.compression > 0 { t.itxt_length } else { t.text_length };
        hex(out, &t.text[..len.min(t.text.len())]);
        out.push(',');
        match &t.lang {
            Some(l) => hex(out, cstr(l)),
            None => out.push('-'),
        }
        out.push(',');
        match &t.lang_key {
            Some(l) => hex(out, cstr(l)),
            None => out.push('-'),
        }
        out.push('\n');
    }
    if let Some((name, prof)) = png.get_iccp(info) {
        out.push_str("iccp=");
        hex(out, cstr(name));
        let _ = write!(out, ",0,{},", info.iccp_proflen);
        hex(out, prof);
        out.push('\n');
    }
    if let Some(ex) = png.get_exif_1(info) {
        let _ = write!(out, "exif={},", info.num_exif);
        hex(out, ex);
        out.push('\n');
    }
    if info.valid & 0x20000 != 0 {
        let _ = writeln!(
            out,
            "cicp={},{},{},{}",
            info.cicp_colour_primaries, info.cicp_transfer_function, info.cicp_matrix_coefficients, info.cicp_video_full_range_flag
        );
    }
    if info.valid & 0x40000 != 0 {
        let _ = writeln!(out, "clli={},{}", info.max_cll, info.max_fall);
    }
    if info.valid & 0x80000 != 0 {
        let m = info.mastering;
        let _ = writeln!(
            out,
            "mdcv={},{},{},{},{},{},{},{},{},{}",
            m.whitex * 2,
            m.whitey * 2,
            m.redx * 2,
            m.redy * 2,
            m.greenx * 2,
            m.greeny * 2,
            m.bluex * 2,
            m.bluey * 2,
            info.mastering_max_dl,
            info.mastering_min_dl
        );
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn run_rust_read(
    png: &mut PngRead,
    flags: u32,
    scrn: f64,
    file: f64,
    dump: &mut String,
    rows: &mut Option<Vec<u8>>,
    stage: &mut i32,
    end_dump: &mut String,
) -> Result<(), PngError> {
    let mut info = Info::new();
    let mut end_info = Info::new();
    png.read_info(&mut info)?;
    *stage = 1;
    let h = info.height;
    dump_info(dump, png, &info, "head")?;
    if flags & cpng::DIMS_ONLY != 0 {
        return Ok(());
    }
    if flags & cpng::STRIP16 != 0 {
        png.set_strip_16()?;
    }
    if flags & cpng::PACKING != 0 {
        png.set_packing();
    }
    if flags & cpng::PALETTE_TO_RGB != 0 {
        png.set_palette_to_rgb()?;
    }
    if flags & cpng::EXPAND != 0 {
        png.set_expand()?;
    }
    if flags & cpng::EXPAND_GRAY != 0 {
        png.set_expand_gray_1_2_4_to_8()?;
    }
    if flags & cpng::GRAY_TO_RGB != 0 {
        png.set_gray_to_rgb()?;
    }
    if flags & cpng::TRNS_TO_ALPHA != 0 && (flags & cpng::TRNS_IF_VALID == 0 || png.get_valid(&info, PNG_INFO_TRNS) != 0) {
        png.set_trns_to_alpha()?;
    }
    if flags & cpng::GAMMA != 0 {
        png.set_gamma(scrn, file)?;
    }
    if flags & cpng::STRIP_ALPHA != 0 {
        png.set_strip_alpha()?;
    }
    let passes = if flags & cpng::INTERLACE != 0 { png.set_interlace_handling() } else { 1 };
    png.read_update_info(&mut info)?;
    *stage = 2;
    dump_info(dump, png, &info, "updated")?;
    let stride = info.rowbytes;
    if flags & cpng::NO_ROWS != 0 {
        png.read_end(&mut end_info)?;
        *stage = 4;
        return dump_info(end_dump, png, &end_info, "end");
    }
    if stride == 0 || (stride as u64) * u64::from(h) > (1 << 26) {
        dump.push_str("[skipped rows: too large]\n");
        return Ok(());
    }
    *rows = Some(vec![0u8; stride * h as usize]);
    for _ in 0..passes {
        for y in 0..h as usize {
            let buf = rows.as_mut().expect("rows");
            png.read_row(Some(&mut buf[y * stride..]), None)?;
        }
    }
    *stage = 3;
    png.read_end(&mut end_info)?;
    *stage = 4;
    dump_info(end_dump, png, &end_info, "end")
}

/// Same contract as `zlib_png_oracle::libpng::read`, computed with rs-libpng.
pub fn rust_report(data: &[u8], flags: u32, scrn: f64, file: f64, malloc_max: usize, cache_max: u32) -> (bool, String) {
    use std::cell::RefCell;
    use std::rc::Rc;
    let log: Rc<RefCell<Vec<u8>>> = Rc::new(RefCell::new(Vec::new()));
    let mut png = PngRead::new();
    {
        let l = Rc::clone(&log);
        png.set_error_fn(
            false,
            Some(Box::new(move |m: &[u8]| {
                let mut l = l.borrow_mut();
                l.extend_from_slice(b"W:");
                l.extend_from_slice(m);
                l.push(b'\n');
            })),
        );
    }
    png.set_alloc_limit(i32::MAX as usize);
    if malloc_max != 0 {
        png.set_chunk_malloc_max(malloc_max);
    }
    if cache_max != 0xffff_ffff {
        png.set_chunk_cache_max(cache_max);
    }
    let mut off = 0usize;
    png.set_read_fn(Box::new(move |buf: &mut [u8]| {
        if data.len() - off < buf.len() {
            return Err("ReadFunc: invalid read length (overflow)!".to_string());
        }
        buf.copy_from_slice(&data[off..off + buf.len()]);
        off += buf.len();
        Ok(())
    }));
    let (mut dump, mut end_dump) = (String::new(), String::new());
    let mut rows = None;
    let mut stage = 0;
    let r = run_rust_read(&mut png, flags, scrn, file, &mut dump, &mut rows, &mut stage, &mut end_dump);
    let ok = r.is_ok();
    if let Err(e) = r {
        let mut l = log.borrow_mut();
        l.extend_from_slice(b"E:");
        l.extend_from_slice(&e.message);
        l.push(b'\n');
    }
    drop(png);
    let mut res = String::from_utf8_lossy(&log.borrow()).into_owned();
    let _ = writeln!(res, "status={} stage={}", i32::from(ok), stage);
    res.push_str(&dump);
    if let Some(r) = &rows {
        res.push_str("[rows]\n");
        hex(&mut res, r);
        res.push('\n');
    }
    if stage == 4 && flags & cpng::DIMS_ONLY == 0 {
        res.push_str(&end_dump);
    }
    (ok, res)
}

// ---------------------------------------------------------------------------------------------------------------
// Comparison driver

/// Option sets of the direct (non-pngdec) read comparison: (flags, screen gamma, file gamma).
pub const DIRECT_OPTION_SETS: &[(u32, f64, f64)] = &[
    (cpng::NO_ROWS, 0.0, 0.0),
    (cpng::INTERLACE, 0.0, 0.0),
    (cpng::EXPAND | cpng::INTERLACE, 0.0, 0.0),
    (cpng::STRIP16 | cpng::PACKING | cpng::INTERLACE, 0.0, 0.0),
    (cpng::PALETTE_TO_RGB | cpng::TRNS_TO_ALPHA | cpng::INTERLACE, 0.0, 0.0),
    (cpng::EXPAND | cpng::STRIP_ALPHA | cpng::GRAY_TO_RGB | cpng::INTERLACE, 0.0, 0.0),
    (cpng::EXPAND_GRAY | cpng::GRAY_TO_RGB | cpng::STRIP16 | cpng::GAMMA | cpng::INTERLACE, 2.2, 0.45455),
    (cpng::EXPAND | cpng::TRNS_TO_ALPHA | cpng::GAMMA | cpng::INTERLACE, 2.2, 0.7),
    (cpng::GAMMA | cpng::PACKING | cpng::INTERLACE, 1.0, 1.0),
    (cpng::EXPAND | cpng::STRIP16 | cpng::PACKING | cpng::GAMMA | cpng::STRIP_ALPHA | cpng::INTERLACE, 2.2, 0.35),
];

#[derive(Default)]
pub struct Tally {
    pub matched: usize,
    pub mismatches: Vec<String>,
    pub cases_ok: usize,
    pub cases_err: usize,
    /// Comparisons whose (identical) stderr text was not empty / direct reports that carried a W:/E: message.
    pub with_stderr: usize,
    pub direct_with_log: usize,
}

impl Tally {
    fn fail(&mut self, what: &str, why: String) {
        if self.mismatches.len() < 200 {
            self.mismatches.push(format!("{what}: {why}"));
        } else if self.mismatches.len() == 200 {
            self.mismatches.push("... more mismatches not listed".to_string());
        }
    }

    pub fn mismatch_count(&self) -> usize {
        self.mismatches.len().min(201)
    }

    /// Prints the summary line and asserts that there was no mismatch.
    pub fn finish(&self, test: &str) {
        let _g = lock();
        for m in self.mismatches.iter().take(30) {
            eprintln!("MISMATCH {m}");
        }
        eprintln!(
            "{test}: {} cases matched ({} mismatches); pngdec results: {} read ok, {} rejected; {} comparisons with non-empty stderr, {} direct reports with libpng messages",
            self.matched,
            self.mismatches.len(),
            self.cases_ok,
            self.cases_err,
            self.with_stderr,
            self.direct_with_log
        );
        assert!(self.mismatches.is_empty(), "{test}: {} mismatches", self.mismatches.len());
    }
}

fn show(b: &[u8]) -> String {
    let s = String::from_utf8_lossy(b);
    if s.len() > 300 {
        format!("{}...({} bytes)", &s[..300], s.len())
    } else {
        s.into_owned()
    }
}

/// Compares the C `ReadPNG` (through `read_image`) with the Rust reader for the four (keep_alpha, use_argb)
/// combinations: result, pixels, metadata and the text written to stderr; then `ReadPngDimensions` against the C
/// libpng header read, and (when `direct` is set) a set of direct libpng-option reads against the C report text.
pub fn compare_png(t: &mut Tally, what: &str, data: &[u8], direct: &[usize]) {
    let g = lock();
    for keep_alpha in [false, true] {
        for use_argb in [false, true] {
            let (c, cerr) = capture_stderr(&g, || read_image(data, keep_alpha, use_argb, true));
            let (r, rerr) = capture_stderr(&g, || rust_read(data, keep_alpha, use_argb, true));
            let w = format!("{what} keep_alpha={keep_alpha} use_argb={use_argb}");
            if c != r {
                t.fail(&w, describe_diff(&c, &r));
            } else if cerr != rerr {
                t.fail(&w, format!("stderr differs: C {:?} Rust {:?}", show(&cerr), show(&rerr)));
            } else {
                t.matched += 1;
                if !cerr.is_empty() {
                    t.with_stderr += 1;
                }
                if keep_alpha && use_argb {
                    if c.is_some() {
                        t.cases_ok += 1;
                    } else {
                        t.cases_err += 1;
                    }
                }
            }
        }
    }
    // ReadPngDimensions: silent (nothing on stderr) and equal to the C header read.
    let (rd, rerr) = capture_stderr(&g, || read_png_dimensions(data));
    let (cok, crep) = cpng::read(data, cpng::DIMS_ONLY, 0.0, 0.0, 0, 0xffff_ffff);
    let cd = if cok && data.len() >= 8 && data[..8] == [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a] {
        crep.lines().find_map(|l| l.strip_prefix("ihdr=")).and_then(|l| {
            let mut it = l.split(',');
            let w: u32 = it.next()?.parse().ok()?;
            let h: u32 = it.next()?.parse().ok()?;
            Some((w as i32, h as i32))
        })
    } else {
        None
    };
    if !rerr.is_empty() {
        t.fail(what, format!("ReadPngDimensions wrote to stderr: {:?}", show(&rerr)));
    } else if rd != cd {
        t.fail(what, format!("ReadPngDimensions: C {cd:?} Rust {rd:?}"));
    } else {
        t.matched += 1;
    }
    // Direct libpng reads with transform options the pngdec flow does not request.
    if data.len() >= 8 && data[..8] == [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a] {
        for &i in direct {
            let (flags, sg, fg) = DIRECT_OPTION_SETS[i];
            let (cok, crep) = cpng::read(data, flags, sg, fg, 0, 0xffff_ffff);
            let (rok, rrep) = rust_report(data, flags, sg, fg, 0, 0xffff_ffff);
            if cok != rok || crep != rrep {
                t.fail(&format!("{what} direct#{i}"), first_diff(&crep, &rrep));
            } else {
                t.matched += 1;
                if crep.starts_with("W:") || crep.starts_with("E:") {
                    t.direct_with_log += 1;
                }
            }
        }
    }
}

/// Compares only the direct reports with other limits (chunk cache / malloc max).
pub fn compare_direct_limits(t: &mut Tally, what: &str, data: &[u8], malloc_max: usize, cache_max: u32) {
    if std::env::var_os("PNG_TRACE").is_some() { eprintln!("limits {what} {malloc_max} {cache_max}"); }
    let (cok, crep) = cpng::read(data, cpng::INTERLACE | cpng::EXPAND, 0.0, 0.0, malloc_max, cache_max);
    let (rok, rrep) = rust_report(data, cpng::INTERLACE | cpng::EXPAND, 0.0, 0.0, malloc_max, cache_max);
    if cok != rok || crep != rrep {
        t.fail(&format!("{what} limits({malloc_max},{cache_max})"), first_diff(&crep, &rrep));
    } else {
        t.matched += 1;
    }
}

fn first_diff(c: &str, r: &str) -> String {
    let mut cl = c.lines();
    let mut rl = r.lines();
    let mut n = 0;
    loop {
        match (cl.next(), rl.next()) {
            (None, None) => return "equal?".into(),
            (a, b) => {
                if a != b {
                    let cut = |s: Option<&str>| s.map(|s| if s.len() > 200 { format!("{}...", &s[..200]) } else { s.to_string() });
                    return format!("line {n}: C {:?} Rust {:?}", cut(a), cut(b));
                }
            }
        }
        n += 1;
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Chunk surgery

pub const SIG: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];

#[derive(Clone, Debug)]
pub struct Chunk {
    pub ty: [u8; 4],
    pub data: Vec<u8>,
}

/// Splits a PNG into chunks (CRCs are not checked); stops at the first malformed chunk.
pub fn split_chunks(png: &[u8]) -> Vec<Chunk> {
    let mut v = Vec::new();
    let mut p = 8;
    while p + 12 <= png.len() {
        let len = u32::from_be_bytes([png[p], png[p + 1], png[p + 2], png[p + 3]]) as usize;
        if p + 12 + len > png.len() {
            break;
        }
        v.push(Chunk { ty: [png[p + 4], png[p + 5], png[p + 6], png[p + 7]], data: png[p + 8..p + 8 + len].to_vec() });
        p += 12 + len;
    }
    v
}

pub fn join_chunks(chunks: &[Chunk]) -> Vec<u8> {
    let mut out = SIG.to_vec();
    for c in chunks {
        out.extend(png_chunk(&c.ty, &c.data));
    }
    out
}

/// Replaces all IDAT chunks by pieces of `stream` (sizes taken from `sizes`, cycled; 0 gives empty IDATs).
pub fn resplit_idat(chunks: &[Chunk], stream: &[u8], sizes: &[usize]) -> Vec<Chunk> {
    let first = chunks.iter().position(|c| &c.ty == b"IDAT").unwrap_or(chunks.len());
    let mut out: Vec<Chunk> = chunks[..first].to_vec();
    let mut pos = 0;
    let mut i = 0;
    while pos < stream.len() {
        let n = sizes[i % sizes.len()].min(stream.len() - pos);
        out.push(Chunk { ty: *b"IDAT", data: stream[pos..pos + n].to_vec() });
        pos += n;
        i += 1;
        if i > 20_000 {
            out.push(Chunk { ty: *b"IDAT", data: stream[pos..].to_vec() });
            break;
        }
    }
    if stream.is_empty() {
        out.push(Chunk { ty: *b"IDAT", data: vec![] });
    }
    out.extend(chunks[first..].iter().filter(|c| &c.ty != b"IDAT").cloned());
    out
}

pub fn idat_stream(chunks: &[Chunk]) -> Vec<u8> {
    chunks.iter().filter(|c| &c.ty == b"IDAT").flat_map(|c| c.data.iter().copied()).collect()
}

/// Inserts `after_ihdr` right after IHDR, `before_idat` right before the first IDAT and `before_iend` before IEND.
pub fn insert_chunks(png: &[u8], after_ihdr: &[Chunk], before_idat: &[Chunk], before_iend: &[Chunk]) -> Vec<u8> {
    let chunks = split_chunks(png);
    let mut out = Vec::new();
    let mut idat_done = false;
    for c in chunks {
        if &c.ty == b"IDAT" && !idat_done {
            out.extend(before_idat.iter().cloned());
            idat_done = true;
        }
        if &c.ty == b"IEND" {
            out.extend(before_iend.iter().cloned());
        }
        let is_ihdr = &c.ty == b"IHDR";
        out.push(c);
        if is_ihdr {
            out.extend(after_ihdr.iter().cloned());
        }
    }
    join_chunks(&out)
}

// ---------------------------------------------------------------------------------------------------------------
// Raw PNG builder with caller-controlled filter bytes (the filtered row bytes are random, which exercises every
// unfilter function on arbitrary data)

pub fn row_bytes(w: usize, channels: usize, depth: usize) -> usize {
    (w * channels * depth).div_ceil(8)
}

pub fn channels_of(color: u8) -> usize {
    match color {
        0 | 3 => 1,
        2 => 3,
        4 => 2,
        _ => 4,
    }
}

/// (x0, y0, dx, dy) of the 7 Adam7 passes.
pub const ADAM7: [(usize, usize, usize, usize); 7] =
    [(0, 0, 8, 8), (4, 0, 8, 8), (0, 4, 4, 8), (2, 0, 4, 4), (0, 2, 2, 4), (1, 0, 2, 2), (0, 1, 1, 2)];

/// Raw (pre-deflate) image data of random bytes; `filter` picks the filter byte of every row.
pub fn raw_scanlines(w: usize, h: usize, color: u8, depth: u8, interlaced: bool, rng: &mut Rng, filter: &mut dyn FnMut(&mut Rng) -> u8) -> Vec<u8> {
    let ch = channels_of(color);
    let mut raw = Vec::new();
    let mut emit = |pw: usize, ph: usize, rng: &mut Rng, raw: &mut Vec<u8>| {
        if pw == 0 || ph == 0 {
            return;
        }
        let rb = row_bytes(pw, ch, usize::from(depth));
        for _ in 0..ph {
            raw.push(filter(rng));
            for _ in 0..rb {
                raw.push(rng.byte());
            }
        }
    };
    if interlaced {
        for (x0, y0, dx, dy) in ADAM7 {
            let pw = if w > x0 { (w - x0).div_ceil(dx) } else { 0 };
            let ph = if h > y0 { (h - y0).div_ceil(dy) } else { 0 };
            emit(pw, ph, rng, &mut raw);
        }
    } else {
        emit(w, h, rng, &mut raw);
    }
    raw
}

/// IHDR (+ optional PLTE and tRNS) + one IDAT holding `zlib_stored(raw)` + IEND.
pub fn build_raw_png(w: u32, h: u32, depth: u8, color: u8, interlaced: bool, palette: &[[u8; 3]], trns: Option<&[u8]>, raw: &[u8]) -> Vec<u8> {
    let mut out = SIG.to_vec();
    let mut ihdr = w.to_be_bytes().to_vec();
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.extend_from_slice(&[depth, color, 0, 0, u8::from(interlaced)]);
    out.extend(png_chunk(b"IHDR", &ihdr));
    if !palette.is_empty() {
        let p: Vec<u8> = palette.iter().flatten().copied().collect();
        out.extend(png_chunk(b"PLTE", &p));
    }
    if let Some(t) = trns {
        out.extend(png_chunk(b"tRNS", t));
    }
    out.extend(png_chunk(b"IDAT", &zlib_stored(raw)));
    out.extend(png_chunk(b"IEND", &[]));
    out
}

pub fn valid_depths(color: u8) -> &'static [u8] {
    match color {
        0 => &[1, 2, 4, 8, 16],
        3 => &[1, 2, 4, 8],
        2 | 4 | 6 => &[8, 16],
        _ => unreachable!(),
    }
}

/// An ICC profile that passes libpng's header / tag table checks.
pub fn valid_icc(gray: bool, rng: &mut Rng) -> Vec<u8> {
    let mut p: Vec<u8> = (0..260).map(|_| rng.byte()).collect();
    let n = p.len();
    p[0..4].copy_from_slice(&(n as u32).to_be_bytes());
    p[8] = 2;
    p[12..16].copy_from_slice(b"mntr");
    p[16..20].copy_from_slice(if gray { b"GRAY" } else { b"RGB " });
    p[20..24].copy_from_slice(b"XYZ ");
    p[36..40].copy_from_slice(b"acsp");
    p[64..68].copy_from_slice(&1u32.to_be_bytes());
    p[128..132].copy_from_slice(&2u32.to_be_bytes());
    for i in 0..2 {
        let o = 132 + 12 * i;
        p[o + 4..o + 8].copy_from_slice(&(200u32 + 8 * i as u32).to_be_bytes());
        p[o + 8..o + 12].copy_from_slice(&16u32.to_be_bytes());
    }
    p
}

// ---------------------------------------------------------------------------------------------------------------
// Mutations

pub const MUTATION_KINDS: u32 = 18;

fn pick(rng: &mut Rng, n: usize) -> usize {
    if n == 0 {
        0
    } else {
        rng.range(n as u32) as usize
    }
}

/// zlib damage applied to a merged IDAT stream.
fn damage_stream(s: &mut Vec<u8>, rng: &mut Rng) {
    match rng.range(8) {
        0 => {
            if !s.is_empty() {
                let i = pick(rng, s.len());
                s[i] ^= 1 << rng.range(8);
            }
        }
        1 => {
            let n = pick(rng, s.len() + 1);
            s.truncate(n);
        }
        2 => {
            if !s.is_empty() {
                s[0] = rng.byte();
            }
        }
        3 => {
            if s.len() > 1 {
                s[1] = rng.byte();
            }
        }
        4 => {
            let n = s.len();
            if n >= 4 {
                s[n - 1 - pick(rng, 4)] ^= 0x55;
            }
        }
        5 => {
            for _ in 0..1 + rng.range(8) {
                s.push(rng.byte());
            }
        }
        6 => {
            let n = s.len();
            if n > 6 {
                let i = 2 + pick(rng, n - 2);
                s.insert(i, rng.byte());
            }
        }
        _ => {
            // drop the adler32 / last byte
            s.pop();
        }
    }
}

/// One deterministic mutation of a PNG file. `kind` < MUTATION_KINDS selects the family.
pub fn mutate(png: &[u8], rng: &mut Rng, kind: u32) -> Vec<u8> {
    let chunks = split_chunks(png);
    let mut d = png.to_vec();
    match kind {
        // bit flips anywhere
        0 | 1 => {
            for _ in 0..1 + rng.range(3) {
                let p = pick(rng, d.len());
                d[p] ^= 1 << rng.range(8);
            }
        }
        // random byte replaced
        2 => {
            let p = pick(rng, d.len());
            d[p] = rng.byte();
        }
        // truncation (anywhere, biased to chunk boundaries half of the time)
        3 | 4 => {
            let cut = if kind == 3 || chunks.is_empty() {
                pick(rng, d.len() + 1)
            } else {
                let mut pos = 8;
                let mut bounds = vec![8usize];
                for c in &chunks {
                    pos += 12 + c.data.len();
                    bounds.push(pos);
                }
                let b = bounds[pick(rng, bounds.len())];
                (b as isize + rng.range(5) as isize - 2).clamp(0, d.len() as isize) as usize
            };
            d.truncate(cut);
        }
        // chunk length field corrupted (raw patch)
        5 => {
            if let Some(p) = chunk_offset(png, &chunks, pick(rng, chunks.len())) {
                let cur = u32::from_be_bytes([d[p], d[p + 1], d[p + 2], d[p + 3]]);
                let new = match rng.range(5) {
                    0 => cur.wrapping_add(1),
                    1 => cur.wrapping_sub(1),
                    2 => 0,
                    3 => 0x7fff_ffff,
                    _ => rng.next() as u32,
                };
                d[p..p + 4].copy_from_slice(&new.to_be_bytes());
            }
        }
        // chunk type corrupted, CRC recomputed or not
        6 | 7 => {
            if let Some(p) = chunk_offset(png, &chunks, pick(rng, chunks.len())) {
                let i = p + 4 + pick(rng, 4);
                d[i] = match rng.range(3) {
                    0 => d[i] ^ 0x20,
                    1 => rng.byte(),
                    _ => b'A' + (rng.byte() % 26),
                };
                if kind == 7 {
                    let len = u32::from_be_bytes([d[p], d[p + 1], d[p + 2], d[p + 3]]) as usize;
                    if p + 12 + len <= d.len() {
                        let crc = crc32(&d[p + 4..p + 8 + len]);
                        d[p + 8 + len..p + 12 + len].copy_from_slice(&crc.to_be_bytes());
                    }
                }
            }
        }
        // CRC corrupted
        8 => {
            if let Some(p) = chunk_offset(png, &chunks, pick(rng, chunks.len())) {
                let len = u32::from_be_bytes([d[p], d[p + 1], d[p + 2], d[p + 3]]) as usize;
                if p + 12 + len <= d.len() {
                    d[p + 8 + len + pick(rng, 4)] ^= 1 << rng.range(8);
                }
            }
        }
        // payload mutated with a valid CRC (exercises the semantic checks)
        9 | 10 => {
            let mut c = chunks.clone();
            if !c.is_empty() {
                let i = pick(rng, c.len());
                if !c[i].data.is_empty() {
                    for _ in 0..1 + rng.range(3) {
                        let j = pick(rng, c[i].data.len());
                        c[i].data[j] = if rng.range(2) == 0 { c[i].data[j] ^ (1 << rng.range(8)) } else { rng.byte() };
                    }
                }
                d = join_chunks(&c);
            }
        }
        // IDAT split changes (sizes cycle, zero sized pieces included)
        11 => {
            let s = idat_stream(&chunks);
            let sizes: Vec<usize> = (0..1 + rng.range(5)).map(|_| [0usize, 1, 2, 3, 7, 64, 1000][pick(rng, 7)]).collect();
            let sizes = if sizes.iter().all(|&z| z == 0) { vec![1, 0] } else { sizes };
            d = join_chunks(&resplit_idat(&chunks, &s, &sizes));
        }
        // zlib stream damage inside IDAT with valid chunk CRCs
        12 | 13 => {
            let mut s = idat_stream(&chunks);
            damage_stream(&mut s, rng);
            if rng.range(3) == 0 {
                damage_stream(&mut s, rng);
            }
            let sizes = [[usize::MAX].to_vec(), vec![5, 9, 1], vec![100]][pick(rng, 3)].clone();
            d = join_chunks(&resplit_idat(&chunks, &s, &sizes));
        }
        // drop a chunk (IHDR / PLTE / IEND / IDAT / random)
        14 => {
            let mut c = chunks.clone();
            if !c.is_empty() {
                let i = match rng.range(5) {
                    0 => c.iter().position(|x| &x.ty == b"IHDR"),
                    1 => c.iter().position(|x| &x.ty == b"PLTE"),
                    2 => c.iter().position(|x| &x.ty == b"IEND"),
                    3 => c.iter().position(|x| &x.ty == b"IDAT"),
                    _ => Some(pick(rng, c.len())),
                }
                .unwrap_or(0);
                c.remove(i);
                d = join_chunks(&c);
            }
        }
        // duplicate or swap chunks
        15 => {
            let mut c = chunks.clone();
            if c.len() >= 2 {
                let i = pick(rng, c.len());
                if rng.range(2) == 0 {
                    let x = c[i].clone();
                    c.insert(i, x);
                } else {
                    let j = pick(rng, c.len());
                    c.swap(i, j);
                }
                d = join_chunks(&c);
            }
        }
        // extra data after IEND / an unknown chunk (critical or ancillary, safe-to-copy or not) somewhere
        16 => {
            if rng.range(2) == 0 {
                for _ in 0..1 + rng.range(20) {
                    d.push(rng.byte());
                }
            } else {
                let mut c = chunks.clone();
                let ty = [
                    [b'a', b'b', b'C', b'd'],
                    [b'A', b'b', b'C', b'd'],
                    [b'a', b'b', b'c', b'd'],
                    [b'z', b'Z', b'Z', b'z'],
                    [rng.byte(), rng.byte(), rng.byte(), rng.byte()],
                ][pick(rng, 5)];
                let at = pick(rng, c.len() + 1);
                let n = rng.range(30) as usize;
                c.insert(at, Chunk { ty, data: (0..n).map(|_| rng.byte()).collect() });
                d = join_chunks(&c);
            }
        }
        // IHDR field mutation with a valid CRC
        _ => {
            let mut c = chunks.clone();
            if let Some(h) = c.iter_mut().find(|x| &x.ty == b"IHDR") {
                if h.data.len() == 13 {
                    match rng.range(8) {
                        0 => h.data[0..4].copy_from_slice(&(1 + rng.range(80)).to_be_bytes()),
                        1 => h.data[4..8].copy_from_slice(&(1 + rng.range(80)).to_be_bytes()),
                        2 => h.data[8] = [0, 1, 2, 3, 4, 8, 12, 16, 17, 32, 255][pick(rng, 11)],
                        3 => h.data[9] = [0, 1, 2, 3, 4, 5, 6, 7, 255][pick(rng, 9)],
                        4 => h.data[10] = 1 + rng.range(3) as u8,
                        5 => h.data[11] = 1 + rng.range(3) as u8,
                        6 => h.data[12] = rng.range(4) as u8,
                        _ => {
                            let w = [0u32, 1_000_000, 1_000_001, 0x7fff_ffff, 0x8000_0000, 0xffff_ffff, 4096][pick(rng, 7)];
                            h.data[0..4].copy_from_slice(&w.to_be_bytes());
                            if rng.range(2) == 0 {
                                h.data[4..8].copy_from_slice(&w.to_be_bytes());
                            }
                        }
                    }
                }
            }
            d = join_chunks(&c);
        }
    }
    d
}

/// File offset of the length field of chunk `idx` as split by `split_chunks`.
fn chunk_offset(_png: &[u8], chunks: &[Chunk], idx: usize) -> Option<usize> {
    if idx >= chunks.len() {
        return None;
    }
    let mut p = 8;
    for c in &chunks[..idx] {
        p += 12 + c.data.len();
    }
    Some(p)
}

// ---------------------------------------------------------------------------------------------------------------
// Tag list for the C libpng writer (see `zp_png_gen` in c/zp_shim.c)

#[derive(Default)]
pub struct Tlv(pub Vec<u8>);

impl Tlv {
    fn tag(&mut self, t: u8) -> &mut Self {
        self.0.push(t);
        self
    }
    fn u16(&mut self, v: u32) -> &mut Self {
        self.0.extend_from_slice(&(v as u16).to_be_bytes());
        self
    }
    fn u32(&mut self, v: u32) -> &mut Self {
        self.0.extend_from_slice(&v.to_be_bytes());
        self
    }
    fn u8(&mut self, v: u8) -> &mut Self {
        self.0.push(v);
        self
    }
    fn s(&mut self, s: &[u8]) -> &mut Self {
        assert!(!s.contains(&0));
        self.0.extend_from_slice(s);
        self.0.push(0);
        self
    }
    pub fn gama(&mut self, v: u32) -> &mut Self {
        self.tag(b'g').u32(v)
    }
    pub fn srgb(&mut self, i: u8) -> &mut Self {
        self.tag(b's').u8(i)
    }
    pub fn chrm(&mut self, v: [u32; 8]) -> &mut Self {
        self.tag(b'c');
        for x in v {
            self.u32(x);
        }
        self
    }
    pub fn iccp(&mut self, name: &[u8], profile: &[u8]) -> &mut Self {
        self.tag(b'i').s(name).u32(profile.len() as u32);
        self.0.extend_from_slice(profile);
        self
    }
    pub fn sbit(&mut self, v: [u8; 5]) -> &mut Self {
        self.tag(b'b');
        self.0.extend_from_slice(&v);
        self
    }
    pub fn bkgd(&mut self, index: u8, rgb: [u16; 3], gray: u16) -> &mut Self {
        self.tag(b'k').u8(index).u16(rgb[0].into()).u16(rgb[1].into()).u16(rgb[2].into()).u16(gray.into())
    }
    pub fn phys(&mut self, x: u32, y: u32, unit: u8) -> &mut Self {
        self.tag(b'p').u32(x).u32(y).u8(unit)
    }
    pub fn time(&mut self, y: u16, mo: u8, d: u8, h: u8, mi: u8, s: u8) -> &mut Self {
        self.tag(b't').u16(y.into()).u8(mo).u8(d).u8(h).u8(mi).u8(s)
    }
    /// compression: -1 tEXt, 0 zTXt, 1 iTXt, 2 compressed iTXt; `end` places the chunk after IDAT.
    pub fn text(&mut self, end: bool, compression: i8, key: &[u8], lang: &[u8], lang_key: &[u8], text: &[u8]) -> &mut Self {
        self.tag(b'x').u8(u8::from(end)).u8(compression as u8).s(key).s(lang).s(lang_key).s(text)
    }
    pub fn exif(&mut self, d: &[u8]) -> &mut Self {
        self.tag(b'e').u32(d.len() as u32);
        self.0.extend_from_slice(d);
        self
    }
    pub fn splt(&mut self, name: &[u8], depth: u8, entries: &[[u16; 5]]) -> &mut Self {
        self.tag(b'l').s(name).u8(depth).u16(entries.len() as u32);
        for e in entries {
            for v in e {
                self.u16(u32::from(*v));
            }
        }
        self
    }
    pub fn offs(&mut self, x: i32, y: i32, unit: u8) -> &mut Self {
        self.tag(b'o').u32(x as u32).u32(y as u32).u8(unit)
    }
    pub fn pcal(&mut self, purpose: &[u8], x0: i32, x1: i32, ty: u8, units: &[u8], params: &[&[u8]]) -> &mut Self {
        self.tag(b'a').s(purpose).u32(x0 as u32).u32(x1 as u32).u8(ty).u8(params.len() as u8).s(units);
        for p in params {
            self.s(p);
        }
        self
    }
    pub fn scal(&mut self, unit: u8, w: &[u8], h: &[u8]) -> &mut Self {
        self.tag(b'S').u8(unit).s(w).s(h)
    }
    pub fn hist(&mut self, v: &[u16]) -> &mut Self {
        self.tag(b'h').u16(v.len() as u32);
        for x in v {
            self.u16(u32::from(*x));
        }
        self
    }
    pub fn plte(&mut self, p: &[[u8; 3]]) -> &mut Self {
        self.tag(b'P').u16(p.len() as u32);
        for c in p {
            self.0.extend_from_slice(c);
        }
        self
    }
    pub fn trns_alpha(&mut self, a: &[u8]) -> &mut Self {
        self.tag(b'T').u16(a.len() as u32);
        self.0.extend_from_slice(a);
        self
    }
    pub fn trns_color(&mut self, index: u16, rgb: [u16; 3], gray: u16) -> &mut Self {
        self.tag(b'U').u16(index.into()).u16(rgb[0].into()).u16(rgb[1].into()).u16(rgb[2].into()).u16(gray.into())
    }
    pub fn cicp(&mut self, v: [u8; 4]) -> &mut Self {
        self.tag(b'C');
        self.0.extend_from_slice(&v);
        self
    }
    pub fn clli(&mut self, a: u32, b: u32) -> &mut Self {
        self.tag(b'L').u32(a).u32(b)
    }
    pub fn mdcv(&mut self, v: [u32; 8], a: u32, b: u32) -> &mut Self {
        self.tag(b'M');
        for x in v {
            self.u32(x);
        }
        self.u32(a).u32(b)
    }
    pub fn filter_mask(&mut self, m: u32) -> &mut Self {
        self.tag(b'F').u32(m)
    }
    pub fn level(&mut self, l: i32) -> &mut Self {
        self.tag(b'V').u32(l as u32)
    }
    pub fn strategy(&mut self, s: u32) -> &mut Self {
        self.tag(b'R').u32(s)
    }
    pub fn mem_level(&mut self, s: u32) -> &mut Self {
        self.tag(b'Y').u32(s)
    }
    pub fn window_bits(&mut self, s: u32) -> &mut Self {
        self.tag(b'W').u32(s)
    }
    pub fn idat_size(&mut self, s: u32) -> &mut Self {
        self.tag(b'Z').u32(s)
    }
}

/// ImageMagick style raw profile text: "\n<name>\n<len %8lu>\n<hex>\n".
pub fn raw_profile_text(name: &str, payload: &[u8]) -> Vec<u8> {
    let mut s = format!("\n{name}\n{:8}\n", payload.len());
    for (i, b) in payload.iter().enumerate() {
        let _ = write!(s, "{b:02x}");
        if i % 36 == 35 {
            s.push('\n');
        }
    }
    s.push('\n');
    s.into_bytes()
}
