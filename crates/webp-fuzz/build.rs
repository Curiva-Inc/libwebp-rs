// Compiles the reference side (c/fz_ref.c, plus the unmodified upstream webpinfo.c / anim_util.c when the
// `imageio` feature is on) against the pinned original sources, and turns upstream's img_*.h seed images and
// fuzz.dict into files under OUT_DIR (nothing from upstream's test tree is copied into this repository).
use std::path::{Path, PathBuf};

fn parse_header(path: &Path) -> (usize, usize, Vec<u8>) {
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut w = 0;
    let mut h = 0;
    for l in text.lines() {
        if l.contains("Width =") {
            w = l.split('=').nth(1).unwrap().trim().trim_end_matches(';').parse().unwrap();
        }
        if l.contains("Height =") {
            h = l.split('=').nth(1).unwrap().trim().trim_end_matches(';').parse().unwrap();
        }
    }
    let start = text.find("Data[] = {").expect("data array") + "Data[] = {".len();
    let end = text[start..].find("};").unwrap() + start;
    let bytes: Vec<u8> = text[start..end]
        .split(',')
        .filter_map(|t| {
            let t = t.trim();
            t.strip_prefix("0x").map(|h| u8::from_str_radix(h, 16).unwrap())
        })
        .collect();
    assert_eq!(bytes.len(), w * h * 4, "{}", path.display());
    (w, h, bytes)
}

fn main() {
    println!("cargo:rerun-if-changed=c");
    println!("cargo:rerun-if-changed=build.rs");
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let root = manifest.join("../../oracle/libwebp");
    if !root.join("src/webp/decode.h").exists() {
        panic!("oracle missing: run `cargo xtask fetch-oracle` first");
    }
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let fuzzer = root.join("tests/fuzzer");
    // img_*.h -> OUT_DIR/img_<name>.rgba (w and h in the file name)
    for name in ["alpha", "grid", "peak"] {
        let (w, h, bytes) = parse_header(&fuzzer.join(format!("img_{name}.h")));
        std::fs::write(out.join(format!("img_{name}_{w}x{h}.rgba")), bytes).unwrap();
    }
    std::fs::copy(fuzzer.join("fuzz.dict"), out.join("fuzz.dict")).unwrap();

    let inc = out.join("include/src/webp");
    std::fs::create_dir_all(&inc).unwrap();
    std::fs::write(inc.join("config.h"), "").unwrap();
    let inc2 = out.join("include/webp");
    std::fs::create_dir_all(&inc2).unwrap();
    std::fs::write(inc2.join("config.h"), "").unwrap();
    let mut b = cc::Build::new();
    b.include(&root)
        .include(root.join("src"))
        .include(out.join("include"))
        .define("HAVE_CONFIG_H", None)
        .opt_level(2)
        .warnings(false)
        .file(manifest.join("c/fz_ref.c"));
    if std::env::var("CARGO_FEATURE_IMAGEIO").is_ok() {
        b.include(root.join("examples")).include(root.join("imageio"));
        b.file(manifest.join("c/fz_tools.c"));
        b.file(root.join("examples/anim_util.c"));
    }
    b.compile("fzref");
}
