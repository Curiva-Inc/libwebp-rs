//! JPEG-in-TIFF (compression 7): the port (`rs-libtiff` + `rs-libjpeg`) against the original libtiff 4.7.2 built with
//! JPEG support on the pinned libjpeg-turbo (SIMD off).
//!
//! Files come from two sources: the C libtiff writer (`o::write`: gray, RGB, YCbCr with every subsampling, CMYK,
//! gray+alpha, RGBA; strips and tiles; contiguous and separate planes; JPEGQUALITY 1..100; JPEGTABLESMODE 0..3;
//! JPEGCOLORMODE raw and RGB; many sizes) and a hand-built TIFF container around streams from the C libjpeg
//! compressor (progressive, arithmetic, restart markers, lossless, 12-bit, abbreviated streams with JPEGTables, wrong
//! sampling factors, wrong sizes, bogus tables). Every file is compared through `TIFFReadRGBAImageOriented`, the
//! raw `TIFFReadEncodedStrip/Tile` bytes (JPEGCOLORMODE raw and RGB), the directory dump (JPEGTABLES, JPEGCOLORMODE,
//! strip/tile sizes) and libwebp's `ReadTIFF`/`ReadTiffDimensions`; messages are compared line by line.
#![cfg(feature = "jpeg")]

mod common;
use common::jpeg_build::{split_tables, Container};
use common::*;
use libjpeg_oracle as oj;
use libtiff_oracle as o;

#[derive(Default)]
struct Stats {
    files: usize,
    c_rgba_ok: usize,
    units: usize,
    units_c_ok: usize,
    e2e: usize,
    e2e_c_ok: usize,
    damaged: usize,
    damaged_c_ok: usize,
    msgs: std::collections::BTreeMap<String, usize>,
}

fn note_msgs(st: &mut Stats, log: &[String]) {
    for l in log {
        let key: String = l.split([':', ',']).next().unwrap_or("").chars().filter(|c| !c.is_ascii_digit()).take(70).collect();
        *st.msgs.entry(key).or_default() += 1;
    }
}

fn units_in(data: &[u8], tiled: bool) -> u32 {
    let (d, _) = o::dump(data);
    d.and_then(|d| {
        d.lines()
            .find_map(|l| l.strip_prefix(if tiled { "ntiles=" } else { "nstrips=" }).and_then(|l| l.split_whitespace().next()?.parse().ok()))
    })
    .unwrap_or(0)
}

/// Compares one file through every reader; pushes one line per difference.
fn check(desc: &str, data: &[u8], rng: &mut Rng, st: &mut Stats, mism: &mut Vec<String>) {
    st.files += 1;
    let orient = rng.pick(&[1u16, 1, 2, 3, 4, 5, 6, 7, 8]);
    for stop in [true, false] {
        let c = o::rgba(data, orient, stop);
        let p = port_rgba(data, orient, stop);
        note_msgs(st, &c.log);
        if stop && c.status == 1 {
            st.c_rgba_ok += 1;
        }
        if !(c.status == p.status && c.width == p.width && c.height == p.height && c.pixels == p.pixels && norm_log(&c.log) == norm_log(&p.log)) {
            let first = c.pixels.iter().zip(&p.pixels).position(|(a, b)| a != b);
            mism.push(format!(
                "{desc}: rgba(orient {orient}, stop {stop}) status {} vs {}, pixels equal {}, first diff {first:?}, log C={:?} port={:?}",
                c.status,
                p.status,
                c.pixels == p.pixels,
                c.log,
                p.log
            ));
        }
    }
    let (cd, pd) = (o::dump(data), port_dump(data));
    if cd.0 != pd.0 || norm_log(&cd.1) != norm_log(&pd.1) {
        mism.push(format!("{desc}: dump differs\nC:\n{:?}\nport:\n{:?}", cd, pd));
    }
    let (dump, _) = cd;
    if let Some(dump) = dump {
        let tiled = dump.contains("tiled=1");
        let n = units_in(data, tiled);
        for i in 0..n.min(6) {
            for mode in [-1i32, 0, 1] {
                let (cr, cb, cl) = o::read_encoded_mode(data, tiled, i, mode);
                let (pr, pb, pl) = port_read_encoded_mode(data, tiled, i, mode);
                st.units += 1;
                if cr > 0 {
                    st.units_c_ok += 1;
                }
                if cr != pr || cb != pb || norm_log(&cl) != norm_log(&pl) {
                    let first = cb.iter().zip(&pb).position(|(a, b)| a != b);
                    mism.push(format!("{desc}: unit {i} colormode {mode}: ret {cr} vs {pr}, len {} vs {}, first diff {first:?}, log C={cl:?} port={pl:?}", cb.len(), pb.len()));
                }
            }
        }
    }
    let (ka, ua) = (rng.next().is_multiple_of(2), rng.next().is_multiple_of(2));
    st.e2e += 1;
    if o::dec(data, ka, ua, false).ok {
        st.e2e_c_ok += 1;
    }
    if let Some(d) = compare(data, ka, ua, false) {
        mism.push(format!("{desc}: ReadTIFF(keep_alpha {ka}, argb {ua}): {d}"));
    }
}

