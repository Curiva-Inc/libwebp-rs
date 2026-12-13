#![allow(dead_code)]
use webp::enc::picture::WebPPicture;
use webp_difftest::Rng;
use webp_imageio::image_dec::webp_read_image;
use webp_imageio::metadata::Metadata;
use webp_imageio::oracle::CImage;

/// Runs the Rust reader (`WebPReadImage`) and flattens the result like `oracle::read_image` does.
pub fn rust_read(data: &[u8], keep_alpha: bool, use_argb: bool, want_meta: bool) -> Option<CImage> {
    let mut pic = webp::enc::picture::webp_picture_init();
    let mut meta = Metadata::default();
    let ok = webp_read_image(data, &mut pic, keep_alpha, use_argb, if want_meta { Some(&mut meta) } else { None });
    if !ok {
        return None;
    }
    Some(flatten(&pic, &meta))
}

pub fn flatten(pic: &WebPPicture, meta: &Metadata) -> CImage {
    let (w, h) = (pic.width as usize, pic.height as usize);
    let mut img = CImage {
        width: pic.width, height: pic.height, use_argb: pic.use_argb != 0, colorspace: pic.colorspace,
        argb: vec![], y: vec![], u: vec![], v: vec![], a: vec![],
        exif: meta.exif.bytes.clone(), iccp: meta.iccp.bytes.clone(), xmp: meta.xmp.bytes.clone(),
    };
    if pic.use_argb != 0 {
        for y in 0..h {
            img.argb.extend_from_slice(&pic.argb[y * pic.argb_stride as usize..][..w]);
        }
    } else {
        let (uw, uh) = ((w + 1) / 2, (h + 1) / 2);
        for y in 0..h {
            img.y.extend_from_slice(&pic.y[y * pic.y_stride as usize..][..w]);
        }
        for y in 0..uh {
            img.u.extend_from_slice(&pic.u[y * pic.uv_stride as usize..][..uw]);
            img.v.extend_from_slice(&pic.v[y * pic.uv_stride as usize..][..uw]);
        }
        if !pic.a.is_empty() {
            for y in 0..h {
                img.a.extend_from_slice(&pic.a[y * pic.a_stride as usize..][..w]);
            }
        }
    }
    img
}

/// Compare the two readers on `data` for all (keep_alpha, use_argb) combinations. Returns the number of cases
/// compared; panics with `what` on the first mismatch.
pub fn compare_readers(what: &str, data: &[u8]) -> usize {
    let mut n = 0;
    for keep_alpha in [false, true] {
        for use_argb in [false, true] {
            let c = webp_imageio::oracle::read_image(data, keep_alpha, use_argb, true);
            let r = rust_read(data, keep_alpha, use_argb, true);
            assert_eq!(c, r, "{what}: keep_alpha={keep_alpha} use_argb={use_argb}");
            n += 1;
        }
    }
    n
}

pub fn random_bytes(rng: &mut Rng, n: usize) -> Vec<u8> {
    (0..n).map(|_| rng.byte()).collect()
}
