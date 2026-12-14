//! Rust ports of upstream tests that use libwebp's internal DSP / utils entry points and so cannot link against the
//! public C API: tests/test_lossless_transforms.cc, tests/test_lossless_enc_dsp.cc and tests/test_filters.cc.
//!
//! Same inputs and assertions as the C++ tests. Differences forced by the port:
//!
//! * the C tests are parameterised over `kCPUInfos` (VP8GetCPUInfo variants); the port has one runtime switch, so
//!   each test runs twice: SIMD disabled (scalar) and SIMD forced (every SIMD implementation the host supports);
//! * `absl::BitGen` is replaced by a small deterministic generator (same ranges, different values);
//! * C pointers/NULLs become slices/`Option`s; the NULL-argument cases of the quantize/dequantize bounds test become
//!   empty slices.

use webp::dsp::cpu::{with_simd_disabled, with_simd_forced};
use webp::dsp::filters::{
    webp_filter, webp_unfilter_in_place, WEBP_FILTER_LAST, WEBP_FILTER_NONE,
};
use webp::dsp::lossless::{vp8l_convert_from_bgra, vp8l_inverse_transform, Transform};
use webp::dsp::lossless_enc::{vp8l_add_vector, vp8l_add_vector_eq};
use webp::types::{
    CspMode, COLOR_INDEXING_TRANSFORM, CROSS_COLOR_TRANSFORM, SUBTRACT_GREEN_TRANSFORM,
};
use webp::utils::quant_levels::quantize_levels;
use webp::utils::quant_levels_dec::webp_dequantize_levels;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        // xorshift64*
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11
    }
    /// Uniform in [lo, hi).
    fn uniform(&mut self, lo: u64, hi: u64) -> u64 {
        lo + self.next() % (hi - lo)
    }
}

/// Runs `f` once per "CPU variant": scalar, then SIMD.
fn for_each_cpu(f: impl Fn(&str)) {
    with_simd_disabled(|| f("scalar"));
    with_simd_forced(|| f("simd"));
}

// ---------------------------------------------------------------------------------------------------------------
// test_lossless_transforms.cc

fn transform_and_compare(t: &Transform, row_start: usize, row_end: usize, data_in: &[u32], data_out: &mut [u32], expected: &[u32]) {
    vp8l_inverse_transform(t, row_start, row_end, data_in, data_out, 0);
    let num_pix = (t.xsize * t.ysize) as usize;
    for i in 0..num_pix {
        assert_eq!(expected[i], data_out[i], "Transform: {}", t.ttype);
    }
}

fn do_inverse_transform_test(t: &Transform, in_data: &[u32], row_interm: usize, expected: &[u32]) {
    let mut data = vec![0u32; in_data.len()];
    // Transform full image in one go.
    transform_and_compare(t, 0, t.ysize as usize, in_data, &mut data, expected);
    // Transform image in two steps.
    // Step 1: Transform rows 0 to row_interm.
    let xsize = t.xsize as usize;
    vp8l_inverse_transform(t, 0, row_interm, in_data, &mut data, 0);
    // Step 2: Transform rows row_interm to ysize - 1.
    vp8l_inverse_transform(t, row_interm, t.ysize as usize, &in_data[row_interm * xsize..], &mut data, row_interm * xsize);
    let num_pix = (t.xsize * t.ysize) as usize;
    for i in 0..num_pix {
        assert_eq!(expected[i], data[i], "Transform: {}", t.ttype);
    }
}

#[test]
fn transform_add_green_to_blue_and_red() {
    for_each_cpu(|cpu| {
        let in_data = [0xffbe7c16u32, 0xf033cc67, 0x011e7aa4, 0x10d84a0d, 0x2466669a, 0x7f006400];
        let expected = [0xff3a7c92u32, 0xf0ffcc33, 0x01987a1e, 0x10224a57, 0x24cc6600, 0x7f646464];
        let t = Transform { ttype: SUBTRACT_GREEN_TRANSFORM, bits: 0, xsize: 2, ysize: 3, data: &[] };
        let _ = cpu;
        do_inverse_transform_test(&t, &in_data, 2, &expected);
    });
}

