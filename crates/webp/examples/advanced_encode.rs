//! Encode with explicit settings: presets, per-field tuning, statistics, a progress hook and a custom writer.
//!
//! ```text
//! cargo run --release -p libwebp-rs --example advanced_encode [output.webp]
//! ```

use std::cell::RefCell;
use std::rc::Rc;

use webp::enc::config::{webp_config_lossless_preset, webp_config_preset, webp_validate_config, WebPConfig};
use webp::enc::picture::{webp_picture_init, WebPAuxStats, WebPPicture};
use webp::enc::picture_csp::webp_picture_import_rgb;
use webp::enc::webp::webp_encode;
use webp::types::Preset;

const WIDTH: i32 = 320;
const HEIGHT: i32 = 200;

/// Packed RGB rows: a colour gradient with a grid of sharp lines (hard for a lossy codec).
fn test_image() -> Vec<u8> {
    let mut rgb = Vec::with_capacity((WIDTH * HEIGHT * 3) as usize);
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            if x % 40 == 0 || y % 40 == 0 {
                rgb.extend_from_slice(&[255, 255, 255]);
            } else {
                rgb.extend_from_slice(&[(x * 255 / WIDTH) as u8, (y * 255 / HEIGHT) as u8, 128]);
            }
        }
    }
    rgb
}

/// A picture holding `rgb`. `use_argb` selects the ARGB planes (what lossless wants) over YUV (lossy).
fn picture(rgb: &[u8], use_argb: bool) -> WebPPicture {
    let mut pic = webp_picture_init();
    pic.use_argb = use_argb as i32;
    pic.width = WIDTH;
    pic.height = HEIGHT;
    assert!(webp_picture_import_rgb(&mut pic, rgb, WIDTH * 3), "import: {:?}", pic.error_code);
    pic
}

/// Runs the encoder and returns the file and the statistics.
fn encode(config: &WebPConfig, rgb: &[u8]) -> (Vec<u8>, WebPAuxStats) {
    assert!(webp_validate_config(config), "invalid configuration");
    let mut pic = picture(rgb, config.lossless != 0);
    pic.stats = Some(WebPAuxStats::default()); // ask for statistics
    let writer = pic.set_memory_writer(); // collect the output in memory
    if !webp_encode(config, &mut pic) {
        panic!("encode failed: {:?}", pic.error_code);
    }
    let bytes = writer.borrow().bytes().to_vec();
    (bytes, pic.stats.expect("stats"))
}

fn main() {
    let rgb = test_image();
    println!("{WIDTH}x{HEIGHT}, {} raw bytes", rgb.len());

    // 1. A preset is the starting point; fields can then be changed one by one.
    let mut config = WebPConfig::zeroed();
    assert!(webp_config_preset(&mut config, Preset::Drawing, 80.0));
    config.method = 6; // 0 = fastest, 6 = smallest file
    config.use_sharp_yuv = 1; // better colour edges, slower
    let (drawing, stats) = encode(&config, &rgb);
    println!("lossy, drawing preset q80 m6: {} bytes, PSNR {:.2} dB", drawing.len(), stats.psnr[3]);

    // 2. The same picture across qualities.
    for quality in [25.0f32, 50.0, 75.0, 95.0] {
        let config = WebPConfig { quality, ..Default::default() };
        let (bytes, stats) = encode(&config, &rgb);
        println!("lossy, q{quality:<3}: {:>6} bytes, PSNR {:.2} dB", bytes.len(), stats.psnr[3]);
    }

    // 3. A size target instead of a quality: the encoder searches for the quality that fits.
    // The search needs several passes.
    let config = WebPConfig { target_size: 3000, pass: 6, ..Default::default() };
    let (bytes, _) = encode(&config, &rgb);
    println!("lossy, target 3000 bytes: {} bytes", bytes.len());

    // 4. Lossless, from fastest (0) to smallest (9), and near-lossless.
    for level in [0, 6, 9] {
        let mut config = WebPConfig::default();
        assert!(webp_config_lossless_preset(&mut config, level));
        let (bytes, _) = encode(&config, &rgb);
        println!("lossless, level {level}: {} bytes", bytes.len());
    }
    // near_lossless: 100 = off; lower values adjust pixels slightly so that they compress better.
    let config = WebPConfig { lossless: 1, near_lossless: 60, ..Default::default() };
    println!("near-lossless 60: {} bytes", encode(&config, &rgb).0.len());

    // 5. A progress hook (return false to abort) and a writer of your own: any `FnMut(&[u8]) -> bool`.
    let mut pic = picture(&rgb, false);
    let steps = Rc::new(RefCell::new(0));
    let steps2 = Rc::clone(&steps);
    pic.progress_hook = Some(Rc::new(RefCell::new(move |_percent: i32| {
        *steps2.borrow_mut() += 1;
        true
    })));
    let out = Rc::new(RefCell::new(Vec::new()));
    let out2 = Rc::clone(&out);
    pic.writer = Some(Rc::new(RefCell::new(move |chunk: &[u8]| {
        out2.borrow_mut().extend_from_slice(chunk);
        true
    })));
    assert!(webp_encode(&WebPConfig::default(), &mut pic), "encode failed: {:?}", pic.error_code);
    println!("custom writer got {} bytes, progress hook ran {} times", out.borrow().len(), steps.borrow());

    if let Some(path) = std::env::args().nth(1) {
        std::fs::write(&path, &drawing).expect("write");
        println!("wrote {path}");
    }
}
