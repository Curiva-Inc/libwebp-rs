//! Smoke / self-check for the WIC modules (Windows only): `wic_smoke <work-dir>`.
//!
//! Writes a known 17x9 BGRA image through WIC (`webp_write_png_wic`), reads the PNG back with the pure-Rust PNG
//! reader and compares; then reads PNG / BMP / TIFF files through WIC (`read_wic`) and compares the pixels with the
//! known pattern and with the port's own PNG / TIFF readers. Exits non-zero on any mismatch.
//! Intended to be run on Windows or under Wine; on other platforms it only prints a notice.
//!
//! `wic_smoke stdout > out.png` writes the pattern through WIC to stdout.
//!
//! `wic_smoke hash <file>...` instead prints, per file, the result and a hash of the decoded picture in the format of
//! scripts/wic-wine/wic_hash.c (the original C `ReadWIC`), so the two programs' outputs can be diffed.

#[cfg(not(windows))]
fn main() {
    println!("wic_smoke: WIC is Windows-only; nothing to do on this platform");
}

#[cfg(windows)]
fn main() {
    std::process::exit(win::run());
}

#[cfg(windows)]
mod win {
    use webp::dec::buffer::{WebPDecBuffer, MODE_BGR, MODE_BGRA};
    use webp::enc::picture::{webp_picture_init, WebPPicture};
    use webp_imageio::image_dec::webp_read_image;
    use webp_imageio::image_enc::{webp_save_image, webp_write_bmp, webp_write_tiff, WebPOutputFileFormat};
    use webp_imageio::metadata::Metadata;
    use webp_imageio::pngdec::read_png;
    use webp_imageio::tiffdec::read_tiff;
    use webp_imageio::wicdec::{read_picture_with_wic, read_wic};
    use webp_imageio::wicenc::webp_write_png_wic;

    const W: usize = 17;
    const H: usize = 9;

    /// BGRA pattern with varied alpha.
    fn pattern(alpha: bool) -> Vec<u8> {
        let mut v = Vec::new();
        for y in 0..H {
            for x in 0..W {
                let (r, g, b) = ((x * 15) as u8, (y * 28) as u8, ((x * 7 + y * 13) % 256) as u8);
                let a = if alpha { (255 - (x * 9 + y * 5)) as u8 } else { 255 };
                v.extend_from_slice(&[b, g, r]);
                if alpha {
                    v.push(a);
                }
            }
        }
        v
    }

    fn buffer(alpha: bool) -> WebPDecBuffer {
        let bpp = if alpha { 4 } else { 3 };
        let mut b = WebPDecBuffer { colorspace: if alpha { MODE_BGRA } else { MODE_BGR }, width: W as i32, height: H as i32, ..Default::default() };
        b.rgba.rgba = pattern(alpha);
        b.rgba.stride = (W * bpp) as i32;
        b.rgba.size = W * H * bpp;
        b
    }

    fn argb(pic: &WebPPicture) -> Vec<u32> {
        let p = pic.argb.read();
        let mut v = Vec::new();
        for y in 0..pic.height as usize {
            for x in 0..pic.width as usize {
                v.push(p[y * pic.argb_stride as usize + x]);
            }
        }
        v
    }

    fn expected_argb(alpha: bool) -> Vec<u32> {
        let bpp = if alpha { 4 } else { 3 };
        pattern(alpha)
            .chunks(bpp)
            .map(|p| {
                let a = if alpha { p[3] as u32 } else { 255 };
                (a << 24) | ((p[2] as u32) << 16) | ((p[1] as u32) << 8) | p[0] as u32
            })
            .collect()
    }

    struct T {
        ok: u32,
        bad: u32,
    }
    impl T {
        fn check(&mut self, name: &str, cond: bool) {
            if cond {
                self.ok += 1;
                println!("ok   {name}");
            } else {
                self.bad += 1;
                println!("FAIL {name}");
            }
        }
    }

    fn fnv(bytes: &[u8]) -> u64 {
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        for &b in bytes {
            h = (h ^ b as u64).wrapping_mul(0x0000_0100_0000_01b3);
        }
        h
    }

    fn report(name: &str, keep: bool, how: &str, ok: bool, pic: &WebPPicture, md: &Metadata) {
        print!("{name} keep={} {how} ok={}", keep as i32, ok as i32);
        if ok {
            let bytes: Vec<u8> = argb(pic).iter().flat_map(|v| v.to_le_bytes()).collect();
            print!(
                " {}x{} use_argb={} argb={:016x} iccp={}:{:016x}",
                pic.width,
                pic.height,
                pic.use_argb,
                fnv(&bytes),
                md.iccp.size(),
                if md.iccp.is_set() { fnv(&md.iccp.bytes) } else { 0 }
            );
        }
        println!();
    }

    fn hash_mode(files: &[String]) -> i32 {
        for f in files {
            let base = f.rsplit(['\\', '/']).next().unwrap_or(f);
            for keep in [true, false] {
                let Ok(data) = std::fs::read(f) else {
                    println!("{base} keep={} read-failed", keep as i32);
                    continue;
                };
                let mut pic = webp_picture_init();
                let mut md = Metadata::default();
                let ok = read_wic(&data, &mut pic, keep, Some(&mut md));
                report(base, keep, "mem", ok, &pic, &md);
                let mut pic = webp_picture_init();
                let mut md = Metadata::default();
                let ok = read_picture_with_wic(f, &mut pic, keep, Some(&mut md));
                report(base, keep, "file", ok, &pic, &md);
            }
        }
        0
    }