#[test]
fn transform_color_space_inverse_transform() {
    for_each_cpu(|_| {
        let tdata = [0xff010203u32, 0xff040506];
        let in_data = [
            0xff563412u32, 0xaa77aa9f, 0xbbcd24ff, 0x001278ab, 0xcc995511, 0xff563412, 0xaa77aa9f, 0xbbcd24ff, 0x001278ab,
            0xcc995511,
        ];
        let expected = [
            0xff5a3417u32, 0xaa6eaa9c, 0xbbd024ff, 0x001d78b2, 0xcca85513, 0xff5a3417, 0xaa6eaa9c, 0xbbd024ff, 0x001d78b2,
            0xcca85513,
        ];
        let t = Transform { ttype: CROSS_COLOR_TRANSFORM, bits: 2, xsize: 5, ysize: 2, data: &tdata };
        do_inverse_transform_test(&t, &in_data, 1, &expected);
    });
}

#[test]
fn transform_color_indexing_inverse() {
    for_each_cpu(|_| {
        let mut rnd = Rng(0x1234_5678_9abc_def1);
        let num_colors = rnd.uniform(1, 256) as usize;
        let xsize = rnd.uniform(1, 500) as i32;
        let ysize = rnd.uniform(2, 500) as i32;
        // Fill up some random data (0x7fffffff is the max limit for rnd()).
        let tdata: Vec<u32> = (0..num_colors).map(|_| rnd.uniform(0, 0x7fff_ffff) as u32).collect();
        let n = (xsize * ysize) as usize;
        let in_data: Vec<u32> = (0..n).map(|_| (rnd.uniform(0, num_colors as u64) as u32) << 8).collect();
        let expected: Vec<u32> = in_data.iter().map(|&p| tdata[((p >> 8) & 0xff) as usize]).collect();
        let row_interm = 1 + rnd.uniform(0, (ysize - 1) as u64) as usize;
        let t = Transform { ttype: COLOR_INDEXING_TRANSFORM, bits: 0, xsize, ysize, data: &tdata };
        do_inverse_transform_test(&t, &in_data, row_interm, &expected);
    });
}

fn check_rgb_data(expected: &[u8], actual: &[u8], bpp: usize, count: usize) {
    for i in 0..count {
        assert_eq!(expected, &actual[i * bpp..(i + 1) * bpp], "index: {i}");
    }
}

#[test]
fn transform_bgra_to_others() {
    for_each_cpu(|_| {
        const NUM_PIX: usize = 10;
        let bgra = [0xff995511u32; NUM_PIX];
        let mut out = [0u8; 4 * NUM_PIX];
        for (mode, bpp, expected) in [
            (CspMode::Rgb, 3, &[0x99u8, 0x55, 0x11][..]),
            (CspMode::Rgba, 4, &[0x99, 0x55, 0x11, 0xff][..]),
            (CspMode::Bgr, 3, &[0x11, 0x55, 0x99][..]),
            (CspMode::Bgra, 4, &[0x11, 0x55, 0x99, 0xff][..]),
            (CspMode::Argb, 4, &[0xff, 0x99, 0x55, 0x11][..]),
            (CspMode::Rgb565, 2, &[0x9a, 0xa2][..]),
            (CspMode::Rgba4444, 2, &[0x95, 0x1f][..]),
        ] {
            vp8l_convert_from_bgra(&bgra, NUM_PIX, mode, &mut out);
            check_rgb_data(expected, &out, bpp, NUM_PIX);
        }
    });
}

// ---------------------------------------------------------------------------------------------------------------
// test_lossless_enc_dsp.cc

