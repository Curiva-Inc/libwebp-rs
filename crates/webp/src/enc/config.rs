// Port of src/enc/config_enc.c and the WebPConfig/WebPPreset part of src/webp/encode.h.
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! Encoder configuration (`WebPConfig`), presets and validation.
//!
//! All fields keep the C `int`/`float` types so that out-of-range values (which `validate_config` must reject)
//! can be represented; `image_hint` is the integer value of `WebPImageHint`.

use crate::types::{ImageHint, Preset, ENCODER_ABI_VERSION};

/// C: encode.h `WebPConfig`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WebPConfig {
    pub lossless: i32,
    pub quality: f32,
    pub method: i32,
    /// `WebPImageHint` as an integer (see [`ImageHint`]).
    pub image_hint: i32,
    pub target_size: i32,
    pub target_psnr: f32,
    pub segments: i32,
    pub sns_strength: i32,
    pub filter_strength: i32,
    pub filter_sharpness: i32,
    pub filter_type: i32,
    pub autofilter: i32,
    pub alpha_compression: i32,
    pub alpha_filtering: i32,
    pub alpha_quality: i32,
    pub pass: i32,
    pub show_compressed: i32,
    pub preprocessing: i32,
    pub partitions: i32,
    pub partition_limit: i32,
    pub emulate_jpeg_size: i32,
    pub thread_level: i32,
    pub low_memory: i32,
    pub near_lossless: i32,
    pub exact: i32,
    pub use_delta_palette: i32,
    pub use_sharp_yuv: i32,
    pub qmin: i32,
    pub qmax: i32,
}

impl Default for WebPConfig {
    /// `WebPConfigInit()`: the default preset at quality 75.
    fn default() -> Self {
        let mut c = WebPConfig::zeroed();
        let ok = webp_config_init_internal(&mut c, Preset::Default, 75.0, ENCODER_ABI_VERSION);
        debug_assert!(ok);
        c
    }
}

impl WebPConfig {
    /// All-zero configuration (the state of an uninitialised C struct; not valid).
    pub fn zeroed() -> Self {
        WebPConfig {
            lossless: 0,
            quality: 0.0,
            method: 0,
            image_hint: 0,
            target_size: 0,
            target_psnr: 0.0,
            segments: 0,
            sns_strength: 0,
            filter_strength: 0,
            filter_sharpness: 0,
            filter_type: 0,
            autofilter: 0,
            alpha_compression: 0,
            alpha_filtering: 0,
            alpha_quality: 0,
            pass: 0,
            show_compressed: 0,
            preprocessing: 0,
            partitions: 0,
            partition_limit: 0,
            emulate_jpeg_size: 0,
            thread_level: 0,
            low_memory: 0,
            near_lossless: 0,
            exact: 0,
            use_delta_palette: 0,
            use_sharp_yuv: 0,
            qmin: 0,
            qmax: 0,
        }
    }
}

/// `WEBP_ABI_IS_INCOMPATIBLE(a, b)`: major versions differ.
fn abi_is_incompatible(a: i32, b: i32) -> bool {
    (a >> 8) != (b >> 8)
}

/// C: config_enc.c:WebPConfigInitInternal. Returns false when the ABI versions are incompatible or the
/// resulting configuration does not validate (e.g. `quality` out of range).
pub fn webp_config_init_internal(
    config: &mut WebPConfig,
    preset: Preset,
    quality: f32,
    version: i32,
) -> bool {
    if abi_is_incompatible(version, ENCODER_ABI_VERSION) {
        return false;
    }
    config.quality = quality;
    config.target_size = 0;
    config.target_psnr = 0.0;
    config.method = 4;
    config.sns_strength = 50;
    config.filter_strength = 60; // mid-filtering
    config.filter_sharpness = 0;
    config.filter_type = 1; // default: strong (so U/V is filtered too)
    config.partitions = 0;
    config.segments = 4;
    config.pass = 1;
    config.qmin = 0;
    config.qmax = 100;
    config.show_compressed = 0;
    config.preprocessing = 0;
    config.autofilter = 0;
    config.partition_limit = 0;
    config.alpha_compression = 1;
    config.alpha_filtering = 1;
    config.alpha_quality = 100;
    config.lossless = 0;
    config.exact = 0;
    config.image_hint = ImageHint::Default as i32;
    config.emulate_jpeg_size = 0;
    config.thread_level = 0;
    config.low_memory = 0;
    config.near_lossless = 100;
    config.use_sharp_yuv = 0;
    // `use_delta_palette` is not touched by the C code (reserved field).

    match preset {
        Preset::Picture => {
            config.sns_strength = 80;
            config.filter_sharpness = 4;
            config.filter_strength = 35;
            config.preprocessing &= !2; // no dithering
        }
        Preset::Photo => {
            config.sns_strength = 80;
            config.filter_sharpness = 3;
            config.filter_strength = 30;
            config.preprocessing |= 2;
        }
        Preset::Drawing => {
            config.sns_strength = 25;
            config.filter_sharpness = 6;
            config.filter_strength = 10;
        }
        Preset::Icon => {
            config.sns_strength = 0;
            config.filter_strength = 0; // disable filtering to retain sharpness
            config.preprocessing &= !2; // no dithering
        }
        Preset::Text => {
            config.sns_strength = 0;
            config.filter_strength = 0; // disable filtering to retain sharpness
            config.preprocessing &= !2; // no dithering
            config.segments = 2;
        }
        Preset::Default => {}
    }
    webp_validate_config(config)
}

