//! Real PNG files: every `*.png` of the libwebp test data (`$WEBP_TEST_DATA`, default
//! `<repo>/third_party/libwebp-test-data`) and, as extra coverage, every PNG of libpng's own `contrib` collection
//! (pngsuite, testpngs, badpal, crashers; `<repo>/third_party/libpng/contrib`). Each file is read by the C `ReadPNG`
//! and the Rust port (pixels, metadata, result, stderr), through `ReadPngDimensions` and directly through libpng with
//! several option sets; the contrib files are also compared truncated at three points.
mod imageio_common;
mod imageio_png_support;
use imageio_png_support::*;
use std::path::{Path, PathBuf};

/// `$WEBP_TEST_DATA`, else `<repo>/third_party/libwebp-test-data`.
fn test_data_dir() -> PathBuf {
    match std::env::var_os("WEBP_TEST_DATA") {
        Some(p) => PathBuf::from(p),
        None => Path::new(env!("CARGO_MANIFEST_DIR")).join("../../third_party/libwebp-test-data"),
    }
}

fn test_data_files(ext: &str) -> Vec<PathBuf> {
    let dir = test_data_dir();
    let rd = std::fs::read_dir(&dir).unwrap_or_else(|e| panic!("test data directory {} unreadable ({e}); set WEBP_TEST_DATA", dir.display()));
    let mut v: Vec<_> = rd.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.extension().and_then(|e| e.to_str()) == Some(ext)).collect();
    v.sort();
    v
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    let rd = std::fs::read_dir(dir).unwrap_or_else(|e| panic!("{} unreadable ({e})", dir.display()));
    let mut ents: Vec<_> = rd.filter_map(|e| e.ok().map(|e| e.path())).collect();
    ents.sort();
    for p in ents {
        if p.is_dir() {
            collect(&p, out);
        } else if p.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("png")) {
            out.push(p);
        }
    }
}

#[test]
fn imageio_png_libwebp_test_data() {
    let files = test_data_files("png");
    assert!(!files.is_empty(), "no PNG in {}", test_data_dir().display());
    let mut t = Tally::default();
    for f in &files {
        let data = std::fs::read(f).expect("read test file");
        let what = f.file_name().unwrap().to_string_lossy().into_owned();
        let all: Vec<usize> = (0..DIRECT_OPTION_SETS.len()).collect();
        compare_png(&mut t, &what, &data, &all);
    }
    eprintln!("imageio_png_libwebp_test_data: {} PNG files", files.len());
    t.finish("imageio_png_libwebp_test_data");
}

#[test]
fn imageio_png_libpng_contrib() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../third_party/libpng/contrib");
    let mut files = Vec::new();
    collect(&root, &mut files);
    assert!(files.len() >= 100, "only {} PNGs under {}", files.len(), root.display());
    let mut t = Tally::default();
    for f in &files {
        let data = std::fs::read(f).expect("read contrib file");
        let what = f.strip_prefix(&root).unwrap().to_string_lossy().into_owned();
        let all: Vec<usize> = (0..DIRECT_OPTION_SETS.len()).collect();
        compare_png(&mut t, &what, &data, &all);
        for cut in [data.len() / 4, data.len() / 2, data.len().saturating_sub(13)] {
            compare_png(&mut t, &format!("{what} truncated at {cut}"), &data[..cut], &[1, 6]);
        }
    }
    eprintln!("imageio_png_libpng_contrib: {} PNG files", files.len());
    t.finish("imageio_png_libpng_contrib");
}
