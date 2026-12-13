//! Differential tests: `webp::dec::vp8l` (lossless decoder) against the original C `vp8l_dec.c`, through the
//! flat shims in crates/webp-oracle/c/shim_dec_vp8l_decode.c. Inputs are raw VP8L chunk payloads.
use webp::dec::buffer::{webp_allocate_dec_buffer, WebPDecBuffer, WebPDecoderOptions};
use webp::dec::io::{VP8Io, WebPDecParams};
use webp::dec::vp8l::{
    vp8l_check_signature, vp8l_decode_header, vp8l_decode_image, vp8l_get_info, vp8l_new,
};
use webp::types::VP8StatusCode;
use webp_difftest::{
    encoder_settings, image, oracle_encode, Alpha, Kind, Rng, ALPHAS, KINDS, SIZES,
};
use webp_oracle as _;

extern "C" {
    fn shim_dec_vp8l_info(d: *const u8, n: usize, out: *mut i32);
    fn shim_dec_vp8l_decode(
        d: *const u8,
        n: usize,
        mode: i32,
        p: *const i32,
        np: i32,
        out: *mut u8,
        cap: usize,
        info: *mut i32,
        written: *mut usize,
    ) -> i32;
}

#[derive(Debug, PartialEq, Eq)]
struct Res {
    status: i32,
    header_ok: i32,
    decode_ok: i32,
    dec_status: i32,
    last_y: i32,
    w: i32,
    h: i32,
    bytes: Vec<u8>,
}

fn c_decode(d: &[u8], mode: i32, p: &[i32]) -> Res {
    let mut info = [0i32; 6];
    let mut written = 0usize;
    let mut out = vec![0u8; 1 << 30];
    let st = unsafe {
        shim_dec_vp8l_decode(
            d.as_ptr(),
            d.len(),
            mode,
            p.as_ptr(),
            p.len() as i32,
            out.as_mut_ptr(),
            out.len(),
            info.as_mut_ptr(),
            &mut written,
        )
    };
    out.truncate(written);
    Res {
        status: st,
        header_ok: info[0],
        decode_ok: info[5],
        dec_status: info[4],
        last_y: info[3],
        w: info[1],
        h: info[2],
        bytes: out,
    }
}

fn buffer_bytes(buf: &mut WebPDecBuffer, mode: i32) -> Vec<u8> {
    let (w, h) = (buf.width as usize, buf.height as usize);
    let mut out = Vec::new();
    if mode < 11 {
        let bpp = [3usize, 4, 3, 4, 4, 2, 2, 4, 4, 4, 2][mode as usize];
        for y in 0..h {
            out.extend_from_slice(&buf.rgba.row_mut(y as i32)[..w * bpp]);
        }
    } else {
        let (uvw, uvh) = ((w + 1) / 2, (h + 1) / 2);
        for y in 0..h {
            out.extend_from_slice(&buf.yuva.y_row_mut(y as i32)[..w]);
        }
        for y in 0..uvh {
            out.extend_from_slice(&buf.yuva.u_row_mut(y as i32)[..uvw]);
        }
        for y in 0..uvh {
            out.extend_from_slice(&buf.yuva.v_row_mut(y as i32)[..uvw]);
        }
        if mode == 12 && !buf.yuva.a.is_empty() {
            for y in 0..h {
                out.extend_from_slice(&buf.yuva.a_row_mut(y as i32)[..w]);
            }
        }
    }
    out
}

fn rust_decode(d: &[u8], mode: i32, p: &[i32]) -> Res {
    let g = |i: usize| p.get(i).copied().unwrap_or(0);
    let opts = WebPDecoderOptions {
        use_cropping: g(0),
        crop_left: g(1),
        crop_top: g(2),
        crop_width: g(3),
        crop_height: g(4),
        use_scaling: g(5),
        scaled_width: g(6),
        scaled_height: g(7),
        ..Default::default()
    };
    let mut buf = WebPDecBuffer {
        colorspace: mode,
        ..Default::default()
    };
    let mut io = VP8Io::new();
    io.data = d;
    let mut dec = vp8l_new();
    let mut res = Res {
        status: 0,
        header_ok: 0,
        decode_ok: 0,
        dec_status: 0,
        last_y: 0,
        w: 0,
        h: 0,
        bytes: Vec::new(),
    };
    let status;
    if !vp8l_decode_header(&mut dec, &mut io) {
        status = dec.status;
    } else {
        res.header_ok = 1;
        let mut st = webp_allocate_dec_buffer(io.width, io.height, Some(&opts), &mut buf);
        if st == VP8StatusCode::Ok {
            let mut params = WebPDecParams::new(&mut buf, Some(&opts));
            if !vp8l_decode_image(&mut dec, &mut io, &mut params) {
                st = dec.status;
            } else {
                res.decode_ok = 1;
                res.last_y = params.last_y;
            }
        }
        status = st;
    }
    res.dec_status = dec.status as i32;
    res.status = status as i32;
    if status == VP8StatusCode::Ok {
        res.w = buf.width;
        res.h = buf.height;
        res.bytes = buffer_bytes(&mut buf, mode);
    } else if res.header_ok == 1 {
        res.w = io.width;
        res.h = io.height;
    }
    res
}

