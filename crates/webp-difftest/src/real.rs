//! Access to Google's `libwebp-test-data` corpus (fetched by `cargo xtask fetch-test-data`, never committed).
//!
//! The directory is `$WEBP_TEST_DATA`, or `third_party/libwebp-test-data` at the repository root. When it is
//! missing the real-corpus tests FAIL with instructions, unless the environment says that is acceptable
//! (`CI` set, or `WEBP_TEST_DATA_SKIP=1`): then they print a `SKIPPED` line and return. A skipped run is
//! reported as such; it never counts as a pass of the real corpus.
use std::path::{Path, PathBuf};

/// One corpus file, read into memory.
#[derive(Clone)]
pub struct RealFile {
    pub name: String,
    pub path: PathBuf,
    pub data: Vec<u8>,
}

/// `Some(dir)` when the corpus is available. Panics when it is not, except in CI-like contexts (see module doc).
pub fn test_data_dir() -> Option<PathBuf> {
    let dir = match std::env::var_os("WEBP_TEST_DATA") {
        Some(d) => PathBuf::from(d),
        None => Path::new(env!("CARGO_MANIFEST_DIR")).join("../../third_party/libwebp-test-data"),
    };
    if dir.join("libwebp_tests.md5").exists() {
        return Some(dir);
    }
    let lenient = std::env::var_os("CI").is_some() || std::env::var("WEBP_TEST_DATA_SKIP").is_ok_and(|v| v == "1");
    if lenient {
        eprintln!(
            "SKIPPED: libwebp-test-data not found at {} (set WEBP_TEST_DATA or run `cargo xtask fetch-test-data`); \
             this test did NOT run",
            dir.display()
        );
        return None;
    }
    panic!(
        "libwebp-test-data not found at {}: run `cargo xtask fetch-test-data` or set WEBP_TEST_DATA \
         (set WEBP_TEST_DATA_SKIP=1 to skip the real-corpus tests explicitly)",
        dir.display()
    );
}

/// Every corpus file with one of the extensions, sorted by name. Empty only when the corpus is skipped.
pub fn files(exts: &[&str]) -> Vec<RealFile> {
    let Some(dir) = test_data_dir() else { return Vec::new() };
    let mut v: Vec<RealFile> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| exts.iter().any(|x| e.eq_ignore_ascii_case(x))))
        .map(|p| RealFile {
            name: p.file_name().unwrap().to_string_lossy().into_owned(),
            data: std::fs::read(&p).unwrap(),
            path: p,
        })
        .collect();
    v.sort_by(|a, b| a.name.cmp(&b.name));
    v
}

/// All `.webp` files (including the intentionally invalid ones).
pub fn webp_files() -> Vec<RealFile> {
    files(&["webp"])
}

/// `true` when the exhaustive (slow) variant was requested with `WEBP_FULL=1`.
pub fn full() -> bool {
    std::env::var("WEBP_FULL").is_ok_and(|v| v == "1")
}

/// The decoded pixel count of a file, from the original's `WebPGetFeatures` (0 when it does not parse).
pub fn area(data: &[u8]) -> usize {
    let f = webp_oracle::get_features(data);
    if f[0] != 0 {
        return 0;
    }
    (f[1].max(0) as usize) * (f[2].max(0) as usize)
}
