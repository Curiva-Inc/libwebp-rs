// Port of extras/get_disto.c.
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! `get_disto`: PSNR/SSIM distortion between two images, optionally saving the difference map.

use crate::util::{read_file, write_file};
use crate::{err, out, Ctx};
use webp::enc::picture::{
    webp_encode_lossless_bgra, webp_picture_free, webp_picture_init, WebPPicture,
};
use webp::enc::picture_psnr::webp_picture_distortion;
use webp::enc::picture_tools::webp_blend_alpha;
use webp_imageio::image_dec::{webp_get_enabled_input_file_formats, webp_read_image};

// C: get_disto.c:ReadPicture. Returns the file size, 0 on failure.
fn read_picture(ctx: &mut Ctx, filename: &str, pic: &mut WebPPicture, keep_alpha: bool) -> usize {
    let mut ok = false;
    let mut size = 0;
    if let Some(data) = read_file(ctx, filename) {
        ctx.sync();
        size = data.len();
        ok = webp_read_image(&data, pic, keep_alpha, true, None);
    }
    if !ok {
        err!(ctx, "Error! Could not process file {}\n", filename);
    }
    if ok {
        size
    } else {
        0
    }
}

// The C code views the ARGB buffer as bytes (little endian): channel `n` of pixel (x, y) is byte `n` of the u32.
fn get_ch(p: &[u32], idx: usize, n: u32) -> i32 {
    ((p[idx] >> (8 * n)) & 0xff) as i32
}
fn set_ch(p: &mut [u32], idx: usize, n: u32, v: u8) {
    p[idx] = (p[idx] & !(0xff << (8 * n))) | ((v as u32) << (8 * n));
}

// C: get_disto.c:RescalePlane
fn rescale_plane(plane: &mut [u32], n: u32, width: i32, height: i32, stride: i32, max: i32) {
    let factor: u32 = if max > 0 {
        (255u32 << 16) / max as u32
    } else {
        0
    };
    for y in 0..height as usize {
        for x in 0..width as usize {
            let i = y * stride as usize + x;
            let diff = (get_ch(plane, i, n) as u32)
                .wrapping_mul(factor)
                .wrapping_add(1 << 15)
                >> 16;
            set_ch(plane, i, n, diff as u8);
        }
    }
}

// C: get_disto.c:DiffScaleChannel
fn diff_scale_channel(
    src1: &mut [u32],
    src2: &[u32],
    n: u32,
    stride: i32,
    w: i32,
    h: i32,
    do_scaling: bool,
) -> i32 {
    let mut max = 0;
    for y in 0..h as usize {
        for x in 0..w as usize {
            let i = y * stride as usize + x;
            let diff = (get_ch(src1, i, n) - get_ch(src2, i, n)).abs();
            if diff > max {
                max = diff;
            }
            set_ch(src1, i, n, diff as u8);
        }
    }
    if do_scaling {
        rescale_plane(src1, n, w, h, stride, max);
    }
    max
}

const SSIM_KERNEL: i32 = 3;
const K_WEIGHT: [u32; 7] = [1, 2, 3, 4, 3, 2, 1];

#[derive(Default)]
struct DistoStats {
    w: u32,
    xm: u32,
    ym: u32,
    xxm: u32,
    xym: u32,
    yym: u32,
}

// C: get_disto.c:SSIMCalculation
fn ssim_calculation(stats: &DistoStats) -> f64 {
    let n = stats.w;
    let w2 = n.wrapping_mul(n);
    let c1 = 20u32.wrapping_mul(w2);
    let c2 = 60u32.wrapping_mul(w2);
    let c3 = 8u32.wrapping_mul(8).wrapping_mul(w2);
    let xmxm = stats.xm as u64 * stats.xm as u64;
    let ymym = stats.ym as u64 * stats.ym as u64;
    if xmxm.wrapping_add(ymym) >= c3 as u64 {
        let xmym = (stats.xm as i64).wrapping_mul(stats.ym as i64);
        let sxy = (stats.xym as i64).wrapping_mul(n as i64).wrapping_sub(xmym);
        let sxx = (stats.xxm as u64).wrapping_mul(n as u64).wrapping_sub(xmxm);
        let syy = (stats.yym as u64).wrapping_mul(n as u64).wrapping_sub(ymym);
        let num_s = (2u64
            .wrapping_mul(if sxy < 0 { 0 } else { sxy as u64 })
            .wrapping_add(c2 as u64))
            >> 8;
        let den_s = sxx.wrapping_add(syy).wrapping_add(c2 as u64) >> 8;
        let fnum = ((2i64.wrapping_mul(xmym).wrapping_add(c1 as i64)) as u64).wrapping_mul(num_s);
        let fden = xmxm
            .wrapping_add(ymym)
            .wrapping_add(c1 as u64)
            .wrapping_mul(den_s);
        return fnum as f64 / fden as f64;
    }
    1.
}

