//! Differential tests: `webp::enc::syntax` (`vp8_enc_write`: RIFF/VP8X/ALPH/VP8 headers, partition 0,
//! partition sizes, padding, progress and error paths) against the original C `syntax_enc.c`
//! (through crates/webp-oracle/c/shim_enc_vp8frame_syntax.c).
mod enc_vp8frame_common;

use std::cell::RefCell;
use std::rc::Rc;

use enc_vp8frame_common::new_enc;
use webp::enc::config::WebPConfig;
use webp::enc::picture::{WebPAuxStats, WebPPicture};
use webp::enc::syntax::vp8_enc_write;
use webp::enc::vp8i::*;
use webp::utils::bit_writer::VP8BitWriter;
use webp_difftest::Rng;
use webp_oracle as _;

extern "C" {
    fn shim_vp8frame_enc_write(
        p: *const i32,
        dqm_quant: *const i32,
        dqm_fstrength: *const i32,
        segments: *const u8,
        coeffs: *const u8,
        mbinfo: *const u8,
        preds: *const u8,
        part_ops: *const i32,
        alpha: *const u8,
        out: *mut u8,
        out_cap: i32,
        out_info: *mut i32,
    ) -> i32;
}

// Same order as the C enum in the shim.
const P_COUNT: usize = 27;

struct Case {
    p: [i32; P_COUNT],
    dqm_quant: [i32; 4],
    dqm_fstrength: [i32; 4],
    segments: [u8; 3],
    coeffs: Vec<u8>,
    mbinfo: Vec<u8>,
    preds: Vec<u8>,
    part_ops: Vec<i32>,
    alpha: Vec<u8>,
}

fn gen_case(rng: &mut Rng) -> Case {
    let mb_w = 1 + rng.range(6) as i32;
    let mb_h = 1 + rng.range(5) as i32;
    let num_parts = [1, 2, 4, 8][rng.range(4) as usize];
    let has_alpha = rng.range(2) as i32;
    let alpha_size = if has_alpha != 0 {
        rng.range(40) as i32
    } else {
        0
    };
    let mut p = [0i32; P_COUNT];
    p[0] = mb_w;
    p[1] = mb_h;
    p[2] = num_parts;
    p[3] = rng.range(4) as i32; // profile
    p[4] = has_alpha;
    p[5] = rng.range(2) as i32; // simple
    p[6] = rng.range(64) as i32; // level
    p[7] = rng.range(8) as i32; // sharpness
    p[8] = [0, 0, 1, -3, 63, -63][rng.range(6) as usize]; // i4x4_lf_delta
    p[9] = 1 + rng.range(4) as i32; // num_segments
    p[10] = if p[9] > 1 { rng.range(2) as i32 } else { 0 }; // update_map
    p[11] = rng.range(128) as i32; // base_quant
    for v in &mut p[12..17] {
        *v = rng.range(31) as i32 - 15; // dq_*
    }
    p[17] = rng.range(2) as i32; // use_skip_proba
    p[18] = 1 + rng.range(254) as i32; // skip_proba
    p[19] = rng.range(2) as i32; // with_stats
    p[20] = (mb_w - 1) * 16 + 1 + rng.range(16) as i32; // width
    p[21] = (mb_h - 1) * 16 + 1 + rng.range(16) as i32; // height
    p[22] = rng.range(80) as i32; // percent
    p[23] = alpha_size;
    p[24] = if rng.range(4) == 0 {
        1 + rng.range(14) as i32
    } else {
        0
    }; // fail_at
    p[25] = if rng.range(5) == 0 {
        1 + rng.range(4) as i32
    } else {
        0
    }; // abort_at
    p[26] = if p[25] != 0 { 1 } else { rng.range(2) as i32 }; // with_hook
    let mut dqm_quant = [0; 4];
    let mut dqm_fstrength = [0; 4];
    for s in 0..4 {
        dqm_quant[s] = rng.range(255) as i32 - 127;
        dqm_fstrength[s] = rng.range(127) as i32 - 63;
    }
    let mut segments = [0u8; 3];
    for s in segments.iter_mut() {
        *s = if rng.range(3) == 0 {
            255
        } else {
            1 + rng.range(254) as u8
        };
    }
    let coeffs: Vec<u8> = (0..4 * 8 * 3 * 11)
        .map(|_| 1 + (rng.byte() % 254))
        .collect();
    let mut mbinfo = Vec::new();
    for _ in 0..mb_w * mb_h {
        mbinfo.extend_from_slice(&[
            rng.range(2) as u8,
            rng.range(4) as u8,
            rng.range(2) as u8,
            rng.range(4) as u8,
        ]);
    }
    let preds_w = 4 * mb_w + 1;
    let preds_h = 4 * mb_h + 1;
    let preds: Vec<u8> = (0..preds_w * preds_h)
        .map(|_| rng.range(10) as u8)
        .collect();
    let mut part_ops = Vec::new();
    for _ in 0..num_parts {
        let cnt = if rng.range(8) == 0 {
            0
        } else {
            rng.range(300) as i32
        };
        part_ops.push(cnt);
        for _ in 0..cnt {
            part_ops.push(rng.range(2) as i32);
            part_ops.push(1 + rng.range(255) as i32);
        }
    }
    let alpha: Vec<u8> = (0..alpha_size.max(1)).map(|_| rng.byte()).collect();
    Case {
        p,
        dqm_quant,
        dqm_fstrength,
        segments,
        coeffs,
        mbinfo,
        preds,
        part_ops,
        alpha,
    }
}

