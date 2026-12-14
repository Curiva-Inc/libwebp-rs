// Compiles the ORIGINAL C libtiff (third_party/libtiff, fetched by cargo xtask fetch-libtiff) with a hand-written
// configuration, plus the original libwebp imageio/tiffdec.c, plus a flat shim, for differential tests.
use std::path::PathBuf;

const LIBTIFF_FILES: &[&str] = &[
    "tif_aux.c",
    "tif_close.c",
    "tif_codec.c",
    "tif_color.c",
    "tif_compress.c",
    "tif_dir.c",
    "tif_dirinfo.c",
    "tif_dirread.c",
    "tif_dirwrite.c",
    "tif_dumpmode.c",
    "tif_error.c",
    "tif_extension.c",
    "tif_fax3.c",
    "tif_fax3sm.c",
    "tif_flush.c",
    "tif_getimage.c",
    "tif_hash_set.c",
    "tif_lzw.c",
    "tif_next.c",
    "tif_open.c",
    "tif_packbits.c",
    "tif_predict.c",
    "tif_print.c",
    "tif_read.c",
    "tif_strip.c",
    "tif_swab.c",
    "tif_thunder.c",
    "tif_tile.c",
    "tif_unix.c",
    "tif_version.c",
    "tif_warning.c",
    "tif_write.c",
];

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=c");
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let tiff_dir = manifest.join("../../third_party/libtiff/libtiff");
    let webp_root = manifest.join("../../oracle/libwebp");
    if !tiff_dir.join("tiffio.h").exists() {
        panic!("libtiff oracle missing: run `cargo xtask fetch-libtiff` first");
    }
    if !webp_root.join("imageio/tiffdec.c").exists() {
        panic!("libwebp oracle missing: run `cargo xtask fetch-oracle` first");
    }
    let zip = std::env::var("CARGO_FEATURE_ZIP").is_ok();
    let jpeg = std::env::var("CARGO_FEATURE_JPEG").is_ok();
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let inc = out.join("include");
    std::fs::create_dir_all(inc.join("webp")).unwrap();
    std::fs::write(inc.join("webp/config.h"), "").unwrap();

    let mut conf = String::from(
        "#ifndef TIF_CONFIG_H\n#define TIF_CONFIG_H\n\
#define HAVE_ASSERT_H 1\n#define HAVE_FCNTL_H 1\n#define HAVE_UNISTD_H 1\n#define HAVE_SYS_TYPES_H 1\n\
#define HAVE_STRINGS_H 1\n#define HAVE_FSEEKO 1\n#define HAVE_GETOPT 1\n\
#define PACKAGE \"libtiff\"\n#define PACKAGE_NAME \"LibTIFF Software\"\n#define PACKAGE_TARNAME \"tiff\"\n\
#define PACKAGE_BUGREPORT \"\"\n#define PACKAGE_URL \"\"\n\
#define SIZEOF_SIZE_T 8\n#define STRIP_SIZE_DEFAULT 8192\n#define TIFF_MAX_DIR_COUNT 1048576\n\
#define WORDS_BIGENDIAN 0\n#define MDI_SUPPORT 1\n#include <inttypes.h>\n#define TIFF_SIZE_FORMAT \"zu\"\n#define TIFF_SSIZE_FORMAT PRId64\n",
    );
    let mut tconf = String::from(
        "#ifndef _TIFFCONF_\n#define _TIFFCONF_\n#include <stddef.h>\n#include <stdint.h>\n#include <inttypes.h>\n\
#define TIFF_INT16_T int16_t\n#define TIFF_INT32_T int32_t\n#define TIFF_INT64_T int64_t\n#define TIFF_INT8_T int8_t\n\
#define TIFF_UINT16_T uint16_t\n#define TIFF_UINT32_T uint32_t\n#define TIFF_UINT64_T uint64_t\n#define TIFF_UINT8_T uint8_t\n\
#define TIFF_SSIZE_T int64_t\n#define HAVE_IEEEFP 1\n#define HOST_FILLORDER FILLORDER_LSB2MSB\n#define HOST_BIGENDIAN 0\n\
#define CCITT_SUPPORT 1\n#define LZW_SUPPORT 1\n#define NEXT_SUPPORT 1\n#define PACKBITS_SUPPORT 1\n#define THUNDER_SUPPORT 1\n\
#define STRIPCHOP_DEFAULT TIFF_STRIPCHOP\n#define SUBIFD_SUPPORT 1\n#define DEFAULT_EXTRASAMPLE_AS_ALPHA 1\n\
#define CHECK_JPEG_YCBCR_SUBSAMPLING 1\n#define MDI_SUPPORT 1\n\
#define COLORIMETRY_SUPPORT\n#define YCBCR_SUPPORT\n#define CMYK_SUPPORT\n#define ICC_SUPPORT\n#define PHOTOSHOP_SUPPORT\n#define IPTC_SUPPORT\n",
    );
    if zip {
        tconf.push_str("#define ZIP_SUPPORT 1\n");
    }
    if jpeg {
        tconf.push_str("#define JPEG_SUPPORT 1\n");
    }
    tconf.push_str("#endif\n");
    conf.push_str("#endif\n");
    std::fs::write(inc.join("tif_config.h"), conf).unwrap();
    std::fs::write(inc.join("tiffconf.h"), tconf).unwrap();
    std::fs::write(
        inc.join("tiffvers.h"),
        "#define TIFFLIB_VERSION_STR \"LIBTIFF, Version 4.7.2\"\n#define TIFFLIB_VERSION 20260101\n\
#define TIFFLIB_MAJOR_VERSION 4\n#define TIFFLIB_MINOR_VERSION 7\n#define TIFFLIB_MICRO_VERSION 2\n\
#define TIFFLIB_VERSION_STR_MAJ_MIN_MIC \"4.7.2\"\n\
#define TIFFLIB_AT_LEAST(major, minor, micro) \\\n (TIFFLIB_MAJOR_VERSION > (major) || (TIFFLIB_MAJOR_VERSION == (major) && TIFFLIB_MINOR_VERSION > (minor)) || \\\n (TIFFLIB_MAJOR_VERSION == (major) && TIFFLIB_MINOR_VERSION == (minor) && TIFFLIB_MICRO_VERSION >= (micro)))\n",
    )
    .unwrap();

    let mut b = cc::Build::new();
    b.include(&inc)
        .include(&tiff_dir)
        .include(webp_root.join("src"))
        .include(&webp_root)
        .define("HAVE_CONFIG_H", None)
        .warnings(false)
        .opt_level(2)
        // aarch64 gcc fuses a*b+c by default, x86-64 does not; the port is plain IEEE, so build the oracle the same way
        // to keep the comparison independent of the host architecture.
        .flag_if_supported("-ffp-contract=off");
    for f in LIBTIFF_FILES {
        b.file(tiff_dir.join(f));
    }
    if zip {
        b.file(tiff_dir.join("tif_zip.c"));
        // zlib of zlib-png-oracle: symbols carry the z_ prefix (Z_PREFIX), so tif_zip.c is compiled with it too.
        b.define("Z_PREFIX", None);
        let v = std::env::var("DEP_ZLIB_PNG_ORACLE_INCLUDE").expect("DEP_ZLIB_PNG_ORACLE_INCLUDE not set (zlib-png-oracle)");
        for p in std::env::split_paths(&v) {
            b.include(p);
        }
    }
    if jpeg {
        b.file(tiff_dir.join("tif_jpeg.c"));
        let v = std::env::var("DEP_JPEG_ORACLE_INCLUDE").expect("DEP_JPEG_ORACLE_INCLUDE not set (libjpeg-oracle)");
        for p in std::env::split_paths(&v) {
            b.include(p);
        }
    }
    // The original libwebp TIFF reader, compiled with TIFF support on, and its helpers.
    b.define("WEBP_HAVE_TIFF", None);
    // The webp-imageio oracle also compiles these files (with a stub tiffdec.c); rename the globals so that both can
    // be linked into one test binary (cargo feature unification can enable both).
    for sym in [
        "ImgIoUtilCheckSizeArgumentsOverflow",
        "ImgIoUtilCopyPlane",
        "ImgIoUtilReadFile",
        "ImgIoUtilReadFromStdin",
        "ImgIoUtilSetBinaryMode",
        "ImgIoUtilWriteFile",
        "MetadataCopy",
        "MetadataFree",
        "MetadataInit",
        "MetadataPayloadDelete",
        "ReadTIFF",
        "ReadTiffDimensions",
    ] {
        b.define(sym, format!("lt_{sym}").as_str());
    }
    for f in ["imageio/tiffdec.c", "imageio/imageio_util.c", "imageio/metadata.c"] {
        b.file(webp_root.join(f));
    }
    b.file(manifest.join("c/lt_shim.c"));
    b.compile("libtiff_oracle");

    build_reference_prefix(&manifest, &out, &tiff_dir, &reference_conf(&inc), zip, jpeg);
}

