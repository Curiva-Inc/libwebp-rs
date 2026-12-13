//! Differential tests: buffer allocation/validation (`webp_allocate_dec_buffer`, `webp_validate_decoder_config`,
//! `webp_check_crop_dimensions`, `webp_io_init_from_options`) against the original through the flat shims in
//! crates/webp-oracle/c/shim_dec_api_buffer.c.
use webp::dec::buffer::*;
use webp::dec::io::VP8Io;
use webp::dec::webp::{
    webp_check_crop_dimensions, webp_io_init_from_options, webp_validate_decoder_config,
};
use webp::types::VP8StatusCode;
use webp_difftest::Rng;
use webp_oracle as _;

extern "C" {
    fn shim_dec_validate_config(v: *const i32) -> i32;
    fn shim_dec_check_crop(iw: i32, ih: i32, x: i32, y: i32, w: i32, h: i32) -> i32;
    fn shim_dec_io_init_from_options(
        w: i32,
        h: i32,
        use_opt: i32,
        opt: *const i32,
        src_cs: i32,
        out: *mut i32,
    ) -> i32;
    fn shim_dec_alloc_buffer(
        w: i32,
        h: i32,
        use_opt: i32,
        opt: *const i32,
        mode: i32,
        ext: i32,
        ep: *const i32,
        out: *mut i32,
    ) -> i32;
}

fn opts_from(v: &[i32]) -> WebPDecoderOptions {
    WebPDecoderOptions {
        bypass_filtering: v[0],
        no_fancy_upsampling: v[1],
        use_cropping: v[2],
        crop_left: v[3],
        crop_top: v[4],
        crop_width: v[5],
        crop_height: v[6],
        use_scaling: v[7],
        scaled_width: v[8],
        scaled_height: v[9],
        use_threads: v[10],
        dithering_strength: v[11],
        flip: v[12],
        alpha_dithering_strength: v[13],
    }
}

const EDGE: [i32; 14] = [-1, 0, 1, 2, 3, 5, 8, 16, 17, 33, 100, 101, 5000, i32::MAX];

fn pick(r: &mut Rng) -> i32 {
    match r.range(4) {
        0 => EDGE[r.range(EDGE.len() as u32) as usize],
        1 => r.range(40) as i32,
        2 => r.range(200) as i32 - 20,
        _ => (r.next() as i32) >> r.range(30),
    }
}

fn rand_opts(r: &mut Rng) -> [i32; 14] {
    let mut v = [0i32; 14];
    for (i, x) in v.iter_mut().enumerate() {
        *x = match i {
            0 | 1 | 2 | 7 | 10 | 12 => r.range(3) as i32 - if r.range(8) == 0 { 1 } else { 0 },
            11 | 13 => {
                if r.range(2) == 0 {
                    r.range(130) as i32 - 10
                } else {
                    0
                }
            }
            _ => pick(r),
        };
    }
    v
}

#[test]
fn dec_api_validate_config() {
    let mut r = Rng(0x7a11_dec0_0001);
    let mut n = 0;
    for _ in 0..200_000 {
        let mode = r.range(17) as i32 - 2;
        let (iw, ih) = if r.range(3) == 0 {
            (0, 0)
        } else {
            (pick(&mut r), pick(&mut r))
        };
        let o = rand_opts(&mut r);
        let mut v = vec![mode, iw, ih];
        v.extend_from_slice(&o);
        let c = unsafe { shim_dec_validate_config(v.as_ptr()) } != 0;
        let mut cfg = WebPDecoderConfig::default();
        cfg.output.colorspace = mode;
        cfg.input.width = iw;
        cfg.input.height = ih;
        cfg.options = opts_from(&o);
        assert_eq!(webp_validate_decoder_config(&cfg), c, "validate {v:?}");
        n += 1;
    }
    eprintln!("dec_api_buffer_validate_config: {n} differential cases matched");
}

#[test]
fn dec_api_crop_dimensions() {
    let mut r = Rng(0xc0b0_0002);
    let mut n = 0;
    for _ in 0..300_000 {
        let a: Vec<i32> = (0..6).map(|_| pick(&mut r)).collect();
        let c = unsafe { shim_dec_check_crop(a[0], a[1], a[2], a[3], a[4], a[5]) } != 0;
        assert_eq!(
            webp_check_crop_dimensions(a[0], a[1], a[2], a[3], a[4], a[5]),
            c,
            "crop {a:?}"
        );
        n += 1;
    }
    eprintln!("dec_api_buffer_crop_dimensions: {n} differential cases matched");
}

