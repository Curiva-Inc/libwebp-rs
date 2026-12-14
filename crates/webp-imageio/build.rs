// Build script: with feature `oracle`, compiles the original C imageio readers/writers that need no external
// library (PNM, WebP, writers, util, metadata) plus a flat shim, for differential tests.
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=c/imageio_shim.c");
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_FEATURE_ORACLE").is_err() {
        return;
    }
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let root = manifest.join("../../oracle/libwebp");
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    // Empty config.h + HAVE_CONFIG_H keeps the original headers from probing the platform.
    let inc = out.join("include/webp");
    std::fs::create_dir_all(&inc).unwrap();
    std::fs::write(inc.join("config.h"), "").unwrap();
    let mut b = cc::Build::new();
    b.include(root.join("src"))
        .include(&root)
        .include(out.join("include"))
        .define("HAVE_CONFIG_H", None)
        .warnings(false)
        .opt_level(2);
    for f in [
        "imageio_util.c",
        "metadata.c",
        "pnmdec.c",
        "webpdec.c",
        "image_enc.c",
        "image_dec.c",
    ] {
        b.file(root.join("imageio").join(f));
    }
    b.file(root.join("examples/example_util.c"));
    // tiffdec.c always compiles to its "not compiled" stub (no libtiff available); pngdec.c/jpegdec.c are the
    // real readers only with `oracle-codecs` (libpng/libjpeg built from vendored source by the -sys crates).
    for f in ["pngdec.c", "jpegdec.c", "tiffdec.c"] {
        b.file(root.join("imageio").join(f));
    }
    if std::env::var("CARGO_FEATURE_ORACLE_CODECS").is_ok() {
        b.define("WEBP_HAVE_PNG", None)
            .define("WEBP_HAVE_JPEG", None);
        for var in ["DEP_ZLIB_PNG_ORACLE_INCLUDE", "DEP_JPEG_ORACLE_INCLUDE"] {
            let v = std::env::var(var).unwrap_or_else(|_| panic!("{var} not set"));
            for p in std::env::split_paths(&v) {
                b.include(p);
            }
        }
    }
    b.file(manifest.join("c/imageio_shim.c"));
    b.compile("imageio_oracle");
}
