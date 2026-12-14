//! The WIC-under-Wine differential run: the Rust `read_wic` (example `wic_smoke`) and the ORIGINAL C `wicdec.c`
//! (`scripts/wic-wine/wic_hash.c`) decode the same small image files under Wine; their output lines are diffed.
//!
//! Also holds the test-input writer (formerly `make_inputs.py`) and the `zig cc` linker wrapper for the
//! `aarch64-pc-windows-gnullvm` target (formerly `zigcc-aarch64-windows.sh`).

use crate::common::*;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

// ---------------------------------------------------------------------------------------------------------------
// Input files

const W: usize = 19;
const H: usize = 11;

/// The pixel pattern: (r, g, b, a).
fn px(x: usize, y: usize) -> [u8; 4] {
    [((x * 13) & 255) as u8, ((y * 23) & 255) as u8, ((x * 7 + y * 11) & 255) as u8, (255 - ((x * 9 + y * 5) & 127)) as u8]
}

/// CRC-32 (IEEE), as PNG uses.
pub fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for &x in data {
        a = (a + x as u32) % 65521;
        b = (b + a) % 65521;
    }
    (b << 16) | a
}

/// A valid zlib stream made of stored (uncompressed) deflate blocks; the inputs are tiny, so size does not matter.
pub fn zlib_store(data: &[u8]) -> Vec<u8> {
    let mut out = vec![0x78, 0x01];
    let mut chunks = data.chunks(65535).peekable();
    if data.is_empty() {
        out.extend_from_slice(&[1, 0, 0, 0xFF, 0xFF]);
    }
    while let Some(c) = chunks.next() {
        out.push(u8::from(chunks.peek().is_none()));
        out.extend_from_slice(&(c.len() as u16).to_le_bytes());
        out.extend_from_slice(&(!(c.len() as u16)).to_le_bytes());
        out.extend_from_slice(c);
    }
    out.extend_from_slice(&adler32(data).to_be_bytes());
    out
}

fn chunk(t: &[u8; 4], d: &[u8]) -> Vec<u8> {
    let mut c = (d.len() as u32).to_be_bytes().to_vec();
    c.extend_from_slice(t);
    c.extend_from_slice(d);
    let mut td = t.to_vec();
    td.extend_from_slice(d);
    c.extend_from_slice(&crc32(&td).to_be_bytes());
    c
}

struct PngOpts<'a> {
    color: u8,
    depth: u8,
    plte: Option<&'a [u8]>,
    trns: Option<&'a [u8]>,
    icc: Option<&'a [u8]>,
}

fn png_bytes(rows: &[Vec<u8>], o: &PngOpts) -> Vec<u8> {
    let mut d = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = (W as u32).to_be_bytes().to_vec();
    ihdr.extend_from_slice(&(H as u32).to_be_bytes());
    ihdr.extend_from_slice(&[o.depth, o.color, 0, 0, 0]);
    d.extend(chunk(b"IHDR", &ihdr));
    if let Some(icc) = o.icc {
        let mut p = b"test\0\0".to_vec();
        p.extend(zlib_store(icc));
        d.extend(chunk(b"iCCP", &p));
    }
    if let Some(p) = o.plte {
        d.extend(chunk(b"PLTE", p));
    }
    if let Some(t) = o.trns {
        d.extend(chunk(b"tRNS", t));
    }
    let mut raw = Vec::new();
    for r in rows {
        raw.push(0);
        raw.extend_from_slice(r);
    }
    d.extend(chunk(b"IDAT", &zlib_store(&raw)));
    d.extend(chunk(b"IEND", b""));
    d
}

fn s15(v: f64) -> [u8; 4] {
    ((v * 65536.0).round() as i32).to_be_bytes()
}

