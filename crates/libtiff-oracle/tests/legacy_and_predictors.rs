//! ThunderScan and NeXT 2-bit decoders (the C writer cannot produce them, so the files are built here from random
//! data, which also exercises the error paths) and the horizontal / floating-point predictors on 8..64-bit samples.

mod common;
use common::*;
use libtiff_oracle as o;

#[allow(clippy::too_many_arguments)]
/// Little-endian classic TIFF, one gray sample per pixel, `rows_per_strip` rows per strip, each strip holding the
/// given raw bytes.
fn build(w: u32, h: u32, bps: u16, compression: u16, photometric: u16, rps: u32, strips: &[Vec<u8>], fill_order: u16) -> Vec<u8> {
    let nstrips = strips.len() as u32;
    let mut entries: Vec<(u16, u16, u32, Vec<u8>)> = Vec::new();
    let short = |v: u16| v.to_le_bytes().to_vec();
    let long = |v: u32| v.to_le_bytes().to_vec();
    let ifd_entries = 11u32;
    let ifd_len = 2 + ifd_entries * 12 + 4;
    let mut extra_off = 8 + ifd_len;
    let off_array_pos = extra_off;
    extra_off += nstrips * 4;
    let cnt_array_pos = extra_off;
    extra_off += nstrips * 4;
    let mut data_off = extra_off;
    let mut offsets = Vec::new();
    for s in strips {
        offsets.push(data_off);
        data_off += s.len() as u32;
    }
    entries.push((256, 4, 1, long(w)));
    entries.push((257, 4, 1, long(h)));
    entries.push((258, 3, 1, short(bps)));
    entries.push((259, 3, 1, short(compression)));
    entries.push((262, 3, 1, short(photometric)));
    entries.push((266, 3, 1, short(fill_order)));
    entries.push((273, 4, nstrips, long(off_array_pos)));
    entries.push((277, 3, 1, short(1)));
    entries.push((278, 4, 1, long(rps)));
    entries.push((279, 4, nstrips, long(cnt_array_pos)));
    entries.push((284, 3, 1, short(1)));
    let mut out = vec![b'I', b'I', 42, 0, 8, 0, 0, 0];
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    for (tag, ty, count, val) in &entries {
        out.extend_from_slice(&tag.to_le_bytes());
        out.extend_from_slice(&ty.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        let mut v = val.clone();
        v.resize(4, 0);
        out.extend_from_slice(&v);
    }
    out.extend_from_slice(&[0, 0, 0, 0]);
    for o in &offsets {
        out.extend_from_slice(&o.to_le_bytes());
    }
    for s in strips {
        out.extend_from_slice(&(s.len() as u32).to_le_bytes());
    }
    for s in strips {
        out.extend_from_slice(s);
    }
    out
}

fn random_bytes(rng: &mut Rng, n: usize, skew: u32) -> Vec<u8> {
    // skew biases towards the code values the decoders treat specially (run codes / delta nibbles)
    (0..n)
        .map(|_| {
            let r = rng.next();
            match skew {
                0 => r as u8,
                1 => [0x00u8, 0x40, 0x80, 0xc0, 0x3f, 0xff, 0x41, 0x81][r as usize % 8] | (r as u8 & 0x0f),
                _ => (r as u8 & 0x33) | 0x40,
            }
        })
        .collect()
}

fn legacy(label: &str, compression: u16, bps: u16, seed: u64, n: usize) {
    let mut rng = Rng(seed);
    let (mut files, mut units, mut decoded) = (0, 0, 0);
    let mut mism = Vec::new();
    for i in 0..n {
        let (w, h) = rng.pick(&[(1u32, 1u32), (7, 3), (16, 16), (33, 9), (64, 5), (5, 40), (100, 10), (3, 3)]);
        let rps = rng.pick(&[1u32, 2, 3, h, h]).min(h).max(1);
        let nstrips = h.div_ceil(rps);
        let scan = match bps {
            4 => w.div_ceil(2),
            _ => w.div_ceil(4),
        } as usize;
        let skew = rng.pick(&[0u32, 1, 2]);
        let strips: Vec<Vec<u8>> = (0..nstrips)
            .map(|_| {
                let sz = (scan * rps as usize).saturating_sub(rng.pick(&[0usize, 0, 0, 1, 3]).min(scan * rps as usize));
                let extra = rng.pick(&[0usize, 0, 2, 9]);
                random_bytes(&mut rng, sz + extra, skew)
            })
            .collect();
        let photometric = rng.pick(&[0u16, 1, 1]);
        let fill = rng.pick(&[1u16, 1, 1, 2]);
        let mut data = build(w, h, bps, compression, photometric, rps, &strips, fill);
        if i % 5 == 4 {
            data = mutate(&data, &mut rng);
        }
        files += 1;
        let desc = format!("{label} {w}x{h} rps{rps} ph{photometric} fill{fill} skew{skew} #{i}");
        units += compare_units(&desc, &data, false, &mut mism);
        let orient = rng.pick(&[1u16, 3, 6, 8]);
        let c = o::rgba(&data, orient, i % 3 != 0);
        let p = port_rgba(&data, orient, i % 3 != 0);
        if c.status == 1 {
            decoded += 1;
        }
        if c.status != p.status || c.pixels != p.pixels || norm_log(&c.log) != norm_log(&p.log) {
            mism.push(format!("{desc} RGBA: status {} vs {}; log C={:?} port={:?}", c.status, p.status, c.log, p.log));
        }
    }
    eprintln!("{label}: {decoded} of {files} files decoded to RGBA by C");
    report(label, files, units, 0, &mism);
}

#[test]
fn thunderscan_matches_c() {
    legacy("thunderscan", 32809, 4, 0x7001, 4000);
}

#[test]
fn next_matches_c() {
    legacy("next", 32766, 2, 0x7002, 4000);
}

#[test]
fn predictors_on_all_sample_widths() {
    let mut rng = Rng(0x9e_d1c7);
    let (mut cases, mut units, mut skipped) = (0, 0, 0);
    let mut mism = Vec::new();
    for i in 0..4000usize {
        let spp = rng.pick(&[1u16, 3, 4]);
        let bps = rng.pick(&[8u16, 16, 32, 64]);
        let float = rng.next().is_multiple_of(3) && bps >= 16;
        let mut s = o::Spec { width: 1, height: 1, spp, bps, photometric: if spp == 1 { 1 } else { 2 }, ..Default::default() };
        let (w, h) = rng.pick(&[(1u32, 1u32), (13, 7), (16, 16), (40, 24), (5, 5), (33, 31)]);
        s.width = w;
        s.height = h;
        s.compression = rng.pick(&[COMP_LZW, COMP_ADOBE_DEFLATE, COMP_DEFLATE]);
        s.predictor = if float { 3 } else { 2 };
        s.sampleformat = if float { 3 } else { rng.pick(&[0, 1, 2]) };
        s.planar = if spp > 1 && rng.next().is_multiple_of(3) { 2 } else { 1 };
        s.extra_count = if spp == 4 { 1 } else { 0 };
        s.extra[0] = 2;
        s.seed = rng.next() | 1;
        s.entropy = rng.pick(&[0, 1, 2]);
        s.bigendian = rng.pick(&[0, 1]);
        if rng.next().is_multiple_of(3) {
            s.tile_w = rng.pick(&[16, 32]);
            s.tile_h = rng.pick(&[16, 32]);
        } else {
            s.rows_per_strip = rng.pick(&[0, 1, 3, 8]);
        }
        let Some((data, _)) = o::write(&s, &[], &[]) else {
            skipped += 1;
            continue;
        };
        cases += 1;
        let desc = format!("{} float{float} #{i}", describe(&s));
        units += compare_units(&desc, &data, s.tile_w != 0, &mut mism);
        let c = o::rgba(&data, 1, true);
        let p = port_rgba(&data, 1, true);
        if c.status != p.status || c.pixels != p.pixels || norm_log(&c.log) != norm_log(&p.log) {
            mism.push(format!("{desc} RGBA: status {} vs {}", c.status, p.status));
        }
    }
    report("predictors", cases, units, skipped, &mism);
}