/// The reference prefix shares `tif_config.h` / `tiffconf.h` with the in-process oracle (so the same codecs are on).
fn reference_conf(inc: &std::path::Path) -> PathBuf {
    let ref_inc = inc.parent().unwrap().join("include_ref");
    std::fs::create_dir_all(&ref_inc).unwrap();
    for f in ["tif_config.h", "tiffvers.h", "tiffconf.h"] {
        std::fs::copy(inc.join(f), ref_inc.join(f)).unwrap();
    }
    ref_inc
}

/// A conventional install prefix (`include/*.h`, `lib/libtiff.a`) of the same libtiff sources, with Deflate (when the
/// `zip` feature is on; the zlib archive is exported as `LIBTIFF_ORACLE_ZLIB`) and JPEG (when the `jpeg` feature is on;
/// compiled against the libjpeg-oracle headers, the consumer links its own libjpeg.a),
/// so that libwebp's own CMake build can compile the original `cwebp` against it (tests/ in webp-tools). It is not
/// linked into any Rust artifact (`cargo_metadata(false)`); its path is exported as `LIBTIFF_ORACLE_PREFIX`.
fn build_reference_prefix(manifest: &std::path::Path, out: &std::path::Path, tiff_dir: &std::path::Path, ref_inc: &std::path::Path, zip: bool, jpeg: bool) {
    let _ = manifest;
    let prefix = out.join("prefix");
    let (inc_dir, lib_dir) = (prefix.join("include"), prefix.join("lib"));
    std::fs::create_dir_all(&inc_dir).unwrap();
    std::fs::create_dir_all(&lib_dir).unwrap();
    for h in ["tiff.h", "tiffio.h"] {
        std::fs::copy(tiff_dir.join(h), inc_dir.join(h)).unwrap();
    }
    for h in ["tiffconf.h", "tiffvers.h"] {
        std::fs::copy(ref_inc.join(h), inc_dir.join(h)).unwrap();
    }
    let mut b = cc::Build::new();
    b.include(ref_inc)
        .include(tiff_dir)
        .define("HAVE_CONFIG_H", None)
        .warnings(false)
        .opt_level(2)
        .flag_if_supported("-ffp-contract=off")
        .cargo_metadata(false)
        .out_dir(&lib_dir);
    for f in LIBTIFF_FILES {
        b.file(tiff_dir.join(f));
    }
    if zip {
        b.file(tiff_dir.join("tif_zip.c"));
        // A plain (unprefixed) libz.a of the same pinned zlib, for the separate C cwebp to link: it is never linked into a
        // Rust artifact (the in-process libtiff uses the Z_PREFIX zlib of zlib-png-oracle, so one zlib per binary).
        let zdir = manifest.join("../../third_party/zlib");
        b.include(&zdir);
        let mut z = cc::Build::new();
        z.include(&zdir).warnings(false).opt_level(2).cargo_metadata(false).out_dir(&lib_dir);
        for f in ["adler32", "compress", "crc32", "deflate", "infback", "inffast", "inflate", "inftrees", "trees", "uncompr", "zutil"] {
            z.file(zdir.join(format!("{f}.c")));
        }
        z.compile("z");
        println!("cargo:rustc-env=LIBTIFF_ORACLE_ZLIB={}", lib_dir.join("libz.a").display());
    } else {
        println!("cargo:rustc-env=LIBTIFF_ORACLE_ZLIB=");
    }
    if jpeg {
        b.file(tiff_dir.join("tif_jpeg.c"));
        let v = std::env::var("DEP_JPEG_ORACLE_INCLUDE").expect("DEP_JPEG_ORACLE_INCLUDE not set (libjpeg-oracle)");
        for p in std::env::split_paths(&v) {
            b.include(p);
        }
    }
    b.compile("tiff");
    println!("cargo:rustc-env=LIBTIFF_ORACLE_PREFIX={}", prefix.display());
}