#[test]
fn dec_api_io_init_from_options() {
    let mut r = Rng(0x10_0003);
    let mut n = 0;
    for _ in 0..200_000 {
        let (w, h) = (pick(&mut r).max(1), pick(&mut r).max(1));
        let use_opt = r.range(5) != 0;
        let o = rand_opts(&mut r);
        let cs = [MODE_YUV, MODE_RGB, MODE_BGRA, MODE_YUVA][r.range(4) as usize];
        let mut out = [0i32; 13];
        unsafe {
            shim_dec_io_init_from_options(w, h, use_opt as i32, o.as_ptr(), cs, out.as_mut_ptr())
        };
        let mut io = VP8Io::new();
        io.width = w;
        io.height = h;
        let opts = opts_from(&o);
        let ret = webp_io_init_from_options(use_opt.then_some(&opts), &mut io, cs);
        assert_eq!(ret as i32, out[0], "ret w{w} h{h} {o:?} cs {cs}");
        if ret {
            let m = [
                io.use_cropping,
                io.crop_left,
                io.crop_right,
                io.crop_top,
                io.crop_bottom,
                io.mb_w,
                io.mb_h,
                io.use_scaling,
                io.scaled_width,
                io.scaled_height,
                io.bypass_filtering,
                io.fancy_upsampling,
            ];
            assert_eq!(&m[..], &out[1..13], "io fields w{w} h{h} {o:?} cs {cs}");
        }
        n += 1;
    }
    eprintln!("dec_api_buffer_io_init: {n} differential cases matched");
}