// C: get_disto.c:SSIMGetClipped
fn ssim_get_clipped(src1: &[u8], src2: &[u8], xo: i32, yo: i32, w: i32, h: i32) -> f64 {
    let mut stats = DistoStats::default();
    let ymin = (yo - SSIM_KERNEL).max(0);
    let ymax = (yo + SSIM_KERNEL).min(h - 1);
    let xmin = (xo - SSIM_KERNEL).max(0);
    let xmax = (xo + SSIM_KERNEL).min(w - 1);
    for y in ymin..=ymax {
        for x in xmin..=xmax {
            let wt = K_WEIGHT[(SSIM_KERNEL + x - xo) as usize]
                * K_WEIGHT[(SSIM_KERNEL + y - yo) as usize];
            let s1 = src1[(y * w + x) as usize] as u32;
            let s2 = src2[(y * w + x) as usize] as u32;
            stats.w = stats.w.wrapping_add(wt);
            stats.xm = stats.xm.wrapping_add(wt.wrapping_mul(s1));
            stats.ym = stats.ym.wrapping_add(wt.wrapping_mul(s2));
            stats.xxm = stats.xxm.wrapping_add(wt.wrapping_mul(s1).wrapping_mul(s1));
            stats.xym = stats.xym.wrapping_add(wt.wrapping_mul(s1).wrapping_mul(s2));
            stats.yym = stats.yym.wrapping_add(wt.wrapping_mul(s2).wrapping_mul(s2));
        }
    }
    ssim_calculation(&stats)
}

// C: get_disto.c:SSIMScaleChannel
fn ssim_scale_channel(
    src1: &mut [u32],
    src2: &[u32],
    n: u32,
    stride: i32,
    w: i32,
    h: i32,
    do_scaling: bool,
) -> i32 {
    let mut max = 0;
    let mut plane1 = vec![0u8; (w * h) as usize];
    let mut plane2 = vec![0u8; (w * h) as usize];
    for y in 0..h {
        for x in 0..w {
            plane1[(x + y * w) as usize] = get_ch(src1, (y * stride + x) as usize, n) as u8;
            plane2[(x + y * w) as usize] = get_ch(src2, (y * stride + x) as usize, n) as u8;
        }
    }
    for y in 0..h {
        for x in 0..w {
            let ssim = ssim_get_clipped(&plane1, &plane2, x, y, w, h);
            let mut diff = (255. * (1. - ssim)) as i32;
            if diff < 0 {
                diff = 0;
            } else if diff > max {
                max = diff;
            }
            set_ch(
                src1,
                (y * stride + x) as usize,
                n,
                if diff > 255 { 255 } else { diff as u8 },
            );
        }
    }
    if do_scaling {
        rescale_plane(src1, n, w, h, stride, max);
    }
    max
}

// C: get_disto.c:ConvertToGray
fn convert_to_gray(pic: &mut WebPPicture) {
    let mut pargb = pic.argb.write();
    for y in 0..pic.height as usize {
        for x in 0..pic.width as usize {
            let i = y * pic.argb_stride as usize + x;
            let argb = pargb[i];
            let r = ((argb >> 16) & 0xff) as f64;
            let g = ((argb >> 8) & 0xff) as f64;
            let b = (argb & 0xff) as f64;
            let yy = (0.2126 * r + 0.7152 * g + 0.0722 * b + 0.5) as u32;
            pargb[i] = (argb & 0xff00_0000) | yy.wrapping_mul(0x010101);
        }
    }
}

fn help(ctx: &mut Ctx) {
    err!(
        ctx,
        "{}\nSupported input formats:\n  {}\n",
        include_str!("help/get_disto.txt"),
        webp_get_enabled_input_file_formats()
    );
}

