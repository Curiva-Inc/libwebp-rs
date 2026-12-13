//! Shared helpers of the dec_vp8_* differential tests: RIFF chunk extraction, the Rust-side decode driver
//! (the equivalent of the C shim's `shim_vp8dec_decode_yuv`) and the lossy corpus.
#![allow(dead_code)]
use std::sync::OnceLock;
use webp::dec::frame::{
    vp8_enter_critical, vp8_init_dithering, vp8_init_frame, VP8DitheringOptions,
};
use webp::dec::io::{IoRows, VP8Io, VP8IoHooks};
use webp::dec::tree::vp8_parse_intra_mode_row;
use webp::dec::vp8::{vp8_decode, vp8_decode_mb, vp8_get_headers, vp8_init_scanline};
use webp::dec::vp8i::*;
use webp::types::VP8StatusCode;

/// Returns `(vp8_payload, alph_payload)` of a RIFF/WEBP file holding a lossy image.
pub fn lossy_payload(d: &[u8]) -> Option<(&[u8], Option<&[u8]>)> {
    if d.len() < 12 || &d[0..4] != b"RIFF" || &d[8..12] != b"WEBP" {
        return None;
    }
    let mut p = 12;
    let (mut vp8, mut alph) = (None, None);
    while p + 8 <= d.len() {
        let sz = u32::from_le_bytes([d[p + 4], d[p + 5], d[p + 6], d[p + 7]]) as usize;
        let body = d.get(p + 8..p + 8 + sz)?;
        match &d[p..p + 4] {
            b"VP8 " => vp8 = Some(body),
            b"ALPH" => alph = Some(body),
            _ => {}
        }
        p += 8 + sz + (sz & 1);
    }
    vp8.map(|v| (v, alph))
}

/// Lossy corpus files as complete RIFF files: (name, file, has ALPH chunk).
pub fn lossy_files() -> &'static Vec<(String, Vec<u8>, bool)> {
    static C: OnceLock<Vec<(String, Vec<u8>, bool)>> = OnceLock::new();
    C.get_or_init(|| {
        let stride: usize = std::env::var("DEC_VP8_STRIDE")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(9);
        webp_difftest::corpus(stride)
            .into_iter()
            .filter(|(n, _)| n.starts_with("lossy"))
            .filter_map(|(n, b)| {
                let has_alph = lossy_payload(&b)?.1.is_some();
                Some((n, b, has_alph))
            })
            .collect()
    })
}

/// Lossy corpus files as (name, vp8 payload, alph payload).
pub type LossyCorpusEntry = (String, Vec<u8>, Option<Vec<u8>>);
pub fn lossy_corpus() -> &'static Vec<LossyCorpusEntry> {
    static C: OnceLock<Vec<LossyCorpusEntry>> = OnceLock::new();
    C.get_or_init(|| {
        let stride: usize = std::env::var("DEC_VP8_STRIDE")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(9);
        webp_difftest::corpus(stride)
            .into_iter()
            .filter(|(n, _)| n.starts_with("lossy"))
            .filter_map(|(n, b)| {
                let (v, a) = lossy_payload(&b)?;
                Some((n, v.to_vec(), a.map(|a| a.to_vec())))
            })
            .collect()
    })
}

#[derive(Clone, Copy, Default, Debug)]
pub struct Opts {
    pub bypass: i32,
    pub dither: i32,
    pub crop: Option<(i32, i32, i32, i32)>, // left, top, right, bottom
    pub abort_after: i32,
}

#[derive(Default)]
pub struct Planes {
    pub y: Vec<u8>,
    pub u: Vec<u8>,
    pub v: Vec<u8>,
    pub put_log: Vec<i32>,
    pub status: i32,
    pub w: i32,
    pub h: i32,
}