// ------------------------------------------------------------------------------------------------ C-written files

#[derive(Clone, Copy)]
struct Kind {
    photometric: u16,
    spp: u16,
    extras: &'static [u16],
}

const KINDS: &[Kind] = &[
    Kind { photometric: 1, spp: 1, extras: &[] },
    Kind { photometric: 2, spp: 3, extras: &[] },
    Kind { photometric: 6, spp: 3, extras: &[] },
    Kind { photometric: 5, spp: 4, extras: &[] },
    Kind { photometric: 1, spp: 2, extras: &[2] },
    Kind { photometric: 2, spp: 4, extras: &[2] },
    Kind { photometric: 6, spp: 3, extras: &[] },
];

const SIZES: &[(u32, u32)] = &[(1, 1), (7, 9), (8, 8), (13, 7), (16, 16), (17, 33), (31, 97), (40, 24), (64, 3), (65, 2), (100, 50), (33, 31)];

fn written_spec(rng: &mut Rng) -> o::Spec {
    let k = rng.pick(KINDS);
    let (w, h) = rng.pick(SIZES);
    let mut s = o::Spec { width: w, height: h, spp: k.spp, bps: 8, photometric: k.photometric, compression: COMP_JPEG, ..Default::default() };
    s.extra_count = k.extras.len() as u16;
    for (i, e) in k.extras.iter().enumerate() {
        s.extra[i] = *e;
    }
    s.seed = rng.next() | 1;
    s.entropy = rng.pick(&[0, 2, 3, 3, 3]);
    s.bigendian = rng.pick(&[0, 1]);
    s.bigtiff = if rng.next().is_multiple_of(8) { 1 } else { 0 };
    s.orientation = rng.pick(&[0, 1, 2, 3, 4, 5, 6, 7, 8]);
    s.planar = if k.spp > 1 && rng.next().is_multiple_of(4) { 2 } else { 1 };
    s.jpeg_quality = rng.pick(&[0, 1, 2, 10, 25, 50, 75, 90, 95, 99, 100]);
    s.jpeg_tablesmode = rng.pick(&[0, 1, 2, 3, 4]);
    s.jpeg_colormode = rng.pick(&[0, 0, 1]);
    if k.photometric == 6 {
        let hs = rng.pick(&[1u16, 2, 2, 2, 4, 1, 4]);
        let vs = rng.pick(&[1u16, 2, 2, 1, 1, 4]);
        s.ycc_h = hs;
        s.ycc_v = vs;
        if rng.next().is_multiple_of(3) {
            s.ycc_pos = rng.pick(&[1, 2]);
        }
    }
    if rng.next().is_multiple_of(3) {
        s.tile_w = rng.pick(&[16, 32, 48, 64]);
        s.tile_h = rng.pick(&[16, 32, 64]);
    } else {
        s.rows_per_strip = rng.pick(&[0, 0, 8, 16, 32, 24, 5, 3, 1, 7]);
    }
    s
}

fn describe_jpeg(s: &o::Spec) -> String {
    format!("{} jq{} tm{} cm{}", describe(s), s.jpeg_quality, s.jpeg_tablesmode, s.jpeg_colormode)
}

