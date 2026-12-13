// Build script: with feature `oracle` (enabled for the tests through a self dev-dependency), compiles the ORIGINAL
// examples/vwebp.c against a recording GL/GLUT stub (c/GL/glut.h + c/vwebp_harness.c), plus the original
// imageio_util.c and example_util.c it calls (included into the same translation unit so their messages are
// captured too), for differential tests. The libwebp C itself comes from webp-oracle.
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=c");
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
    b.include(manifest.join("c"))
        .include(root.join("src"))
        .include(&root)
        .include(out.join("include"))
        .define("HAVE_CONFIG_H", None)
        .warnings(false)
        .opt_level(2);
    b.file(manifest.join("c/vwebp_harness.c"));
    b.compile("vwebp_oracle");
}
