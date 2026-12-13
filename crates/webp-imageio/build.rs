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
    // pngdec/jpegdec/tiffdec compile to their "not compiled" stubs (no libpng/libjpeg/libtiff headers on
    // this host); they are only needed to satisfy image_dec.c's reader table.
    for f in ["pngdec.c", "jpegdec.c", "tiffdec.c"] {
        b.file(root.join("imageio").join(f));
    }
    b.file(manifest.join("c/imageio_shim.c"));
    b.compile("imageio_oracle");
}
