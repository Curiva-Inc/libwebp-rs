// cwebp with TIFF input: the Rust tool (rs-libtiff based reader) against the original C cwebp built with the original
// libtiff (same pinned sources as libtiff-oracle, built with Deflate and with JPEG against the pinned libjpeg-turbo,
// scalar; the corpus uses uncompressed / PackBits / LZW / CCITT G4 / Deflate / Adobe-deflate / JPEG files).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
mod common;
use common::*;
use libtiff_oracle as lt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Builds the original `cwebp` (libwebp's CMake build) against the libtiff prefix of `libtiff-oracle`.
fn build_c_cwebp() -> PathBuf {
    // One build directory per libtiff prefix, rebuilt when the prefix library is newer than the tool.
    let tag = lt::PREFIX.bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3));
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("oracle-tools-tiff-{tag:016x}"));
    let build = root.join("build");
    let mtime = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    let lib = Path::new(lt::PREFIX).join("lib/libtiff.a");
    let jpeg = libjpeg_prefix().join("lib/libjpeg.a");
    if let (Some(t), Some(l), Some(j)) = (mtime(&build.join("cwebp")), mtime(&lib), mtime(&jpeg)) {
        if t > l && t > j {
            return build;
        }
    }
    std::fs::create_dir_all(&build).unwrap();
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../oracle/libwebp");
    let prefix = Path::new(lt::PREFIX);
    let st = Command::new("cmake")
        .arg("-S")
        .arg(&src)
        .arg("-B")
        .arg(&build)
        .args([
            "-DCMAKE_BUILD_TYPE=Release",
            "-DWEBP_BUILD_CWEBP=ON",
            "-DWEBP_BUILD_DWEBP=OFF",
            "-DWEBP_BUILD_WEBPINFO=OFF",
            "-DWEBP_BUILD_WEBPMUX=OFF",
            "-DWEBP_BUILD_ANIM_UTILS=OFF",
            "-DWEBP_BUILD_GIF2WEBP=OFF",
            "-DWEBP_BUILD_IMG2WEBP=OFF",
            "-DWEBP_BUILD_VWEBP=OFF",
            "-DWEBP_BUILD_EXTRAS=OFF",
            "-DBUILD_SHARED_LIBS=OFF",
            // libwebp's CMake skips TIFF when linking statically; the executables are still linked normally.
            "-DWEBP_LINK_STATIC=OFF",
        ])
        .arg(format!("-DTIFF_INCLUDE_DIR={}", prefix.join("include").display()))
        .arg(format!("-DTIFF_LIBRARY_RELEASE={}", prefix.join("lib/libtiff.a").display()))
        // libtiff's Deflate codec needs zlib and its JPEG codec the pinned libjpeg-turbo (the same sources and
        // configuration as crates/libjpeg-oracle): appended after the libraries on the link line
        .arg(format!("-DCMAKE_C_STANDARD_LIBRARIES={} {}", lt::ZLIB_ARCHIVE, libjpeg_prefix().join("lib/libjpeg.a").display()))
        .stdout(Stdio::null())
        .status()
        .expect("cmake not found");
    assert!(st.success(), "cmake configure failed");
    let st = Command::new("cmake")
        .arg("--build")
        .arg(&build)
        .args(["-j4", "--target", "cwebp"])
        .stdout(Stdio::null())
        .status()
        .unwrap();
    assert!(st.success(), "cmake build failed");
    let cfg = std::fs::read_to_string(build.join("src/webp/config.h")).unwrap();
    assert!(cfg.contains("#define WEBP_HAVE_TIFF 1"), "the C cwebp was built without TIFF support");
    build
}

struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 33) as u32
    }
    fn pick<T: Copy>(&mut self, v: &[T]) -> T {
        v[self.next() as usize % v.len()]
    }
}

