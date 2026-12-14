//! Differential test of `webp_imageio::tiffdec` (the Rust `ReadTIFF` / `ReadTiffDimensions` on `rs-libtiff`) against
//! the original libwebp `imageio/tiffdec.c` linked with the original C libtiff. Compared on every input: success
//! status, picture dimensions, the ARGB words or Y/U/V/A planes, the ICC/XMP/EXIF bytes handed back, the libtiff
//! messages, and the `ReadTiffDimensions` result.

mod common;
use common::*;
use libtiff_oracle as o;
use rs_libtiff::{set_sinks, take_captured, Sink};
use webp::enc::picture::webp_picture_init;
use webp_imageio::metadata::Metadata;
use webp_imageio::tiffdec::{read_tiff, read_tiff_dimensions};

struct PortDec {
    ok: bool,
    width: i32,
    height: i32,
    argb: Vec<u32>,
    yuva: Option<libtiff_oracle::Yuva>,
    exif: Vec<u8>,
    icc: Vec<u8>,
    xmp: Vec<u8>,
    log: Vec<String>,
}

fn port_dec(data: &[u8], keep_alpha: bool, use_argb: bool, want_meta: bool) -> PortDec {
    capture_begin();
    let mut pic = webp_picture_init();
    pic.use_argb = use_argb as i32;
    let mut meta = Metadata::default();
    let ok = read_tiff(data, &mut pic, keep_alpha, if want_meta { Some(&mut meta) } else { None });
    let log = take_captured();
    let mut r = PortDec {
        ok,
        width: pic.width,
        height: pic.height,
        argb: Vec::new(),
        yuva: None,
        exif: meta.exif.bytes.clone(),
        icc: meta.iccp.bytes.clone(),
        xmp: meta.xmp.bytes.clone(),
        log,
    };
    if ok && pic.width > 0 && pic.height > 0 {
        let (w, h) = (pic.width as usize, pic.height as usize);
        if pic.use_argb != 0 {
            let a = pic.argb.read();
            for y in 0..h {
                r.argb.extend_from_slice(&a[y * pic.argb_stride as usize..y * pic.argb_stride as usize + w]);
            }
        } else {
            let (uvw, uvh) = (w.div_ceil(2), h.div_ceil(2));
            let (py, pu, pv) = (pic.y.read(), pic.u.read(), pic.v.read());
            let (mut y, mut u, mut v) = (Vec::new(), Vec::new(), Vec::new());
            for j in 0..h {
                y.extend_from_slice(&py[j * pic.y_stride as usize..j * pic.y_stride as usize + w]);
            }
            for j in 0..uvh {
                u.extend_from_slice(&pu[j * pic.uv_stride as usize..j * pic.uv_stride as usize + uvw]);
                v.extend_from_slice(&pv[j * pic.uv_stride as usize..j * pic.uv_stride as usize + uvw]);
            }
            let has_a = !pic.a.read().is_empty();
            let a = has_a.then(|| {
                let pa = pic.a.read();
                let mut a = Vec::new();
                for j in 0..h {
                    a.extend_from_slice(&pa[j * pic.a_stride as usize..j * pic.a_stride as usize + w]);
                }
                a
            });
            r.yuva = Some((y, u, v, a));
        }
    }
    r
}