/// A minimal valid ICC v2 matrix/TRC-less RGB display profile (header + wtpt, cprt, desc tags).
pub fn icc_profile() -> Vec<u8> {
    let pad = |mut b: Vec<u8>| {
        while !b.len().is_multiple_of(4) {
            b.push(0);
        }
        b
    };
    let mut wtpt = b"XYZ \0\0\0\0".to_vec();
    for v in [0.9642, 1.0, 0.8249] {
        wtpt.extend_from_slice(&s15(v));
    }
    let cprt = b"text\0\0\0\0none\0".to_vec();
    let mut desc = b"desc\0\0\0\0".to_vec();
    desc.extend_from_slice(&5u32.to_be_bytes());
    desc.extend_from_slice(b"test\0");
    desc.extend_from_slice(&[0; 8]);
    desc.extend_from_slice(b"\0\0");
    desc.push(0);
    desc.extend_from_slice(&[0; 67]);
    let tags = [(*b"wtpt", pad(wtpt)), (*b"cprt", pad(cprt)), (*b"desc", pad(desc))];
    let off = 128 + 4 + 12 * tags.len();
    let mut table = (tags.len() as u32).to_be_bytes().to_vec();
    let mut body = Vec::new();
    for (sig, data) in &tags {
        table.extend_from_slice(sig);
        table.extend_from_slice(&((off + body.len()) as u32).to_be_bytes());
        table.extend_from_slice(&(data.len() as u32).to_be_bytes());
        body.extend_from_slice(data);
    }
    let size = off + body.len();
    let mut hdr = Vec::new();
    for v in [size as u32, 0, 0x0210_0000, 0x6D6E_7472, 0x5247_4220, 0x5859_5A20] {
        hdr.extend_from_slice(&v.to_be_bytes());
    }
    for v in [2024u16, 1, 1, 0, 0, 0] {
        hdr.extend_from_slice(&v.to_be_bytes());
    }
    hdr.extend_from_slice(b"acsp");
    hdr.extend_from_slice(&[0; 4 + 4 + 4 + 4 + 8]);
    hdr.extend_from_slice(&[0; 4]);
    for v in [0.9642, 1.0, 0.8249] {
        hdr.extend_from_slice(&s15(v));
    }
    hdr.extend_from_slice(&[0; 4 + 16 + 28]);
    assert_eq!(hdr.len(), 128);
    hdr.extend(table);
    hdr.extend(body);
    hdr
}