/// Extracts the VP8L chunk payload of a RIFF/WebP file.
fn vp8l_payload(file: &[u8]) -> Option<&[u8]> {
    let mut off = 12;
    while off + 8 <= file.len() {
        let size = u32::from_le_bytes([file[off + 4], file[off + 5], file[off + 6], file[off + 7]])
            as usize;
        let end = (off + 8 + size).min(file.len());
        if &file[off..off + 4] == b"VP8L" {
            return Some(&file[off + 8..end]);
        }
        off += 8 + size + (size & 1);
    }
    None
}

fn lossless_corpus(stride: usize) -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    let mut n = 0usize;
    for (si, (sname, params)) in encoder_settings().iter().enumerate() {
        if params[0] != 1 {
            continue;
        }
        for (ki, &k) in KINDS.iter().enumerate() {
            for (ai, &a) in ALPHAS.iter().enumerate() {
                for (zi, &(w, h)) in SIZES.iter().enumerate() {
                    n += 1;
                    if n % stride != 0 {
                        continue;
                    }
                    let seed = (si * 1000 + ki * 100 + ai * 10 + zi) as u64 + 1;
                    let img = image(k, a, w, h, seed);
                    if let Some(b) = oracle_encode(&img, w, h, params) {
                        if let Some(p) = vp8l_payload(&b) {
                            out.push((format!("{sname}/{k:?}/{a:?}/{w}x{h}"), p.to_vec()));
                        }
                    }
                }
            }
        }
    }
    out
}

fn check(name: &str, d: &[u8], mode: i32, p: &[i32]) {
    let c = c_decode(d, mode, p);
    let r = rust_decode(d, mode, p);
    if c != r {
        let first = c.bytes.iter().zip(r.bytes.iter()).position(|(a, b)| a != b);
        let ndiff = c
            .bytes
            .iter()
            .zip(r.bytes.iter())
            .filter(|(a, b)| a != b)
            .count();
        panic!(
            "{name} mode={mode} params={p:?} len={} data={:02x?}\n C: status={} hdr={} dec={} dec_status={} last_y={} {}x{} nbytes={}\n R: status={} hdr={} dec={} dec_status={} last_y={} {}x{} nbytes={}\n first_diff={first:?} ndiff={ndiff} cb={:?} rb={:?}",
            d.len(), &d[..d.len().min(64)],
            c.status, c.header_ok, c.decode_ok, c.dec_status, c.last_y, c.w, c.h, c.bytes.len(),
            r.status, r.header_ok, r.decode_ok, r.dec_status, r.last_y, r.w, r.h, r.bytes.len(),
            first.map(|i| &c.bytes[i..(i + 8).min(c.bytes.len())]), first.map(|i| &r.bytes[i..(i + 8).min(r.bytes.len())])
        );
    }
}

#[test]
fn dec_vp8l_info_matches() {
    let corpus = lossless_corpus(9);
    assert!(corpus.len() > 100, "corpus too small: {}", corpus.len());
    let mut cases = 0;
    let mut rng = Rng(0x1234_5678_9abc_def1);
    let test = |d: &[u8]| {
        let mut o = [0i32; 5];
        unsafe { shim_dec_vp8l_info(d.as_ptr(), d.len(), o.as_mut_ptr()) };
        assert_eq!(
            o[0] != 0,
            vp8l_check_signature(d),
            "signature len={}",
            d.len()
        );
        let r = vp8l_get_info(d);
        assert_eq!(
            o[1] != 0,
            r.is_some(),
            "get_info ok len={} {:?}",
            d.len(),
            &d[..d.len().min(8)]
        );
        if let Some((w, h, a)) = r {
            assert_eq!((o[2], o[3], o[4]), (w, h, a));
        }
    };
    for (_, d) in &corpus {
        test(d);
        cases += 1;
        for cut in 0..d.len().min(12) {
            test(&d[..cut]);
            cases += 1;
        }
        for _ in 0..8 {
            let mut m = d[..d.len().min(16)].to_vec();
            let i = rng.range(m.len() as u32) as usize;
            m[i] ^= 1 << rng.range(8);
            test(&m);
            cases += 1;
        }
    }
    eprintln!("{cases} differential cases matched");
}

