use webp_difftest::*;
use webp_oracle as o;

#[test]
fn oracle_round_trips_lossless() {
    let img = image(Kind::Photo, Alpha::Smooth, 40, 30, 7);
    let enc = oracle_encode(&img, 40, 30, &[1, 7500, 4]).expect("encode");
    assert_eq!(o::get_info(&enc), Some((40, 30)));
    let d = o::decode(&enc, o::mode::RGBA, &[]);
    assert_eq!(d.status, 0);
    // lossless keeps colour where alpha != 0
    for (a, b) in img.chunks(4).zip(d.bytes.chunks(4)) {
        assert_eq!(a[3], b[3]);
        if a[3] != 0 { assert_eq!(a, b); }
    }
}

#[test]
fn oracle_corpus_builds() {
    let c = corpus(97);
    assert!(c.len() > 50, "corpus too small: {}", c.len());
    for (name, bytes) in &c { assert!(o::get_info(bytes).is_some(), "{name}"); }
}
