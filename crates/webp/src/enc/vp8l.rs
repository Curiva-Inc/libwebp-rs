// Port of libwebp src/enc/vp8l_enc.c
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! Main entry of the lossless (VP8L) encoder.
//!
//! DEVIATIONS (see also vp8li.rs): the `(pic, percent)` pair is an [`EncProgress`];
//! `WebPPicture::error_code` is only written back when the call returns. With `thread_level > 0` the side
//! thread's [`vp8l_encode_stream`] job owns copies of everything it reads (config, the ARGB plane of the "side
//! picture" and a side encoder it builds itself) and returns its bit writer, stats and error code through a
//! mutex-protected slot, exactly the data the C hands back through `params_side` / `picture_side`.
#![allow(clippy::needless_range_loop)]
#![allow(clippy::too_many_arguments)]

use crate::dsp::lossless::{vp8l_sub_pixels, vp8l_sub_sample_size};
use crate::dsp::lossless_enc::{
    vp8l_bundle_color_map, vp8l_fast_log2, vp8l_prefix_encode,
    vp8l_subtract_green_from_blue_and_red, LOG_2_PRECISION_BITS,
};
use crate::enc::backward_references::{
    vp8l_backward_refs_clear, vp8l_backward_refs_init, vp8l_get_backward_references,
    vp8l_hash_chain_fill, vp8l_hash_chain_init, EncProgress, VP8LBackwardRefs, VP8LHashChain,
    K_LZ77_BOX, K_LZ77_RLE, K_LZ77_STANDARD, MAX_COLOR_CACHE_BITS, MAX_REFS_BLOCK_PER_IMAGE,
};
use crate::enc::config::WebPConfig;
use crate::enc::histogram::{
    vp8l_allocate_histogram_set, vp8l_bits_entropy, vp8l_get_histo_image_symbols,
    vp8l_histogram_num_codes, vp8l_histogram_set_clear, vp8l_histogram_store_refs,
    VP8LHistogramSet,
};
use crate::enc::near_lossless::vp8_apply_near_lossless_raw;
use crate::enc::picture::{WebPAuxStats, WebPPicture};
use crate::enc::predictor::{
    vp8l_color_space_transform, vp8l_optimize_sampling, vp8l_residual_image,
};
use crate::enc::vp8li::*;
use crate::types::{
    EncodingError, ImageHint, CHUNK_HEADER_SIZE, CODE_LENGTH_CODES, COLOR_INDEXING_TRANSFORM,
    CROSS_COLOR_TRANSFORM, MAX_PALETTE_SIZE, MIN_HUFFMAN_BITS, MIN_TRANSFORM_BITS,
    NUM_DISTANCE_CODES, NUM_LENGTH_CODES, NUM_TRANSFORM_BITS, PREDICTOR_TRANSFORM,
    RIFF_HEADER_SIZE, SUBTRACT_GREEN_TRANSFORM, TAG_SIZE, TRANSFORM_PRESENT, VP8L_IMAGE_SIZE_BITS,
    VP8L_MAGIC_BYTE, VP8L_SIGNATURE_SIZE, VP8L_VERSION, VP8L_VERSION_BITS,
};
use crate::utils::bit_writer::VP8LBitWriter;
use crate::utils::thread::{webp_get_worker_interface, WebPWorker};
use std::sync::{Arc, Mutex};
use crate::utils::huffman_encode::{
    vp8l_create_compressed_huffman_tree, vp8l_create_huffman_tree, HuffmanTree, HuffmanTreeCode,
    HuffmanTreeToken,
};
use crate::utils::misc::bits_log2_floor;
use crate::utils::palette::{
    get_color_palette, palette_sort, prepare_map_to_palette, search_color_no_idx, PaletteImage,
    PaletteSorting,
};

/// C: common_dec.h `MAX_HUFF_IMAGE_SIZE`.
const MAX_HUFF_IMAGE_SIZE: i32 = 2600;
const ENC_ERROR_OUT_OF_MEMORY: i32 = EncodingError::OutOfMemory as i32;

// ---------------------------------------------------------------------------------------------------------
// Helpers over WebPPicture / EncProgress (C: WebPEncodingSetError, WebPReportProgress).

fn error_from_i32(code: i32) -> EncodingError {
    match code {
        0 => EncodingError::Ok,
        1 => EncodingError::OutOfMemory,
        2 => EncodingError::BitstreamOutOfMemory,
        3 => EncodingError::NullParameter,
        4 => EncodingError::InvalidConfiguration,
        5 => EncodingError::BadDimension,
        6 => EncodingError::Partition0Overflow,
        7 => EncodingError::PartitionOverflow,
        8 => EncodingError::BadWrite,
        9 => EncodingError::FileTooBig,
        _ => EncodingError::UserAbort,
    }
}

/// C: `WebPEncodingSetError` (the oldest error wins). Returns false.
fn pic_set_error(pic: &mut WebPPicture, error: EncodingError) -> bool {
    if pic.error_code == EncodingError::Ok {
        pic.error_code = error;
    }
    false
}

/// C: `WebPReportProgress(pic, percent, percent_store)` on the picture itself.
fn pic_report_progress(pic: &mut WebPPicture, percent: i32, store: &mut i32) -> bool {
    if percent != *store {
        *store = percent;
        if let Some(hook) = pic.progress_hook.clone() {
            if !(hook.borrow_mut())(percent) {
                return pic_set_error(pic, EncodingError::UserAbort);
            }
        }
    }
    true
}

/// An [`EncProgress`] mirroring the picture's `error_code` and `progress_hook`.
fn progress_of(pic: &WebPPicture) -> EncProgress {
    let hook = pic.progress_hook.clone();
    EncProgress {
        error_code: pic.error_code as i32,
        percent: 0,
        progress_hook: hook
            .map(|h| Box::new(move |p: i32| (h.borrow_mut())(p)) as Box<dyn FnMut(i32) -> bool>),
    }
}

/// C: `WebPPictureHasTransparency` for an ARGB picture.
fn picture_has_transparency(pic: &WebPPicture) -> bool {
    if pic.argb.is_empty() {
        return false;
    }
    let (w, h, stride) = (
        pic.width as usize,
        pic.height as usize,
        pic.argb_stride as usize,
    );
    (0..h).any(|y| {
        pic.argb[y * stride..y * stride + w]
            .iter()
            .any(|&p| (p >> 24) != 0xff)
    })
}

// ---------------------------------------------------------------------------------------------------------
// Palette

type HistogramBuckets = [u32; NUM_BUCKETS];

/// C: vp8l_enc.c `Histograms`: keeping track of histograms, indexed by [`HistoIx`].
struct Histograms {
    category: Vec<HistogramBuckets>,
}

// C: vp8l_enc.c:82 `AddSingleSubGreen` (`r`, `b` are indices into the histogram categories)
#[inline]
fn add_single_sub_green(category: &mut [HistogramBuckets], p: u32, r: HistoIx, b: HistoIx) {
    let green = (p as i32) >> 8; // The upper bits are masked away later.
    category[r as usize][((((p as i32) >> 16) - green) & 0xff) as usize] += 1;
    category[b as usize][(((p as i32) - green) & 0xff) as usize] += 1;
}

// C: vp8l_enc.c:89 `AddSingle`
#[inline]
fn add_single(
    category: &mut [HistogramBuckets],
    p: u32,
    a: HistoIx,
    r: HistoIx,
    g: HistoIx,
    b: HistoIx,
) {
    category[a as usize][((p >> 24) & 0xff) as usize] += 1;
    category[r as usize][((p >> 16) & 0xff) as usize] += 1;
    category[g as usize][((p >> 8) & 0xff) as usize] += 1;
    category[b as usize][(p & 0xff) as usize] += 1;
}

// C: vp8l_enc.c:97 `HashPix`
#[inline]
fn hash_pix(pix: u32) -> u8 {
    // Note that masking with 0xffffffffu is for preventing an 'unsigned int overflow' warning.
    (((((pix as u64) + ((pix >> 19) as u64)).wrapping_mul(0x39c5_fba7u64)) & 0xffff_ffff) >> 24)
        as u8
}

/// Result of [`analyze_entropy`].
struct EntropyAnalysis {
    min_entropy_ix: EntropyIx,
    red_and_blue_always_zero: bool,
    red_and_blue_transformed_always_zero: bool,
}