#[test]
fn dec_vp8l_decode_corpus_bgra() {
    let corpus = lossless_corpus(5);
    assert!(corpus.len() > 300, "corpus too small: {}", corpus.len());
    for (name, d) in &corpus {
        check(name, d, 3, &[]);
    }
    eprintln!("{} differential cases matched", corpus.len());
}

#[test]
fn dec_vp8l_decode_all_modes() {
    let corpus = lossless_corpus(47);
    assert!(corpus.len() > 40, "corpus too small: {}", corpus.len());
    let mut cases = 0;
    for (name, d) in &corpus {
        for mode in 0..=12 {
            check(name, d, mode, &[]);
            cases += 1;
        }
    }
    eprintln!("{cases} differential cases matched");
}

#[test]
fn dec_vp8l_decode_crop_scale() {
    let corpus = lossless_corpus(61);
    let mut cases = 0;
    for (name, d) in &corpus {
        let Some((w, h, _)) = vp8l_get_info(d) else {
            continue;
        };
        let (w, h) = (w as i32, h as i32);
        let crops: Vec<Vec<i32>> = vec![
            vec![1, 0, 0, w, h],
            vec![1, 1, 1, (w - 1).max(1), (h - 1).max(1)],
            vec![1, w / 3, h / 4, (w / 2).max(1), (h / 2).max(1)],
            vec![0, 0, 0, 0, 0, 1, (w / 2).max(1), (h / 2).max(1)],
            vec![0, 0, 0, 0, 0, 1, w + 3, h + 5],
            vec![
                1,
                w / 4,
                h / 4,
                (w / 2).max(1),
                (h / 2).max(1),
                1,
                (w / 3).max(1),
                (h / 3).max(1),
            ],
        ];
        for p in &crops {
            for mode in [1, 3, 7, 11, 12] {
                check(name, d, mode, p);
                cases += 1;
            }
        }
    }
    eprintln!("{cases} differential cases matched");
}

#[test]
fn dec_vp8l_decode_truncated_mutated_garbage() {
    let corpus = lossless_corpus(97);
    assert!(corpus.len() > 20, "corpus too small: {}", corpus.len());
    let mut rng = Rng(0xdead_beef_1234_5678);
    let mut cases = 0;
    for (name, d) in &corpus {
        // truncated at many prefix lengths
        let n = d.len();
        let mut cuts: Vec<usize> = (0..n.min(40)).collect();
        for _ in 0..40 {
            cuts.push(rng.range(n as u32) as usize);
        }
        cuts.push(n.saturating_sub(1));
        for cut in cuts {
            check(name, &d[..cut], 3, &[]);
            cases += 1;
        }
        // byte mutations
        for _ in 0..40 {
            let mut m = d.clone();
            for _ in 0..1 + rng.range(3) {
                let i = rng.range(m.len() as u32) as usize;
                m[i] = rng.byte();
            }
            check(name, &m, 3, &[]);
            cases += 1;
        }
        // mutate within the header/transform area (more likely to reach deep error paths)
        for _ in 0..40 {
            let mut m = d.clone();
            let i = rng.range(m.len().min(64) as u32) as usize;
            m[i] ^= 1 << rng.range(8);
            check(name, &m, 3, &[]);
            cases += 1;
        }
    }
    // random garbage behind a valid signature
    for i in 0..400 {
        let len = 5 + rng.range(300) as usize;
        let mut g: Vec<u8> = (0..len).map(|_| rng.byte()).collect();
        g[0] = 0x2f;
        g[4] &= 0x1f;
        // keep dimensions small so the C decoder stays fast
        g[1] = 0;
        g[2] &= 0xc3;
        g[3] &= 0x03;
        check(&format!("garbage{i}"), &g, 3, &[]);
        cases += 1;
    }
    eprintln!("{cases} differential cases matched");
    let _ = (Kind::Flat, Alpha::Opaque);
}