struct Collect<'p> {
    o: Opts,
    pl: &'p mut Planes,
    calls: i32,
}
impl VP8IoHooks for Collect<'_> {
    fn setup(&mut self, io: &mut VP8Io) -> bool {
        io.bypass_filtering = self.o.bypass;
        if let Some((l, t, r, b)) = self.o.crop {
            io.use_cropping = 1;
            io.crop_left = l;
            io.crop_top = t;
            io.crop_right = r;
            io.crop_bottom = b;
        }
        true
    }
    fn put(&mut self, io: &VP8Io, rows: &IoRows) -> bool {
        let w = (io.crop_right - io.crop_left) as usize;
        let uvw = (w + 1) >> 1;
        let uv_row0 = (io.mb_y >> 1) as usize;
        self.calls += 1;
        if self.pl.put_log.len() < 3 * 64 {
            self.pl
                .put_log
                .extend_from_slice(&[io.mb_y, io.mb_w, io.mb_h]);
        }
        for j in 0..io.mb_h as usize {
            let d = (io.mb_y as usize + j) * w;
            let s = j * io.y_stride as usize;
            self.pl.y[d..d + w].copy_from_slice(&rows.y[s..s + w]);
        }
        for j in 0..((io.mb_h + 1) >> 1) as usize {
            let d = (uv_row0 + j) * uvw;
            let s = j * io.uv_stride as usize;
            self.pl.u[d..d + uvw].copy_from_slice(&rows.u[s..s + uvw]);
            self.pl.v[d..d + uvw].copy_from_slice(&rows.v[s..s + uvw]);
        }
        !(self.o.abort_after > 0 && self.calls >= self.o.abort_after)
    }
}

/// Output plane sizes for a payload (+ options); None when the C/Rust header parse fails.
pub fn plane_sizes(data: &[u8], o: &Opts) -> Option<(usize, usize)> {
    let (w, h) = webp::dec::vp8::vp8_get_info(data, usize::MAX)?;
    let (cw, ch) = match o.crop {
        Some((l, t, r, b)) => ((r - l) as usize, (b - t) as usize),
        None => (w as usize, h as usize),
    };
    Some((cw * ch, cw.div_ceil(2) * ch.div_ceil(2)))
}

/// Rust equivalent of `shim_vp8dec_decode_yuv`.
pub fn rust_decode_yuv(data: &[u8], o: &Opts, ysz: usize, uvsz: usize) -> Planes {
    let mut pl = Planes {
        y: vec![0; ysz],
        u: vec![0; uvsz],
        v: vec![0; uvsz],
        ..Default::default()
    };
    let mut dec = VP8Decoder::new();
    let mut io = VP8Io::new();
    io.data = data;
    {
        let mut hooks = Collect {
            o: *o,
            pl: &mut pl,
            calls: 0,
        };
        if !vp8_get_headers(&mut dec, &mut io) {
            let st = dec.status as i32;
            pl.status = st;
            return pl;
        }
        vp8_init_dithering(
            Some(&VP8DitheringOptions {
                dithering_strength: o.dither,
                alpha_dithering_strength: 0,
            }),
            &mut dec,
        );
        vp8_decode(&mut dec, &mut io, &mut hooks);
    }
    pl.status = dec.status as i32;
    pl.w = io.width;
    pl.h = io.height;
    pl
}

pub const MB_REC: usize = 411;

/// Rust equivalent of `shim_vp8dec_mb_dump`.
pub fn rust_mb_dump(data: &[u8], bypass: i32, max_mb: usize) -> (i32, Vec<i32>) {
    let mut out: Vec<i32> = Vec::new();
    let mut dec = VP8Decoder::new();
    let mut io = VP8Io::new();
    io.data = data;
    let mut pl = Planes::default();
    let mut hooks = Collect {
        o: Opts {
            bypass,
            ..Default::default()
        },
        pl: &mut pl,
        calls: 0,
    };
    if !vp8_get_headers(&mut dec, &mut io) {
        return (dec.status as i32, out);
    }
    if vp8_enter_critical(&mut dec, &mut io, &mut hooks) != VP8StatusCode::Ok {
        return (dec.status as i32, out);
    }
    if !vp8_init_frame(&mut dec, &mut io) {
        return (dec.status as i32, out);
    }
    let mut rows_ok = true;
    dec.mb_y = 0;
    while dec.mb_y < dec.br_mb_y && rows_ok {
        let part = (dec.mb_y as u32 & dec.num_parts_minus_one) as usize;
        let mut br = std::mem::replace(&mut dec.br, empty_bit_reader());
        let ok = vp8_parse_intra_mode_row(&mut br, &mut dec);
        dec.br = br;
        if !ok {
            webp::dec::vp8::vp8_set_error(
                &mut dec,
                VP8StatusCode::NotEnoughData,
                "Premature end-of-partition0 encountered.",
            );
            break;
        }
        let mut token_br = std::mem::replace(&mut dec.parts[part], empty_bit_reader());
        while dec.mb_x < dec.mb_w {
            if !vp8_decode_mb(&mut dec, &mut token_br) {
                webp::dec::vp8::vp8_set_error(
                    &mut dec,
                    VP8StatusCode::NotEnoughData,
                    "Premature end-of-file encountered.",
                );
                rows_ok = false;
                break;
            }
            if out.len() / MB_REC < max_mb {
                let b = &dec.mb_data[dec.mb_x as usize];
                let mut r = vec![0i32; MB_REC];
                r[0] = b.segment as i32;
                r[1] = if dec.use_skip_proba { b.skip as i32 } else { 0 };
                r[2] = b.is_i4x4 as i32;
                r[3] = b.uvmode as i32;
                r[4] = b.non_zero_y as i32;
                r[5] = b.non_zero_uv as i32;
                r[6] = b.dither as i32;
                if dec.filter_type > 0 {
                    let f = &dec.f_info[dec.mb_x as usize];
                    r[7] = f.f_limit as i32;
                    r[8] = f.f_ilevel as i32;
                    r[9] = f.f_inner as i32;
                    r[10] = f.hev_thresh as i32;
                }
                for i in 0..16 {
                    r[11 + i] = if b.is_i4x4 != 0 || i == 0 {
                        b.imodes[i] as i32
                    } else {
                        0
                    };
                }
                for i in 0..384 {
                    r[27 + i] = if (b.non_zero_y | b.non_zero_uv) != 0 {
                        b.coeffs[i] as i32
                    } else {
                        0
                    };
                }
                out.extend_from_slice(&r);
            }
            dec.mb_x += 1;
        }
        dec.parts[part] = token_br;
        if !rows_ok {
            break;
        }
        vp8_init_scanline(&mut dec);
        dec.mb_y += 1;
    }
    (dec.status as i32, out)
}

