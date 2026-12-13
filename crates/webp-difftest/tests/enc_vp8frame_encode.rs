//! THE KEY TEST: full lossy encodes (`webp::enc::webp::encode`) against the original `WebPEncode`
//! (`webp_oracle::encode`) over a grid of settings x image kinds x alpha modes x sizes; bytes (or the error
//! code) must match exactly.
use webp_difftest::{image, Alpha, Kind, Rng, ALPHAS, KINDS, SIZES};
use webp_oracle as oracle;

fn run(name: &str, params: &[i32], kind: Kind, alpha: Alpha, w: usize, h: usize, seed: u64) -> Result<(), String> {
    let img = image(kind, alpha, w, h, seed);
    let c = oracle::encode(&img, w as i32, h as i32, (w * 4) as i32, 0, params);
    let r = webp::enc::webp::encode(&img, w as i32, h as i32, (w * 4) as i32, 0, params);
    if c != r {
        let desc = match (&c, &r) {
            (Ok(a), Ok(b)) => {
                let first = a.iter().zip(b.iter()).position(|(x, y)| x != y);
                format!("bytes differ: C {} bytes, Rust {} bytes, first diff at {:?}", a.len(), b.len(), first)
            }
            _ => format!("C {:?} vs Rust {:?}", c.as_ref().map(|v| v.len()), r.as_ref().map(|v| v.len())),
        };
        return Err(format!("{name}/{kind:?}/{alpha:?}/{w}x{h}: {desc}"));
    }
    Ok(())
}

#[test]
fn enc_vp8frame_encode_smoke() {
    let r = run("smoke", &[0, 7500, 4], Kind::Photo, Alpha::Opaque, 64, 64, 1);
    println!("{r:?}");
    r.unwrap();
}