fn bmp_bytes(bpp: usize, rows: &dyn Fn(usize) -> Vec<u8>, palette: &[u8]) -> Vec<u8> {
    let stride = (W * bpp).div_ceil(32) * 4;
    let mut body = Vec::new();
    for y in (0..H).rev() {
        let mut r = rows(y);
        r.resize(stride, 0);
        body.extend(r);
    }
    let off = 14 + 40 + palette.len();
    let mut out = b"BM".to_vec();
    out.extend_from_slice(&((off + body.len()) as u32).to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&(off as u32).to_le_bytes());
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(W as i32).to_le_bytes());
    out.extend_from_slice(&(H as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&(bpp as u16).to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(&2835i32.to_le_bytes());
    out.extend_from_slice(&2835i32.to_le_bytes());
    out.extend_from_slice(&((palette.len() / 4) as u32).to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(palette);
    out.extend(body);
    out
}

fn tiff_bytes(channels: usize) -> Vec<u8> {
    let mut rows = Vec::new();
    for y in 0..H {
        for x in 0..W {
            rows.extend_from_slice(&px(x, y)[..channels]);
        }
    }
    let n = if channels == 4 { 9 } else { 8 };
    let mut entries: Vec<(u16, [u8; 12])> = Vec::new();
    let mut e = |tag: u16, typ: u16, cnt: u32, val: u32| {
        let mut b = [0u8; 12];
        b[0..2].copy_from_slice(&tag.to_le_bytes());
        b[2..4].copy_from_slice(&typ.to_le_bytes());
        b[4..8].copy_from_slice(&cnt.to_le_bytes());
        b[8..12].copy_from_slice(&val.to_le_bytes());
        entries.push((tag, b));
    };
    let data_off = (8 + 2 + n * 12 + 4) as u32;
    let bps: Vec<u8> = (0..channels).flat_map(|_| 8u16.to_le_bytes()).collect();
    let strip_off = data_off + bps.len() as u32;
    e(256, 3, 1, W as u32);
    e(257, 3, 1, H as u32);
    e(258, 3, channels as u32, if channels > 2 { data_off } else { 8 });
    e(259, 3, 1, 1);
    e(262, 3, 1, 2);
    e(273, 4, 1, strip_off);
    e(277, 3, 1, channels as u32);
    e(278, 3, 1, H as u32);
    e(279, 4, 1, rows.len() as u32);
    if channels == 4 {
        e(338, 3, 1, 2); // unassociated alpha
    }
    entries.sort_by_key(|(t, _)| *t);
    let mut out = b"II*\0".to_vec();
    out.extend_from_slice(&8u32.to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    for (_, b) in &entries {
        out.extend_from_slice(b);
    }
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend(bps);
    out.extend(rows);
    out
}

fn lzw_literal(pixels: &[u8]) -> Vec<u8> {
    // Uncompressed-style LZW: a clear code after every second symbol (3-bit codes).
    let (mut bits, mut nb, mut out) = (0u32, 0u32, Vec::new());
    let mut put = |code: u32, size: u32| {
        bits |= code << nb;
        nb += size;
        while nb >= 8 {
            out.push((bits & 255) as u8);
            bits >>= 8;
            nb -= 8;
        }
    };
    put(4, 3);
    for (i, &p) in pixels.iter().enumerate() {
        put(p as u32, 3);
        if i % 2 == 1 {
            put(4, 3);
        }
    }
    put(5, 3);
    if nb > 0 {
        out.push((bits & 255) as u8);
    }
    out
}

fn gif_bytes() -> Vec<u8> {
    let mut gif = b"GIF89a".to_vec();
    gif.extend_from_slice(&(W as u16).to_le_bytes());
    gif.extend_from_slice(&(H as u16).to_le_bytes());
    gif.extend_from_slice(&[0x80, 0, 0]);
    gif.extend_from_slice(&[255, 0, 0, 0, 0, 255]);
    gif.extend_from_slice(b"\x21\xf9\x04\x01\x00\x00\x01\x00\x2c");
    for v in [0u16, 0, W as u16, H as u16] {
        gif.extend_from_slice(&v.to_le_bytes());
    }
    gif.extend_from_slice(&[0, 2]);
    let pixels: Vec<u8> = (0..H).flat_map(|y| (0..W).map(move |x| if (x + y) % 3 < 2 { ((x + y) % 3) as u8 } else { 1 })).collect();
    let lz = lzw_literal(&pixels);
    for c in lz.chunks(255) {
        gif.push(c.len() as u8);
        gif.extend_from_slice(c);
    }
    gif.extend_from_slice(&[0, 0x3b]);
    gif
}

/// Every input file of the run as (file name, bytes), in the order the Python script wrote them.
pub fn input_files() -> Vec<(&'static str, Vec<u8>)> {
    let rows = |f: &dyn Fn(usize, usize) -> Vec<u8>| -> Vec<Vec<u8>> { (0..H).map(|y| (0..W).flat_map(|x| f(x, y)).collect()).collect() };
    let rgba = rows(&|x, y| px(x, y).to_vec());
    let rgb = rows(&|x, y| px(x, y)[..3].to_vec());
    let gray = rows(&|x, y| vec![px(x, y)[0]]);
    let rgb16 = rows(&|x, y| px(x, y)[..3].iter().flat_map(|&c| (c as u16 * 257).to_be_bytes()).collect());
    let idx = rows(&|x, y| vec![((x + y) % 4) as u8]);
    let plte = [255u8, 0, 0, 0, 255, 0, 0, 0, 255, 9, 9, 9];
    let icc = icc_profile();
    let none = PngOpts { color: 0, depth: 8, plte: None, trns: None, icc: None };
    let mut v: Vec<(&'static str, Vec<u8>)> = vec![
        ("rgba.png", png_bytes(&rgba, &PngOpts { color: 6, ..none })),
        ("rgb.png", png_bytes(&rgb, &PngOpts { color: 2, ..none })),
        ("gray.png", png_bytes(&gray, &none)),
        ("rgb16.png", png_bytes(&rgb16, &PngOpts { color: 2, depth: 16, ..none })),
        ("palette-trns.png", png_bytes(&idx, &PngOpts { color: 3, plte: Some(&plte), trns: Some(&[255, 128, 0, 255]), ..none })),
        ("palette-opaque.png", png_bytes(&idx, &PngOpts { color: 3, plte: Some(&plte), ..none })),
        ("rgba-icc.png", png_bytes(&rgba, &PngOpts { color: 6, icc: Some(&icc), ..none })),
    ];
    v.push(("rgb24.bmp", bmp_bytes(24, &|y| (0..W).flat_map(|x| [px(x, y)[2], px(x, y)[1], px(x, y)[0]]).collect(), &[])));
    let mut pal: Vec<u8> = (0..16u8).flat_map(|i| [i * 15, 255 - i * 15, i * 7, 0]).collect();
    pal.resize(256 * 4, 0);
    v.push(("pal8.bmp", bmp_bytes(8, &|y| (0..W).map(|x| ((x + y) % 16) as u8).collect(), &pal)));
    v.push(("rgb.tiff", tiff_bytes(3)));
    v.push(("rgba.tiff", tiff_bytes(4)));
    v.push(("frame.gif", gif_bytes()));
    v.push(("garbage.png", b"\x89PNG\r\n\x1a\nthis is not really a png file".to_vec()));
    v.push(("text.txt", b"plain text, not an image\n".to_vec()));
    v
}

/// Writes the small image files used by the run into `out`.
pub fn make_inputs(out: &Path) -> Res<()> {
    fs::create_dir_all(out).map_err(|e| format!("mkdir {}: {e}", out.display()))?;
    for (name, bytes) in input_files() {
        fs::write(out.join(name), bytes).map_err(|e| format!("write {name}: {e}"))?;
    }
    Ok(())
}

/// `wic-make-inputs <out-dir>`.
pub fn cmd_make_inputs(args: &[String]) -> Res<i32> {
    let out = args.first().ok_or("usage: wic-make-inputs <out-dir>")?;
    make_inputs(Path::new(out))?;
    Ok(0)
}

// ---------------------------------------------------------------------------------------------------------------
// Linker wrapper

/// The arguments rustc passes to the linker, adapted for `zig cc` (which ships the MinGW import libraries):
/// `-lsynchronization` becomes the api-set import library, the GNU runtime options are dropped.
pub fn filter_linker_args(args: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for a in args {
        let a = if a == "-lsynchronization" { "-lapi-ms-win-core-synch-l1-2-0".to_string() } else { a.clone() };
        if matches!(a.as_str(), "-lmsvcrt" | "-nolibc" | "-static-libgcc" | "-lgcc_eh" | "-lgcc_s") || a.starts_with("--unwindlib=") {
            continue;
        }
        out.push(a);
    }
    out
}

/// Linker wrapper: lets rustc's aarch64-pc-windows-gnullvm target link with `zig cc` when no MinGW toolchain is
/// installed. Needs `$ZIG` (path to the zig binary); `$ZIG_CACHE` for zig's cache.
pub fn cmd_zigcc_linker(args: &[String]) -> Res<i32> {
    use std::os::unix::process::CommandExt;
    let zig = std::env::var("ZIG").map_err(|_| "ZIG: set ZIG to the zig binary".to_string())?;
    let cache = std::env::var_os("ZIG_CACHE")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::var_os("TMPDIR").map(PathBuf::from).unwrap_or_else(|| "/tmp".into()).join("zig-cache"));
    let e = Command::new(zig)
        .env("ZIG_GLOBAL_CACHE_DIR", &cache)
        .env("ZIG_LOCAL_CACHE_DIR", &cache)
        .args(["cc", "-target", "aarch64-windows-gnu"])
        .args(filter_linker_args(args))
        .arg("-lunwind")
        .exec();
    Err(format!("cannot exec zig: {e}"))
}

// ---------------------------------------------------------------------------------------------------------------
// The run

/// Unix path -> Wine drive Z: path (`/a/b` -> `Z:\a\b`).
pub fn wine_path(p: &Path) -> String {
    format!("Z:{}", p.to_string_lossy().replace('/', "\\"))
}

/// Output of a Wine program with CRs removed.
pub fn strip_cr(b: &[u8]) -> Vec<u8> {
    b.iter().copied().filter(|&c| c != b'\r').collect()
}

fn count_lines(b: &[u8]) -> usize {
    b.iter().filter(|&&c| c == b'\n').count()
}

/// Runs the WIC code under Wine and diffs it against the ORIGINAL C wicdec.c on the same machine.
///
/// Needs (none of it is installed by this command):
///   ZIG        zig >= 0.13 binary (C compiler + MinGW headers/libs for the target)
///   WINE_ROOT  an unpacked aarch64 Wine >= 11 (Debian `libwine` + `wine64` + `wine-common` .deb files extracted
///              with `dpkg -x`); Wine 9.0 from Ubuntu 24.04 aarch64 spins forever in wineboot (unsupported
///              DW_CFA_AARCH64_negate_ra_state), Wine 11.0 works
///   rustup target aarch64-pc-windows-gnullvm, oracle/libwebp (`cargo xtask fetch-oracle`)
/// An aarch64 Linux host runs aarch64 Windows binaries natively under Wine; on x86-64 use the x86_64-pc-windows-gnu
/// target and an x86-64 Wine instead (adapt `-target` and the cargo target below).
///
/// Output: the wic_smoke self-check, then "C vs Rust: IDENTICAL" when `wic_hash.exe` (original C) and
/// `wic_smoke.exe hash` (the Rust port) print the same lines for every input file.
pub fn cmd_wic_wine(_args: &[String]) -> Res<i32> {
    let zig = std::env::var("ZIG").map_err(|_| "ZIG: parameter null or not set".to_string())?;
    let wine_root = std::env::var("WINE_ROOT").map_err(|_| "WINE_ROOT: parameter null or not set".to_string())?;
    let root = repo_root();
    let here = root.join("scripts/wic-wine");
    let work = std::env::var_os("WORK")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::var_os("TMPDIR").map(PathBuf::from).unwrap_or_else(|| "/tmp".into()).join("wic-wine"));
    fs::create_dir_all(work.join("inputs")).map_err(|e| e.to_string())?;
    let w = format!("{wine_root}/usr/lib/aarch64-linux-gnu/wine");

    // The linker wrapper is this very binary under another name (see main.rs).
    let bin_dir = work.join("bin");
    fs::create_dir_all(&bin_dir).map_err(|e| e.to_string())?;
    let linker = bin_dir.join("zigcc-aarch64-windows");
    let _ = fs::remove_file(&linker);
    std::os::unix::fs::symlink(std::env::current_exe().map_err(|e| e.to_string())?, &linker).map_err(|e| format!("symlink: {e}"))?;

    let env: Vec<(String, String)> = vec![
        ("WINEPREFIX".into(), work.join("prefix").to_string_lossy().into()),
        ("WINEDEBUG".into(), "-all".into()),
        ("WINESERVER".into(), format!("{w}/wineserver")),
        ("WINEDLLPATH".into(), w.clone()),
        ("DISPLAY".into(), String::new()),
        ("LD_LIBRARY_PATH".into(), format!("{wine_root}/usr/lib/aarch64-linux-gnu:{w}/aarch64-unix")),
        ("WINEDLLOVERRIDES".into(), "mscoree,mshtml=".into()),
        ("CARGO_TARGET_AARCH64_PC_WINDOWS_GNULLVM_LINKER".into(), linker.to_string_lossy().into()),
        ("ZIG".into(), zig.clone()),
    ];
    let o = root.join("oracle/libwebp");
    make_inputs(&work.join("inputs"))?;
    run_ok(
        Command::new("cargo")
            .env("PATH", path_with_cargo_bin())
            .envs(env.iter().cloned())
            .current_dir(&root)
            .args(["build", "--release", "-p", "webp-imageio", "--example", "wic_smoke", "--target", "aarch64-pc-windows-gnullvm"]),
    )?;
    let smoke = cargo_target_dir(&root).join("aarch64-pc-windows-gnullvm/release/examples/wic_smoke.exe");
    let mut srcs: Vec<PathBuf> = Vec::new();
    for d in ["src/dec", "src/dsp", "src/enc", "src/utils", "sharpyuv"] {
        let mut v: Vec<PathBuf> = fs::read_dir(o.join(d)).map_err(|e| e.to_string())?.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "c")).collect();
        v.sort();
        srcs.extend(v);
    }
    srcs.extend(["imageio/wicdec.c", "imageio/imageio_util.c", "imageio/metadata.c"].iter().map(|s| o.join(s)));
    srcs.push(here.join("wic_hash.c"));
    run_ok(
        Command::new(&zig)
            .envs(env.iter().cloned())
            .env("ZIG_GLOBAL_CACHE_DIR", work.join("zig"))
            .env("ZIG_LOCAL_CACHE_DIR", work.join("zig"))
            .args(["cc", "-target", "aarch64-windows-gnu", "-O2", "-DHAVE_WINCODEC_H"])
            .arg(format!("-I{}", o.display()))
            .arg(format!("-I{}", o.join("src").display()))
            .args(&srcs)
            .args(["-lole32", "-lshlwapi", "-luuid", "-lwindowscodecs", "-o"])
            .arg(work.join("wic_hash.exe")),
    )?;
    fs::create_dir_all(work.join("out")).map_err(|e| e.to_string())?;
    let wine = format!("{w}/wine");
    let wine_run = |args: &[String]| -> Res<Vec<u8>> {
        let out = Command::new(&wine).envs(env.iter().cloned()).args(args).stdin(Stdio::null()).stderr(Stdio::null()).output().map_err(|e| format!("cannot run {wine}: {e}"))?;
        Ok(strip_cr(&out.stdout))
    };
    // The self-check prints "ok ..." lines per passing check: only the others are shown.
    let out = Command::new(&wine)
        .envs(env.iter().cloned())
        .arg(&smoke)
        .arg(wine_path(&work.join("out")))
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("cannot run {wine}: {e}"))?;
    for l in String::from_utf8_lossy(&strip_cr(&out.stdout)).lines() {
        if !l.starts_with("ok ") {
            println!("{l}");
        }
    }
    let mut inputs: Vec<PathBuf> = fs::read_dir(work.join("inputs")).map_err(|e| e.to_string())?.flatten().map(|e| e.path()).collect();
    inputs.sort();
    let files: Vec<String> = inputs.iter().map(|p| wine_path(p)).collect();
    let mut c_args = vec![work.join("wic_hash.exe").to_string_lossy().to_string()];
    c_args.extend(files.iter().cloned());
    let c_out = wine_run(&c_args)?;
    let mut rs_args = vec![smoke.to_string_lossy().to_string(), "hash".to_string()];
    rs_args.extend(files.iter().cloned());
    let rs_out = wine_run(&rs_args)?;
    fs::write(work.join("c.txt"), &c_out).map_err(|e| e.to_string())?;
    fs::write(work.join("rs.txt"), &rs_out).map_err(|e| e.to_string())?;
    let (nc, nr) = (count_lines(&c_out), count_lines(&rs_out));
    println!("{nc:>4} {}", work.join("c.txt").display());
    println!("{nr:>4} {}", work.join("rs.txt").display());
    println!("{:>4} total", nc + nr);
    let st = Command::new("diff").arg(work.join("c.txt")).arg(work.join("rs.txt")).status().map_err(|e| format!("cannot run diff: {e}"))?;
    if st.success() {
        println!("C vs Rust: IDENTICAL");
    }
    Ok(exit_code(st))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc32_known_value() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn adler32_known_value() {
        assert_eq!(adler32(b"Wikipedia"), 0x11E6_0398);
    }

    #[test]
    fn zlib_store_framing() {
        let z = zlib_store(b"abc");
        assert_eq!(&z[..2], [0x78, 0x01]);
        assert_eq!(z[2], 1, "final block");
        assert_eq!(&z[3..7], [3, 0, 0xFC, 0xFF]);
        assert_eq!(&z[7..10], b"abc");
        assert_eq!(&z[10..], adler32(b"abc").to_be_bytes());
        // multi-block
        let big = vec![7u8; 70000];
        let z = zlib_store(&big);
        assert_eq!(z[2], 0, "first block is not final");
        assert_eq!(z.len(), 2 + 5 + 65535 + 5 + (70000 - 65535) + 4);
    }

    #[test]
    fn icc_header_is_consistent() {
        let p = icc_profile();
        assert_eq!(u32::from_be_bytes(p[0..4].try_into().unwrap()) as usize, p.len());
        assert_eq!(&p[36..40], b"acsp");
        assert_eq!(&p[12..16], b"mntr");
        assert_eq!(u32::from_be_bytes(p[128..132].try_into().unwrap()), 3, "three tags");
    }

    #[test]
    fn input_set_matches_the_run() {
        let v = input_files();
        let names: Vec<_> = v.iter().map(|(n, _)| *n).collect();
        assert_eq!(names.len(), 14);
        assert!(names.contains(&"rgba-icc.png") && names.contains(&"frame.gif") && names.contains(&"text.txt"));
        for (n, b) in &v {
            if n.ends_with(".png") && *n != "garbage.png" {
                assert_eq!(&b[..8], b"\x89PNG\r\n\x1a\n", "{n}");
                assert_eq!(&b[b.len() - 12..b.len() - 8], [0, 0, 0, 0], "{n}: IEND length");
                assert_eq!(&b[b.len() - 8..b.len() - 4], b"IEND", "{n}");
            }
        }
        // BMP sizes agree with their headers.
        for (n, b) in &v {
            if n.ends_with(".bmp") {
                assert_eq!(u32::from_le_bytes(b[2..6].try_into().unwrap()) as usize, b.len(), "{n}");
            }
        }
    }

    #[test]
    fn linker_args_are_filtered_for_zig() {
        let a: Vec<String> = ["-o", "x", "-lsynchronization", "-lmsvcrt", "-nolibc", "--unwindlib=none", "-static-libgcc", "-lgcc_eh", "-lgcc_s", "-lfoo"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(filter_linker_args(&a), ["-o", "x", "-lapi-ms-win-core-synch-l1-2-0", "-lfoo"]);
    }

    #[test]
    fn wine_paths() {
        assert_eq!(wine_path(Path::new("/tmp/a b/c")), "Z:\\tmp\\a b\\c");
        assert_eq!(strip_cr(b"a\r\nb\r\n"), b"a\nb\n");
    }
}