/// Compares one input; returns a description of the difference, if any.
fn compare(data: &[u8], keep_alpha: bool, use_argb: bool, want_meta: bool) -> Option<String> {
    let c = o::dec(data, keep_alpha, use_argb, want_meta);
    let p = port_dec(data, keep_alpha, use_argb, want_meta);
    let mut diffs = Vec::new();
    if c.ok != p.ok {
        diffs.push(format!("ok {} vs {}", c.ok, p.ok));
    }
    if c.ok && p.ok {
        if (c.width, c.height) != (p.width, p.height) {
            diffs.push(format!("dims {}x{} vs {}x{}", c.width, c.height, p.width, p.height));
        }
        if c.argb != p.argb {
            diffs.push("argb pixels differ".into());
        }
        if c.yuva != p.yuva {
            diffs.push("yuva planes differ".into());
        }
        if (&c.exif, &c.icc, &c.xmp) != (&p.exif, &p.icc, &p.xmp) {
            diffs.push(format!(
                "metadata differs (C icc/xmp {}/{} bytes, port {}/{})",
                c.icc.len(),
                c.xmp.len(),
                p.icc.len(),
                p.xmp.len()
            ));
        }
    }
    if norm_log(&c.log) != norm_log(&p.log) {
        diffs.push(format!("libtiff messages C={:?} port={:?}", c.log, p.log));
    }
    // ReadTiffDimensions
    set_sinks(Sink::Capture, Sink::Capture);
    let _ = take_captured();
    let pd = read_tiff_dimensions(data);
    let plog = take_captured();
    let (cok, cw, ch, clog) = o::dims(data);
    let cd = cok.then_some((cw, ch));
    if cd != pd {
        diffs.push(format!("dimensions {cd:?} vs {pd:?}"));
    }
    if norm_log(&clog) != norm_log(&plog) {
        diffs.push(format!("dimension-call messages C={clog:?} port={plog:?}"));
    }
    if diffs.is_empty() {
        None
    } else {
        Some(diffs.join("; "))
    }
}

fn make_metadata(r: &mut Rng) -> (Vec<u8>, Vec<u8>) {
    let mk = |r: &mut Rng, n: usize| (0..n).map(|_| r.next() as u8).collect::<Vec<u8>>();
    let (a, b) = (r.next().is_multiple_of(2), r.next().is_multiple_of(2));
    let (na, nb) = (1 + r.next() as usize % 300, 1 + r.next() as usize % 200);
    let icc = if a { mk(r, na) } else { Vec::new() };
    let xmp = if b { mk(r, nb) } else { Vec::new() };
    (icc, xmp)
}

#[test]
fn tiffdec_matches_c_on_written_corpus() {
    let cols = colours();
    let mut rng = Rng(0x7157_dec0);
    let (mut compared, mut decoded, mut rejected, mut skipped) = (0, 0, 0, 0);
    let mut mismatches = Vec::new();
    for i in 0..12000usize {
        let col = cols[i % cols.len()];
        let spec = make_spec(col, &mut rng);
        let (icc, xmp) = make_metadata(&mut rng);
        let Some((data, _)) = o::write(&spec, &icc, &xmp) else {
            skipped += 1;
            continue;
        };
        let (keep_alpha, use_argb, want_meta) = (rng.next().is_multiple_of(2), !rng.next().is_multiple_of(3), !rng.next().is_multiple_of(3));
        compared += 1;
        if o::dec(&data, keep_alpha, use_argb, want_meta).ok {
            decoded += 1;
        } else {
            rejected += 1;
        }
        if let Some(d) = compare(&data, keep_alpha, use_argb, want_meta) {
            mismatches.push(format!("{} alpha{keep_alpha} argb{use_argb} meta{want_meta}: {d}", describe(&spec)));
        }
    }
    eprintln!(
        "tiffdec corpus: {compared} files compared ({decoded} decoded by C, {rejected} rejected by C), {skipped} not writable by C, {} mismatches",
        mismatches.len()
    );
    for m in mismatches.iter().take(10) {
        eprintln!("  MISMATCH {m}");
    }
    assert!(mismatches.is_empty());
}