const ADD_VECTOR_RANGE_HI: u64 = 16383 * 16383; // WEBP_MAX_DIMENSION^2
const ADD_VECTOR_BUF_SIZES: [usize; 5] = [40, 256, 280, 282, 284];

#[test]
fn lossless_enc_dsp_add_vector() {
    for_each_cpu(|_| {
        let mut rng = Rng(42);
        for buf_size in ADD_VECTOR_BUF_SIZES {
            let input1: Vec<u32> = (0..buf_size).map(|_| rng.uniform(0, ADD_VECTOR_RANGE_HI) as u32).collect();
            let input2: Vec<u32> = (0..buf_size).map(|_| rng.uniform(0, ADD_VECTOR_RANGE_HI) as u32).collect();
            let mut output = vec![0u32; buf_size];
            vp8l_add_vector(&input1, &input2, &mut output, buf_size);
            for i in 0..buf_size {
                assert_eq!(output[i], input1[i].wrapping_add(input2[i]), "index: {i}");
            }
        }
    });
}

#[test]
fn lossless_enc_dsp_add_vector_eq() {
    for_each_cpu(|_| {
        let mut rng = Rng(43);
        for buf_size in ADD_VECTOR_BUF_SIZES {
            let input: Vec<u32> = (0..buf_size).map(|_| rng.uniform(0, ADD_VECTOR_RANGE_HI) as u32).collect();
            let mut output: Vec<u32> = (0..buf_size).map(|_| rng.uniform(0, ADD_VECTOR_RANGE_HI) as u32).collect();
            let output_ref = output.clone();
            vp8l_add_vector_eq(&input, &mut output, buf_size);
            for i in 0..buf_size {
                assert_eq!(output[i], output_ref[i].wrapping_add(input[i]), "index: {i}");
            }
        }
    });
}

// ---------------------------------------------------------------------------------------------------------------
// test_filters.cc (--iter_count=200, --max_rows_per_unfilter=21, --check_output=true: the flag defaults)

const ITER_COUNT: usize = 200;
const MAX_ROWS_PER_UNFILTER: usize = 21;

/// `ApplyUnfilter`: reconstructs `num_rows` rows starting at `row`, in place; rows before `row` are already done.
fn apply_unfilter(unfilter: webp::dsp::filters::UnfilterInPlaceFunc, width: usize, stride: usize, row: usize, num_rows: usize, data: &mut [u8]) {
    for r in row..row + num_rows {
        let (head, tail) = data.split_at_mut(r * stride);
        let prev = if r == 0 { None } else { Some(&head[(r - 1) * stride..(r - 1) * stride + width]) };
        unfilter(prev, &mut tail[..width], width);
    }
}

fn do_filter_test(filter: webp::dsp::filters::FilterFunc, unfilter: webp::dsp::filters::UnfilterInPlaceFunc) {
    let mut rnd = Rng(7);
    let (width, height) = (101usize, 203usize);
    let stride = (width + 15) & !15; // Multiple of 16.
    let size = stride * height;
    let mut orig = vec![0u8; size];
    for iter in 0..ITER_COUNT {
        // Original data (generate randomly).
        if iter == 0 {
            for h in 0..height {
                for w in 0..width {
                    orig[h * stride + w] = rnd.uniform(0, 256) as u8;
                }
            }
        }
        for rows_per_unfilter in 1..=MAX_ROWS_PER_UNFILTER {
            // Filter data.
            let mut recon = vec![0u8; size];
            filter(&orig, width, height, stride, &mut recon);
            // Reconstruct data (rows_per_unfilter at a time).
            let mut row = 0;
            while row < height {
                let num_rows = if row + rows_per_unfilter < height { rows_per_unfilter } else { height - row };
                apply_unfilter(unfilter, width, stride, row, num_rows, &mut recon);
                row += num_rows;
            }
            // Verify reconstruction.
            for h in 0..height {
                assert_eq!(&orig[h * stride..h * stride + width], &recon[h * stride..h * stride + width], "Error at row: {h}");
            }
        }
    }
}