// C: vp8l_enc.c:108 `AnalyzeEntropy`
fn analyze_entropy(
    argb: &[u32],
    width: i32,
    height: i32,
    argb_stride: i32,
    use_palette: bool,
    palette_size: i32,
    palette_sorted: &[u32],
    transform_bits: i32,
) -> EntropyAnalysis {
    if use_palette && palette_size <= 16 {
        // In the case of small palettes, we pack 2, 4 or 8 pixels together. In practice, small palettes are
        // better than any other transform.
        let mut red_and_blue_always_zero = true;
        for i in 0..palette_size as usize {
            if (palette_sorted[i] & 0x00ff_00ff) != 0 {
                red_and_blue_always_zero = false;
                break;
            }
        }
        return EntropyAnalysis {
            min_entropy_ix: EntropyIx::Palette,
            red_and_blue_always_zero,
            red_and_blue_transformed_always_zero: true,
        };
    }

    let mut histo = Histograms {
        category: vec![[0u32; NUM_BUCKETS]; HISTO_TOTAL],
    };
    {
        let mut prev_row: Option<usize> = None;
        let mut curr_row = 0usize;
        let mut pix_prev = argb[0]; // Skip the first pixel.
        for _y in 0..height {
            for x in 0..width as usize {
                let pix = argb[curr_row + x];
                let pix_diff = vp8l_sub_pixels(pix, pix_prev);
                pix_prev = pix;
                if pix_diff == 0 || (prev_row.is_some() && pix == argb[prev_row.unwrap() + x]) {
                    continue;
                }
                {
                    use HistoIx as H;
                    let c = &mut histo.category;
                    add_single(c, pix, H::Alpha, H::Red, H::Green, H::Blue);
                    add_single(
                        c,
                        pix_diff,
                        H::AlphaPred,
                        H::RedPred,
                        H::GreenPred,
                        H::BluePred,
                    );
                    add_single_sub_green(c, pix, H::RedSubGreen, H::BlueSubGreen);
                    add_single_sub_green(c, pix_diff, H::RedPredSubGreen, H::BluePredSubGreen);
                }
                {
                    // Approximate the palette by the entropy of the multiplicative hash.
                    let hash = hash_pix(pix);
                    histo.category[HistoIx::Palette as usize][hash as usize] += 1;
                }
            }
            prev_row = Some(curr_row);
            curr_row += argb_stride as usize;
        }
    }
    let min_entropy_ix;
    {
        let mut entropy_comp = [0u64; HISTO_TOTAL];
        let mut entropy = [0u64; NUM_ENTROPY_IX];
        let last_mode_to_analyze = if use_palette {
            EntropyIx::Palette
        } else {
            EntropyIx::SpatialSubGreen
        } as i32;
        // Let's add one zero to the predicted histograms. The zeros are removed too efficiently by the
        // pix_diff == 0 comparison, at least one of the zeros is likely to exist.
        histo.category[HistoIx::RedPredSubGreen as usize][0] += 1;
        histo.category[HistoIx::BluePredSubGreen as usize][0] += 1;
        histo.category[HistoIx::RedPred as usize][0] += 1;
        histo.category[HistoIx::GreenPred as usize][0] += 1;
        histo.category[HistoIx::BluePred as usize][0] += 1;
        histo.category[HistoIx::AlphaPred as usize][0] += 1;

        for i in 0..HISTO_TOTAL {
            entropy_comp[i] = vp8l_bits_entropy(&histo.category[i], NUM_BUCKETS as i32);
        }
        use HistoIx as H;
        let ec = |h: H| entropy_comp[h as usize];
        entropy[EntropyIx::Direct as usize] =
            ec(H::Alpha) + ec(H::Red) + ec(H::Green) + ec(H::Blue);
        entropy[EntropyIx::Spatial as usize] =
            ec(H::AlphaPred) + ec(H::RedPred) + ec(H::GreenPred) + ec(H::BluePred);
        entropy[EntropyIx::SubGreen as usize] =
            ec(H::Alpha) + ec(H::RedSubGreen) + ec(H::Green) + ec(H::BlueSubGreen);
        entropy[EntropyIx::SpatialSubGreen as usize] =
            ec(H::AlphaPred) + ec(H::RedPredSubGreen) + ec(H::GreenPred) + ec(H::BluePredSubGreen);
        entropy[EntropyIx::Palette as usize] = ec(H::Palette);

        // When including transforms, there is an overhead in bits from storing them. This overhead is small
        // but matters for small images. For spatial, there are 14 transformations.
        entropy[EntropyIx::Spatial as usize] = entropy[EntropyIx::Spatial as usize].wrapping_add(
            (vp8l_sub_sample_size(width as u32, transform_bits as u32) as u64)
                .wrapping_mul(vp8l_sub_sample_size(height as u32, transform_bits as u32) as u64)
                .wrapping_mul(vp8l_fast_log2(14) as u64),
        );
        // For color transforms: 24 as only 3 channels are considered in a ColorTransformElement.
        entropy[EntropyIx::SpatialSubGreen as usize] = entropy[EntropyIx::SpatialSubGreen as usize]
            .wrapping_add(
                (vp8l_sub_sample_size(width as u32, transform_bits as u32) as u64)
                    .wrapping_mul(vp8l_sub_sample_size(height as u32, transform_bits as u32) as u64)
                    .wrapping_mul(vp8l_fast_log2(24) as u64),
            );
        // For palettes, add the cost of storing the palette. We empirically estimate the cost of a compressed
        // entry as 8 bits.
        entropy[EntropyIx::Palette as usize] = entropy[EntropyIx::Palette as usize]
            .wrapping_add(((palette_size as u64) * 8) << LOG_2_PRECISION_BITS);

        let mut m = EntropyIx::Direct as usize;
        for i in (EntropyIx::Direct as usize + 1)..=(last_mode_to_analyze as usize) {
            if entropy[m] > entropy[i] {
                m = i;
            }
        }
        min_entropy_ix = EntropyIx::from_i32(m as i32);
        debug_assert!(m as i32 <= last_mode_to_analyze);
    }
    // Every skipped pixel above equals an earlier pixel (pix_prev or prev_row[x]), so argb[0] together with
    // kHistoRed and kHistoBlue cover all distinct colors in the image.
    let mut red_and_blue_always_zero = (argb[0] & 0x00ff_00ff) == 0;
    let mut i = 1;
    while red_and_blue_always_zero && i < NUM_BUCKETS {
        if (histo.category[HistoIx::Red as usize][i] | histo.category[HistoIx::Blue as usize][i])
            != 0
        {
            red_and_blue_always_zero = false;
            break;
        }
        i += 1;
    }
    // Let's check if the histogram of the chosen entropy mode has non-zero red and blue values. If all are
    // zero, we can later skip the cross color optimization.
    let red_and_blue_transformed_always_zero;
    {
        use HistoIx as H;
        const K_HISTO_PAIRS: [[HistoIx; 2]; 5] = [
            [H::Red, H::Blue],
            [H::RedPred, H::BluePred],
            [H::RedSubGreen, H::BlueSubGreen],
            [H::RedPredSubGreen, H::BluePredSubGreen],
            [H::Red, H::Blue],
        ];
        let red_histo = &histo.category[K_HISTO_PAIRS[min_entropy_ix as usize][0] as usize];
        let blue_histo = &histo.category[K_HISTO_PAIRS[min_entropy_ix as usize][1] as usize];
        let mut z = true;
        for i in 1..NUM_BUCKETS {
            if (red_histo[i] | blue_histo[i]) != 0 {
                z = false;
                break;
            }
        }
        red_and_blue_transformed_always_zero = z;
    }
    EntropyAnalysis {
        min_entropy_ix,
        red_and_blue_always_zero,
        red_and_blue_transformed_always_zero,
    }
}

// C: vp8l_enc.c:259 `ClampBits`: clamp histogram and transform bits.
fn clamp_bits(
    width: i32,
    height: i32,
    bits: i32,
    min_bits: i32,
    max_bits: i32,
    image_size_max: i32,
) -> i32 {
    let mut bits = if bits < min_bits {
        min_bits
    } else if bits > max_bits {
        max_bits
    } else {
        bits
    };
    let sub = |s: i32, b: i32| vp8l_sub_sample_size(s as u32, b as u32) as i32;
    let mut image_size = sub(width, bits).wrapping_mul(sub(height, bits));
    while bits < max_bits && image_size > image_size_max {
        bits += 1;
        image_size = sub(width, bits).wrapping_mul(sub(height, bits));
    }
    // In case the bits reduce the image too much, choose the smallest value setting the histogram image size
    // to 1.
    while bits > min_bits && image_size == 1 {
        image_size = sub(width, bits - 1).wrapping_mul(sub(height, bits - 1));
        if image_size != 1 {
            break;
        }
        bits -= 1;
    }
    bits
}

// C: vp8l_enc.c:280 `GetHistoBits`
fn get_histo_bits(method: i32, use_palette: bool, width: i32, height: i32) -> i32 {
    // Make tile size a function of encoding method (Range: 0 to 6).
    let histo_bits = (if use_palette { 9 } else { 7 }) - method;
    clamp_bits(
        width,
        height,
        histo_bits,
        MIN_HUFFMAN_BITS,
        MAX_HUFFMAN_BITS,
        MAX_HUFF_IMAGE_SIZE,
    )
}

// C: vp8l_enc.c:287 `GetTransformBits`
fn get_transform_bits(method: i32, histo_bits: i32) -> i32 {
    let max_transform_bits = if method < 4 {
        6
    } else if method > 4 {
        4
    } else {
        5
    };
    let res = if histo_bits > max_transform_bits {
        max_transform_bits
    } else {
        histo_bits
    };
    debug_assert!(res <= MAX_TRANSFORM_BITS);
    res
}

// C: vp8l_enc.c:320 `AddPaletteSortingConfigs`: appends one crunch_config per PaletteSorting method
// compatible with entropy_idx.
fn add_palette_sorting_configs(
    entropy_idx: EntropyIx,
    include_modified_zeng: bool,
    crunch_configs: &mut [CrunchConfig; CRUNCH_CONFIGS_MAX],
    crunch_configs_size: &mut usize,
) {
    use PaletteSorting as P;
    for sorting_method in 0..(P::PaletteSortingNum as i32) {
        let typed_sorting_method = match sorting_method {
            0 => P::SortedDefault,
            1 => P::MinimizeDelta,
            2 => P::ModifiedZeng,
            3 => P::MinLAFromZeng,
            4 => P::MinLAFromDelta,
            _ => P::UnusedPalette,
        };
        // kSortedDefault should be tested. It is omitted for now for backward compatibility.
        if typed_sorting_method == P::UnusedPalette || typed_sorting_method == P::SortedDefault {
            continue;
        }
        if typed_sorting_method == P::ModifiedZeng && !include_modified_zeng {
            continue;
        }
        if (typed_sorting_method == P::MinLAFromZeng || typed_sorting_method == P::MinLAFromDelta)
            && entropy_idx != EntropyIx::PaletteAndSpatial
        {
            continue;
        }
        debug_assert!(*crunch_configs_size < CRUNCH_CONFIGS_MAX);
        crunch_configs[*crunch_configs_size].entropy_idx = entropy_idx as i32;
        crunch_configs[*crunch_configs_size].palette_sorting_type = typed_sorting_method;
        *crunch_configs_size += 1;
    }
}

// C: vp8l_enc.c:350 `EncoderAnalyze`. Returns `Some((crunch_configs_size, red_and_blue_transformed_always_zero))`
// or None on error.
fn encoder_analyze(
    enc: &mut VP8LEncoder,
    crunch_configs: &mut [CrunchConfig; CRUNCH_CONFIGS_MAX],
) -> Option<(usize, bool)> {
    let pic = enc.pic;
    let width = pic.width;
    let height = pic.height;
    let config = enc.config;
    let method = config.method;
    let low_effort = config.method == 0;
    // If set to 0, analyze the cache with the computed cache value. If 1, also analyze with no-cache.
    let mut do_no_cache = 0;
    let mut red_and_blue_transformed_always_zero = false;
    let mut crunch_configs_size: usize;
    debug_assert!(!pic.argb.is_empty());

    // Check whether a palette is possible.
    let pimg = PaletteImage {
        argb: &pic.argb,
        argb_stride: pic.argb_stride,
        width,
        height,
    };
    enc.palette_size = get_color_palette(&pimg, Some(&mut enc.palette_sorted));
    let use_palette = enc.palette_size <= MAX_PALETTE_SIZE as i32;
    if !use_palette {
        enc.palette_size = 0;
    }

    // Empirical bit sizes.
    enc.histo_bits = get_histo_bits(method, use_palette, pic.width, pic.height);
    let transform_bits = get_transform_bits(method, enc.histo_bits);
    enc.predictor_transform_bits = transform_bits;
    enc.cross_color_transform_bits = transform_bits;

    let n_lz77s;
    if low_effort {
        // AnalyzeEntropy is somewhat slow.
        crunch_configs[0].entropy_idx = if use_palette {
            EntropyIx::Palette
        } else {
            EntropyIx::SpatialSubGreen
        } as i32;
        crunch_configs[0].palette_sorting_type = if use_palette {
            PaletteSorting::SortedDefault
        } else {
            PaletteSorting::UnusedPalette
        };
        n_lz77s = 1;
        crunch_configs_size = 1;
    } else {
        // Try out multiple LZ77 on images with few colors.
        n_lz77s = if enc.palette_size > 0 && enc.palette_size <= 16 {
            2
        } else {
            1
        };
        let an = analyze_entropy(
            &pic.argb,
            width,
            height,
            pic.argb_stride,
            use_palette,
            enc.palette_size,
            &enc.palette_sorted,
            transform_bits,
        );
        let min_entropy_ix = an.min_entropy_ix;
        let red_and_blue_always_zero = an.red_and_blue_always_zero;
        red_and_blue_transformed_always_zero = an.red_and_blue_transformed_always_zero;
        if method == 6 && config.quality == 100.0 {
            do_no_cache = 1;
            // Go brute force on all transforms.
            crunch_configs_size = 0;
            for i in 0..NUM_ENTROPY_IX as i32 {
                // Subtracting green when red and blue are already always 0 only duplicates the negated green
                // channel into red and blue.
                if (i == EntropyIx::SubGreen as i32 || i == EntropyIx::SpatialSubGreen as i32)
                    && red_and_blue_always_zero
                {
                    continue;
                }
                // We can only apply kPalette or kPaletteAndSpatial if we can indeed use a palette.
                if (i != EntropyIx::Palette as i32 && i != EntropyIx::PaletteAndSpatial as i32)
                    || use_palette
                {
                    debug_assert!(crunch_configs_size < CRUNCH_CONFIGS_MAX);
                    if use_palette
                        && (i == EntropyIx::Palette as i32
                            || i == EntropyIx::PaletteAndSpatial as i32)
                    {
                        add_palette_sorting_configs(
                            EntropyIx::from_i32(i),
                            true,
                            crunch_configs,
                            &mut crunch_configs_size,
                        );
                    } else {
                        crunch_configs[crunch_configs_size].entropy_idx = i;
                        crunch_configs[crunch_configs_size].palette_sorting_type =
                            PaletteSorting::UnusedPalette;
                        crunch_configs_size += 1;
                    }
                }
            }
        } else {
            // Only choose the guessed best transform.
            crunch_configs_size = 1;
            crunch_configs[0].entropy_idx = min_entropy_ix as i32;
            crunch_configs[0].palette_sorting_type = if use_palette {
                PaletteSorting::MinimizeDelta
            } else {
                PaletteSorting::UnusedPalette
            };
            if method >= 4 && config.quality >= 50.0 {
                if method == 5 {
                    // Test with and without color cache.
                    do_no_cache = 1;
                }
                if use_palette
                    && (min_entropy_ix == EntropyIx::Palette
                        || enc.palette_size >= MIN_PALETTE_SIZE_FOR_SPATIAL_SORT)
                {
                    add_palette_sorting_configs(
                        EntropyIx::PaletteAndSpatial,
                        false,
                        crunch_configs,
                        &mut crunch_configs_size,
                    );
                }
            }
        }
    }
    // Fill in the different LZ77s.
    debug_assert!(n_lz77s <= CRUNCH_SUBCONFIGS_MAX);
    for i in 0..crunch_configs_size {
        for j in 0..n_lz77s {
            crunch_configs[i].sub_configs[j].lz77 = if j == 0 {
                K_LZ77_STANDARD | K_LZ77_RLE
            } else {
                K_LZ77_BOX
            };
            crunch_configs[i].sub_configs[j].do_no_cache = do_no_cache;
        }
        crunch_configs[i].sub_configs_size = n_lz77s as i32;
    }
    Some((crunch_configs_size, red_and_blue_transformed_always_zero))
}

