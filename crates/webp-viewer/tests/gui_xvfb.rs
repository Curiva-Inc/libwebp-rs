// Runs scripts/test-viewer-gui.sh: the viewer's window layer under Xvfb against the original C (see that script).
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
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let status = Command::new(root.join("scripts/test-viewer-gui.sh"))
        .status()
        .expect("run scripts/test-viewer-gui.sh");
    assert!(status.success(), "scripts/test-viewer-gui.sh failed");
}