/// C: get_disto.c:main.
pub fn main(ctx: &mut Ctx, argv: &[String]) -> i32 {
    let mut pic1 = webp_picture_init();
    let mut pic2 = webp_picture_init();
    let mut ret = 1;
    let (mut exact, mut type_, mut show_help, mut keep_alpha, mut scale, mut use_gray) =
        (false, 0, false, false, false, false);
    let (mut name1, mut name2, mut output): (Option<&str>, Option<&str>, Option<&str>) =
        (None, None, None);

    'end: {
        let mut c = 0;
        while c < argv.len() {
            let a = argv[c].as_str();
            match a {
                "-ssim" => type_ = 1,
                "-psnr" => type_ = 0,
                "-alpha" => keep_alpha = true,
                "-exact" => exact = true,
                "-scale" => scale = true,
                "-gray" => use_gray = true,
                "-h" => {
                    show_help = true;
                    ret = 0;
                }
                "-o" => {
                    c += 1;
                    if c == argv.len() {
                        // C reads argv[c - 1] after the increment.
                        err!(ctx, "missing file name after {} option.\n", argv[c - 1]);
                        break 'end;
                    }
                    output = Some(argv[c].as_str());
                }
                _ => {
                    if name1.is_none() {
                        name1 = Some(a);
                    } else {
                        name2 = Some(a);
                    }
                }
            }
            c += 1;
        }
        let (Some(n1), Some(n2)) = (name1, name2) else {
            if !show_help {
                err!(ctx, "Error: missing arguments.\n");
            }
            help(ctx);
            break 'end;
        };
        if show_help {
            help(ctx);
            break 'end;
        }
        let size1 = read_picture(ctx, n1, &mut pic1, true);
        let size2 = read_picture(ctx, n2, &mut pic2, true);
        if size1 == 0 || size2 == 0 {
            break 'end;
        }
        if !keep_alpha {
            webp_blend_alpha(&mut pic1, 0);
            webp_blend_alpha(&mut pic2, 0);
        }
        let Some(disto) = webp_picture_distortion(&pic1, &pic2, type_) else {
            err!(ctx, "Error while computing the distortion.\n");
            break 'end;
        };
        out!(
            ctx,
            "{} {:.2}    {:.2} {:.2} {:.2} {:.2} [ {:.2} bpp ]\n",
            size1 as u32,
            disto[4] as f64,
            disto[0] as f64,
            disto[1] as f64,
            disto[2] as f64,
            disto[3] as f64,
            (8.0f32 * size1 as f32 / pic1.width as f32 / pic1.height as f32) as f64
        );
        if exact && disto[4] < 99.0 {
            err!(
                ctx,
                "Pictures do not match (distortion: {:.2}).\n",
                disto[4] as f64
            );
            break 'end;
        }
        if let Some(o) = output {
            if pic1.use_argb != pic2.use_argb {
                err!(
                    ctx,
                    "Pictures are not in the same argb format. Can't save the difference map.\n"
                );
                break 'end;
            }
            if pic1.use_argb != 0 {
                err!(ctx, "max differences per channel: ");
                let (w, h, stride) = (pic1.width, pic1.height, pic1.argb_stride);
                for n in 0..3u32 {
                    let range = if type_ == 1 {
                        ssim_scale_channel(
                            &mut pic1.argb.write(),
                            &pic2.argb.read(),
                            n,
                            stride,
                            w,
                            h,
                            scale,
                        )
                    } else {
                        diff_scale_channel(
                            &mut pic1.argb.write(),
                            &pic2.argb.read(),
                            n,
                            stride,
                            w,
                            h,
                            scale,
                        )
                    };
                    if range < 0 {
                        err!(ctx, "\nError computing diff map\n");
                    }
                    err!(ctx, "[{}]", range);
                }
                err!(ctx, "\n");
                if use_gray {
                    convert_to_gray(&mut pic1);
                }
            } else {
                err!(ctx, "Can only compute the difference map in ARGB format.\n");
                break 'end;
            }
            let bytes: Vec<u8> = pic1
                .argb
                .read()
                .iter()
                .flat_map(|v| v.to_le_bytes())
                .collect();
            let Some(data) =
                webp_encode_lossless_bgra(&bytes, pic1.width, pic1.height, pic1.argb_stride * 4)
            else {
                err!(ctx, "Error during lossless encoding.\n");
                break 'end;
            };
            let ok = write_file(ctx, o, &data);
            ret = if ok { 0 } else { 1 };
            if !ok {
                break 'end;
            }
        }
        ret = 0;
    }
    webp_picture_free(&mut pic1);
    webp_picture_free(&mut pic2);
    ret
}