// C: vp8l_enc.c:461 `EncoderInit`
fn encoder_init(enc: &mut VP8LEncoder) -> bool {
    let pic = enc.pic;
    let width = pic.width;
    let height = pic.height;
    let pix_cnt = width * height;
    // we round the block size up, so we're guaranteed to have at most MAX_REFS_BLOCK_PER_IMAGE blocks used:
    let refs_block_size = (pix_cnt - 1) / MAX_REFS_BLOCK_PER_IMAGE + 1;
    if !vp8l_hash_chain_init(&mut enc.hash_chain, pix_cnt) {
        return false;
    }
    for i in 0..4 {
        vp8l_backward_refs_init(&mut enc.refs[i], refs_block_size);
    }
    true
}

// C: vp8l_enc.c:478 `GetHuffBitLengthsAndCodes`. Returns false in case of memory error.
fn get_huff_bit_lengths_and_codes(
    histogram_image: &mut VP8LHistogramSet,
    huffman_codes: &mut [HuffmanTreeCode],
) -> bool {
    let histogram_image_size = histogram_image.size as usize;
    let mut max_num_symbols = 0usize;

    // Iterate over all histograms and get the aggregate number of codes used.
    for i in 0..histogram_image_size {
        let histo = &histogram_image.histograms[i];
        for k in 0..5 {
            let num_symbols = if k == 0 {
                vp8l_histogram_num_codes(histo.palette_code_bits) as usize
            } else if k == 4 {
                NUM_DISTANCE_CODES
            } else {
                256
            };
            huffman_codes[5 * i + k] = HuffmanTreeCode::new(num_symbols);
            max_num_symbols = max_num_symbols.max(num_symbols);
        }
    }

    let mut buf_rle = vec![0u8; max_num_symbols];
    let mut huff_tree = vec![HuffmanTree::default(); 3 * max_num_symbols];

    // Create Huffman trees.
    for i in 0..histogram_image_size {
        let histo = &mut histogram_image.histograms[i];
        let codes = &mut huffman_codes[5 * i..5 * i + 5];
        vp8l_create_huffman_tree(
            &mut histo.literal,
            15,
            &mut buf_rle,
            &mut huff_tree,
            &mut codes[0],
        );
        vp8l_create_huffman_tree(
            &mut histo.red,
            15,
            &mut buf_rle,
            &mut huff_tree,
            &mut codes[1],
        );
        vp8l_create_huffman_tree(
            &mut histo.blue,
            15,
            &mut buf_rle,
            &mut huff_tree,
            &mut codes[2],
        );
        vp8l_create_huffman_tree(
            &mut histo.alpha,
            15,
            &mut buf_rle,
            &mut huff_tree,
            &mut codes[3],
        );
        vp8l_create_huffman_tree(
            &mut histo.distance,
            15,
            &mut buf_rle,
            &mut huff_tree,
            &mut codes[4],
        );
    }
    true
}

// C: vp8l_enc.c:553 `StoreHuffmanTreeOfHuffmanTreeToBitMask`
fn store_huffman_tree_of_huffman_tree_to_bit_mask(
    bw: &mut VP8LBitWriter,
    code_length_bitdepth: &[u8],
) {
    // RFC 1951 will calm you down if you are worried about this funny sequence. This sequence is tuned from
    // that, but more weighted for lower symbol count, and more spiking histograms.
    const K_STORAGE_ORDER: [u8; CODE_LENGTH_CODES] = [
        17, 18, 0, 1, 2, 3, 4, 5, 16, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15,
    ];
    // Throw away trailing zeros:
    let mut codes_to_store = CODE_LENGTH_CODES;
    while codes_to_store > 4 {
        if code_length_bitdepth[K_STORAGE_ORDER[codes_to_store - 1] as usize] != 0 {
            break;
        }
        codes_to_store -= 1;
    }
    bw.put_bits((codes_to_store - 4) as u32, 4);
    for i in 0..codes_to_store {
        bw.put_bits(code_length_bitdepth[K_STORAGE_ORDER[i] as usize] as u32, 3);
    }
}

// C: vp8l_enc.c:574 `ClearHuffmanTreeIfOnlyOneSymbol`
pub fn clear_huffman_tree_if_only_one_symbol(huffman_code: &mut HuffmanTreeCode) {
    let mut count = 0;
    for k in 0..huffman_code.num_symbols() {
        if huffman_code.code_lengths[k] != 0 {
            count += 1;
            if count > 1 {
                return;
            }
        }
    }
    for k in 0..huffman_code.num_symbols() {
        huffman_code.code_lengths[k] = 0;
        huffman_code.codes[k] = 0;
    }
}

// C: vp8l_enc.c:590 `StoreHuffmanTreeToBitMask`
fn store_huffman_tree_to_bit_mask(
    bw: &mut VP8LBitWriter,
    tokens: &[HuffmanTreeToken],
    num_tokens: usize,
    huffman_code: &HuffmanTreeCode,
) {
    for i in 0..num_tokens {
        let ix = tokens[i].code as usize;
        let extra_bits = tokens[i].extra_bits as u32;
        bw.put_bits(
            huffman_code.codes[ix] as u32,
            huffman_code.code_lengths[ix] as i32,
        );
        match ix {
            16 => bw.put_bits(extra_bits, 2),
            17 => bw.put_bits(extra_bits, 3),
            18 => bw.put_bits(extra_bits, 7),
            _ => {}
        }
    }
}

// C: vp8l_enc.c:613 `StoreFullHuffmanCode`. 'huff_tree' and 'tokens' are pre-allocated buffers.
fn store_full_huffman_code(
    bw: &mut VP8LBitWriter,
    huff_tree: &mut [HuffmanTree],
    tokens: &mut [HuffmanTreeToken],
    tree: &HuffmanTreeCode,
) {
    let mut huffman_code = HuffmanTreeCode::new(CODE_LENGTH_CODES);

    bw.put_bits(0, 1);
    let num_tokens = vp8l_create_compressed_huffman_tree(tree, tokens) as usize;
    {
        let mut histogram = [0u32; CODE_LENGTH_CODES];
        let mut buf_rle = [0u8; CODE_LENGTH_CODES];
        for i in 0..num_tokens {
            histogram[tokens[i].code as usize] += 1;
        }
        vp8l_create_huffman_tree(
            &mut histogram,
            7,
            &mut buf_rle,
            huff_tree,
            &mut huffman_code,
        );
    }

    store_huffman_tree_of_huffman_tree_to_bit_mask(bw, &huffman_code.code_lengths);
    clear_huffman_tree_if_only_one_symbol(&mut huffman_code);
    {
        let mut trailing_zero_bits = 0;
        let mut trimmed_length = num_tokens as i32;
        let mut i = num_tokens;
        while i > 0 {
            i -= 1;
            let ix = tokens[i].code as usize;
            if ix == 0 || ix == 17 || ix == 18 {
                trimmed_length -= 1; // discount trailing zeros
                trailing_zero_bits += huffman_code.code_lengths[ix] as i32;
                if ix == 17 {
                    trailing_zero_bits += 3;
                } else if ix == 18 {
                    trailing_zero_bits += 7;
                }
            } else {
                break;
            }
        }
        let write_trimmed_length = trimmed_length > 1 && trailing_zero_bits > 12;
        let length = if write_trimmed_length {
            trimmed_length as usize
        } else {
            num_tokens
        };
        bw.put_bits(write_trimmed_length as u32, 1);
        if write_trimmed_length {
            if trimmed_length == 2 {
                bw.put_bits(0, 3 + 2); // nbitpairs=1, trimmed_length=2
            } else {
                let nbits = bits_log2_floor((trimmed_length - 2) as u32);
                let nbitpairs = nbits / 2 + 1;
                debug_assert!(trimmed_length > 2);
                debug_assert!(nbitpairs - 1 < 8);
                bw.put_bits((nbitpairs - 1) as u32, 3);
                bw.put_bits((trimmed_length - 2) as u32, nbitpairs * 2);
            }
        }
        store_huffman_tree_to_bit_mask(bw, tokens, length, &huffman_code);
    }
}