#[test]
fn dec_api_allocate_buffer() {
    let mut r = Rng(0xa_110c_0004);
    let mut n = 0;
    let mut ok_n = 0;
    for it in 0..150_000 {
        let mode = if r.range(10) == 0 {
            r.range(17) as i32 - 2
        } else {
            r.range(13) as i32
        };
        let (w, h) = match r.range(8) {
            0 => (pick(&mut r), pick(&mut r)),
            1 => (r.range(70_000) as i32, r.range(3) as i32 + 1), // may hit INVALID/OOM-free sizes only if small
            _ => (r.range(300) as i32 + 1, r.range(300) as i32 + 1),
        };
        // keep real allocations modest in both implementations
        if (w.max(0) as u64) * (h.max(0) as u64) > 40_000_000 {
            continue;
        }
        let use_opt = r.range(3) != 0;
        let mut o = rand_opts(&mut r);
        if use_opt && r.range(3) != 0 {
            // make crop/scale mostly plausible so allocation is reached
            o[2] = r.range(2) as i32;
            o[3] = r.range(w.max(1) as u32) as i32;
            o[4] = r.range(h.max(1) as u32) as i32;
            o[5] = 1 + r.range(w.max(1) as u32) as i32;
            o[6] = 1 + r.range(h.max(1) as u32) as i32;
            o[7] = r.range(2) as i32;
            o[8] = r.range(300) as i32;
            o[9] = r.range(300) as i32;
            o[12] = r.range(2) as i32;
        } else if use_opt {
            // avoid enormous scaled outputs
            o[8] = o[8].min(400);
            o[9] = o[9].min(400);
        }
        let ext = if r.range(3) == 0 {
            0
        } else {
            1 + r.range(2) as i32
        };
        // external description: plausible minimal sizes, sometimes perturbed
        let (cw, ch) = {
            let (mut cw, mut ch) = (w, h);
            if use_opt && o[2] != 0 {
                cw = o[5];
                ch = o[6];
            }
            if use_opt && o[7] != 0 {
                cw = o[8];
                ch = o[9];
            }
            (cw.clamp(1, 600), ch.clamp(1, 600))
        };
        let rgb = (0..MODE_YUV).contains(&mode);
        let bpp = if rgb {
            K_MODE_BPP[mode as usize] as i32
        } else {
            1
        };
        let jitter = |r: &mut Rng, v: i32, e: i32| -> i32 {
            let v = v + e;
            match r.range(10) {
                0 => v - 1,
                1 => v + r.range(7) as i32,
                2 => -v,
                3 => 0,
                _ => v,
            }
        };
        let rs = {
            let e = r.range(4) as i32;
            jitter(&mut r, cw * bpp, e)
        };
        let rsize = (rs.unsigned_abs() as usize * ch as usize)
            .saturating_sub(r.range(3) as usize * 3) as i32;
        let uvw = (cw + 1) / 2;
        let uvh = (ch + 1) / 2;
        let ys = {
            let e = r.range(3) as i32;
            jitter(&mut r, cw, e)
        };
        let us = {
            let e = r.range(3) as i32;
            jitter(&mut r, uvw, e)
        };
        let as_ = {
            let e = r.range(3) as i32;
            jitter(&mut r, cw, e)
        };
        let ysz = ys.unsigned_abs() as i32 * ch - r.range(2) as i32;
        let usz = us.unsigned_abs() as i32 * uvh - r.range(2) as i32;
        let asz = as_.unsigned_abs() as i32 * ch - r.range(2) as i32;
        let nm = if r.range(8) == 0 {
            r.range(32) as i32
        } else {
            0
        };
        let ep = [
            rs,
            rsize.max(0),
            ys,
            ysz.max(0),
            us,
            usz.max(0),
            us,
            usz.max(0),
            as_,
            asz.max(0),
            nm,
        ];

        let mut out = [0i32; 16];
        let cst = unsafe {
            shim_dec_alloc_buffer(
                w,
                h,
                use_opt as i32,
                o.as_ptr(),
                mode,
                ext,
                ep.as_ptr(),
                out.as_mut_ptr(),
            )
        };

        let mut b = WebPDecBuffer {
            colorspace: mode,
            is_external_memory: ext,
            ..Default::default()
        };
        if ext != 0 {
            let mk = |size: i32, null: bool| {
                if null {
                    Vec::new()
                } else {
                    vec![0u8; size as usize + 1]
                }
            };
            if rgb {
                b.rgba = WebPRGBABuffer {
                    rgba: mk(ep[1], nm & 1 != 0),
                    offset: 0,
                    stride: ep[0],
                    size: ep[1] as usize,
                };
            } else {
                b.yuva = WebPYUVABuffer {
                    y: mk(ep[3], nm & 2 != 0),
                    u: mk(ep[5], nm & 4 != 0),
                    v: mk(ep[7], nm & 8 != 0),
                    a: mk(ep[9], nm & 16 != 0),
                    y_stride: ep[2],
                    y_size: ep[3] as usize,
                    u_stride: ep[4],
                    u_size: ep[5] as usize,
                    v_stride: ep[6],
                    v_size: ep[7] as usize,
                    a_stride: ep[8],
                    a_size: ep[9] as usize,
                    ..Default::default()
                };
            }
        }
        let opts = opts_from(&o);
        let st = webp_allocate_dec_buffer(w, h, use_opt.then_some(&opts), &mut b);
        let ctx = format!("it {it}: w{w} h{h} mode {mode} ext {ext} opt {use_opt}:{o:?} ep {ep:?}");
        assert_eq!(st as i32, cst, "status {ctx}");
        if st == VP8StatusCode::Ok || cst != 0 && matches!(cst, 2) {
            // dimensions are set before allocation in both
        }
        assert_eq!((b.width, b.height), (out[1], out[2]), "dims {ctx}");
        if st == VP8StatusCode::Ok {
            ok_n += 1;
            let internal = ext == 0;
            if rgb {
                let g = &b.rgba;
                assert_eq!(
                    [g.offset as i32, g.stride, g.size as i32],
                    [out[3], out[4], out[5]],
                    "rgba {ctx}"
                );
            } else {
                let g = &b.yuva;
                let (ysz_, usz_) = (g.y_size as i32, g.u_size as i32);
                let (ub, vb, ab) = if internal {
                    (ysz_, ysz_ + usz_, ysz_ + 2 * usz_)
                } else {
                    (0, 0, 0)
                };
                assert_eq!(
                    [
                        g.y_off as i32,
                        g.y_stride,
                        g.y_size as i32,
                        g.u_off as i32 + ub,
                        g.u_stride,
                        g.u_size as i32,
                        g.v_off as i32 + vb,
                        g.v_stride,
                        g.v_size as i32
                    ],
                    [out[3], out[4], out[5], out[6], out[7], out[8], out[9], out[10], out[11]],
                    "yuv {ctx}"
                );
                assert_eq!(!g.a.is_empty() as i32, out[12], "a nonnull {ctx}");
                if !g.a.is_empty() {
                    assert_eq!(
                        [g.a_off as i32 + ab, g.a_stride, g.a_size as i32],
                        [out[13], out[14], out[15]],
                        "a {ctx}"
                    );
                }
            }
        }
        n += 1;
    }
    eprintln!(
        "dec_api_buffer_allocate: {n} differential cases matched ({ok_n} successful allocations)"
    );
    assert!(ok_n > 5000);
}