#[test]
fn jpeg_written_by_c_matches_c() {
    let mut rng = Rng(0x6a70_6701);
    let mut st = Stats::default();
    let mut mism = Vec::new();
    let (mut not_writable, mut by_photometric, mut subs) = (0, [0usize; 8], std::collections::BTreeMap::<(u16, u16), usize>::new());
    for _ in 0..2600 {
        let spec = written_spec(&mut rng);
        let Some((data, wlog)) = o::write(&spec, &[], &[]) else {
            not_writable += 1;
            continue;
        };
        by_photometric[(spec.photometric as usize).min(7)] += 1;
        if spec.photometric == 6 {
            *subs.entry((spec.ycc_h, spec.ycc_v)).or_default() += 1;
        }
        let desc = describe_jpeg(&spec);
        let _ = wlog;
        check(&desc, &data, &mut rng, &mut st, &mut mism);
        // damaged variants of the same file
        for _ in 0..2 {
            let d = mutate(&data, &mut rng);
            let c = o::rgba(&d, 1, true);
            let p = port_rgba(&d, 1, true);
            st.damaged += 1;
            st.damaged_c_ok += (c.status == 1) as usize;
            if !(c.status == p.status && c.pixels == p.pixels && norm_log(&c.log) == norm_log(&p.log)) {
                mism.push(format!("damaged {desc}: status {} vs {}; log C={:?} port={:?}", c.status, p.status, c.log, p.log));
            }
        }
    }
    eprintln!(
        "jpeg-in-tiff written by C: {} files ({} decoded by C via RGBA; photometric 1/2/5/6: {}/{}/{}/{}; ycc subsamplings {:?}; {} not writable by C), {} strip/tile reads ({} ok in C), {} ReadTIFF runs ({} ok in C), {} damaged variants ({} ok in C), {} mismatches",
        st.files,
        st.c_rgba_ok,
        by_photometric[1],
        by_photometric[2],
        by_photometric[5],
        by_photometric[6],
        subs,
        not_writable,
        st.units,
        st.units_c_ok,
        st.e2e,
        st.e2e_c_ok,
        st.damaged,
        st.damaged_c_ok,
        mism.len()
    );
    for m in mism.iter().take(8) {
        eprintln!("MISMATCH {m}");
    }
    assert!(mism.is_empty());
    assert!(st.files > 1500 && st.c_rgba_ok > 800);
}

// ------------------------------------------------------------------------------------------------ hand-built files

#[derive(Clone)]
struct Stream {
    w: u32,
    h: u32,
    nc: u32,
    samp: Option<Vec<(i32, i32)>>,
    quality: i32,
    prog: bool,
    arith: bool,
    rst_rows: u32,
    optimize: bool,
    lossless: bool,
    precision: u32,
    jcs: Option<i32>,
    seed: u64,
    adobe: Option<bool>,
}

fn stream_bytes(s: &Stream) -> Vec<u8> {
    let cs = match s.nc {
        1 => oj::jcs::GRAYSCALE,
        3 => oj::jcs::RGB,
        _ => oj::jcs::CMYK,
    };
    let mut p = if s.precision > 8 {
        let mut p = oj::CompressParams::new8(s.w, s.h, s.nc, cs, Vec::new());
        p.precision = s.precision;
        p.pixels16 = oj::synth_image16(s.w, s.h, s.nc, s.seed, oj::SynthKind::Photo, s.precision);
        p
    } else {
        oj::CompressParams::new8(s.w, s.h, s.nc, cs, oj::synth_image(s.w, s.h, s.nc, s.seed, oj::SynthKind::Photo))
    };
    p.quality = Some(s.quality);
    p.sampling = s.samp.clone();
    p.progressive = s.prog;
    p.arith_code = s.arith;
    p.restart_in_rows = s.rst_rows;
    p.optimize_coding = s.optimize;
    p.jpeg_color_space = s.jcs;
    p.write_adobe_marker = s.adobe;
    if s.lossless {
        p.lossless = Some((1, 0));
    }
    oj::compress(&p).unwrap_or_default()
}

fn samp_of(nc: u32, h: i32, v: i32) -> Option<Vec<(i32, i32)>> {
    if nc == 3 {
        Some(vec![(h, v), (1, 1), (1, 1)])
    } else {
        None
    }
}

/// A random complete stream; `(h, v)` is the luma sampling for 3 components.
fn random_stream(rng: &mut Rng, w: u32, h: u32, nc: u32, hv: (i32, i32)) -> Stream {
    let variant = rng.pick(&[0, 0, 0, 1, 2, 3, 4, 5, 6, 7]);
    Stream {
        w,
        h,
        nc,
        samp: samp_of(nc, hv.0, hv.1),
        quality: rng.pick(&[10, 50, 75, 90, 100]),
        prog: variant == 1,
        arith: variant == 2,
        rst_rows: if variant == 3 { 1 } else { 0 },
        optimize: variant == 4,
        lossless: variant == 5,
        precision: if variant == 6 { 12 } else { 8 },
        jcs: if nc != 3 { None } else if variant == 7 { Some(oj::jcs::RGB) } else { Some(oj::jcs::YCBCR) },
        seed: rng.next() as u64,
        adobe: None,
    }
}

