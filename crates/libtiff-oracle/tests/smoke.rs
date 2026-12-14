mod common;
use common::*;
use libtiff_oracle as o;

#[test]
fn smoke_gray8() {
    let spec = o::Spec { width: 13, height: 7, ..Default::default() };
    let (data, _) = o::write(&spec, &[], &[]).expect("write");
    let c = o::rgba(&data, 1, true);
    let p = port_rgba(&data, 1, true);
    assert_eq!(c.status, p.status, "{:?} {:?}", c.log, p.log);
    assert_eq!(c.pixels, p.pixels);
    assert_eq!(c.log, p.log);
}
