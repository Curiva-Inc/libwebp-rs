//! Output writers (PAM/PPM/PGM/BMP/TIFF/raw YUV/alpha plane/16-bit PGM): Rust port vs the original C writers,
//! byte for byte, over every colourspace mode, odd sizes and padded strides.
mod imageio_common;
use imageio_common::*;
use webp::dec::buffer::{WebPDecBuffer, WebPRGBABuffer, WebPYUVABuffer};
use webp_difftest::Rng;
use webp_imageio::image_enc::*;
use webp_imageio::oracle::{write, WriterInput};

const FORMATS: [(WebPOutputFileFormat, &str); 8] = [
    (WebPOutputFileFormat::Pam, "PAM"),
    (WebPOutputFileFormat::Ppm, "PPM"),
    (WebPOutputFileFormat::Pgm, "PGM"),
    (WebPOutputFileFormat::Bmp, "BMP"),
    (WebPOutputFileFormat::Tiff, "TIFF"),
    (WebPOutputFileFormat::RawYuv, "RAW_YUV"),
    (WebPOutputFileFormat::AlphaPlaneOnly, "ALPHA_PLANE_ONLY"),
    (WebPOutputFileFormat::Rgba4444, "16bAsPGM"),
];

fn rust_write(fmt: WebPOutputFileFormat, b: &WebPDecBuffer) -> (bool, Vec<u8>) {
    let mut out = Vec::new();
    let ok = match fmt {
        WebPOutputFileFormat::Pam => webp_write_pam(&mut out, b),
        WebPOutputFileFormat::Ppm => webp_write_ppm(&mut out, b),
        WebPOutputFileFormat::Pgm => webp_write_pgm(&mut out, b),
        WebPOutputFileFormat::Bmp => webp_write_bmp(&mut out, b),
        WebPOutputFileFormat::Tiff => webp_write_tiff(&mut out, b),
        WebPOutputFileFormat::RawYuv => webp_write_yuv(&mut out, b),
        WebPOutputFileFormat::AlphaPlaneOnly => webp_write_alpha_plane(&mut out, b),
        WebPOutputFileFormat::Rgba4444 => webp_write_16b_as_pgm(&mut out, b),
        _ => unreachable!(),
    };
    (ok, out)
}

#[test]
fn imageio_writers_bytes() {
    let mut rng = Rng(0xBEEF);
    let mut n = 0usize;
    let mut ok_count = 0usize;
    for &(w, h) in &[
        (1usize, 1usize),
        (2, 1),
        (3, 2),
        (5, 7),
        (8, 8),
        (13, 6),
        (31, 9),
        (64, 3),
    ] {
        for mode in 0..=12i32 {
            for pad in [0usize, 1, 3, 8] {
                for with_a in [true, false] {
                    let (mut rgba, mut y, mut u, mut v, mut a) =
                        (vec![], vec![], vec![], vec![], vec![]);
                    let (mut stride, mut y_stride, mut uv_stride, mut a_stride) = (0, 0, 0, 0);
                    let (uw, uh) = (w.div_ceil(2), h.div_ceil(2));
                    if mode < 11 {
                        stride = w * 4 + pad;
                        rgba = random_bytes(&mut rng, stride * h);
                    } else {
                        y_stride = w + pad;
                        uv_stride = uw + pad;
                        a_stride = w + pad;
                        y = random_bytes(&mut rng, y_stride * h);
                        u = random_bytes(&mut rng, uv_stride * uh);
                        v = random_bytes(&mut rng, uv_stride * uh);
                        if with_a {
                            a = random_bytes(&mut rng, a_stride * h);
                        }
                    }
                    let rbuf = WebPDecBuffer {
                        colorspace: mode,
                        width: w as i32,
                        height: h as i32,
                        is_external_memory: 1,
                        rgba: WebPRGBABuffer {
                            rgba: rgba.clone(),
                            offset: 0,
                            stride: stride as i32,
                            size: rgba.len(),
                        },
                        yuva: WebPYUVABuffer {
                            y: y.clone(),
                            u: u.clone(),
                            v: v.clone(),
                            a: a.clone(),
                            y_stride: y_stride as i32,
                            u_stride: uv_stride as i32,
                            v_stride: uv_stride as i32,
                            a_stride: a_stride as i32,
                            ..Default::default()
                        },
                        private_memory: false,
                    };
                    let cin = WriterInput {
                        colorspace: mode,
                        width: w as i32,
                        height: h as i32,
                        rgba: &rgba,
                        stride: stride as i32,
                        y: &y,
                        y_stride: y_stride as i32,
                        u: &u,
                        v: &v,
                        uv_stride: uv_stride as i32,
                        a: &a,
                        a_stride: a_stride as i32,
                    };
                    for (fmt, name) in FORMATS {
                        // The C `WebPDecBuffer` is a union: an RGBA writer handed a YUV buffer (or vice versa)
                        // reads aliased garbage (UB), so only matching writer/buffer classes are compared.
                        let yuv_writer = matches!(
                            fmt,
                            WebPOutputFileFormat::Pgm
                                | WebPOutputFileFormat::RawYuv
                                | WebPOutputFileFormat::AlphaPlaneOnly
                        );
                        if yuv_writer != (mode >= 11) {
                            continue;
                        }
                        let (cok, cbytes) = write(fmt as i32, &cin);
                        let (rok, rbytes) = rust_write(fmt, &rbuf);
                        assert_eq!(
                            cok, rok,
                            "{name} ok mode={mode} {w}x{h} pad={pad} a={with_a}"
                        );
                        if cok {
                            ok_count += 1;
                            assert_eq!(
                                cbytes, rbytes,
                                "{name} bytes mode={mode} {w}x{h} pad={pad} a={with_a}"
                            );
                        }
                        n += 1;
                    }
                }
            }
        }
    }
    assert!(ok_count > 900, "only {ok_count} successful writes compared");
    eprintln!(
        "imageio_writers_bytes: {n} differential cases matched ({ok_count} with output bytes)"
    );
}