fn container_for(rng: &mut Rng, id: usize) -> (String, Vec<u8>) {
    let (w, h) = rng.pick(&[(16u32, 16u32), (17, 9), (33, 31), (8, 8), (1, 1), (40, 24), (64, 3), (15, 33)]);
    let nc = rng.pick(&[1u32, 3, 3, 3, 4]);
    let hv = if nc == 3 { rng.pick(&[(1, 1), (2, 1), (2, 2), (1, 2), (4, 1), (2, 2), (4, 2)]) } else { (1, 1) };
    let mut s = random_stream(rng, w, h, nc, hv);
    // photometric the TIFF claims
    let mut photometric = match nc {
        1 => 1,
        3 => rng.pick(&[6, 6, 6, 2]),
        _ => 5,
    };
    let mut ycc = if photometric == 6 { Some((hv.0 as u16, hv.1 as u16)) } else { None };
    let mut spp = nc as u16;
    let (mut cw, mut ch) = (w, h);
    let mut bps = 8u16;
    let mut planar = 1u16;
    let mut label = String::new();
    // what is wrong with the file
    let flaw = rng.pick(&[0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14]);
    match flaw {
        1 => {
            cw += 1 + rng.next() % 5;
            label += "claim-wider ";
        }
        2 => {
            ch += 1 + rng.next() % 5;
            label += "claim-taller ";
        }
        3 if cw > 1 => {
            cw -= 1;
            label += "claim-narrower ";
        }
        4 if ch > 1 => {
            ch -= 1;
            label += "claim-shorter ";
        }
        5 => {
            ycc = if photometric == 6 { None } else { ycc };
            label += "no-subsampling-tag ";
        }
        6 if photometric == 6 => {
            ycc = Some(rng.pick(&[(1, 1), (2, 2), (2, 1), (1, 2), (4, 4), (4, 1), (3, 3)]));
            label += "wrong-subsampling-tag ";
        }
        7 => {
            spp = rng.pick(&[1u16, 3, 4, 2, 5]);
            label += "wrong-spp ";
        }
        8 => {
            photometric = rng.pick(&[1u16, 2, 5, 6, 8]);
            label += "wrong-photometric ";
        }
        9 => {
            bps = 12;
            label += "claim-12bit ";
        }
        10 => {
            // 12-bit stream
            s.precision = 12;
            label += "stream-12bit ";
        }
        11 if nc == 3 => {
            // stream sampling differs from what the file claims for chroma (component 1 not 1x1)
            s.samp = Some(vec![(hv.0, hv.1), (2, 1), (1, 1)]);
            label += "chroma-not-1x1 ";
        }
        12 => {
            planar = 2;
            label += "planar-sep ";
        }
        _ => {}
    }
    let stream = stream_bytes(&s);
    // tables handling
    let tmode = rng.pick(&[0, 0, 1, 1, 2, 3, 4, 5, 6]);
    let (tables, stream_final) = match tmode {
        1 => {
            let (t, a) = split_tables(&stream);
            label += "abbreviated ";
            (Some(t), a)
        }
        2 => {
            label += "bogus-tables-random ";
            let n = 1 + rng.next() as usize % 60;
            (Some((0..n).map(|_| rng.next() as u8).collect()), stream.clone())
        }
        3 => {
            label += "tables-are-full-image ";
            (Some(stream.clone()), stream.clone())
        }
        4 => {
            label += "abbreviated-without-tables ";
            (None, split_tables(&stream).1)
        }
        5 => {
            label += "tables-soi-eoi-only ";
            (Some(vec![0xFF, 0xD8, 0xFF, 0xD9]), stream.clone())
        }
        6 => {
            label += "tables-quant-only ";
            let (t, a) = split_tables(&stream);
            // keep DQT segments only: drop DHT segments from the tables stream
            let mut q = vec![0xFF, 0xD8];
            let mut i = 2;
            while i + 4 <= t.len() && t[i] == 0xFF && t[i + 1] != 0xD9 {
                let len = u16::from_be_bytes([t[i + 2], t[i + 3]]) as usize;
                if t[i + 1] == 0xDB {
                    q.extend_from_slice(&t[i..i + 2 + len]);
                }
                i += 2 + len;
            }
            q.extend_from_slice(&[0xFF, 0xD9]);
            (Some(q), a)
        }
        _ => (None, stream.clone()),
    };
    // geometry: one strip, several strips (last one truncated), or tiles
    let geometry = rng.pick(&[0, 0, 0, 1, 2]);
    let mut striles = Vec::new();
    let (mut rps, mut tile) = (Some(ch), None);
    match geometry {
        1 if planar == 1 => {
            // two strips of the stream's height; the file's height covers the first and a part of the second
            label += "two-strips ";
            let extra = 1 + rng.next() % s.h.max(1);
            ch = s.h + extra;
            rps = Some(s.h.max(1));
            striles.push(stream_final.clone());
            let mut s2 = s.clone();
            s2.seed ^= 0x55;
            let b2 = stream_bytes(&s2);
            striles.push(if tmode == 1 { split_tables(&b2).1 } else { b2 });
        }
        2 if planar == 1 => {
            label += "tiled ";
            let (tw, tl) = (rng.pick(&[16u32, 32]), rng.pick(&[16u32, 32]));
            let mut ss = s.clone();
            ss.w = tw;
            ss.h = tl;
            let n = cw.div_ceil(tw) * ch.div_ceil(tl);
            for i in 0..n.min(6) {
                ss.seed = ss.seed.wrapping_add(i as u64 * 977);
                let b = stream_bytes(&ss);
                striles.push(if tmode == 1 { split_tables(&b).1 } else { b });
            }
            while (striles.len() as u32) < n {
                striles.push(striles[0].clone());
            }
            tile = Some((tw, tl));
            rps = None;
            label += &format!("{tw}x{tl} ");
        }
        _ => {
            if planar == 2 {
                // one stream per plane: spp copies (each decoded as a 1-component stream by the reader)
                for p in 0..spp.max(1) {
                    let mut sp = s.clone();
                    sp.nc = 1;
                    sp.samp = None;
                    sp.jcs = None;
                    sp.seed ^= p as u64 * 31;
                    if p > 0 {
                        if let Some((hs, vs)) = ycc {
                            if photometric == 6 {
                                sp.w = s.w.div_ceil(hs as u32);
                                sp.h = s.h.div_ceil(vs as u32);
                            }
                        }
                    }
                    let b = stream_bytes(&sp);
                    striles.push(if tmode == 1 { split_tables(&b).1 } else { b });
                }
            } else {
                striles.push(stream_final.clone());
            }
        }
    }
    let c = Container {
        width: cw,
        height: ch,
        spp,
        bps,
        photometric,
        planar,
        rps,
        tile,
        ycc,
        tables,
        compression: 7,
        striles,
    };
    let desc = format!(
        "#{id} {w}x{h} nc{nc} samp{hv:?} claim {cw}x{ch} spp{spp} ph{photometric} ycc{ycc:?} bps{bps} planar{planar} {label}[prog{} ar{} rst{} opt{} ll{} prec{}]",
        s.prog as u8, s.arith as u8, s.rst_rows, s.optimize as u8, s.lossless as u8, s.precision
    );
    (desc, c.build())
}

