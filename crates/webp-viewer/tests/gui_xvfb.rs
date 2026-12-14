// Runs `cargo xtask-env test-viewer-gui` in-process: the viewer's window layer under Xvfb against the original C.
// Only built with `--features gui`. Skipped, loudly, when Xvfb or WEBP_TEST_DATA is missing; set REQUIRE_GUI_TESTS=1
// to turn the skip into a failure.
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
#![cfg(feature = "gui")]

use std::path::Path;
use std::process::Command;

#[test]
fn window_layer_under_xvfb_matches_the_c() {
    let required = std::env::var("REQUIRE_GUI_TESTS").is_ok();
    let have_xvfb = Command::new("Xvfb").arg("-version").output().is_ok();
    let have_data = std::env::var("WEBP_TEST_DATA").is_ok_and(|d| Path::new(&d).is_dir());
    if !have_xvfb || !have_data {
        assert!(
            !required,
            "REQUIRE_GUI_TESTS is set but Xvfb ({have_xvfb}) or WEBP_TEST_DATA ({have_data}) is missing"
        );
        eprintln!("SKIPPED window_layer_under_xvfb_matches_the_c: needs Xvfb (found: {have_xvfb}) and WEBP_TEST_DATA (found: {have_data})");
        return;
    }
    let code = xtask_env::test_viewer_gui(&[]).expect("cargo xtask-env test-viewer-gui");
    assert_eq!(code, 0, "cargo xtask-env test-viewer-gui reported failed checks");
}