// C: vp8l_enc.c:681 `StoreHuffmanCode`. 'huff_tree' and 'tokens' are pre-allocated buffers.
fn store_huffman_code(
    bw: &mut VP8LBitWriter,
    huff_tree: &mut [HuffmanTree],
    tokens: &mut [HuffmanTreeToken],
    huffman_code: &HuffmanTreeCode,
) {
    let mut count = 0;
    let mut symbols = [0i32; 2];
    const K_MAX_BITS: i32 = 8;
    const K_MAX_SYMBOL: i32 = 1 << K_MAX_BITS;

    // Check whether it's a small tree.
    let mut i = 0;
    while i < huffman_code.num_symbols() && count < 3 {
        if huffman_code.code_lengths[i] != 0 {
            if count < 2 {
                symbols[count] = i as i32;
            }
            count += 1;
        }
        i += 1;
    }

    if count == 0 {
        // emit minimal tree for empty cases
        // bits: small tree marker: 1, count-1: 0, large 8-bit code: 0, code: 0
        bw.put_bits(0x01, 4);
    } else if count <= 2 && symbols[0] < K_MAX_SYMBOL && symbols[1] < K_MAX_SYMBOL {
        bw.put_bits(1, 1); // Small tree marker to encode 1 or 2 symbols.
        bw.put_bits((count - 1) as u32, 1);
        if symbols[0] <= 1 {
            bw.put_bits(0, 1); // Code bit for small (1 bit) symbol value.
            bw.put_bits(symbols[0] as u32, 1);
        } else {
            bw.put_bits(1, 1);
            bw.put_bits(symbols[0] as u32, 8);
        }
        if count == 2 {
            bw.put_bits(symbols[1] as u32, 8);
        }
    } else {
        store_full_huffman_code(bw, huff_tree, tokens, huffman_code);
    }
}

// C: vp8l_enc.c:720 `WriteHuffmanCode`
#[inline]
fn write_huffman_code(bw: &mut VP8LBitWriter, code: &HuffmanTreeCode, code_index: usize) {
    let depth = code.code_lengths[code_index] as i32;
    let symbol = code.codes[code_index] as u32;
    bw.put_bits(symbol, depth);
}

// C: vp8l_enc.c:728 `WriteHuffmanCodeWithExtraBits`
#[inline]
fn write_huffman_code_with_extra_bits(
    bw: &mut VP8LBitWriter,
    code: &HuffmanTreeCode,
    code_index: usize,
    bits: i32,
    n_bits: i32,
) {
    let depth = code.code_lengths[code_index] as i32;
    let symbol = code.codes[code_index] as i32;
    bw.put_bits(((bits << depth) | symbol) as u32, depth + n_bits);
}

// C: vp8l_enc.c:736 `StoreImageToBitMask`
fn store_image_to_bit_mask(
    bw: &mut VP8LBitWriter,
    width: i32,
    histo_bits: i32,
    refs: &VP8LBackwardRefs,
    histogram_symbols: &[u32],
    huffman_codes: &[HuffmanTreeCode],
    prog: &mut EncProgress,
) -> bool {
    let histo_xsize = if histo_bits != 0 {
        vp8l_sub_sample_size(width as u32, histo_bits as u32) as i32
    } else {
        1
    };
    let tile_mask: i32 = if histo_bits == 0 {
        0
    } else {
        -(1 << histo_bits)
    };
    // x and y trace the position in the image.
    let mut x: i32 = 0;
    let mut y: i32 = 0;
    let mut tile_x = x & tile_mask;
    let mut tile_y = y & tile_mask;
    let mut histogram_ix = ((histogram_symbols[0] >> 8) & 0xffff) as usize;
    let mut codes = &huffman_codes[5 * histogram_ix..];
    for v in refs.iter() {
        if tile_x != (x & tile_mask) || tile_y != (y & tile_mask) {
            tile_x = x & tile_mask;
            tile_y = y & tile_mask;
            histogram_ix = ((histogram_symbols
                [((y >> histo_bits) * histo_xsize + (x >> histo_bits)) as usize]
                >> 8)
                & 0xffff) as usize;
            codes = &huffman_codes[5 * histogram_ix..];
        }
        if v.is_literal() {
            const ORDER: [i32; 4] = [1, 2, 0, 3];
            for k in 0..4 {
                let code = v.literal(ORDER[k]) as usize;
                write_huffman_code(bw, &codes[k], code);
            }
        } else if v.is_cache_idx() {
            let code = v.cache_idx() as usize;
            let literal_ix = 256 + NUM_LENGTH_CODES + code;
            write_huffman_code(bw, &codes[0], literal_ix);
        } else {
            let distance = v.distance() as i32;
            let (code, n_bits, bits) = vp8l_prefix_encode(v.length() as i32);
            write_huffman_code_with_extra_bits(bw, &codes[0], 256 + code as usize, bits, n_bits);

            // Don't write the distance with the extra bits code since the distance can be up to 18 bits of
            // extra bits, and the prefix 15 bits, totaling to 33, and our PutBits only supports up to 32 bits.
            let (code, n_bits, bits) = vp8l_prefix_encode(distance);
            write_huffman_code(bw, &codes[4], code as usize);
            bw.put_bits(bits as u32, n_bits);
        }
        x += v.length() as i32;
        while x >= width {
            x -= width;
            y += 1;
        }
    }
    if bw.error {
        return prog.set_error(ENC_ERROR_OUT_OF_MEMORY);
    }
    true
}

// C: vp8l_enc.c:802 `EncodeImageNoHuffman`: special case of EncodeImageInternal() for cache-bits=0,
// histo_bits=31.
fn encode_image_no_huffman(
    bw: &mut VP8LBitWriter,
    argb: &[u32],
    hash_chain: &mut VP8LHashChain,
    refs_array: &mut [VP8LBackwardRefs],
    width: i32,
    height: i32,
    quality: i32,
    low_effort: i32,
    prog: &mut EncProgress,
    percent_range: i32,
) -> bool {
    let histogram_symbols = [0u32; 1]; // only one tree, one symbol
    let mut cache_bits = 0;
    let mut huff_tree = vec![HuffmanTree::default(); 3 * CODE_LENGTH_CODES];
    let mut huffman_codes: Vec<HuffmanTreeCode> = vec![HuffmanTreeCode::default(); 5];

    'body: {
        // Calculate backward references from ARGB image.
        if !vp8l_hash_chain_fill(
            hash_chain,
            quality,
            argb,
            width,
            height,
            low_effort != 0,
            prog,
            percent_range / 2,
        ) {
            break 'body;
        }
        if !vp8l_get_backward_references(
            width,
            height,
            argb,
            quality,
            false,
            K_LZ77_STANDARD | K_LZ77_RLE,
            cache_bits,
            false,
            hash_chain,
            refs_array,
            &mut cache_bits,
            prog,
            percent_range - percent_range / 2,
        ) {
            break 'body;
        }
        let refs = &refs_array[0];
        let mut histogram_image = vp8l_allocate_histogram_set(1, cache_bits);
        vp8l_histogram_set_clear(&mut histogram_image);

        // Build histogram image and symbols from backward references.
        vp8l_histogram_store_refs(refs, None, 0, &mut histogram_image.histograms[0]);

        // Create Huffman bit lengths and codes for each histogram image.
        debug_assert!(histogram_image.size == 1);
        if !get_huff_bit_lengths_and_codes(&mut histogram_image, &mut huffman_codes) {
            prog.set_error(ENC_ERROR_OUT_OF_MEMORY);
            break 'body;
        }

        // No color cache, no Huffman image.
        bw.put_bits(0, 1);

        // Find maximum number of symbols for the huffman tree-set.
        let mut max_tokens = 0;
        for i in 0..5 {
            max_tokens = max_tokens.max(huffman_codes[i].num_symbols());
        }
        let mut tokens = vec![HuffmanTreeToken::default(); max_tokens];

        // Store Huffman codes.
        for i in 0..5 {
            store_huffman_code(bw, &mut huff_tree, &mut tokens, &huffman_codes[i]);
            clear_huffman_tree_if_only_one_symbol(&mut huffman_codes[i]);
        }

        // Store actual literals.
        if !store_image_to_bit_mask(bw, width, 0, refs, &histogram_symbols, &huffman_codes, prog) {
            break 'body;
        }
    }
    prog.error_code == 0
}