#[test]
fn jpeg_handbuilt_containers_match_c() {
    let mut rng = Rng(0x6a70_6702);
    let mut st = Stats::default();
    let mut mism = Vec::new();
    let mut empty_streams = 0;
    for id in 0..5200 {
        let (desc, data) = container_for(&mut rng, id);
        if data.is_empty() {
            empty_streams += 1;
            continue;
        }
        check(&desc, &data, &mut rng, &mut st, &mut mism);
        if id % 2 == 0 {
            let d = mutate(&data, &mut rng);
            let c = o::rgba(&d, 1, true);
            let p = port_rgba(&d, 1, true);
            st.damaged += 1;
            st.damaged_c_ok += (c.status == 1) as usize;
            if !(c.status == p.status && c.pixels == p.pixels && norm_log(&c.log) == norm_log(&p.log)) {
                mism.push(format!("damaged {desc}: status {} vs {}; log C={:?} port={:?}", c.status, p.status, c.log, p.log));
            }
        }
    }
    eprintln!(
        "jpeg-in-tiff hand-built: {} files ({} decoded by C via RGBA, {} with no stream from the C compressor), {} strip/tile reads ({} ok in C), {} ReadTIFF runs ({} ok in C), {} damaged variants ({} ok in C), {} mismatches",
        st.files, st.c_rgba_ok, empty_streams, st.units, st.units_c_ok, st.e2e, st.e2e_c_ok, st.damaged, st.damaged_c_ok, mism.len()
    );
    eprintln!("libtiff messages seen in the C reads (digits stripped, count): {:#?}", st.msgs);
    for m in mism.iter().take(8) {
        eprintln!("MISMATCH {m}");
    }
    assert!(mism.is_empty());
    assert!(st.files > 3000 && st.c_rgba_ok > 800);
}

