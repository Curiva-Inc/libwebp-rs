//! PNG writer: the Rust port (`rs-libpng` write path over `rs-zlib`) against the original libpng 1.6.59 + zlib 1.3.1,
//! compared byte for byte. Three levels: (1) `WebPWritePNG` (the function the tools use) on synthetic and real
//! decoded images; (2) the writer for every colour type / bit depth / interlace setting libpng accepts in an
//! IHDR-only file, including the pass-row path and the error/warning log; (3) invalid headers and I/O errors.
mod zlib_common;
use rs_libpng::write::{PngWrite, PngWriteError, WriteInfo};
use std::io::Write;
use webp::dec::buffer::{WebPDecBuffer, WebPRGBABuffer};
use webp_difftest::{image, Alpha, Rng, KINDS};
use webp_imageio::image_enc::webp_write_png;
use webp_imageio::oracle::{write, WriterInput};
use zlib_common::{test_data_files, WORDS};
use zlib_png_oracle::pngwrite::write_png;

fn rgba_buffer(mode: i32, w: usize, h: usize, stride: usize, data: Vec<u8>) -> WebPDecBuffer {
    WebPDecBuffer {
        colorspace: mode,
        width: w as i32,
        height: h as i32,
        is_external_memory: 1,
        rgba: WebPRGBABuffer { size: data.len(), rgba: data, offset: 0, stride: stride as i32 },
        ..Default::default()
    }
}

/// Compares `webp_write_png` with the C `WebPWritePNG` for one buffer. Returns true when ok flag and bytes match.
fn compare_webp_write_png(mode: i32, w: usize, h: usize, stride: usize, data: &[u8]) -> bool {
    let buf = rgba_buffer(mode, w, h, stride, data.to_vec());
    let mut rust = Vec::new();
    let rust_ok = webp_write_png(&mut rust, &buf);
    let cin = WriterInput {
        colorspace: mode,
        width: w as i32,
        height: h as i32,
        rgba: data,
        stride: stride as i32,
        y: &[],
        y_stride: 0,
        u: &[],
        v: &[],
        uv_stride: 0,
        a: &[],
        a_stride: 0,
    };
    let (c_ok, c_bytes) = write(0, &cin);
    if rust_ok != c_ok || rust != c_bytes {
        eprintln!("MISMATCH mode {mode} {w}x{h} stride {stride}: ok rust {rust_ok} c {c_ok}, {} vs {} bytes", rust.len(), c_bytes.len());
        return false;
    }
    true
}

#[test]
fn png_write_webp_writer_synthetic() {
    let sizes: [(usize, usize); 24] = [
        (1, 1), (1, 2), (2, 1), (1, 40), (40, 1), (2, 2), (3, 5), (7, 9), (8, 8), (15, 17), (16, 16), (33, 31),
        (64, 64), (100, 40), (127, 3), (128, 128), (200, 90), (255, 255), (301, 197), (512, 33), (640, 480), (97, 1031), (5, 13), (77, 5),
    ];
    let (mut n, mut mism, mut total_bytes) = (0usize, 0usize, 0usize);
    let mut seed = 1u64;
    for &(w, h) in &sizes {
        for (ki, &kind) in KINDS.iter().enumerate() {
            for (ai, alpha) in [Alpha::Opaque, Alpha::Binary, Alpha::Smooth, Alpha::Noisy].into_iter().enumerate() {
                seed += 1;
                let rgba = image(kind, alpha, w, h, seed);
                // RGBA-class modes (1 = RGBA, 3 = BGRA): 4 bytes per pixel, rows padded in half of the cases
                let pad = if (ki + ai) % 2 == 0 { 0 } else { 5 };
                for mode in [1, 3] {
                    let stride = w * 4 + pad;
                    let mut data = vec![0xA5u8; stride * h];
                    for y in 0..h {
                        data[y * stride..y * stride + w * 4].copy_from_slice(&rgba[y * w * 4..][..w * 4]);
                    }
                    n += 1;
                    mism += !compare_webp_write_png(mode, w, h, stride, &data) as usize;
                    total_bytes += data.len();
                }
                // RGB-class modes (0 = RGB, 2 = BGR): 3 bytes per pixel (once per alpha kind 0 only)
                if ai == 0 {
                    for mode in [0, 2] {
                        let stride = w * 3 + pad;
                        let mut data = vec![0x5Au8; stride * h];
                        for y in 0..h {
                            for x in 0..w {
                                data[y * stride + x * 3..][..3].copy_from_slice(&rgba[(y * w + x) * 4..][..3]);
                            }
                        }
                        n += 1;
                        mism += !compare_webp_write_png(mode, w, h, stride, &data) as usize;
                        total_bytes += data.len();
                    }
                }
            }
        }
    }
    println!("png_write_webp_writer_synthetic: {n} WebPWritePNG outputs compared byte for byte, {mism} mismatches ({total_bytes} input bytes)");
    assert_eq!(mism, 0);
    assert!(n > 2000);
}