#[test]
fn tiffdec_matches_c_on_damaged_files_and_odd_inputs() {
    let cols = colours();
    let mut rng = Rng(0xdada_0007);
    let (mut compared, mut decoded) = (0, 0);
    let mut mismatches = Vec::new();
    for i in 0..9000usize {
        let col = cols[i % cols.len()];
        let mut spec = make_spec(col, &mut rng);
        // keep the codecs to the ones the C writer can produce without the optional back-ends
        spec.compression = rng.pick(&[COMP_NONE, COMP_PACKBITS, COMP_LZW, COMP_CCITTRLE, COMP_CCITTFAX3, COMP_CCITTFAX4]);
        if spec.compression >= COMP_CCITTRLE && spec.compression <= COMP_CCITTFAX4 {
            spec.photometric = 0;
            spec.spp = 1;
            spec.bps = 1;
            spec.extra_count = 0;
            spec.planar = 1;
            spec.palette = 0;
            spec.predictor = 0;
        }
        let (icc, xmp) = make_metadata(&mut rng);
        let Some((data, _)) = o::write(&spec, &icc, &xmp) else { continue };
        for _ in 0..3 {
            let d = mutate(&data, &mut rng);
            let (keep_alpha, use_argb) = (rng.next().is_multiple_of(2), rng.next().is_multiple_of(2));
            compared += 1;
            if o::dec(&d, keep_alpha, use_argb, true).ok {
                decoded += 1;
            }
            if let Some(m) = compare(&d, keep_alpha, use_argb, true) {
                mismatches.push(format!("{} (mutated #{compared}): {m}", describe(&spec)));
            }
        }
    }
    // inputs that never reach libtiff
    let odd: Vec<Vec<u8>> = vec![
        vec![],
        b"I".to_vec(),
        b"II".to_vec(),
        b"II*\0".to_vec(),
        b"MM\0*".to_vec(),
        b"IM*\0\x08\0\0\0".to_vec(),
        b"II*\0\x08\0\0\0\0\0\0\0\0\0".to_vec(),
        b"II+\0\x08\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0".to_vec(),
        vec![0xff; 64],
        vec![b'I', b'I', 42, 0, 0xff, 0xff, 0xff, 0xff],
    ];
    for d in &odd {
        compared += 1;
        if let Some(m) = compare(d, true, true, true) {
            mismatches.push(format!("odd input {:02x?}: {m}", &d[..d.len().min(16)]));
        }
    }
    eprintln!(
        "tiffdec damaged/odd: {compared} inputs compared ({decoded} decoded by C), {} mismatches",
        mismatches.len()
    );
    for m in mismatches.iter().take(10) {
        eprintln!("  MISMATCH {m}");
    }
    assert!(mismatches.is_empty());
}

/// The files libwebp's own TIFF writer produces (`WebPWriteTIFF`, here the Rust port of it) read through both
/// readers: this covers the associated-alpha path (premultiplied colourspaces write ExtraSamples = 1).
#[test]
fn tiffdec_matches_c_on_writer_output() {
    use webp::dec::buffer::{WebPDecBuffer, WebPRGBABuffer};
    use webp_imageio::image_enc::webp_write_tiff;
    let mut rng = Rng(0x71ff_0001);
    let (mut files, mut decoded) = (0, 0);
    let mut mismatches = Vec::new();
    for &(w, h) in &[(1usize, 1usize), (2, 3), (7, 5), (16, 16), (33, 9), (64, 40), (100, 7)] {
        for mode in 0..=10i32 {
            for pad in [0usize, 5] {
                let bpp = 4;
                let stride = w * bpp + pad;
                let rgba: Vec<u8> = (0..stride * h).map(|_| rng.next() as u8).collect();
                let buf = WebPDecBuffer {
                    colorspace: mode,
                    width: w as i32,
                    height: h as i32,
                    is_external_memory: 1,
                    rgba: WebPRGBABuffer { rgba: rgba.clone(), offset: 0, stride: stride as i32, size: rgba.len() },
                    ..Default::default()
                };
                let mut out = Vec::new();
                assert!(webp_write_tiff(&mut out, &buf));
                for (keep_alpha, use_argb) in [(true, true), (false, true), (true, false)] {
                    files += 1;
                    if o::dec(&out, keep_alpha, use_argb, true).ok {
                        decoded += 1;
                    }
                    if let Some(m) = compare(&out, keep_alpha, use_argb, true) {
                        mismatches.push(format!("{w}x{h} mode{mode} pad{pad} alpha{keep_alpha} argb{use_argb}: {m}"));
                    }
                }
            }
        }
    }
    eprintln!("tiffdec writer output: {files} reads compared ({decoded} decoded by C), {} mismatches", mismatches.len());
    for m in mismatches.iter().take(10) {
        eprintln!("  MISMATCH {m}");
    }
    assert!(decoded > files / 2);
    assert!(mismatches.is_empty());
}