fn run_c(c: &Case) -> (Vec<u8>, Vec<i32>) {
    let mut out = vec![0u8; 1 << 20];
    let mut info = vec![0i32; 8];
    unsafe {
        shim_vp8frame_enc_write(
            c.p.as_ptr(),
            c.dqm_quant.as_ptr(),
            c.dqm_fstrength.as_ptr(),
            c.segments.as_ptr(),
            c.coeffs.as_ptr(),
            c.mbinfo.as_ptr(),
            c.preds.as_ptr(),
            c.part_ops.as_ptr(),
            c.alpha.as_ptr(),
            out.as_mut_ptr(),
            out.len() as i32,
            info.as_mut_ptr(),
        );
    }
    out.truncate(info[7] as usize);
    (out, info)
}

fn run_rust(c: &Case) -> (Vec<u8>, Vec<i32>) {
    let p = &c.p;
    let config = WebPConfig::zeroed();
    let mut pic = WebPPicture {
        width: p[20],
        height: p[21],
        ..Default::default()
    };
    let out: Rc<RefCell<Vec<u8>>> = Rc::new(RefCell::new(Vec::new()));
    let calls = Rc::new(RefCell::new(0i32));
    let fail_at = p[24];
    {
        let (out, calls) = (Rc::clone(&out), Rc::clone(&calls));
        pic.writer = Some(Rc::new(RefCell::new(move |d: &[u8]| {
            *calls.borrow_mut() += 1;
            if fail_at > 0 && *calls.borrow() == fail_at {
                return false;
            }
            out.borrow_mut().extend_from_slice(d);
            true
        })));
    }
    if p[19] != 0 {
        pic.stats = Some(WebPAuxStats::default());
    }
    if p[26] != 0 {
        let hc = Rc::new(RefCell::new(0i32));
        let abort_at = p[25];
        pic.progress_hook = Some(Rc::new(RefCell::new(move |_percent: i32| {
            *hc.borrow_mut() += 1;
            !(abort_at > 0 && *hc.borrow() == abort_at)
        })));
    }
    let (mb_w, mb_h) = (p[0], p[1]);
    let mut enc = new_enc(&config, &mut pic, mb_w, mb_h);
    enc.num_parts = p[2];
    enc.profile = p[3];
    enc.has_alpha = p[4];
    enc.filter_hdr.simple = p[5];
    enc.filter_hdr.level = p[6];
    enc.filter_hdr.sharpness = p[7];
    enc.filter_hdr.i4x4_lf_delta = p[8];
    enc.segment_hdr.num_segments = p[9];
    enc.segment_hdr.update_map = p[10];
    enc.base_quant = p[11];
    enc.dq_y1_dc = p[12];
    enc.dq_y2_dc = p[13];
    enc.dq_y2_ac = p[14];
    enc.dq_uv_dc = p[15];
    enc.dq_uv_ac = p[16];
    enc.proba.use_skip_proba = p[17];
    enc.proba.skip_proba = p[18] as u8;
    enc.percent = p[22];
    enc.alpha_data_size = p[23] as u32;
    enc.alpha_data = c.alpha.clone();
    for s in 0..4 {
        enc.dqm[s].quant = c.dqm_quant[s];
        enc.dqm[s].fstrength = c.dqm_fstrength[s];
    }
    enc.proba.segments = c.segments;
    let mut k = 0;
    for t in enc.proba.coeffs.iter_mut().take(4) {
        for b in t.iter_mut().take(8) {
            for cx in b.iter_mut().take(3) {
                for v in cx.iter_mut().take(11) {
                    *v = c.coeffs[k];
                    k += 1;
                }
            }
        }
    }
    for i in 0..(mb_w * mb_h) as usize {
        enc.mb_info[i] = VP8MBInfo {
            type_: c.mbinfo[4 * i],
            uv_mode: c.mbinfo[4 * i + 1],
            skip: c.mbinfo[4 * i + 2],
            segment: c.mbinfo[4 * i + 3],
            alpha: 0,
        };
    }
    enc.preds.copy_from_slice(&c.preds);
    let mut ops = c.part_ops.iter().copied();
    for part in 0..enc.num_parts as usize {
        let cnt = ops.next().unwrap();
        let (mut bw, ok) = VP8BitWriter::init(0);
        assert!(ok);
        for _ in 0..cnt {
            let bit = ops.next().unwrap();
            let prob = ops.next().unwrap();
            bw.put_bit(bit, prob);
        }
        bw.finish();
        enc.parts[part] = bw;
    }

    let ret = vp8_enc_write(&mut enc);
    let coded_size = enc.coded_size;
    let percent = enc.percent;
    let err = enc.pic.error_code as i32;
    let (hb0, hb1, asz) = enc.pic.stats.as_ref().map_or((0, 0, 0), |s| {
        (s.header_bytes[0], s.header_bytes[1], s.alpha_data_size)
    });
    let bytes = out.borrow().clone();
    let info = vec![
        err,
        ret as i32,
        coded_size,
        percent,
        hb0,
        hb1,
        asz,
        bytes.len() as i32,
    ];
    (bytes, info)
}

#[test]
fn enc_vp8frame_syntax_write() {
    let mut rng = Rng(0x5f27_0a1e_dead_beef);
    let mut cases = 0;
    let mut errs = 0;
    for round in 0..1500 {
        let c = gen_case(&mut rng);
        let (cb, ci) = run_c(&c);
        let (rb, ri) = run_rust(&c);
        assert_eq!(
            ci, ri,
            "info (err, ret, coded_size, percent, hb0, hb1, alpha, len) round {round}"
        );
        assert_eq!(cb, rb, "bytes round {round}");
        if ci[0] != 0 {
            errs += 1;
        }
        cases += 1;
    }
    println!("{cases} differential cases matched ({errs} with an error code)");
}