#[test]
fn png_write_webp_writer_real_decoded_webp() {
    let files = test_data_files("webp");
    assert!(files.len() >= 100, "expected the libwebp test-data corpus");
    let (mut n, mut mism, mut decoded, mut alpha_imgs, mut failed_decode) = (0usize, 0usize, 0usize, 0usize, 0usize);
    for f in &files {
        let data = std::fs::read(f).unwrap();
        let mut any = false;
        if let Some(img) = webp::dec::webp::decode_rgba(&data) {
            any = true;
            let (w, h, stride) = (img.width as usize, img.height as usize, img.stride as usize);
            let has_alpha = (0..h).any(|y| (0..w).any(|x| img.data[y * stride + x * 4 + 3] != 255));
            alpha_imgs += has_alpha as usize;
            n += 1;
            mism += !compare_webp_write_png(1, w, h, stride, &img.data) as usize;
            // BGRA on the same pixels
            n += 1;
            mism += !compare_webp_write_png(3, w, h, stride, &img.data) as usize;
        }
        if let Some(img) = webp::dec::webp::decode_rgb(&data) {
            any = true;
            n += 1;
            mism += !compare_webp_write_png(0, img.width as usize, img.height as usize, img.stride as usize, &img.data) as usize;
        }
        if any {
            decoded += 1;
        } else {
            failed_decode += 1;
        }
    }
    println!(
        "png_write_webp_writer_real_decoded_webp: {n} WebPWritePNG outputs from {decoded} decoded test-data WebP files ({alpha_imgs} with non-opaque alpha; {failed_decode} files not decodable by the Rust decoder) compared byte for byte, {mism} mismatches"
    );
    assert_eq!(mism, 0);
    assert!(decoded >= 100);
}

// ---------------------------------------------------------------------------------------------------------------