    pub fn run() -> i32 {
        let args: Vec<String> = std::env::args().collect();
        if args.get(1).map(String::as_str) == Some("hash") {
            return hash_mode(&args[2..]);
        }
        // `wic_smoke stdout`: the 17x9 BGRA pattern as a PNG on stdout (exercises the `use_stdout` path).
        if args.get(1).map(String::as_str) == Some("stdout") {
            return if webp_write_png_wic("-", true, &buffer(true)) { 0 } else { 1 };
        }
        let dir = args.get(1).expect("usage: wic_smoke <work-dir> | wic_smoke hash <file>...").clone();
        let p = |n: &str| format!("{dir}\\{n}");
        let mut t = T { ok: 0, bad: 0 };

        // 1. PNG written by WIC, read by the port's pure-Rust PNG reader.
        for alpha in [true, false] {
            let name = if alpha { "wic-rgba.png" } else { "wic-rgb.png" };
            let wrote = webp_write_png_wic(&p(name), false, &buffer(alpha));
            t.check(&format!("WIC writes {name}"), wrote);
            let data = std::fs::read(p(name)).unwrap_or_default();
            let mut pic = webp_picture_init();
            pic.use_argb = 1;
            let read = read_png(&data, &mut pic, true, None);
            t.check(&format!("{name}: port PNG reader reads it"), read);
            if read {
                t.check(&format!("{name}: pixels equal the written pattern"), argb(&pic) == expected_argb(alpha));
            }
            // 2. The same file through WIC (read_wic, read_picture_with_wic, webp_read_image) vs the port's reader.
            let mut pw = webp_picture_init();
            let mut md = Metadata::default();
            let r = read_wic(&data, &mut pw, true, Some(&mut md));
            t.check(&format!("{name}: read_wic succeeds"), r);
            if r {
                t.check(&format!("{name}: read_wic forces use_argb"), pw.use_argb == 1);
                t.check(&format!("{name}: read_wic pixels equal the pattern"), argb(&pw) == expected_argb(alpha));
            }
            let mut pf = webp_picture_init();
            t.check(&format!("{name}: read_picture_with_wic(file)"), read_picture_with_wic(&p(name), &mut pf, true, None));
            t.check(&format!("{name}: file and memory reads agree"), argb(&pf) == argb(&pw));
            let mut pr = webp_picture_init();
            t.check(&format!("{name}: webp_read_image (WIC first)"), webp_read_image(&data, &mut pr, true, true, None));
            t.check(&format!("{name}: webp_read_image pixels"), argb(&pr) == expected_argb(alpha));
        }

        // keep_alpha = false drops alpha even for an RGBA PNG.
        {
            let data = std::fs::read(p("wic-rgba.png")).unwrap_or_default();
            let mut pw = webp_picture_init();
            let r = read_wic(&data, &mut pw, false, None);
            t.check("keep_alpha=false: read_wic succeeds", r);
            if r {
                t.check("keep_alpha=false: every alpha is 0xff", argb(&pw).iter().all(|v| v >> 24 == 255));
            }
        }

        // 3. BMP and TIFF written by the port, read by WIC. Opaque (BGR) files must come back exactly; files with
        // alpha depend on what the installed WIC codec does with alpha in BMP/TIFF, so they are informational.
        for alpha in [false, true] {
            for (name, kind) in [("port.bmp", 0), ("port.tiff", 1)] {
                let mut out = Vec::new();
                let w = if kind == 0 { webp_write_bmp(&mut out, &buffer(alpha)) } else { webp_write_tiff(&mut out, &buffer(alpha)) };
                let label = format!("{name} ({})", if alpha { "alpha" } else { "opaque" });
                t.check(&format!("port writes {label}"), w);
                let mut pw = webp_picture_init();
                let r = read_wic(&out, &mut pw, true, None);
                if alpha {
                    let colour = r && argb(&pw).iter().zip(expected_argb(true)).all(|(a, b)| a & 0xffffff == b & 0xffffff);
                    println!("info {label}: read_wic ok={r}, colour channels equal the pattern={colour}");
                    continue;
                }
                t.check(&format!("{label}: read_wic succeeds"), r);
                if r {
                    // (the TIFF writer wants RGB samples, this buffer is BGR, so only the BMP is compared with the pattern)
                    if kind == 0 {
                        t.check(&format!("{label}: pixels equal the pattern"), argb(&pw) == expected_argb(false));
                    }
                    if kind == 1 {
                        let mut pt = webp_picture_init();
                        pt.use_argb = 1;
                        t.check("port TIFF reader reads the TIFF", read_tiff(&out, &mut pt, true, None));
                        t.check("TIFF: WIC and port reader agree", argb(&pt) == argb(&pw));
                    }
                }
            }
        }

        // 4. webp_save_image routes PNG through WIC (named file).
        {
            let ok = webp_save_image(&buffer(true), WebPOutputFileFormat::Png, &p("saved.png"));
            t.check("webp_save_image(Png) via WIC", ok);
            let data = std::fs::read(p("saved.png")).unwrap_or_default();
            let mut pic = webp_picture_init();
            pic.use_argb = 1;
            t.check("saved.png decodes with the port reader", read_png(&data, &mut pic, true, None) && argb(&pic) == expected_argb(true));
        }

        // 5. Errors: garbage and an empty frame count must fail without crashing.
        {
            let mut pw = webp_picture_init();
            t.check("garbage input is rejected", !read_wic(b"this is not an image at all", &mut pw, true, None));
            let mut pw = webp_picture_init();
            t.check("empty input is rejected", !read_wic(&[], &mut pw, true, None));
            let mut pw = webp_picture_init();
            t.check("missing file is rejected", !read_picture_with_wic(&p("does-not-exist.png"), &mut pw, true, None));
        }

        println!("wic_smoke: {} checks passed, {} failed", t.ok, t.bad);
        if t.bad == 0 { 0 } else { 1 }
    }
}
