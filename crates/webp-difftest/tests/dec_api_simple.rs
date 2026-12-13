//! Simple API (`decode_rgba`, `decode_bgr`, `decode_yuv`, `decode_*_into`, ...) against `WebPDecode` through the
//! oracle facade (default options; external memory for the `_into` variants).
use webp::dec::buffer::*;
use webp::dec::webp::*;
use webp_difftest::corpus;
use webp_oracle as oracle;

fn pack_rgb(img: &DecodedImage, bpp: usize) -> Vec<u8> {
    let mut v = Vec::new();
    for y in 0..img.height as usize {
        let s = y * img.stride as usize;
        v.extend_from_slice(&img.data[s..s + img.width as usize * bpp]);
    }
    v
}

#[test]
fn dec_api_simple_api_matches_oracle() {
    let mut n = 0;
    for (name, data) in corpus(89) {
        type TypeFn = (i32, usize, fn(&[u8]) -> Option<DecodedImage>);
        let type_fns: [TypeFn; 5] = [
            (MODE_RGB, 3, decode_rgb),
            (MODE_RGBA, 4, decode_rgba),
            (MODE_ARGB, 4, decode_argb),
            (MODE_BGR, 3, decode_bgr),
            (MODE_BGRA, 4, decode_bgra),
        ];
        for (mode, bpp, f) in type_fns {
            let o = oracle::decode(&data, mode, &[]);
            let m = f(&data);
            assert_eq!(m.is_some(), o.status == 0, "{name} mode {mode}");
            if let Some(img) = m {
                assert_eq!((img.width, img.height), (o.width, o.height));
                assert_eq!(pack_rgb(&img, bpp), o.bytes, "{name} mode {mode}");
                // _into with a padded stride
                let extra = 7usize;
                let stride = img.width as usize * bpp + extra;
                let mut buf = vec![0u8; stride * img.height as usize];
                let into: fn(&[u8], &mut [u8], i32) -> bool = match mode {
                    MODE_RGB => decode_rgb_into,
                    MODE_RGBA => decode_rgba_into,
                    MODE_ARGB => decode_argb_into,
                    MODE_BGR => decode_bgr_into,
                    _ => decode_bgra_into,
                };
                assert!(into(&data, &mut buf, stride as i32), "{name} into {mode}");
                let mut packed = Vec::new();
                for y in 0..img.height as usize {
                    packed.extend_from_slice(&buf[y * stride..y * stride + img.width as usize * bpp]);
                }
                assert_eq!(packed, o.bytes, "{name} into mode {mode}");
                n += 1;
            }
            n += 1;
        }
        let o = oracle::decode(&data, MODE_YUV, &[]);
        let m = decode_yuv(&data);
        assert_eq!(m.is_some(), o.status == 0, "{name} yuv");
        if let Some(y) = m {
            let (w, h) = (y.width as usize, y.height as usize);
            let (uw, uh) = (w.div_ceil(2), h.div_ceil(2));
            let mut v = Vec::new();
            for r in 0..h {
                v.extend_from_slice(&y.y[r * y.stride as usize..][..w]);
            }
            for r in 0..uh {
                v.extend_from_slice(&y.u[r * y.uv_stride as usize..][..uw]);
            }
            for r in 0..uh {
                v.extend_from_slice(&y.v[r * y.uv_stride as usize..][..uw]);
            }
            assert_eq!(v, o.bytes, "{name} yuv");
            let (mut yb, mut ub, mut vb) = (vec![0u8; w * h], vec![0u8; uw * uh], vec![0u8; uw * uh]);
            assert!(decode_yuv_into(&data, &mut yb, w as i32, &mut ub, uw as i32, &mut vb, uw as i32));
            assert_eq!([&yb[..], &ub[..], &vb[..]].concat(), o.bytes, "{name} yuv into");
            n += 2;
        }
    }
    eprintln!("dec_api_simple: {n} differential cases matched");
    assert!(n > 100);
}
