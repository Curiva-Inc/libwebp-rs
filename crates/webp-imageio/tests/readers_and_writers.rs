//! Self-contained tests that need no C oracle: TIFF reader (functional; libtiff is not available on the
//! build host), PNG writer round trip (pixels compared by decoding), dispatch and file helpers.
use std::io::Cursor;
use webp::dec::buffer::{WebPDecBuffer, WebPRGBABuffer, MODE_RGB, MODE_RGBA};
use webp::enc::picture::webp_picture_init;
use webp_imageio::image_dec::{
    webp_get_image_reader, webp_guess_image_type, webp_read_image, WebPInputFileFormat,
};
use webp_imageio::image_enc::{webp_save_image, webp_write_png, WebPOutputFileFormat};
use webp_imageio::imageio_util::{img_io_util_read_file, img_io_util_write_file};
use webp_imageio::metadata::Metadata;
use webp_imageio::tiffdec::{read_tiff, read_tiff_dimensions};

fn rng_bytes(n: usize, mut s: u64) -> Vec<u8> {
    (0..n)
        .map(|_| {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            (s >> 24) as u8
        })
        .collect()
}

fn argb_to_rgba(pic: &webp::enc::picture::WebPPicture) -> Vec<u8> {
    let mut v = Vec::new();
    for y in 0..pic.height as usize {
        for x in 0..pic.width as usize {
            let p = pic.argb.read()[y * pic.argb_stride as usize + x];
            v.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, p as u8, (p >> 24) as u8]);
        }
    }
    v
}

fn read(data: &[u8], keep_alpha: bool) -> Option<(i32, i32, Vec<u8>, Metadata)> {
    let mut pic = webp_picture_init();
    let mut meta = Metadata::default();
    if !webp_read_image(data, &mut pic, keep_alpha, true, Some(&mut meta)) {
        return None;
    }
    Some((pic.width, pic.height, argb_to_rgba(&pic), meta))
}

