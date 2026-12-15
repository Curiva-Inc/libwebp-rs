// Compiles the pinned original zlib and libpng (third_party/, see cargo xtask fetch-zlib-png) plus the flat shim
// c/zp_shim.c. zlib is built with Z_PREFIX so its symbols (z_deflate, ...) cannot clash with another zlib.
// Scalar C only: every libpng SIMD option is switched off.
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=c/zp_shim.c");
    println!("cargo:rerun-if-changed=c/zp_pngwrite.c");
    println!("cargo:rerun-if-changed=build.rs");
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let tp = manifest.join("../../third_party");
    let zdir = tp.join("zlib");
    let pdir = tp.join("libpng");
    if !zdir.join("deflate.c").exists() || !pdir.join("png.c").exists() {
        panic!("third_party/zlib or third_party/libpng missing: run `cargo xtask fetch-zlib-png`");
    }
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let inc = out.join("include");
    std::fs::create_dir_all(&inc).unwrap();
    std::fs::copy(pdir.join("scripts/pnglibconf.h.prebuilt"), inc.join("pnglibconf.h")).unwrap();

    let mut b = cc::Build::new();
    b.include(&zdir)
        .include(&pdir)
        .include(&inc)
        .define("Z_PREFIX", None)
        .define("PNG_ARM_NEON_OPT", "0")
        .define("PNG_INTEL_SSE_OPT", "0")
        .define("PNG_MIPS_MSA_OPT", "0")
        .define("PNG_MIPS_MMI_OPT", "0")
        .define("PNG_POWERPC_VSX_OPT", "0")
        .define("PNG_LOONGARCH_LSX_OPT", "0")
        .define("PNG_RISCV_RVV_OPT", "0")
        .warnings(false)
        .opt_level(2);
    for f in [
        "adler32", "compress", "crc32", "deflate", "infback", "inffast", "inflate", "inftrees", "trees",
        "uncompr", "zutil",
    ] {
        b.file(zdir.join(format!("{f}.c")));
    }
    for f in [
        "png", "pngerror", "pngget", "pngmem", "pngpread", "pngread", "pngrio", "pngrtran", "pngrutil",
        "pngset", "pngtrans", "pngwio", "pngwrite", "pngwtran", "pngwutil",
    ] {
        b.file(pdir.join(format!("{f}.c")));
    }
    b.file(manifest.join("c/zp_shim.c"));
    b.file(manifest.join("c/zp_pngwrite.c"));
    b.compile("zlib_png_oracle");
    // Consumers that compile C against these headers (webp-imageio's pngdec.c) read DEP_ZLIB_PNG_ORACLE_INCLUDE.
    let sep = if cfg!(windows) { ";" } else { ":" };
    println!(
        "cargo:include={}{sep}{}{sep}{}",
        pdir.display(),
        zdir.display(),
        inc.display()
    );
}