// C: vp8l_enc.c:893 `EncodeImageInternal`. `refs_array` has 4 entries.
fn encode_image_internal(
    bw: &mut VP8LBitWriter,
    argb: &[u32],
    hash_chain: &mut VP8LHashChain,
    refs_array: &mut [VP8LBackwardRefs],
    width: i32,
    height: i32,
    quality: i32,
    low_effort: i32,
    config: &CrunchConfig,
    cache_bits: &mut i32,
    histogram_bits_in: i32,
    init_byte_position: usize,
    hdr_size: &mut i32,
    data_size: &mut i32,
    prog: &mut EncProgress,
    percent_range: i32,
) -> bool {
    let sub = |s: i32, b: i32| vp8l_sub_sample_size(s as u32, b as u32);
    let histogram_image_xysize = sub(width, histogram_bits_in) * sub(height, histogram_bits_in);
    let mut remaining_percent = percent_range;
    let mut percent_start = prog.percent;
    let mut histogram_image: Option<VP8LHistogramSet> = None;
    let mut huff_tree = vec![HuffmanTree::default(); 3 * CODE_LENGTH_CODES];
    let mut histogram_argb = vec![0u32; histogram_image_xysize as usize];
    let bw_init = VP8LBitWriter {
        bits: bw.bits,
        used: bw.used,
        buf: Vec::new(),
        cur: bw.cur,
        error: bw.error,
    };
    let (mut bw_best, bw_best_ok) = VP8LBitWriter::init(0);
    let mut hash_chain_histogram = VP8LHashChain::default();
    let mut bw_size_best = usize::MAX;
    debug_assert!(histogram_bits_in >= MIN_HUFFMAN_BITS);
    debug_assert!(histogram_bits_in <= MAX_HUFFMAN_BITS);

    'body: {
        if !bw_best_ok {
            prog.set_error(ENC_ERROR_OUT_OF_MEMORY);
            break 'body;
        }

        // Make sure we can allocate the different objects.
        if !vp8l_hash_chain_init(&mut hash_chain_histogram, histogram_image_xysize as i32) {
            prog.set_error(ENC_ERROR_OUT_OF_MEMORY);
            break 'body;
        }

        let prange = remaining_percent / 5;
        if !vp8l_hash_chain_fill(
            hash_chain,
            quality,
            argb,
            width,
            height,
            low_effort != 0,
            prog,
            prange,
        ) {
            break 'body;
        }
        percent_start += prange;
        remaining_percent -= prange;

        // If the value is different from zero, it has been set during the palette analysis.
        let cache_bits_init = if *cache_bits == 0 {
            MAX_COLOR_CACHE_BITS
        } else {
            *cache_bits
        };
        // If several iterations will happen, clone into bw_best.
        if (config.sub_configs_size > 1 || config.sub_configs[0].do_no_cache != 0)
            && !bw.clone_into_writer(&mut bw_best)
        {
            prog.set_error(ENC_ERROR_OUT_OF_MEMORY);
            break 'body;
        }

        for sub_configs_idx in 0..config.sub_configs_size as usize {
            let sub_config = &config.sub_configs[sub_configs_idx];
            let mut cache_bits_best = 0;
            let mut i_remaining_percent = remaining_percent / config.sub_configs_size;
            let mut i_percent_range = i_remaining_percent / 4;
            i_remaining_percent -= i_percent_range;

            if !vp8l_get_backward_references(
                width,
                height,
                argb,
                quality,
                low_effort != 0,
                sub_config.lz77,
                cache_bits_init,
                sub_config.do_no_cache != 0,
                hash_chain,
                &mut refs_array[0..],
                &mut cache_bits_best,
                prog,
                i_percent_range,
            ) {
                break 'body;
            }

            let n_cache = if sub_config.do_no_cache != 0 { 2 } else { 1 };
            for i_cache in 0..n_cache {
                let cache_bits_tmp = if i_cache == 0 { cache_bits_best } else { 0 };
                let mut histogram_bits = histogram_bits_in;
                // Speed-up: no need to study the no-cache case if it was already studied in i_cache == 0.
                if i_cache == 1 && cache_bits_best == 0 {
                    break;
                }

                // Reset the bit writer for this iteration.
                bw.reset(&bw_init);

                // Build histogram image and symbols from backward references.
                i_percent_range = i_remaining_percent / 3;
                i_remaining_percent -= i_percent_range;
                if !vp8l_get_histo_image_symbols(
                    width,
                    height,
                    &refs_array[i_cache],
                    quality,
                    low_effort != 0,
                    histogram_bits,
                    cache_bits_tmp,
                    &mut histogram_image,
                    &mut histogram_argb,
                    prog,
                    i_percent_range,
                ) {
                    break 'body;
                }
                // Create Huffman bit lengths and codes for each histogram image.
                let mut hi = histogram_image.take().expect("histogram image");
                let histogram_image_size = hi.size as usize;
                let bit_array_size = 5 * histogram_image_size;
                let mut huffman_codes: Vec<HuffmanTreeCode> =
                    vec![HuffmanTreeCode::default(); bit_array_size];
                if !get_huff_bit_lengths_and_codes(&mut hi, &mut huffman_codes) {
                    prog.set_error(ENC_ERROR_OUT_OF_MEMORY);
                    break 'body;
                }
                // Free combined histograms.
                drop(hi);

                // Color Cache parameters.
                if cache_bits_tmp > 0 {
                    bw.put_bits(1, 1);
                    bw.put_bits(cache_bits_tmp as u32, 4);
                } else {
                    bw.put_bits(0, 1);
                }

                // Huffman image + meta huffman.
                let mut histogram_image_size = 0u32;
                for i in 0..histogram_image_xysize as usize {
                    if histogram_argb[i] >= histogram_image_size {
                        histogram_image_size = histogram_argb[i] + 1;
                    }
                    histogram_argb[i] <<= 8;
                }

                let write_histogram_image = histogram_image_size > 1;
                bw.put_bits(write_histogram_image as u32, 1);
                if write_histogram_image {
                    vp8l_optimize_sampling(
                        &mut histogram_argb,
                        width,
                        height,
                        histogram_bits_in,
                        MAX_HUFFMAN_BITS,
                        &mut histogram_bits,
                    );
                    bw.put_bits((histogram_bits - 2) as u32, 3);
                    i_percent_range = i_remaining_percent / 2;
                    i_remaining_percent -= i_percent_range;
                    if !encode_image_no_huffman(
                        bw,
                        &histogram_argb,
                        &mut hash_chain_histogram,
                        &mut refs_array[2..],
                        sub(width, histogram_bits) as i32,
                        sub(height, histogram_bits) as i32,
                        quality,
                        low_effort,
                        prog,
                        i_percent_range,
                    ) {
                        break 'body;
                    }
                }

                // Store Huffman codes.
                let mut tokens;
                {
                    let mut max_tokens = 0;
                    // Find maximum number of symbols for the huffman tree-set.
                    for i in 0..5 * histogram_image_size as usize {
                        max_tokens = max_tokens.max(huffman_codes[i].num_symbols());
                    }
                    tokens = vec![HuffmanTreeToken::default(); max_tokens];
                    for i in 0..5 * histogram_image_size as usize {
                        store_huffman_code(bw, &mut huff_tree, &mut tokens, &huffman_codes[i]);
                        clear_huffman_tree_if_only_one_symbol(&mut huffman_codes[i]);
                    }
                }
                // Store actual literals.
                let hdr_size_tmp = (bw.num_bytes() - init_byte_position) as i32;
                if !store_image_to_bit_mask(
                    bw,
                    width,
                    histogram_bits,
                    &refs_array[i_cache],
                    &histogram_argb,
                    &huffman_codes,
                    prog,
                ) {
                    break 'body;
                }
                // Keep track of the smallest image so far.
                if bw.num_bytes() < bw_size_best {
                    bw_size_best = bw.num_bytes();
                    *cache_bits = cache_bits_tmp;
                    *hdr_size = hdr_size_tmp;
                    *data_size = (bw.num_bytes() - init_byte_position) as i32 - *hdr_size;
                    VP8LBitWriter::swap(bw, &mut bw_best);
                }
                drop(tokens);
            }
        }
        VP8LBitWriter::swap(bw, &mut bw_best);

        if !prog.report_progress(percent_start + remaining_percent) {
            break 'body;
        }
    }
    prog.error_code == 0
}

// ---------------------------------------------------------------------------------------------------------
// Transforms

// C: vp8l_enc.c:1107 `ApplySubtractGreen`
fn apply_subtract_green(enc: &mut VP8LEncoder, width: i32, height: i32, bw: &mut VP8LBitWriter) {
    bw.put_bits(TRANSFORM_PRESENT, 1);
    bw.put_bits(SUBTRACT_GREEN_TRANSFORM as u32, 2);
    vp8l_subtract_green_from_blue_and_red(&mut enc.argb, (width * height) as usize);
}

// C: vp8l_enc.c:1114 `ApplyPredictFilter`
fn apply_predict_filter(
    enc: &mut VP8LEncoder,
    width: i32,
    height: i32,
    quality: i32,
    low_effort: i32,
    used_subtract_green: i32,
    bw: &mut VP8LBitWriter,
    prog: &mut EncProgress,
    percent_range: i32,
    best_bits: &mut i32,
) -> bool {
    let near_lossless_strength = if enc.use_palette != 0 {
        100
    } else {
        enc.config.near_lossless
    };
    let max_bits = clamp_bits(
        width,
        height,
        enc.predictor_transform_bits,
        MIN_TRANSFORM_BITS,
        MAX_TRANSFORM_BITS,
        MAX_PREDICTOR_IMAGE_SIZE,
    );
    let min_bits = clamp_bits(
        width,
        height,
        max_bits
            - 2 * (if enc.config.method > 4 {
                enc.config.method - 4
            } else {
                0
            }),
        MIN_TRANSFORM_BITS,
        MAX_TRANSFORM_BITS,
        MAX_PREDICTOR_IMAGE_SIZE,
    );

    if !vp8l_residual_image(
        width,
        height,
        min_bits,
        max_bits,
        low_effort,
        &mut enc.argb,
        &mut enc.transform_data,
        near_lossless_strength,
        enc.config.exact,
        used_subtract_green,
        prog,
        percent_range / 2,
        best_bits,
    ) {
        return false;
    }
    bw.put_bits(TRANSFORM_PRESENT, 1);
    bw.put_bits(PREDICTOR_TRANSFORM as u32, 2);
    debug_assert!(*best_bits >= MIN_TRANSFORM_BITS && *best_bits <= MAX_TRANSFORM_BITS);
    bw.put_bits((*best_bits - MIN_TRANSFORM_BITS) as u32, NUM_TRANSFORM_BITS);
    encode_image_no_huffman(
        bw,
        &enc.transform_data,
        &mut enc.hash_chain,
        &mut enc.refs[0..],
        vp8l_sub_sample_size(width as u32, *best_bits as u32) as i32,
        vp8l_sub_sample_size(height as u32, *best_bits as u32) as i32,
        quality,
        low_effort,
        prog,
        percent_range - percent_range / 2,
    )
}

// C: vp8l_enc.c:1146 `ApplyCrossColorFilter`
fn apply_cross_color_filter(
    enc: &mut VP8LEncoder,
    width: i32,
    height: i32,
    quality: i32,
    low_effort: i32,
    bw: &mut VP8LBitWriter,
    prog: &mut EncProgress,
    percent_range: i32,
    best_bits: &mut i32,
) -> bool {
    let min_bits = enc.cross_color_transform_bits;

    if !vp8l_color_space_transform(
        width,
        height,
        min_bits,
        quality,
        &mut enc.argb,
        &mut enc.transform_data,
        prog,
        percent_range / 2,
        best_bits,
    ) {
        return false;
    }
    bw.put_bits(TRANSFORM_PRESENT, 1);
    bw.put_bits(CROSS_COLOR_TRANSFORM as u32, 2);
    debug_assert!(*best_bits >= MIN_TRANSFORM_BITS && *best_bits <= MAX_TRANSFORM_BITS);
    bw.put_bits((*best_bits - MIN_TRANSFORM_BITS) as u32, NUM_TRANSFORM_BITS);
    encode_image_no_huffman(
        bw,
        &enc.transform_data,
        &mut enc.hash_chain,
        &mut enc.refs[0..],
        vp8l_sub_sample_size(width as u32, *best_bits as u32) as i32,
        vp8l_sub_sample_size(height as u32, *best_bits as u32) as i32,
        quality,
        low_effort,
        prog,
        percent_range - percent_range / 2,
    )
}

// ---------------------------------------------------------------------------------------------------------

// C: vp8l_enc.c:1170 `WriteRiffHeader`
fn write_riff_header(pic: &WebPPicture, riff_size: usize, vp8l_size: usize) -> bool {
    let mut riff = [
        b'R',
        b'I',
        b'F',
        b'F',
        0,
        0,
        0,
        0,
        b'W',
        b'E',
        b'B',
        b'P',
        b'V',
        b'P',
        b'8',
        b'L',
        0,
        0,
        0,
        0,
        VP8L_MAGIC_BYTE,
    ];
    debug_assert!(riff.len() == RIFF_HEADER_SIZE + CHUNK_HEADER_SIZE + VP8L_SIGNATURE_SIZE);
    riff[TAG_SIZE..TAG_SIZE + 4].copy_from_slice(&(riff_size as u32).to_le_bytes());
    riff[RIFF_HEADER_SIZE + TAG_SIZE..RIFF_HEADER_SIZE + TAG_SIZE + 4]
        .copy_from_slice(&(vp8l_size as u32).to_le_bytes());
    pic_write(pic, &riff)
}

/// `pic->writer(data, size, pic)`; a missing writer counts as a write failure.
fn pic_write(pic: &WebPPicture, data: &[u8]) -> bool {
    match pic.writer.as_ref() {
        Some(w) => (w.borrow_mut())(data),
        None => false,
    }
}

// C: vp8l_enc.c:1182 `WriteImageSize`
fn write_image_size(pic: &WebPPicture, bw: &mut VP8LBitWriter) -> bool {
    let width = pic.width - 1;
    let height = pic.height - 1;
    bw.put_bits(width as u32, VP8L_IMAGE_SIZE_BITS as i32);
    bw.put_bits(height as u32, VP8L_IMAGE_SIZE_BITS as i32);
    !bw.error
}

// C: vp8l_enc.c:1193 `WriteRealAlphaAndVersion`
fn write_real_alpha_and_version(bw: &mut VP8LBitWriter, has_alpha: bool) -> bool {
    bw.put_bits(has_alpha as u32, 1);
    bw.put_bits(VP8L_VERSION, VP8L_VERSION_BITS as i32);
    !bw.error
}