// (photometric, spp, bps, extra samples, palette)
type Colour = (u16, u16, u16, &'static [u16], bool);

fn colours() -> Vec<Colour> {
    let mut v: Vec<Colour> = Vec::new();
    for ph in [0u16, 1] {
        for bps in [1u16, 2, 4, 8, 16] {
            v.push((ph, 1, bps, &[], false));
        }
    }
    v.push((1, 2, 8, &[2], false)); // gray + alpha: rejected by cwebp (2 samples per pixel)
    for bps in [1u16, 2, 4, 8, 16] {
        v.push((3, 1, bps, &[], true));
    }
    for bps in [1u16, 2, 4, 8, 16] {
        v.push((2, 3, bps, &[], false));
    }
    for bps in [8u16, 16] {
        v.push((2, 4, bps, &[0], false));
        v.push((2, 4, bps, &[1], false));
        v.push((2, 4, bps, &[2], false));
        v.push((2, 4, bps, &[], false));
    }
    v.push((5, 4, 8, &[], false)); // CMYK
    v.push((5, 4, 16, &[], false));
    v.push((6, 3, 8, &[], false)); // YCbCr
    v.push((8, 3, 8, &[], false)); // CIELab
    v
}

#[test]
fn cwebp_tiff_matches_c() {
    // Must be set before the harness resolves the oracle directory (first use).
    let c_build = build_c_cwebp();
    std::env::set_var("WEBP_ORACLE_TOOLS", &c_build);
    // Sanity: the C tool really reads TIFF here (a plain RGB file converts successfully), so the comparison below is
    // not between two identical failures.
    for (name, compression) in [("plain", 1u16), ("deflate", 8), ("adobe-deflate", 32946), ("jpeg", 7)] {
        let probe = lt::write(
            &lt::Spec { width: 17, height: 9, spp: 3, bps: 8, photometric: 2, compression, ..Default::default() },
            &[],
            &[],
        )
        .expect("probe tiff")
        .0;
        let dir = c_build.join("probe");
        std::fs::create_dir_all(&dir).unwrap();
        let _ = std::fs::remove_file(dir.join("p.webp"));
        std::fs::write(dir.join("p.tif"), &probe).unwrap();
        let st = Command::new(c_build.join("cwebp"))
            .current_dir(&dir)
            .args(["p.tif", "-o", "p.webp"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert!(st.success() && dir.join("p.webp").exists(), "C cwebp could not read a {name} RGB TIFF");
    }
    let cols = colours();
    let mut rng = Lcg(0x71ff_cebb);
    let dims = [(1u32, 1u32), (13, 7), (16, 16), (33, 31), (40, 24), (64, 5), (3, 64), (32, 48), (65, 33)];
    let mut b = Batch::new("cwebp_tiff");
    let (mut files, mut skipped, mut readable, mut deflate_files, mut deflate_readable) = (0usize, 0usize, 0usize, 0usize, 0usize);
    for i in 0..1000usize {
        let (photometric, spp, bps, extras, palette) = cols[i % cols.len()];
        let (w, h) = rng.pick(&dims);
        let mut s = lt::Spec { width: w, height: h, spp, bps, photometric, ..Default::default() };
        s.palette = palette as i32;
        s.extra_count = extras.len() as u16;
        for (k, e) in extras.iter().enumerate() {
            s.extra[k] = *e;
        }
        s.seed = rng.next() | 1;
        s.entropy = rng.pick(&[0, 1, 2]);
        s.bigendian = rng.pick(&[0, 1]);
        s.bigtiff = (rng.next().is_multiple_of(8)) as i32;
        s.orientation = rng.pick(&[0, 1, 2, 3, 4, 5, 6, 7, 8]);
        s.planar = if spp > 1 && rng.next().is_multiple_of(3) { 2 } else { 1 };
        if rng.next().is_multiple_of(3) {
            s.tile_w = rng.pick(&[16, 32, 48]);
            s.tile_h = rng.pick(&[16, 32]);
        } else {
            s.rows_per_strip = rng.pick(&[0, 0, 1, 3, 16]);
        }
        s.compression = if bps == 1 && spp == 1 && photometric < 2 && rng.next().is_multiple_of(3) {
            4 // CCITT G4
        } else {
            rng.pick(&[1u16, 1, 32773, 5, 5, 8, 32946, 32946])
        };
        if matches!(s.compression, 5 | 8 | 32946) && bps >= 8 && rng.next().is_multiple_of(2) {
            s.predictor = 2;
        }
        if photometric == 6 {
            let hs = rng.pick(&[1u16, 2, 4]);
            let vs = rng.pick(&[1u16, 2, 4]);
            s.ycc_h = hs;
            s.ycc_v = vs;
        }
        if photometric == 8 || photometric == 6 {
            s.whitepoint_etc = 1;
        }
        let with_meta = rng.next().is_multiple_of(4);
        let icc: Vec<u8> = (0..(40 + rng.next() % 200)).map(|_| rng.next() as u8).collect();
        let xmp: Vec<u8> = b"<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf/></x:xmpmeta>".to_vec();
        let Some((data, _)) = lt::write(&s, if with_meta { &icc } else { &[] }, if with_meta { &xmp } else { &[] }) else {
            skipped += 1;
            continue;
        };
        files += 1;
        let c_ok = lt::dec(&data, true, true, false).ok;
        readable += c_ok as usize;
        if matches!(s.compression, 8 | 32946) {
            deflate_files += 1;
            deflate_readable += c_ok as usize;
        }
        let mut variants: Vec<Vec<&str>> = vec![vec!["-q", "75"], vec!["-lossless"]];
        if with_meta {
            variants.push(vec!["-q", "60", "-metadata", "all"]);
        }
        if i % 5 == 0 {
            variants.push(vec!["-q", "40", "-alpha_q", "50", "-exact"]);
        }
        for opts in variants {
            let mut args = opts.clone();
            args.extend_from_slice(&["in.tif", "-o", "out.webp"]);
            b.case("cwebp", &args, &[("in.tif", &data)], b"");
        }
    }
    // JPEG-in-TIFF: gray, RGB, YCbCr (every subsampling), CMYK, RGBA; strips and tiles; planar configurations; qualities;
    // JPEGTables modes; JPEGCOLORMODE raw/RGB (the writer's choice; the readers always switch to RGB for YCbCr).
    let (mut jpeg_files, mut jpeg_readable) = (0usize, 0usize);
    let jkinds: [(u16, u16, &'static [u16]); 6] = [(1, 1, &[]), (2, 3, &[]), (6, 3, &[]), (5, 4, &[]), (2, 4, &[2]), (6, 3, &[])];
    for i in 0..360usize {
        let (photometric, spp, extras) = jkinds[i % jkinds.len()];
        let (w, h) = rng.pick(&dims);
        let mut s = lt::Spec { width: w, height: h, spp, bps: 8, photometric, compression: 7, ..Default::default() };
        s.extra_count = extras.len() as u16;
        for (k, e) in extras.iter().enumerate() {
            s.extra[k] = *e;
        }
        s.seed = rng.next() | 1;
        s.entropy = rng.pick(&[0, 2, 3, 3]);
        s.bigendian = rng.pick(&[0, 1]);
        s.orientation = rng.pick(&[0, 1, 2, 3, 4, 5, 6, 7, 8]);
        s.planar = if spp > 1 && rng.next().is_multiple_of(4) { 2 } else { 1 };
        s.jpeg_quality = rng.pick(&[0, 1, 10, 50, 75, 90, 100]);
        s.jpeg_tablesmode = rng.pick(&[0, 1, 2, 3, 4]);
        s.jpeg_colormode = rng.pick(&[0, 1]);
        if photometric == 6 {
            s.ycc_h = rng.pick(&[1u16, 2, 2, 4]);
            s.ycc_v = rng.pick(&[1u16, 2, 2, 1]);
        }
        if rng.next().is_multiple_of(3) {
            s.tile_w = rng.pick(&[16, 32]);
            s.tile_h = rng.pick(&[16, 32]);
        } else {
            s.rows_per_strip = rng.pick(&[0, 0, 8, 16, 32]);
        }
        let Some((data, _)) = lt::write(&s, &[], &[]) else {
            skipped += 1;
            continue;
        };
        jpeg_files += 1;
        jpeg_readable += lt::dec(&data, true, true, false).ok as usize;
        let mut variants: Vec<Vec<&str>> = vec![vec!["-q", "75"], vec!["-lossless"]];
        if i % 4 == 0 {
            variants.push(vec!["-q", "40", "-alpha_q", "50", "-exact"]);
        }
        for opts in variants {
            let mut args = opts.clone();
            args.extend_from_slice(&["in.tif", "-o", "out.webp"]);
            b.case("cwebp", &args, &[("in.tif", &data)], b"");
        }
        // damaged: a few bytes overwritten in the data
        if i % 3 == 0 {
            let mut d = data.clone();
            for _ in 0..3 {
                let p = rng.next() as usize % d.len();
                d[p] = rng.next() as u8;
            }
            b.case("cwebp", &["-q", "75", "in.tif", "-o", "out.webp"], &[("in.tif", &d)], b"");
        }
    }
    eprintln!("cwebp_tiff: {jpeg_files} JPEG-compressed TIFF files ({jpeg_readable} readable by the C reader)");
    eprintln!("cwebp_tiff: {files} TIFF files ({readable} readable by the C reader; {deflate_files} Deflate/Adobe-deflate files, {deflate_readable} readable; {skipped} not writable by C libtiff)");
    b.finish();
}