#[test]
fn tiff_reader_layouts() {
    use tiff::encoder::{colortype, TiffEncoder};
    for (w, h) in [(1u32, 1u32), (3, 2), (17, 9), (40, 33)] {
        let n = (w * h) as usize;
        // Gray 8
        let g = rng_bytes(n, 1 + n as u64);
        let mut buf = Cursor::new(Vec::new());
        TiffEncoder::new(&mut buf)
            .unwrap()
            .write_image::<colortype::Gray8>(w, h, &g)
            .unwrap();
        let (rw, rh, px, _) = read(buf.get_ref(), true).expect("gray8");
        assert_eq!((rw as u32, rh as u32), (w, h));
        for i in 0..n {
            assert_eq!(&px[i * 4..i * 4 + 4], &[g[i], g[i], g[i], 255]);
        }
        // RGB 8
        let c = rng_bytes(n * 3, 7 + n as u64);
        let mut buf = Cursor::new(Vec::new());
        TiffEncoder::new(&mut buf)
            .unwrap()
            .write_image::<colortype::RGB8>(w, h, &c)
            .unwrap();
        let (_, _, px, _) = read(buf.get_ref(), true).expect("rgb8");
        for i in 0..n {
            assert_eq!(
                &px[i * 4..i * 4 + 4],
                &[c[i * 3], c[i * 3 + 1], c[i * 3 + 2], 255]
            );
        }
        assert_eq!(
            read_tiff_dimensions(buf.get_ref()),
            Some((w as i32, h as i32))
        );
        // Gray 16 -> high byte
        let g16: Vec<u16> = rng_bytes(n * 2, 3)
            .chunks(2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
            .collect();
        let mut buf = Cursor::new(Vec::new());
        TiffEncoder::new(&mut buf)
            .unwrap()
            .write_image::<colortype::Gray16>(w, h, &g16)
            .unwrap();
        let (_, _, px, _) = read(buf.get_ref(), true).expect("gray16");
        for i in 0..n {
            let v = (g16[i] >> 8) as u8;
            assert_eq!(&px[i * 4..i * 4 + 4], &[v, v, v, 255]);
        }
    }
    // Not a TIFF / truncated.
    assert!(read(b"II*\0garbagegarbage", true).is_none());
    let mut pic = webp_picture_init();
    assert!(!read_tiff(b"II", &mut pic, true, None));
}

#[test]
fn png_writer_round_trip() {
    for (w, h, mode, pad) in [
        (1usize, 1usize, MODE_RGB, 0usize),
        (5, 3, MODE_RGBA, 0),
        (17, 9, MODE_RGB, 5),
        (8, 8, MODE_RGBA, 3),
    ] {
        let bpp = if mode == MODE_RGBA { 4 } else { 3 };
        let stride = w * bpp + pad;
        let rgba = rng_bytes(stride * h, (w * h) as u64 + 11);
        let buf = WebPDecBuffer {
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
            ..Default::default()
        };
        let mut out = Vec::new();
        assert!(webp_write_png(&mut out, &buf));
        let mut dec = png::Decoder::new(Cursor::new(&out[..]))
            .read_info()
            .unwrap();
        let mut px = vec![0u8; dec.output_buffer_size().unwrap()];
        let info = dec.next_frame(&mut px).unwrap();
        assert_eq!((info.width as usize, info.height as usize), (w, h));
        assert_eq!(
            info.color_type,
            if bpp == 4 {
                png::ColorType::Rgba
            } else {
                png::ColorType::Rgb
            }
        );
        for y in 0..h {
            assert_eq!(
                &px[y * w * bpp..(y + 1) * w * bpp],
                &rgba[y * stride..y * stride + w * bpp],
                "row {y}"
            );
        }
        // and the C reader path (our PNG reader) gets the same pixels back
        let (rw, rh, back, _) = read(&out, true).unwrap();
        assert_eq!((rw as usize, rh as usize), (w, h));
        for y in 0..h {
            for x in 0..w {
                let a = if bpp == 4 {
                    rgba[y * stride + x * 4 + 3]
                } else {
                    255
                };
                assert_eq!(back[(y * w + x) * 4 + 3], a);
                if a != 0 {
                    // import to ARGB keeps RGB only for non-transparent pixels in some paths; compare opaque ones
                    assert_eq!(
                        &back[(y * w + x) * 4..(y * w + x) * 4 + 3],
                        &rgba[y * stride + x * bpp..y * stride + x * bpp + 3]
                    );
                }
            }
        }
    }
}

#[test]
fn dispatch_and_files() {
    assert_eq!(
        webp_guess_image_type(b"P6\n1 1\n255\n\0\0\0"),
        WebPInputFileFormat::Pnm
    );
    assert_eq!(
        webp_guess_image_type(b"short"),
        WebPInputFileFormat::Unsupported
    );
    let mut pic = webp_picture_init();
    let r = webp_get_image_reader(WebPInputFileFormat::Unsupported);
    assert!(!r(b"x", &mut pic, true, None));
    let dir = std::env::temp_dir().join(format!("webp-imageio-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let f = dir.join("a.bin");
    let name = f.to_str().unwrap();
    assert!(img_io_util_write_file(Some(name), b"hello"));
    assert_eq!(
        img_io_util_read_file(Some(name)).as_deref(),
        Some(&b"hello"[..])
    );
    assert!(img_io_util_read_file(Some(dir.join("missing").to_str().unwrap())).is_none());
    // WebPSaveImage: PPM and BMP files
    let buf = WebPDecBuffer {
        colorspace: MODE_RGB,
        width: 2,
        height: 1,
        is_external_memory: 1,
        rgba: WebPRGBABuffer {
            rgba: vec![1, 2, 3, 4, 5, 6],
            offset: 0,
            stride: 6,
            size: 6,
        },
        ..Default::default()
    };
    let ppm = dir.join("a.ppm");
    assert!(webp_save_image(
        &buf,
        WebPOutputFileFormat::Ppm,
        ppm.to_str().unwrap()
    ));
    assert_eq!(
        std::fs::read(&ppm).unwrap(),
        b"P6\n2 1\n255\n\x01\x02\x03\x04\x05\x06"
    );
    assert!(!webp_save_image(
        &buf,
        WebPOutputFileFormat::Ppm,
        dir.join("no/such/dir/x").to_str().unwrap()
    ));
    let _ = std::fs::remove_dir_all(&dir);
}