// C: vp8l_enc.c:1200 `WriteImage`. Returns the coded size on success.
fn write_image(pic: &mut WebPPicture, bw: &mut VP8LBitWriter) -> Option<usize> {
    let webpll_data = bw.finish().to_vec();
    let webpll_size = bw.num_bytes();
    let vp8l_size = VP8L_SIGNATURE_SIZE + webpll_size;
    let pad = vp8l_size & 1;
    let riff_size = TAG_SIZE + CHUNK_HEADER_SIZE + vp8l_size + pad;

    if bw.error {
        pic_set_error(pic, EncodingError::OutOfMemory);
        return None;
    }

    if !write_riff_header(pic, riff_size, vp8l_size) || !pic_write(pic, &webpll_data[..webpll_size])
    {
        pic_set_error(pic, EncodingError::BadWrite);
        return None;
    }

    if pad != 0 {
        let pad_byte = [0u8; 1];
        if !pic_write(pic, &pad_byte) {
            pic_set_error(pic, EncodingError::BadWrite);
            return None;
        }
    }
    Some(CHUNK_HEADER_SIZE + riff_size)
}

// ---------------------------------------------------------------------------------------------------------

// C: vp8l_enc.c:1242 `AllocateTransformBuffer`: allocates the memory for argb (W x H) buffer, 2 rows of
// context for prediction and transform data.
fn allocate_transform_buffer(enc: &mut VP8LEncoder, width: i32, height: i32) -> bool {
    let image_size = width as u64 * height as u64;
    // VP8LResidualImage needs room for 2 scanlines of uint32 pixels with an extra pixel in each, plus 2 regular
    // scanlines of bytes.
    let argb_scratch_size: u64 = if enc.use_predict != 0 {
        (width as u64 + 1) * 2 + (width as u64 * 2).div_ceil(4)
    } else {
        0
    };
    let sub = |s: i32, b: i32| vp8l_sub_sample_size(s as u32, b as u32) as u64;
    let transform_data_size: u64 = if enc.use_predict != 0 || enc.use_cross_color != 0 {
        sub(width, MIN_TRANSFORM_BITS) * sub(height, MIN_TRANSFORM_BITS)
    } else {
        0
    };
    let max_alignment_in_words: u64 = 31u64.div_ceil(4); // (WEBP_ALIGN_CST + sizeof(uint32_t) - 1) / sizeof
    let mem_size = image_size
        + max_alignment_in_words
        + argb_scratch_size
        + max_alignment_in_words
        + transform_data_size;
    if enc.transform_mem_size == 0 || mem_size > enc.transform_mem_size {
        enc.argb = vec![0u32; image_size as usize];
        enc.transform_data = vec![0u32; transform_data_size as usize];
        enc.transform_mem_size = mem_size;
        enc.argb_content = VP8LEncoderARGBContent::None;
    } else {
        if (enc.argb.len() as u64) < image_size {
            enc.argb.resize(image_size as usize, 0);
        }
        if (enc.transform_data.len() as u64) < transform_data_size {
            enc.transform_data.resize(transform_data_size as usize, 0);
        }
    }
    enc.current_width = width;
    true
}

// C: vp8l_enc.c:1283 `MakeInputImageCopy`
fn make_input_image_copy(enc: &mut VP8LEncoder) -> bool {
    let picture = enc.pic;
    let width = picture.width;
    let height = picture.height;

    if !allocate_transform_buffer(enc, width, height) {
        return false;
    }
    if enc.argb_content == VP8LEncoderARGBContent::ARGB {
        return true;
    }
    {
        let (w, stride) = (width as usize, picture.argb_stride as usize);
        for y in 0..height as usize {
            enc.argb[y * w..y * w + w].copy_from_slice(&picture.argb[y * stride..y * stride + w]);
        }
    }
    enc.argb_content = VP8LEncoderARGBContent::ARGB;
    debug_assert!(enc.current_width == width);
    true
}

// ---------------------------------------------------------------------------------------------------------

const APPLY_PALETTE_GREEDY_MAX: i32 = 4;
const PALETTE_INV_SIZE_BITS: u32 = 11;
const PALETTE_INV_SIZE: usize = 1 << PALETTE_INV_SIZE_BITS;

// C: vp8l_enc.c:1310 `SearchColorGreedy`
#[inline]
fn search_color_greedy(palette: &[u32], color: u32) -> u32 {
    if color == palette[0] {
        return 0;
    }
    if color == palette[1] {
        return 1;
    }
    if color == palette[2] {
        return 2;
    }
    3
}

// C: vp8l_enc.c:1322 `ApplyPaletteHash0`
#[inline]
fn apply_palette_hash0(color: u32) -> u32 {
    // Focus on the green color.
    (color >> 8) & 0xff
}

// C: vp8l_enc.c:1330 `ApplyPaletteHash1`
#[inline]
fn apply_palette_hash1(color: u32) -> u32 {
    // Forget about alpha.
    (((color & 0x00ff_ffff) as u64).wrapping_mul(4222244071u64) as u32)
        >> (32 - PALETTE_INV_SIZE_BITS)
}

// C: vp8l_enc.c:1336 `ApplyPaletteHash2`
#[inline]
fn apply_palette_hash2(color: u32) -> u32 {
    // Forget about alpha.
    (((color & 0x00ff_ffff) as u64).wrapping_mul((1u64 << 31) - 1) as u32)
        >> (32 - PALETTE_INV_SIZE_BITS)
}

// C: vp8l_enc.c:1343 `APPLY_PALETTE_FOR`: use 1 pixel cache for ARGB pixels.
fn apply_palette_for<F: Fn(u32) -> u32>(
    src: &[u32],
    src_stride: usize,
    dst: &mut [u32],
    dst_stride: usize,
    palette: &[u32],
    width: usize,
    height: usize,
    xbits: i32,
    tmp_row: &mut [u8],
    color_index: F,
) {
    let mut prev_pix = palette[0];
    let mut prev_idx: u32 = 0;
    for y in 0..height {
        let srow = &src[y * src_stride..];
        for x in 0..width {
            let pix = srow[x];
            if pix != prev_pix {
                prev_idx = color_index(pix);
                prev_pix = pix;
            }
            tmp_row[x] = prev_idx as u8;
        }
        vp8l_bundle_color_map(tmp_row, width, xbits, &mut dst[y * dst_stride..]);
    }
}

// C: vp8l_enc.c:1366 `ApplyPalette`: remap argb values in src[] to packed palettes entries in dst[].
fn apply_palette(
    src: &[u32],
    src_stride: i32,
    dst: &mut [u32],
    dst_stride: i32,
    palette: &[u32],
    palette_size: i32,
    width: i32,
    height: i32,
    xbits: i32,
) -> bool {
    let mut tmp_row = vec![0u8; width as usize];
    let (ss, ds, w, h) = (
        src_stride as usize,
        dst_stride as usize,
        width as usize,
        height as usize,
    );

    if palette_size < APPLY_PALETTE_GREEDY_MAX {
        apply_palette_for(
            src,
            ss,
            dst,
            ds,
            palette,
            w,
            h,
            xbits,
            &mut tmp_row,
            |pix| search_color_greedy(palette, pix),
        );
    } else {
        let mut buffer = [0xffffu16; PALETTE_INV_SIZE];
        let hash_functions: [fn(u32) -> u32; 3] = [
            apply_palette_hash0,
            apply_palette_hash1,
            apply_palette_hash2,
        ];

        // Try to find a perfect hash function able to go from a color to an index within
        // 1 << PALETTE_INV_SIZE_BITS in order to build a hash map to go from color to index in palette.
        let mut i = 0;
        while i < 3 {
            let mut use_lut = true;
            // Set each element in buffer to max uint16_t.
            buffer.fill(0xffff);
            for j in 0..palette_size as usize {
                let ind = hash_functions[i](palette[j]) as usize;
                if buffer[ind] != 0xffff {
                    use_lut = false;
                    break;
                } else {
                    buffer[ind] = j as u16;
                }
            }
            if use_lut {
                break;
            }
            i += 1;
        }

        if i == 0 {
            apply_palette_for(
                src,
                ss,
                dst,
                ds,
                palette,
                w,
                h,
                xbits,
                &mut tmp_row,
                |pix| buffer[apply_palette_hash0(pix) as usize] as u32,
            );
        } else if i == 1 {
            apply_palette_for(
                src,
                ss,
                dst,
                ds,
                palette,
                w,
                h,
                xbits,
                &mut tmp_row,
                |pix| buffer[apply_palette_hash1(pix) as usize] as u32,
            );
        } else if i == 2 {
            apply_palette_for(
                src,
                ss,
                dst,
                ds,
                palette,
                w,
                h,
                xbits,
                &mut tmp_row,
                |pix| buffer[apply_palette_hash2(pix) as usize] as u32,
            );
        } else {
            let mut idx_map = [0u32; MAX_PALETTE_SIZE];
            let mut palette_sorted = [0u32; MAX_PALETTE_SIZE];
            prepare_map_to_palette(
                palette,
                palette_size as u32,
                &mut palette_sorted,
                &mut idx_map,
            );
            apply_palette_for(
                src,
                ss,
                dst,
                ds,
                palette,
                w,
                h,
                xbits,
                &mut tmp_row,
                |pix| idx_map[search_color_no_idx(&palette_sorted, pix, palette_size) as usize],
            );
        }
    }
    true
}

// C: vp8l_enc.c:1431 `MapImageFromPalette`. Note: expects "enc->palette" to be set properly.
fn map_image_from_palette(enc: &mut VP8LEncoder) -> bool {
    let pic = enc.pic;
    let width = pic.width;
    let height = pic.height;
    let palette_size = enc.palette_size;

    // Replace each input pixel by corresponding palette index. This is done line by line.
    let xbits = if palette_size <= 4 {
        if palette_size <= 2 {
            3
        } else {
            2
        }
    } else if palette_size <= 16 {
        1
    } else {
        0
    };

    if !allocate_transform_buffer(
        enc,
        vp8l_sub_sample_size(width as u32, xbits as u32) as i32,
        height,
    ) {
        return false;
    }
    let cw = enc.current_width;
    if !apply_palette(
        &pic.argb,
        pic.argb_stride,
        &mut enc.argb,
        cw,
        &enc.palette,
        palette_size,
        width,
        height,
        xbits,
    ) {
        return false;
    }
    enc.argb_content = VP8LEncoderARGBContent::Palette;
    true
}

