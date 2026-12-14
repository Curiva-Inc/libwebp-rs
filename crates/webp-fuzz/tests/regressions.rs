//! Replays every minimised reproducer in `tests/fixtures` through its harness (file name
//! `<harness>--<description>.bin`). Each one was found by the fuzz campaign (see `docs/fuzzing-campaign.md`);
//! a fixture passes when the harness reports no mismatch, no port panic and no violated invariant.
use webp_fuzz::driver::{exec, Outcome};
use webp_fuzz::harness;

#[test]
fn replay_fixtures() {
    harness::set_simd(cfg!(feature = "simd"));
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("fixtures");
    let mut n = 0;
    let mut bad = Vec::new();
    for e in std::fs::read_dir(&dir).expect("fixtures dir").flatten() {
        let p = e.path();
        let name = p.file_name().unwrap().to_string_lossy().to_string();
        let Some((h, _)) = name.split_once("--") else { continue };
        let h = harness::by_name(h).unwrap_or_else(|| panic!("fixture {name}: unknown harness"));
        let data = std::fs::read(&p).unwrap();
        // some reproducers need recycled (dirty) heap memory to show up
        for sz in [64usize, 512, 4096, 65536, 1 << 20] {
            std::hint::black_box(vec![0xabu8; sz]);
        }
        n += 1;
        if let Outcome::Bad(k, m) = exec(&h, &data) {
            bad.push(format!("{name}: {} {m}", k.name()));
        }
    }
    assert!(n > 0, "no fixtures found");
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
