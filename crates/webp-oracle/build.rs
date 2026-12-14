use std::path::{Path, PathBuf};

fn c_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut v: Vec<_> = rd.flatten().map(|e| e.path()).collect();
    v.sort();
    for p in v {
        if p.extension().is_some_and(|e| e == "c") {
            out.push(p);
        }
    }
}

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let root = manifest.join("../../oracle/libwebp");
    if !root.join("src/webp/decode.h").exists() {
        panic!("oracle missing: run `cargo xtask fetch-oracle` first");
    }
    let simd = std::env::var("CARGO_FEATURE_SIMD").is_ok();
    let threads = std::env::var("CARGO_FEATURE_THREADS").is_ok();
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    // An empty config.h + HAVE_CONFIG_H turns the NEON/SSE autodetection off (cpu.h).
    let inc = out.join("include/src/webp");
    std::fs::create_dir_all(&inc).unwrap();
    std::fs::write(inc.join("config.h"), "").unwrap();

    let mut files = Vec::new();
    for d in ["src/dec", "src/dsp", "src/enc", "src/utils", "src/demux", "src/mux", "sharpyuv"] {
        c_files(&root.join(d), &mut files);
    }
    c_files(&manifest.join("c"), &mut files);
    // Only files that do not need per-file ISA flags; with SIMD off they compile to nothing anyway.
    let files: Vec<_> = files
        .into_iter()
        .filter(|p| {
            let n = p.file_name().unwrap().to_string_lossy().to_string();
            !(n.contains("_mips") || n.contains("_msa") || n.contains("avx2") || n.contains("sse41") || n.contains("sharpyuv_sse2") && !simd)
        })
        .collect();

    let mut b = cc::Build::new();
    b.files(&files)
        .include(&root)
        .include(root.join("src"))
        .opt_level(2)
        .warnings(false);
    // Feature `threads` (on by default, as before): compile the C with WEBP_USE_THREAD (pthreads), so that
    // use_threads / thread_level really run worker threads in the oracle.
    if threads {
        b.define("WEBP_USE_THREAD", None);
    }
    if !simd {
        b.include(out.join("include")).define("HAVE_CONFIG_H", None);
    }
    b.compile("webporacle");
    println!("cargo:rerun-if-changed=c");
    println!("cargo:rerun-if-changed=build.rs");
    if threads {
        println!("cargo:rustc-link-lib=pthread");
    }
}