// C: vp8l_enc.c:1459 `EncodePalette`: save palette[] to bitstream.
fn encode_palette(
    bw: &mut VP8LBitWriter,
    low_effort: i32,
    enc: &mut VP8LEncoder,
    prog: &mut EncProgress,
    percent_range: i32,
) -> bool {
    let mut tmp_palette = [0u32; MAX_PALETTE_SIZE];
    let palette_size = enc.palette_size;
    let palette = &enc.palette;
    // If the last element is 0, do not store it and count on automatic palette 0-filling. This can only happen
    // if there is no pixel packing, hence if there are strictly more than 16 colors (after 0 is removed).
    let encoded_palette_size: usize =
        if palette[palette_size as usize - 1] == 0 && palette_size > 17 {
            palette_size as usize - 1
        } else {
            palette_size as usize
        };
    bw.put_bits(TRANSFORM_PRESENT, 1);
    bw.put_bits(COLOR_INDEXING_TRANSFORM as u32, 2);
    debug_assert!(palette_size >= 1 && palette_size <= MAX_PALETTE_SIZE as i32);
    bw.put_bits((encoded_palette_size - 1) as u32, 8);
    let mut i = encoded_palette_size - 1;
    while i >= 1 {
        tmp_palette[i] = vp8l_sub_pixels(palette[i], palette[i - 1]);
        i -= 1;
    }
    tmp_palette[0] = palette[0];
    encode_image_no_huffman(
        bw,
        &tmp_palette,
        &mut enc.hash_chain,
        &mut enc.refs[0..],
        encoded_palette_size as i32,
        1,
        20,
        low_effort,
        prog,
        percent_range,
    )
}

// ---------------------------------------------------------------------------------------------------------
// VP8LEncoder

// C: vp8l_enc.c:1489 `VP8LEncoderNew`
fn vp8l_encoder_new<'a>(config: &'a WebPConfig, picture: &'a WebPPicture) -> VP8LEncoder<'a> {
    VP8LEncoder {
        config,
        pic: picture,
        argb: Vec::new(),
        argb_content: VP8LEncoderARGBContent::None,
        transform_data: Vec::new(),
        transform_mem_size: 0,
        current_width: 0,
        histo_bits: 0,
        predictor_transform_bits: 0,
        cross_color_transform_bits: 0,
        cache_bits: 0,
        use_cross_color: 0,
        use_subtract_green: 0,
        use_predict: 0,
        use_palette: 0,
        palette_size: 0,
        palette: [0; MAX_PALETTE_SIZE],
        palette_sorted: [0; MAX_PALETTE_SIZE],
        refs: [
            VP8LBackwardRefs::default(),
            VP8LBackwardRefs::default(),
            VP8LBackwardRefs::default(),
            VP8LBackwardRefs::default(),
        ],
        hash_chain: VP8LHashChain::default(),
    }
}

// ---------------------------------------------------------------------------------------------------------
// Main call

// C: vp8l_enc.c:1529 `EncodeStreamHook`
fn encode_stream_hook(
    config: &WebPConfig,
    picture: &WebPPicture,
    bw: &mut VP8LBitWriter,
    enc: &mut VP8LEncoder,
    crunch_configs: &[CrunchConfig],
    num_crunch_configs: usize,
    red_and_blue_transformed_always_zero: bool,
    stats: &mut Option<WebPAuxStats>,
    prog: &mut EncProgress,
) -> bool {
    let quality = config.quality as i32;
    let low_effort = (config.method == 0) as i32;
    let width = picture.width;
    let height = picture.height;
    let byte_position = bw.num_bytes();
    prog.percent = 2; // for WebPProgressHook
    let mut hdr_size = 0;
    let mut data_size = 0;
    let mut best_size = usize::MAX;
    let bw_init = VP8LBitWriter {
        bits: bw.bits,
        used: bw.used,
        buf: Vec::new(),
        cur: bw.cur,
        error: bw.error,
    };
    let (mut bw_best, bw_best_ok) = VP8LBitWriter::init(0);
    let mut tested_palettes: Vec<[u32; MAX_PALETTE_SIZE]> =
        vec![[0u32; MAX_PALETTE_SIZE]; PaletteSorting::PaletteSortingNum as usize];
    let mut num_tested_palettes = 0usize;

    'body: {
        if !bw_best_ok || (num_crunch_configs > 1 && !bw.clone_into_writer(&mut bw_best)) {
            prog.set_error(ENC_ERROR_OUT_OF_MEMORY);
            break 'body;
        }

        for idx in 0..num_crunch_configs {
            let entropy_idx = crunch_configs[idx].entropy_idx;
            let mut remaining_percent = 97 / num_crunch_configs as i32;
            let mut percent_range;
            let mut predictor_transform_bits = 0;
            let mut cross_color_transform_bits = 0;
            enc.use_palette = (entropy_idx == EntropyIx::Palette as i32
                || entropy_idx == EntropyIx::PaletteAndSpatial as i32)
                as i32;
            enc.use_subtract_green = (entropy_idx == EntropyIx::SubGreen as i32
                || entropy_idx == EntropyIx::SpatialSubGreen as i32)
                as i32;
            enc.use_predict = (entropy_idx == EntropyIx::Spatial as i32
                || entropy_idx == EntropyIx::SpatialSubGreen as i32
                || entropy_idx == EntropyIx::PaletteAndSpatial as i32)
                as i32;
            // When using a palette, R/B==0, hence no need to test for cross-color.
            if low_effort != 0 || enc.use_palette != 0 {
                enc.use_cross_color = 0;
            } else {
                enc.use_cross_color = if red_and_blue_transformed_always_zero {
                    0
                } else {
                    enc.use_predict
                };
            }
            // Reset any parameter in the encoder that is set in the previous iteration.
            enc.cache_bits = 0;
            vp8l_backward_refs_clear(&mut enc.refs[0]);
            vp8l_backward_refs_clear(&mut enc.refs[1]);

            // Apply near-lossless preprocessing.
            let use_near_lossless =
                config.near_lossless < 100 && enc.use_palette == 0 && enc.use_predict == 0;
            if use_near_lossless {
                if !allocate_transform_buffer(enc, width, height) {
                    break 'body;
                }
                if enc.argb_content != VP8LEncoderARGBContent::NearLossless
                    && !vp8_apply_near_lossless_raw(
                        &picture.argb,
                        width,
                        height,
                        picture.argb_stride,
                        config.near_lossless,
                        &mut enc.argb,
                    )
                {
                    prog.set_error(ENC_ERROR_OUT_OF_MEMORY);
                    break 'body;
                }
                enc.argb_content = VP8LEncoderARGBContent::NearLossless;
            } else {
                enc.argb_content = VP8LEncoderARGBContent::None;
            }

            // Encode palette
            if enc.use_palette != 0 {
                let mut is_duplicate = false;
                let palette_size = enc.palette_size as usize;
                let pimg = PaletteImage {
                    argb: &picture.argb,
                    argb_stride: picture.argb_stride,
                    width: picture.width,
                    height: picture.height,
                };
                if !palette_sort(
                    crunch_configs[idx].palette_sorting_type,
                    &pimg,
                    &enc.palette_sorted,
                    enc.palette_size as u32,
                    &mut enc.palette,
                ) {
                    prog.set_error(ENC_ERROR_OUT_OF_MEMORY);
                    break 'body;
                }
                if idx == 0
                    || crunch_configs[idx].entropy_idx != crunch_configs[idx - 1].entropy_idx
                {
                    num_tested_palettes = 0;
                }
                for p in 0..num_tested_palettes {
                    if tested_palettes[p][..palette_size] == enc.palette[..palette_size] {
                        is_duplicate = true;
                        break;
                    }
                }
                if is_duplicate {
                    let pct = prog.percent + remaining_percent;
                    if !prog.report_progress(pct) {
                        break 'body;
                    }
                    continue;
                }
                debug_assert!(num_tested_palettes < PaletteSorting::PaletteSortingNum as usize);
                tested_palettes[num_tested_palettes][..palette_size]
                    .copy_from_slice(&enc.palette[..palette_size]);
                num_tested_palettes += 1;
                percent_range = remaining_percent / 4;
                if !encode_palette(bw, low_effort, enc, prog, percent_range) {
                    break 'body;
                }
                remaining_percent -= percent_range;
                if !map_image_from_palette(enc) {
                    break 'body;
                }
                // If using a color cache, do not have it bigger than the number of colors.
                if enc.palette_size < (1 << MAX_COLOR_CACHE_BITS) {
                    enc.cache_bits = bits_log2_floor(enc.palette_size as u32) + 1;
                }
            }
            // In case image is not packed.
            if enc.argb_content != VP8LEncoderARGBContent::NearLossless
                && enc.argb_content != VP8LEncoderARGBContent::Palette
                && !make_input_image_copy(enc)
            {
                break 'body;
            }

            // -----------------------------------------------------------------------------------------
            // Apply transforms and write transform data.

            if enc.use_subtract_green != 0 {
                let cw = enc.current_width;
                apply_subtract_green(enc, cw, height, bw);
            }

            if enc.use_predict != 0 {
                percent_range = remaining_percent / 3;
                let cw = enc.current_width;
                let usg = enc.use_subtract_green;
                if !apply_predict_filter(
                    enc,
                    cw,
                    height,
                    quality,
                    low_effort,
                    usg,
                    bw,
                    prog,
                    percent_range,
                    &mut predictor_transform_bits,
                ) {
                    break 'body;
                }
                remaining_percent -= percent_range;
            }

            if enc.use_cross_color != 0 {
                percent_range = remaining_percent / 2;
                let cw = enc.current_width;
                if !apply_cross_color_filter(
                    enc,
                    cw,
                    height,
                    quality,
                    low_effort,
                    bw,
                    prog,
                    percent_range,
                    &mut cross_color_transform_bits,
                ) {
                    break 'body;
                }
                remaining_percent -= percent_range;
            }

            bw.put_bits(0, 1); // No more transforms (!TRANSFORM_PRESENT).

            // -----------------------------------------------------------------------------------------
            // Encode and write the transformed image.
            let cw = enc.current_width;
            let mut cache_bits = enc.cache_bits;
            let histo_bits = enc.histo_bits;
            if !encode_image_internal(
                bw,
                &enc.argb,
                &mut enc.hash_chain,
                &mut enc.refs[..],
                cw,
                height,
                quality,
                low_effort,
                &crunch_configs[idx],
                &mut cache_bits,
                histo_bits,
                byte_position,
                &mut hdr_size,
                &mut data_size,
                prog,
                remaining_percent,
            ) {
                break 'body;
            }
            enc.cache_bits = cache_bits;

            // If we are better than what we already have.
            if bw.num_bytes() < best_size {
                best_size = bw.num_bytes();
                // Store the BitWriter.
                VP8LBitWriter::swap(bw, &mut bw_best);
                // Update the stats.
                if let Some(stats) = stats.as_mut() {
                    stats.lossless_features = 0;
                    if enc.use_predict != 0 {
                        stats.lossless_features |= 1;
                    }
                    if enc.use_cross_color != 0 {
                        stats.lossless_features |= 2;
                    }
                    if enc.use_subtract_green != 0 {
                        stats.lossless_features |= 4;
                    }
                    if enc.use_palette != 0 {
                        stats.lossless_features |= 8;
                    }
                    stats.histogram_bits = enc.histo_bits;
                    stats.transform_bits = predictor_transform_bits;
                    stats.cross_color_transform_bits = cross_color_transform_bits;
                    stats.cache_bits = enc.cache_bits;
                    stats.palette_size = enc.palette_size;
                    stats.lossless_size = (best_size - byte_position) as i32;
                    stats.lossless_hdr_size = hdr_size;
                    stats.lossless_data_size = data_size;
                }
            }
            // Reset the bit writer for the following iteration if any.
            if num_crunch_configs > 1 {
                bw.reset(&bw_init);
            }
        }
        VP8LBitWriter::swap(&mut bw_best, bw);
    }
    // The hook should return false in case of error.
    prog.error_code == 0
}