/// Rust equivalent of the C shim's `dump_headers` (same field order).
pub fn dump_headers(dec: &VP8Decoder, io: &VP8Io) -> Vec<i32> {
    let mut o: Vec<i32> = Vec::new();
    o.push(dec.status as i32);
    o.push(dec.ready as i32);
    o.extend([
        dec.frm_hdr.key_frame as i32,
        dec.frm_hdr.profile as i32,
        dec.frm_hdr.show as i32,
    ]);
    o.push(dec.frm_hdr.partition_length as i32);
    o.extend([
        dec.pic_hdr.width as i32,
        dec.pic_hdr.height as i32,
        dec.pic_hdr.xscale as i32,
        dec.pic_hdr.yscale as i32,
    ]);
    o.extend([dec.pic_hdr.colorspace as i32, dec.pic_hdr.clamp_type as i32]);
    o.extend([dec.mb_w, dec.mb_h]);
    let s = &dec.segment_hdr;
    o.extend([s.use_segment, s.update_map, s.absolute_delta]);
    o.extend(s.quantizer.iter().map(|&v| v as i32));
    o.extend(s.filter_strength.iter().map(|&v| v as i32));
    let f = &dec.filter_hdr;
    o.extend([f.simple, f.level, f.sharpness, f.use_lf_delta]);
    o.extend(f.ref_lf_delta);
    o.extend(f.mode_lf_delta);
    o.push(dec.filter_type);
    o.push(dec.num_parts_minus_one as i32);
    for q in &dec.dqm {
        o.extend([
            q.y1_mat[0],
            q.y1_mat[1],
            q.y2_mat[0],
            q.y2_mat[1],
            q.uv_mat[0],
            q.uv_mat[1],
            q.uv_quant,
            q.dither,
        ]);
    }
    o.extend(dec.proba.segments.iter().map(|&v| v as i32));
    o.push(dec.use_skip_proba as i32);
    o.push(dec.skip_p as i32);
    for t in dec.proba.bands.iter().take(NUM_TYPES) {
        for b in t.iter().take(NUM_BANDS) {
            for c in b.probas.iter().take(NUM_CTX) {
                for &p in c.iter().take(NUM_PROBAS) {
                    o.push(p as i32);
                }
            }
        }
    }
    o.extend([
        io.width,
        io.height,
        io.use_cropping,
        io.crop_left,
        io.crop_right,
        io.crop_top,
        io.crop_bottom,
    ]);
    o.extend([
        io.use_scaling,
        io.scaled_width,
        io.scaled_height,
        io.mb_w,
        io.mb_h,
    ]);
    o
}

pub fn rust_headers(data: &[u8], incremental: bool) -> (bool, Vec<i32>) {
    let mut dec = VP8Decoder::new();
    let mut io = VP8Io::new();
    io.data = data;
    dec.incremental = incremental;
    let ok = vp8_get_headers(&mut dec, &mut io);
    (ok, dump_headers(&dec, &io))
}
