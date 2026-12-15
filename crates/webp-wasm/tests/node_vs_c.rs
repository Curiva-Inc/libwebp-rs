// Differential test of the wasm module: every decode done by webp_wasm.wasm (run in Node) is compared byte for byte
// with the ORIGINAL C decoder (webp-oracle), for the five simple-API pixel formats and WebPToCanvas.
//
// Inputs: upstream's webp_js sample files, examples/test.webp, a corpus produced by the C encoder (all settings x
// image kinds x alpha x sizes, sampled with a stride), plus truncated and corrupted variants and a few non-WebP blobs.
// Requires `node` on PATH and the rustup target wasm32-unknown-unknown.
#![cfg(not(target_family = "wasm"))]
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const MODES: [(&str, i32, usize); 5] = [
    ("rgba", webp_oracle::mode::RGBA, 4),
    ("bgra", webp_oracle::mode::BGRA, 4),
    ("argb", webp_oracle::mode::ARGB, 4),
    ("rgb", webp_oracle::mode::RGB, 3),
    ("bgr", webp_oracle::mode::BGR, 3),
];

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn scratch() -> PathBuf {
    let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    let d = d.join("webp-wasm-test");
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

fn build_wasm() -> PathBuf {
    let target_dir = std::env::var_os("WEBP_WASM_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| root().join("target/wasm-test"));
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let st = Command::new(cargo)
        .args(["build", "--release", "-p", "webp-wasm", "--target", "wasm32-unknown-unknown"])
        .arg("--target-dir")
        .arg(&target_dir)
        .current_dir(root())
        .status()
        .expect("cannot run cargo");
    assert!(st.success(), "building webp-wasm for wasm32-unknown-unknown failed (rustup target add wasm32-unknown-unknown)");
    target_dir.join("wasm32-unknown-unknown/release/webp_wasm.wasm")
}

fn json_str(s: &str) -> String {
    format!("\"{s}\"")
}

#[test]
fn wasm_decoder_matches_c_decoder() {
    let wasm = build_wasm();
    let dir = scratch();

    let mut inputs: Vec<(String, Vec<u8>)> = Vec::new();
    for (name, rel) in [
        ("sample-js", "oracle/libwebp/webp_js/test_webp_js.webp"),
        ("sample-wasm", "oracle/libwebp/webp_js/test_webp_wasm.webp"),
        ("sample-examples", "oracle/libwebp/examples/test.webp"),
    ] {
        inputs.push((name.into(), fs::read(root().join(rel)).unwrap_or_else(|e| panic!("{rel}: {e} (cargo xtask fetch-oracle)"))));
    }
    for (i, (name, bytes)) in webp_difftest::corpus(60).into_iter().enumerate() {
        let tag = format!("corpus{i}");
        // truncated and corrupted variants of every 5th file
        if i % 5 == 0 {
            inputs.push((format!("{tag}-trunc-half"), bytes[..bytes.len() / 2].to_vec()));
            inputs.push((format!("{tag}-trunc-30"), bytes[..bytes.len().min(30)].to_vec()));
            let mut m = bytes.clone();
            let n = m.len();
            for k in 0..6 {
                let at = 12 + (k * 977 + i * 131) % (n - 12);
                m[at] ^= 0x5a;
            }
            inputs.push((format!("{tag}-mutated"), m));
        }
        let _ = name;
        inputs.push((tag, bytes));
    }
    // Large images (about 12 MP): exercise the 5 MiB stack and memory growth. Lossy with alpha, and lossless.
    {
        let (w, h) = (4000usize, 3000usize);
        let mut px = vec![0u8; w * h * 4];
        let mut s = 0x1234_5678u32;
        for y in 0..h {
            for x in 0..w {
                s = s.wrapping_mul(1664525).wrapping_add(1013904223);
                let o = (y * w + x) * 4;
                px[o] = (x * 255 / w) as u8 ^ ((s >> 28) as u8);
                px[o + 1] = (y * 255 / h) as u8 ^ ((s >> 26) as u8 & 3);
                px[o + 2] = ((x + y) * 255 / (w + h)) as u8;
                px[o + 3] = if (x / 64 + y / 64) % 5 == 0 { 128 } else { 255 };
            }
        }
        for (name, params) in [("big-lossy-alpha", vec![0, 7500, 2]), ("big-lossless", vec![1, 5000, 1])] {
            let b = webp_oracle::encode(&px, w as i32, h as i32, (w * 4) as i32, 0, &params).expect("C encode");
            inputs.push((name.into(), b));
        }
    }
    inputs.push(("empty".into(), vec![]));
    inputs.push(("not-webp".into(), b"hello, this is not a webp file at all".to_vec()));
    inputs.push(("riff-only".into(), b"RIFF\x04\x00\x00\x00WEBP".to_vec()));

    let mut manifest = String::from("[");
    let mut n_ok = 0;
    for (idx, (name, data)) in inputs.iter().enumerate() {
        let file = format!("{idx:04}.webp");
        fs::write(dir.join(&file), data).unwrap();
        let info = webp_oracle::get_info(data);
        let (w, h) = info.unwrap_or((0, 0));
        let mut exp = Vec::new();
        for (mname, mode, bpp) in MODES {
            let d = webp_oracle::decode(data, mode, &[]);
            if d.status == 0 {
                assert_eq!(d.bytes.len(), (d.width * d.height) as usize * bpp, "{name} {mname}");
                let f = format!("{idx:04}.{mname}");
                fs::write(dir.join(&f), &d.bytes).unwrap();
                exp.push(format!("{}:{}", json_str(mname), json_str(&f)));
                if mname == "rgba" {
                    n_ok += 1;
                    assert_eq!((d.width, d.height), (w, h));
                }
            } else {
                exp.push(format!("{}:null", json_str(mname)));
            }
        }
        if idx > 0 {
            manifest.push(',');
        }
        manifest.push_str(&format!(
            "{{\"file\":{},\"info_ok\":{},\"w\":{w},\"h\":{h},\"expected\":{{{}}}}}",
            json_str(&file),
            info.is_some(),
            exp.join(",")
        ));
    }
    manifest.push(']');
    fs::write(dir.join("manifest.json"), manifest).unwrap();
    assert!(n_ok >= 40, "corpus too small: {n_ok} decodable files");

    let node = std::env::var("NODE").unwrap_or_else(|_| "node".into());
    let out = Command::new(node)
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/run_wasm.mjs"))
        .arg(&wasm)
        .arg(&dir)
        .output()
        .expect("cannot run node (install Node.js or set NODE)");
    let text = String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
    println!("{text}");
    assert!(out.status.success(), "wasm decoder differs from the C decoder:\n{text}");
}

// ---- the known-answer table used by tests/wasi_kat.rs ----

mod common;

extern "C" {
    fn shim_simple_encode(kind: i32, px: *const u8, w: i32, h: i32, stride: i32, quality: f32, out: *mut u8, cap: usize) -> usize;
}

fn c_encode(c: &common::Case) -> Vec<u8> {
    let (px, stride): (Vec<u8>, usize) = if c.kind == 0 {
        (c.rgba.chunks(4).flat_map(|p| [p[0], p[1], p[2]]).collect(), c.w * 3)
    } else {
        (c.rgba.clone(), c.w * 4)
    };
    let mut out = vec![0u8; 1 << 22];
    // SAFETY: `px` holds `h` rows of `stride` bytes; `out` is writable for `out.len()` bytes.
    let n = unsafe { shim_simple_encode(c.kind, px.as_ptr(), c.w as i32, c.h as i32, stride as i32, c.quality, out.as_mut_ptr(), out.len()) };
    assert!(n > 0, "C encode failed for {}", c.name);
    out.truncate(n);
    out
}

#[test]
fn kat_table_matches_c() {
    let mut table = String::new();
    for c in common::cases() {
        let bytes = c_encode(&c);
        let d = webp_oracle::decode(&bytes, webp_oracle::mode::RGBA, &[]);
        assert_eq!(d.status, 0);
        table.push_str(&format!("{} {} {:016x} {:016x}\n", c.name.replace(' ', "_"), bytes.len(), common::fnv(&bytes), common::fnv(&d.bytes)));
    }
    let sample = fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("www/test_webp_wasm.webp")).unwrap();
    let sd = webp_oracle::decode(&sample, webp_oracle::mode::RGBA, &[]);
    assert_eq!(sd.status, 0);
    let sample_line = format!("{:016x}\n", common::fnv(&sd.bytes));
    let fx = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    if std::env::var_os("WEBP_WASM_REGEN").is_some() {
        fs::write(fx.join("kat.txt"), &table).unwrap();
        fs::write(fx.join("sample.txt"), &sample_line).unwrap();
    }
    assert_eq!(fs::read_to_string(fx.join("kat.txt")).unwrap(), table, "kat.txt is stale: rerun with WEBP_WASM_REGEN=1");
    assert_eq!(fs::read_to_string(fx.join("sample.txt")).unwrap(), sample_line, "sample.txt is stale");
}