/// Everything the side thread of [`vp8l_encode_stream`] reads (all owned, the job is `'static`).
struct SideJob {
    config: WebPConfig,
    width: i32,
    height: i32,
    argb: Vec<u32>,
    argb_stride: i32,
    histo_bits: i32,
    predictor_transform_bits: i32,
    cross_color_transform_bits: i32,
    palette_size: i32,
    palette: [u32; MAX_PALETTE_SIZE],
    palette_sorted: [u32; MAX_PALETTE_SIZE],
    crunch_configs: [CrunchConfig; CRUNCH_CONFIGS_MAX],
    num_crunch_configs: usize,
    red_and_blue_transformed_always_zero: bool,
    stats: Option<WebPAuxStats>,
    bw: VP8LBitWriter,
}

/// What the side thread hands back (C: `bw_side`, `stats_side`, `picture_side.error_code`).
struct SideStream {
    bw: VP8LBitWriter,
    stats: Option<WebPAuxStats>,
    error_code: i32,
}

impl Default for SideStream {
    fn default() -> Self {
        SideStream {
            bw: VP8LBitWriter::init(0).0,
            stats: None,
            error_code: 0,
        }
    }
}

/// C: `EncodeStreamHook` run on the side thread with `params_side` (the side picture is a copy of the main one).
fn run_side_job(slot: &Mutex<SideStream>, job: &SideJob) -> bool {
    let mut bw = VP8LBitWriter {
        bits: job.bw.bits,
        used: job.bw.used,
        buf: job.bw.buf.clone(),
        cur: job.bw.cur,
        error: job.bw.error,
    };
    let side_pic = WebPPicture {
        use_argb: 1,
        width: job.width,
        height: job.height,
        argb: job.argb.clone(),
        argb_stride: job.argb_stride,
        progress_hook: None, // Progress hook is not thread-safe.
        ..Default::default()
    };
    let mut prog = EncProgress::default();
    let mut stats = job.stats;
    let mut enc_side = vp8l_encoder_new(&job.config, &side_pic);
    let ok = if !encoder_init(&mut enc_side) {
        prog.set_error(ENC_ERROR_OUT_OF_MEMORY);
        false
    } else {
        // Copy the values that were computed for the main encoder.
        enc_side.histo_bits = job.histo_bits;
        enc_side.predictor_transform_bits = job.predictor_transform_bits;
        enc_side.cross_color_transform_bits = job.cross_color_transform_bits;
        enc_side.palette_size = job.palette_size;
        enc_side.palette = job.palette;
        enc_side.palette_sorted = job.palette_sorted;
        encode_stream_hook(
            &job.config,
            &side_pic,
            &mut bw,
            &mut enc_side,
            &job.crunch_configs,
            job.num_crunch_configs,
            job.red_and_blue_transformed_always_zero,
            &mut stats,
            &mut prog,
        )
    };
    let mut s = slot.lock().unwrap_or_else(|e| e.into_inner());
    s.bw = bw;
    s.stats = stats;
    s.error_code = prog.error_code;
    ok
}

/// C: vp8l_enc.c:1732 `VP8LEncodeStream`: encodes the main image stream using the supplied bit writer.
/// Returns false in case of error (stored in `picture.error_code`).
pub fn vp8l_encode_stream(
    config: &WebPConfig,
    picture: &mut WebPPicture,
    bw_main: &mut VP8LBitWriter,
) -> bool {
    let mut crunch_configs = [CrunchConfig::default(); CRUNCH_CONFIGS_MAX];
    let mut prog = progress_of(picture);
    let mut stats = picture.stats.take();
    {
        let pic: &WebPPicture = picture;
        let mut enc_main = vp8l_encoder_new(config, pic);
        'body: {
            // Analyze image (entropy, num_palettes etc)
            let analysis = encoder_analyze(&mut enc_main, &mut crunch_configs);
            let (num_crunch_configs_main, red_and_blue_transformed_always_zero) = match analysis {
                Some(a) if encoder_init(&mut enc_main) => a,
                _ => {
                    prog.set_error(ENC_ERROR_OUT_OF_MEMORY);
                    break 'body;
                }
            };
            // Split the configs between the main and side threads (if any).
            let mut num_crunch_configs_main = num_crunch_configs_main;
            let mut num_crunch_configs_side = 0;
            let mut side_configs = [CrunchConfig::default(); CRUNCH_CONFIGS_MAX];
            if config.thread_level > 0 {
                num_crunch_configs_side = num_crunch_configs_main / 2;
                for idx in 0..num_crunch_configs_side {
                    side_configs[idx] =
                        crunch_configs[num_crunch_configs_main - num_crunch_configs_side + idx];
                }
            }
            num_crunch_configs_main -= num_crunch_configs_side;

            let wi = webp_get_worker_interface();
            let mut worker_side = WebPWorker::new();
            let side_slot = Arc::new(Mutex::new(SideStream::default()));
            let mut side_ok = true;
            'launch: {
                if num_crunch_configs_side != 0 {
                    // Create the side parameters: a side picture (the error_code is not thread-safe), a side
                    // bit writer (a clone of the main one) and, in the job, a side encoder.
                    let (mut bw_side, ok) = VP8LBitWriter::init(0);
                    if !ok || !bw_main.clone_into_writer(&mut bw_side) {
                        prog.set_error(ENC_ERROR_OUT_OF_MEMORY);
                        side_ok = false;
                        break 'launch;
                    }
                    let side = SideJob {
                        config: *config,
                        width: pic.width,
                        height: pic.height,
                        argb: pic.argb.clone(),
                        argb_stride: pic.argb_stride,
                        histo_bits: enc_main.histo_bits,
                        predictor_transform_bits: enc_main.predictor_transform_bits,
                        cross_color_transform_bits: enc_main.cross_color_transform_bits,
                        palette_size: enc_main.palette_size,
                        palette: enc_main.palette,
                        palette_sorted: enc_main.palette_sorted,
                        crunch_configs: side_configs,
                        num_crunch_configs: num_crunch_configs_side,
                        red_and_blue_transformed_always_zero,
                        // C: `memcpy(&stats_side, picture->stats)` at launch time
                        stats,
                        bw: bw_side,
                    };
                    wi.init(&mut worker_side);
                    let slot = Arc::clone(&side_slot);
                    worker_side.hook = Some(Box::new(move || run_side_job(&slot, &side)));
                    // Start the second thread if needed.
                    if !wi.reset(&mut worker_side) {
                        prog.set_error(ENC_ERROR_OUT_OF_MEMORY);
                        side_ok = false;
                        break 'launch;
                    }
                    wi.launch(&mut worker_side);
                }
            }
            if side_ok {
                // Execute the main thread (same call as the C worker_main hook).
                let main_pic = pic;
                let enc_ref = &mut enc_main;
                let stats_ref = &mut stats;
                let prog_ref = &mut prog;
                let crunch_ref = &crunch_configs;
                let bw_ref: &mut VP8LBitWriter = bw_main;
                // `Execute` runs the hook on this thread: a scoped closure over local borrows cannot be a
                // `'static` worker hook, so the main job is called directly (identical to Execute + Sync).
                let ok_main = encode_stream_hook(
                    config,
                    main_pic,
                    bw_ref,
                    enc_ref,
                    crunch_ref,
                    num_crunch_configs_main,
                    red_and_blue_transformed_always_zero,
                    stats_ref,
                    prog_ref,
                );
                if num_crunch_configs_side != 0 {
                    // Wait for the second thread.
                    let ok_side = wi.sync(&mut worker_side);
                    wi.end(&mut worker_side);
                    let mut side = side_slot.lock().unwrap_or_else(|e| e.into_inner());
                    if !ok_main || !ok_side {
                        if prog.error_code == 0 {
                            prog.set_error(side.error_code);
                        }
                    } else if side.bw.num_bytes() < bw_main.num_bytes() {
                        VP8LBitWriter::swap(bw_main, &mut side.bw);
                        if stats.is_some() {
                            stats = side.stats;
                        }
                    }
                }
            } else {
                wi.end(&mut worker_side);
            }
        }
    }
    picture.stats = stats;
    if prog.error_code != 0 {
        pic_set_error(picture, error_from_i32(prog.error_code));
    }
    picture.error_code == EncodingError::Ok
}

/// C: vp8l_enc.c:1890 `VP8LEncodeImage`: encodes the picture (RIFF/VP8L chunk through `picture.writer`).
pub fn vp8l_encode_image(config: &WebPConfig, picture: &mut WebPPicture) -> bool {
    let mut percent = 0;
    let width = picture.width;
    let height = picture.height;
    // Initialize BitWriter with size corresponding to 16 bpp to photo images and 8 bpp for graphical images.
    let initial_size = if config.image_hint == ImageHint::Graph as i32 {
        width.wrapping_mul(height)
    } else {
        width.wrapping_mul(height).wrapping_mul(2)
    };
    let (mut bw, ok) = VP8LBitWriter::init(initial_size.max(0) as usize);
    'body: {
        if !ok {
            pic_set_error(picture, EncodingError::OutOfMemory);
            break 'body;
        }

        if !pic_report_progress(picture, 1, &mut percent) {
            pic_set_error(picture, EncodingError::UserAbort);
            break 'body;
        }
        // Reset stats (for pure lossless coding)
        if let Some(stats) = picture.stats.as_mut() {
            *stats = WebPAuxStats::default();
            stats.psnr = [99.0; 5];
        }

        // Write image size.
        if !write_image_size(picture, &mut bw) {
            pic_set_error(picture, EncodingError::OutOfMemory);
            break 'body;
        }

        let has_alpha = picture_has_transparency(picture);
        // Write the non-trivial Alpha flag and lossless version.
        if !write_real_alpha_and_version(&mut bw, has_alpha) {
            pic_set_error(picture, EncodingError::OutOfMemory);
            break 'body;
        }

        if !pic_report_progress(picture, 2, &mut percent) {
            pic_set_error(picture, EncodingError::UserAbort);
            break 'body;
        }

        // Encode main image stream.
        if !vp8l_encode_stream(config, picture, &mut bw) {
            break 'body;
        }

        if !pic_report_progress(picture, 99, &mut percent) {
            pic_set_error(picture, EncodingError::UserAbort);
            break 'body;
        }

        // Finish the RIFF chunk.
        let coded_size = match write_image(picture, &mut bw) {
            Some(c) => c,
            None => break 'body,
        };

        if !pic_report_progress(picture, 100, &mut percent) {
            pic_set_error(picture, EncodingError::UserAbort);
            break 'body;
        }

        // Save size.
        if let Some(stats) = picture.stats.as_mut() {
            stats.coded_size += coded_size as i32;
            stats.lossless_size = coded_size as i32;
        }

        if !picture.extra_info.is_empty() {
            let mb_w = ((width + 15) >> 4) as usize;
            let mb_h = ((height + 15) >> 4) as usize;
            // extra_info elements are `uint32_t` in C.
            let n = (mb_w * mb_h * 4).min(picture.extra_info.len());
            picture.extra_info[..n].fill(0);
        }
    }
    if bw.error {
        pic_set_error(picture, EncodingError::OutOfMemory);
    }
    bw.wipe_out();
    picture.error_code == EncodingError::Ok
}
