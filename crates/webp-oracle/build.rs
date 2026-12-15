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
    // On x86 with feature `simd` the C is built like its CMake build does: HAVE_CONFIG_H and WEBP_HAVE_{SSE2,SSE41,AVX2}
    // from a config.h, and the `*_sse41.c` / `*_avx2.c` files compiled with -msse4.1 / -mavx2 (see `x86_simd` below).
    let arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    let x86_simd = simd && (arch == "x86_64" || arch == "x86");
    let config_h = if x86_simd {
        "#define WEBP_HAVE_SSE2 1\n#define WEBP_HAVE_SSE41 1\n#define WEBP_HAVE_AVX2 1\n"
    } else {
        ""
    };
    std::fs::write(inc.join("config.h"), config_h).unwrap();

    let mut files = Vec::new();
    for d in ["src/dec", "src/dsp", "src/enc", "src/utils", "src/demux", "src/mux", "sharpyuv"] {
        c_files(&root.join(d), &mut files);
    }
    c_files(&manifest.join("c"), &mut files);
    // Only files that do not need per-file ISA flags; with SIMD off they compile to nothing anyway.
    let isa_files: Vec<_> = files
        .iter()
        .filter(|p| {
            let n = p.file_name().unwrap().to_string_lossy();
            x86_simd && (n.contains("sse41") || n.contains("avx2"))
        })
        .cloned()
        .collect();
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
    if !simd || x86_simd {
        b.include(out.join("include")).define("HAVE_CONFIG_H", None);
    }
    if x86_simd {
        if arch == "x86" {
            b.flag("-msse2");
        }
        // The per-file ISA flags of the CMake build; the objects go into the same archive as everything else.
        for (tag, flag) in [("sse41", "-msse4.1"), ("avx2", "-mavx2")] {
            let mut x = cc::Build::new();
            x.include(&root)
                .include(root.join("src"))
                .include(out.join("include"))
                .define("HAVE_CONFIG_H", None)
                .opt_level(2)
                .warnings(false)
                .flag(flag);
            if arch == "x86" {
                x.flag("-msse2");
            }
            if threads {
                x.define("WEBP_USE_THREAD", None);
            }
            for f in isa_files
                .iter()
                .filter(|p| p.file_name().unwrap().to_string_lossy().contains(tag))
            {
                x.file(f);
            }
            b.objects(x.compile_intermediates());
        }
    }
    b.compile("webporacle");
    println!("cargo:rerun-if-changed=c");
    println!("cargo:rerun-if-changed=build.rs");
    if threads {
        println!("cargo:rustc-link-lib=pthread");
    }
}
