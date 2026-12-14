//! Debug helper: LT_FILE=<path> prints both implementations' results for one file.
mod common;
use common::*;
use libtiff_oracle as o;

#[test]
fn compare_file_from_env() {
    let Ok(path) = std::env::var("LT_FILE") else { return };
    let data = std::fs::read(path).unwrap();
    let (cd, cl) = o::dump(&data);
    let (pd, pl) = port_dump(&data);
    eprintln!("DUMP equal={} logs equal={}\n C={:?}\n P={:?}\n Clog={:?}\n Plog={:?}", cd == pd, norm_log(&cl) == norm_log(&pl), cd, pd, cl, pl);
    for stop in [true, false] {
        let c = o::rgba(&data, 1, stop);
        let p = port_rgba(&data, 1, stop);
        eprintln!("RGBA stop={stop}: status {} vs {}; dims {}x{} vs {}x{}; pixels equal {}\n Clog={:?}\n Plog={:?}", c.status, p.status, c.width, c.height, p.width, p.height, c.pixels == p.pixels, c.log, p.log);
    }
}