/// Damage inside the entropy-coded data of the first strip (a random-byte overwrite, a truncation of the strip's
/// byte count) of C-written files.
#[test]
fn jpeg_damaged_entropy_data_matches_c() {
    let mut rng = Rng(0x6a70_6703);
    let mut st = Stats::default();
    let mut mism = Vec::new();
    let mut cases = 0;
    for _ in 0..1500 {
        let mut spec = written_spec(&mut rng);
        spec.entropy = 3;
        spec.rows_per_strip = 0;
        spec.tile_w = 0;
        let Some((data, _)) = o::write(&spec, &[], &[]) else { continue };
        let (d, _) = o::dump(&data);
        let Some(d) = d else { continue };
        // strile0: off=.. bc=..
        let Some(l) = d.lines().find(|l| l.starts_with("strile0:")) else { continue };
        let nums: Vec<u64> = l.split(|c: char| !c.is_ascii_digit()).filter(|x| !x.is_empty()).skip(1).filter_map(|x| x.parse().ok()).collect();
        if nums.len() < 2 || nums[1] < 8 || (nums[0] + nums[1]) as usize > data.len() {
            continue;
        }
        let (off, bc) = (nums[0] as usize, nums[1] as usize);
        cases += 1;
        for _ in 0..4 {
            let mut m = data.clone();
            match rng.next() % 4 {
                0 => {
                    for _ in 0..1 + rng.next() % 4 {
                        let p = off + rng.next() as usize % bc;
                        m[p] = rng.next() as u8;
                    }
                }
                1 => {
                    // zero a run
                    let p = off + rng.next() as usize % bc;
                    let n = (rng.next() as usize % 32).min(off + bc - p);
                    m[p..p + n].fill(0);
                }
                2 => {
                    // insert a marker-looking pair
                    let p = off + 2 + rng.next() as usize % (bc - 2);
                    m[p] = 0xFF;
                    if p + 1 < off + bc {
                        m[p + 1] = rng.pick(&[0xD0u8, 0xD9, 0xDA, 0xC0, 0xDB, 0x00, 0xFF, 0xD8, 0xDD]);
                    }
                }
                _ => {
                    // flip bits near the header
                    let p = off + rng.next() as usize % bc.min(700);
                    m[p] ^= 1 << (rng.next() % 8);
                }
            }
            st.damaged += 1;
            let c = o::rgba(&m, 1, true);
            let p = port_rgba(&m, 1, true);
            st.damaged_c_ok += (c.status == 1) as usize;
            if !(c.status == p.status && c.pixels == p.pixels && norm_log(&c.log) == norm_log(&p.log)) {
                mism.push(format!("{}: status {} vs {}; log C={:?} port={:?}", describe_jpeg(&spec), c.status, p.status, c.log, p.log));
            }
            let tiled = false;
            let (cr, cb, cl) = o::read_encoded_mode(&m, tiled, 0, rng.pick(&[-1, 1]));
            let (pr, pb, pl) = port_read_encoded_mode(&m, tiled, 0, -1);
            let _ = (cr, cb, cl, pr, pb, pl);
            let mode = rng.pick(&[-1i32, 1]);
            let (cr, cb, cl) = o::read_encoded_mode(&m, tiled, 0, mode);
            let (pr, pb, pl) = port_read_encoded_mode(&m, tiled, 0, mode);
            if cr != pr || cb != pb || norm_log(&cl) != norm_log(&pl) {
                mism.push(format!("{}: strip0 colormode {mode} ret {cr} vs {pr}, log C={cl:?} port={pl:?}", describe_jpeg(&spec)));
            }
        }
    }
    eprintln!("jpeg-in-tiff damaged entropy data: {cases} source files, {} damaged variants ({} ok in C), {} mismatches", st.damaged, st.damaged_c_ok, mism.len());
    for m in mism.iter().take(8) {
        eprintln!("MISMATCH {m}");
    }
    assert!(mism.is_empty());
    assert!(cases > 400);
}