/// `WebPConfigInit` / `WebPConfigPreset` (encode.h inline wrappers using the current ABI version).
pub fn webp_config_preset(config: &mut WebPConfig, preset: Preset, quality: f32) -> bool {
    webp_config_init_internal(config, preset, quality, ENCODER_ABI_VERSION)
}

/// C: config_enc.c:WebPValidateConfig.
#[allow(clippy::neg_cmp_op_on_partial_ord)] // negated so that NaN is rejected, as in C
pub fn webp_validate_config(config: &WebPConfig) -> bool {
    // Written as negated conditions so that NaN is rejected too.
    if !(config.quality >= 0.0 && config.quality <= 100.0) {
        return false;
    }
    if config.target_size < 0 {
        return false;
    }
    if !(config.target_psnr >= 0.0) {
        return false;
    }
    if config.method < 0 || config.method > 6 {
        return false;
    }
    if config.segments < 1 || config.segments > 4 {
        return false;
    }
    if config.sns_strength < 0 || config.sns_strength > 100 {
        return false;
    }
    if config.filter_strength < 0 || config.filter_strength > 100 {
        return false;
    }
    if config.filter_sharpness < 0 || config.filter_sharpness > 7 {
        return false;
    }
    if config.filter_type < 0 || config.filter_type > 1 {
        return false;
    }
    if config.autofilter < 0 || config.autofilter > 1 {
        return false;
    }
    if config.pass < 1 || config.pass > 10 {
        return false;
    }
    if config.qmin < 0 || config.qmax > 100 || config.qmin > config.qmax {
        return false;
    }
    if config.show_compressed < 0 || config.show_compressed > 1 {
        return false;
    }
    if config.preprocessing < 0 || config.preprocessing > 7 {
        return false;
    }
    if config.partitions < 0 || config.partitions > 3 {
        return false;
    }
    if config.partition_limit < 0 || config.partition_limit > 100 {
        return false;
    }
    if config.alpha_compression < 0 || config.alpha_compression > 1 {
        return false;
    }
    if config.alpha_filtering < 0 || config.alpha_filtering > 2 {
        return false;
    }
    if config.alpha_quality < 0 || config.alpha_quality > 100 {
        return false;
    }
    if config.lossless < 0 || config.lossless > 1 {
        return false;
    }
    if config.near_lossless < 0 || config.near_lossless > 100 {
        return false;
    }
    // WEBP_HINT_LAST == 4
    if config.image_hint < 0 || config.image_hint >= 4 {
        return false;
    }
    if config.emulate_jpeg_size < 0 || config.emulate_jpeg_size > 1 {
        return false;
    }
    if config.thread_level < 0 || config.thread_level > 1 {
        return false;
    }
    if config.low_memory < 0 || config.low_memory > 1 {
        return false;
    }
    if config.exact < 0 || config.exact > 1 {
        return false;
    }
    if config.use_sharp_yuv < 0 || config.use_sharp_yuv > 1 {
        return false;
    }
    true
}

const MAX_LEVEL: i32 = 9;

/// Mapping between -z level and -m / -q parameter settings: (method, quality).
const LOSSLESS_PRESETS: [(u8, u8); (MAX_LEVEL + 1) as usize] = [
    (0, 0),
    (1, 20),
    (2, 25),
    (3, 30),
    (3, 50),
    (4, 50),
    (4, 75),
    (4, 90),
    (5, 90),
    (6, 100),
];

/// C: config_enc.c:WebPConfigLosslessPreset.
pub fn webp_config_lossless_preset(config: &mut WebPConfig, level: i32) -> bool {
    if !(0..=MAX_LEVEL).contains(&level) {
        return false;
    }
    config.lossless = 1;
    config.method = LOSSLESS_PRESETS[level as usize].0 as i32;
    config.quality = LOSSLESS_PRESETS[level as usize].1 as f32;
    true
}
