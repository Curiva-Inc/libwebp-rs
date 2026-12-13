#![allow(dead_code)]
//! Shared helpers for the enc_picture_* differential tests.
use webp::enc::config::WebPConfig;
use webp::enc::picture::WebPPicture;

pub fn cfg_to_arr(c: &WebPConfig) -> [i32; 29] {
    [
        c.lossless,
        c.quality.to_bits() as i32,
        c.method,
        c.image_hint,
        c.target_size,
        c.target_psnr.to_bits() as i32,
        c.segments,
        c.sns_strength,
        c.filter_strength,
        c.filter_sharpness,
        c.filter_type,
        c.autofilter,
        c.alpha_compression,
        c.alpha_filtering,
        c.alpha_quality,
        c.pass,
        c.show_compressed,
        c.preprocessing,
        c.partitions,
        c.partition_limit,
        c.emulate_jpeg_size,
        c.thread_level,
        c.low_memory,
        c.near_lossless,
        c.exact,
        c.use_delta_palette,
        c.use_sharp_yuv,
        c.qmin,
        c.qmax,
    ]
}

pub fn arr_to_cfg(a: &[i32; 29]) -> WebPConfig {
    WebPConfig {
        lossless: a[0],
        quality: f32::from_bits(a[1] as u32),
        method: a[2],
        image_hint: a[3],
        target_size: a[4],
        target_psnr: f32::from_bits(a[5] as u32),
        segments: a[6],
        sns_strength: a[7],
        filter_strength: a[8],
        filter_sharpness: a[9],
        filter_type: a[10],
        autofilter: a[11],
        alpha_compression: a[12],
        alpha_filtering: a[13],
        alpha_quality: a[14],
        pass: a[15],
        show_compressed: a[16],
        preprocessing: a[17],
        partitions: a[18],
        partition_limit: a[19],
        emulate_jpeg_size: a[20],
        thread_level: a[21],
        low_memory: a[22],
        near_lossless: a[23],
        exact: a[24],
        use_delta_palette: a[25],
        use_sharp_yuv: a[26],
        qmin: a[27],
        qmax: a[28],
    }
}

/// Tight flat planes of a picture (what the C shim's `store` produces).
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Flat {
    pub w: i32,
    pub h: i32,
    pub use_argb: bool,
    pub has_alpha: bool,
    pub argb: Vec<u32>,
    pub y: Vec<u8>,
    pub u: Vec<u8>,
    pub v: Vec<u8>,
    pub a: Vec<u8>,
}

pub fn flatten(p: &WebPPicture) -> Flat {
    let (w, h) = (p.width as usize, p.height as usize);
    let (uw, uh) = (w.div_ceil(2), h.div_ceil(2));
    let mut f = Flat {
        w: p.width,
        h: p.height,
        use_argb: p.use_argb != 0,
        ..Default::default()
    };
    if p.use_argb != 0 {
        for j in 0..h {
            let s = j * p.argb_stride as usize;
            f.argb.extend_from_slice(&p.argb.read()[s..s + w]);
        }
    } else {
        for j in 0..h {
            let s = j * p.y_stride as usize;
            f.y.extend_from_slice(&p.y.read()[s..s + w]);
        }
        for j in 0..uh {
            let s = j * p.uv_stride as usize;
            f.u.extend_from_slice(&p.u.read()[s..s + uw]);
            f.v.extend_from_slice(&p.v.read()[s..s + uw]);
        }
        if !p.a.is_empty() {
            f.has_alpha = true;
            for j in 0..h {
                let s = j * p.a_stride as usize;
                f.a.extend_from_slice(&p.a.read()[s..s + w]);
            }
        }
    }
    f
}

/// Builds a Rust picture from flat planes.
pub fn load(f: &Flat) -> WebPPicture {
    use webp::enc::picture::*;
    let mut p = webp_picture_init();
    p.width = f.w;
    p.height = f.h;
    p.use_argb = f.use_argb as i32;
    p.colorspace = if !f.use_argb && f.has_alpha {
        WEBP_YUV420A
    } else {
        WEBP_YUV420
    };
    assert!(webp_picture_alloc(&mut p));
    let (w, h) = (f.w as usize, f.h as usize);
    let (uw, uh) = (w.div_ceil(2), h.div_ceil(2));
    if f.use_argb {
        for j in 0..h {
            let s = j * p.argb_stride as usize;
            p.argb.write()[s..s + w].copy_from_slice(&f.argb[j * w..(j + 1) * w]);
        }
    } else {
        for j in 0..h {
            let s = j * p.y_stride as usize;
            p.y.write()[s..s + w].copy_from_slice(&f.y[j * w..(j + 1) * w]);
        }
        for j in 0..uh {
            let s = j * p.uv_stride as usize;
            p.u.write()[s..s + uw].copy_from_slice(&f.u[j * uw..(j + 1) * uw]);
            p.v.write()[s..s + uw].copy_from_slice(&f.v[j * uw..(j + 1) * uw]);
        }
        if f.has_alpha {
            for j in 0..h {
                let s = j * p.a_stride as usize;
                p.a.write()[s..s + w].copy_from_slice(&f.a[j * w..(j + 1) * w]);
            }
        }
    }
    p
}