struct FailingWriter {
    out: Vec<u8>,
    fail_after: usize,
}
impl Write for FailingWriter {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        if self.out.len() + b.len() > self.fail_after {
            return Err(std::io::Error::other("injected"));
        }
        self.out.extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn channels(color_type: i32) -> usize {
    match color_type {
        0 | 3 => 1,
        2 => 3,
        4 => 2,
        6 => 4,
        _ => 1,
    }
}
fn row_bytes(pixel_bits: usize, w: usize) -> usize {
    if pixel_bits >= 8 { w * (pixel_bits >> 3) } else { (w * pixel_bits + 7) >> 3 }
}

const START: [usize; 7] = [0, 4, 0, 2, 0, 1, 0];
const INC: [usize; 7] = [8, 8, 4, 4, 2, 2, 1];
const YSTART: [usize; 7] = [0, 0, 4, 0, 2, 0, 1];
const YINC: [usize; 7] = [8, 8, 8, 4, 4, 2, 2];

/// Row lengths in the order they must be written.
fn row_plan(w: usize, h: usize, pixel_bits: usize, interlace: i32) -> Vec<usize> {
    let mut v = Vec::new();
    if interlace != 1 {
        for _ in 0..h {
            v.push(row_bytes(pixel_bits, w));
        }
    } else {
        for p in 0..7 {
            let pw = (w + INC[p] - 1 - START[p]) / INC[p];
            let ph = (h + YINC[p] - 1 - YSTART[p]) / YINC[p];
            if pw == 0 || ph == 0 {
                continue;
            }
            for _ in 0..ph {
                v.push(row_bytes(pixel_bits, pw));
            }
        }
    }
    v
}

/// Row data of 7 flavours: random, zero, smooth gradient, short period, sparse, text-like, noisy gradient.
fn fill(kind: usize, rng: &mut Rng, plan: &[usize]) -> Vec<u8> {
    let mut v = Vec::new();
    for (y, &len) in plan.iter().enumerate() {
        for x in 0..len {
            let b = match kind {
                0 => rng.byte(),
                1 => 0,
                2 => ((x * 2 + y * 3) & 0xff) as u8,
                3 => [10u8, 200, 30][(x + y) % 3],
                4 => {
                    if rng.range(23) == 0 {
                        rng.byte()
                    } else {
                        0
                    }
                }
                5 => WORDS[(x / 7 + y) % WORDS.len()].as_bytes()[x % 3],
                _ => (((x + y * 2) & 0xff) as u8).wrapping_add(rng.byte() >> 6),
            };
            v.push(b);
        }
    }
    v
}

/// The Rust writer driven exactly like `zp_png_write`: (ok, bytes written, "W:"/"E:" message log).
fn rust_png(w: u32, h: u32, bd: i32, ct: i32, interlace: i32, rows: &[u8], fail_after: usize) -> (bool, Vec<u8>, String) {
    let mut sink = FailingWriter { out: Vec::new(), fail_after };
    let log = std::cell::RefCell::new(String::new());
    let ok;
    {
        let mut png = PngWrite::new(&mut sink);
        png.set_warning_fn(|m| log.borrow_mut().push_str(&format!("W:{m}\n")));
        let mut info = WriteInfo::new();
        let r: Result<(), PngWriteError> = (|| {
            png.set_ihdr(&mut info, w, h, bd, ct, interlace, 0, 0)?;
            png.write_info(&info)?;
            let pixel_bits = channels(ct) * bd as usize;
            let mut pos = 0;
            for len in row_plan(w as usize, h as usize, pixel_bits, interlace) {
                if pos + len > rows.len() {
                    return Err(PngWriteError("test shim: not enough row data".into()));
                }
                png.write_row(&rows[pos..pos + len])?;
                pos += len;
            }
            png.write_end()
        })();
        ok = r.is_ok();
        if let Err(e) = r {
            log.borrow_mut().push_str(&format!("E:{}\n", e.0));
        }
    }
    (ok, sink.out, log.into_inner())
}

fn compare_ihdr_case(w: u32, h: u32, bd: i32, ct: i32, il: i32, rows: &[u8], fail_after: usize) -> bool {
    let c = write_png(w, h, bd, ct, il, rows, fail_after);
    let (ok, bytes, log) = rust_png(w, h, bd, ct, il, rows, fail_after);
    if c.ok != ok || c.bytes != bytes || c.messages != log {
        eprintln!(
            "MISMATCH {w}x{h} depth {bd} colour {ct} interlace {il} fail_after {fail_after}: ok c {} rust {ok}; bytes {} vs {}; log c {:?} rust {:?}",
            c.ok,
            c.bytes.len(),
            bytes.len(),
            c.messages,
            log
        );
        return false;
    }
    true
}

#[test]
fn png_write_every_colour_type_depth_interlace() {
    // (colour type, valid bit depths)
    let combos: [(i32, &[i32]); 4] = [(0, &[1, 2, 4, 8, 16]), (2, &[8, 16]), (4, &[8, 16]), (6, &[8, 16])];
    let sizes: [(u32, u32); 18] = [
        (1, 1), (1, 2), (2, 1), (1, 9), (9, 1), (3, 3), (5, 7), (8, 8), (9, 9), (16, 5), (17, 17), (31, 13), (64, 64),
        (100, 31), (255, 4), (130, 130), (257, 66), (301, 200),
    ];
    let (mut n, mut mism, mut idat_multi) = (0usize, 0usize, 0usize);
    let mut rng = Rng(0x5EED_1234);
    for &(ct, depths) in &combos {
        for &bd in depths {
            for &(w, h) in &sizes {
                for il in [0, 1] {
                    for kind in 0..7 {
                        // all 7 data kinds at the small sizes, a rotating subset at the large ones
                        if w * h > 4000 && kind % 3 != (w as usize + h as usize) % 3 {
                            continue;
                        }
                        let pixel_bits = channels(ct) * bd as usize;
                        let plan = row_plan(w as usize, h as usize, pixel_bits, il);
                        let rows = fill(kind, &mut rng, &plan);
                        n += 1;
                        let c = write_png(w, h, bd, ct, il, &rows, usize::MAX);
                        if c.bytes.windows(4).filter(|x| *x == b"IDAT").count() > 1 {
                            idat_multi += 1;
                        }
                        mism += !compare_ihdr_case(w, h, bd, ct, il, &rows, usize::MAX) as usize;
                    }
                }
            }
        }
    }
    println!("png_write_every_colour_type_depth_interlace: {n} files compared byte for byte plus message log, {mism} mismatches ({idat_multi} with more than one IDAT chunk)");
    assert_eq!(mism, 0);
}

#[test]
fn png_write_palette_and_invalid_headers() {
    let mut rng = Rng(77);
    let (mut n, mut mism) = (0usize, 0usize);
    let dims: [(u32, u32); 8] = [(0, 0), (0, 5), (5, 0), (1, 1), (7, 3), (1_000_000, 1), (1_000_001, 1), (2_147_483_648, 1)];
    for &(w, h) in &dims {
        for ct in -1..=7 {
            for bd in [0, 1, 2, 3, 4, 8, 15, 16, 32] {
                for il in [0, 1, 2, 3] {
                    // Valid headers with data are covered elsewhere; here no row data is supplied, so a header the C
                    // accepts ends in the "not enough row data" error of the shim in both implementations.
                    if w > 1000 || h > 1000 {
                        // do not hand a huge row plan to the harness: only invalid-IHDR outcomes are compared
                        let c = write_png(w, h, bd, ct, il, &[], usize::MAX);
                        let r = rust_png(w, h, bd, ct, il, &[], usize::MAX);
                        n += 1;
                        if c.ok != r.0 || c.bytes != r.1 || c.messages != r.2 {
                            eprintln!("MISMATCH header-only {w}x{h} bd {bd} ct {ct} il {il}: c {:?} {:?} rust {:?}", c.messages, c.bytes.len(), r);
                            mism += 1;
                        }
                        continue;
                    }
                    let pixel_bits = channels(ct) * bd.max(0) as usize;
                    let plan = if matches!(il, 0 | 1) { row_plan(w as usize, h as usize, pixel_bits, il) } else { vec![] };
                    let rows = fill(rng.range(7) as usize, &mut rng, &plan);
                    n += 1;
                    mism += !compare_ihdr_case(w, h, bd, ct, il, &rows, usize::MAX) as usize;
                }
            }
        }
    }
    println!("png_write_palette_and_invalid_headers: {n} header/colour-type/depth/interlace combinations (palette, invalid and out-of-range included) compared on ok flag, written bytes and message log, {mism} mismatches");
    assert_eq!(mism, 0);
}

#[test]
fn png_write_io_errors() {
    let mut rng = Rng(5150);
    let (mut n, mut mism) = (0usize, 0usize);
    for &(w, h, bd, ct, il) in &[(40u32, 30u32, 8, 6, 0), (100, 100, 8, 2, 0), (33, 17, 16, 0, 1), (200, 50, 8, 6, 1), (9, 9, 1, 0, 0)] {
        let pixel_bits = channels(ct) * bd as usize;
        let plan = row_plan(w as usize, h as usize, pixel_bits, il);
        let rows = fill(0, &mut rng, &plan);
        let full = write_png(w, h, bd, ct, il, &rows, usize::MAX).bytes.len();
        // fail at every byte position in the header region and at a spread of positions afterwards
        let mut points: Vec<usize> = (0..80.min(full + 2)).collect();
        points.extend((80..full + 2).step_by(((full + 2 - 80) / 60).max(1)));
        for fa in points {
            n += 1;
            mism += !compare_ihdr_case(w, h, bd, ct, il, &rows, fa) as usize;
        }
    }
    println!("png_write_io_errors: {n} write-error injections (writer fails after N bytes) compared on ok flag, written bytes and message log, {mism} mismatches");
    assert_eq!(mism, 0);
}