fn do_large_filter_test(filter: webp::dsp::filters::FilterFunc, unfilter: webp::dsp::filters::UnfilterInPlaceFunc, max_count: usize) {
    let mut rnd = Rng(11);
    let (base_width, base_height, max_extra_size, extra_stride) = (263usize, 303usize, 64usize, 3usize);
    let (max_width, max_height) = (base_width + max_extra_size, base_height + max_extra_size);
    let max_size = (max_width + extra_stride) * max_height;
    let mut buf: Vec<u8> = (0..max_size).map(|_| rnd.uniform(0, 256) as u8).collect();
    let buf_copy = buf.clone();
    let orig = buf.clone();
    for extra_size in 0..max_extra_size {
        let (width, height) = (base_width + extra_size, base_height + extra_size);
        let stride = width + extra_stride;
        for _ in 0..max_count {
            // Filter/Unfilter data.
            filter(&buf_copy, width, height, stride, &mut buf);
            apply_unfilter(unfilter, width, stride, 0, height, &mut buf);
        }
    }
    // upstream compares CRC32C of the whole buffer before and after.
    assert!(orig == buf, "buffer differs after filter/unfilter round trips");
}

#[test]
fn filters_test_reconstruction() {
    for i in WEBP_FILTER_NONE..WEBP_FILTER_LAST {
        let Some(filter) = webp_filter(i) else { continue };
        let unfilter = webp_unfilter_in_place(i).expect("unfilter for every filter");
        do_filter_test(filter, unfilter);
    }
}

#[test]
fn filters_test_large_reconstruction() {
    for_each_cpu(|_| {
        for i in WEBP_FILTER_NONE..WEBP_FILTER_LAST {
            let Some(filter) = webp_filter(i) else { continue };
            let unfilter = webp_unfilter_in_place(i).expect("unfilter for every filter");
            do_large_filter_test(filter, unfilter, ITER_COUNT / 2);
        }
    });
}

#[test]
fn filters_quantize_and_dequantize_levels_bounds() {
    let mut data = [0u8; 64];
    data[1] = 128;
    data[2] = 255;
    // Invalid WebPDequantizeLevels parameters.
    assert!(!webp_dequantize_levels(&mut [], 4, 4, 4, 50));
    assert!(!webp_dequantize_levels(&mut data, 0, 4, 4, 50));
    assert!(!webp_dequantize_levels(&mut data, 4, 0, 4, 50));
    assert!(!webp_dequantize_levels(&mut data, 4, 4, 3, 50)); // stride < width
    assert!(!webp_dequantize_levels(&mut data, 4, 4, -4, 50));
    assert!(!webp_dequantize_levels(&mut data, 4, 4, 4, -1));
    assert!(!webp_dequantize_levels(&mut data, 4, 4, 4, 101));

    // Valid dequantization with <= 2 levels and > 2 levels.
    data.fill(128);
    assert!(webp_dequantize_levels(&mut data, 4, 4, 4, 50));
    for (i, d) in data.iter_mut().enumerate().take(16) {
        *d = (i % 3) as u8 * 100;
    }
    assert!(webp_dequantize_levels(&mut data, 4, 4, 4, 50));

    // QuantizeLevels bounds checks (including negative width/height).
    assert!(!quantize_levels(&mut [], 4, 4, 4, None));
    assert!(!quantize_levels(&mut data, 0, 4, 4, None));
    assert!(!quantize_levels(&mut data, 4, 0, 4, None));
    assert!(!quantize_levels(&mut data, -4, 4, 4, None));
    assert!(!quantize_levels(&mut data, 4, -4, 4, None));
    assert!(!quantize_levels(&mut data, 4, 4, 1, None));
    assert!(!quantize_levels(&mut data, 4, 4, 257, None));
    assert!(quantize_levels(&mut data, 4, 4, 4, None));
}
