// Port of src/dec/webp_dec.c and src/dec/webpi_dec.h.
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! RIFF/VP8X/ALPH/VP8/VP8L header parsing, `WebPGetInfo`/`WebPGetFeatures`, the advanced `WebPDecode`
//! and the simple `WebPDecode{RGBA,...}[Into]` API.
//!
//! DEVIATION: `WebPDecode*Into` take `&mut [u8]` (the bytes are decoded into an internal buffer and copied
//! out on success); the `WebPDecode*` allocating variants return owned `Vec`s.
use crate::dec::buffer::*;
use crate::dec::frame::{vp8_get_thread_method, vp8_init_dithering, VP8DitheringOptions};
use crate::dec::io::{VP8InitIo, VP8Io, VP8IoHooks, WebPDecParams};
use crate::dec::vp8::{vp8_decode, vp8_get_headers};
use crate::dec::vp8i::VP8Decoder;
use crate::dec::vp8l::{vp8l_decode_header, vp8l_decode_image, vp8l_new};
use crate::types::*;
use crate::utils::misc::{get_le24, get_le32};
use crate::utils::rescaler::webp_rescaler_get_scaled_dimensions;

/// `CHUNK_SIZE_UNKNOWN`.
pub const CHUNK_SIZE_UNKNOWN: usize = usize::MAX;
const ALPHA_FLAG: u32 = 0x10;
const ANIMATION_FLAG: u32 = 0x02;

/// C: `WebPHeaderStructure`. `alpha_data == None` is C's NULL pointer; `alpha_data.len()` is `alpha_data_size`.
#[derive(Clone, Debug)]
pub struct WebPHeaderStructure<'a> {
    pub data: &'a [u8],
    pub have_all_data: bool,
    /// offset to main data chunk (VP8 or VP8L)
    pub offset: usize,
    pub alpha_data: Option<&'a [u8]>,
    /// VP8/VP8L compressed data size (or `CHUNK_SIZE_UNKNOWN`)
    pub compressed_size: usize,
    /// size of the riff payload (or 0 if absent)
    pub riff_size: usize,
    pub is_lossless: bool,
}

impl<'a> WebPHeaderStructure<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        WebPHeaderStructure {
            data,
            have_all_data: false,
            offset: 0,
            alpha_data: None,
            compressed_size: 0,
            riff_size: 0,
            is_lossless: false,
        }
    }
}

// ---- local copies of the probing helpers of vp8_dec.c / vp8l_dec.c (used by header parsing) ----

// C: src/dec/vp8_dec.c:VP8CheckSignature
fn vp8_check_signature(data: &[u8]) -> bool {
    data.len() >= 3 && data[0] == 0x9d && data[1] == 0x01 && data[2] == 0x2a
}

// C: src/dec/vp8_dec.c:VP8GetInfo
fn vp8_get_info(data: &[u8], chunk_size: usize) -> Option<(i32, i32)> {
    if data.len() < VP8_FRAME_HEADER_SIZE {
        return None;
    }
    if !vp8_check_signature(&data[3..]) {
        return None;
    }
    let bits = data[0] as u32 | ((data[1] as u32) << 8) | ((data[2] as u32) << 16);
    let key_frame = bits & 1 == 0;
    let w = (((data[7] as i32) << 8) | data[6] as i32) & 0x3fff;
    let h = (((data[9] as i32) << 8) | data[8] as i32) & 0x3fff;
    if !key_frame {
        return None;
    }
    if ((bits >> 1) & 7) > 3 {
        return None; // unknown profile
    }
    if (bits >> 4) & 1 == 0 {
        return None; // first frame is invisible!
    }
    if (bits >> 5) as usize >= chunk_size {
        return None; // inconsistent size information.
    }
    if w == 0 || h == 0 {
        return None;
    }
    Some((w, h))
}

// C: src/dec/vp8l_dec.c:VP8LCheckSignature
fn vp8l_check_signature(data: &[u8]) -> bool {
    data.len() >= VP8L_FRAME_HEADER_SIZE && data[0] == VP8L_MAGIC_BYTE && (data[4] >> 5) == 0
}

// C: src/dec/vp8l_dec.c:VP8LGetInfo (ReadImageInfo on the first 5 bytes: 8+14+14+1+3 bits).
fn vp8l_get_info(data: &[u8]) -> Option<(i32, i32, i32)> {
    if data.len() < VP8L_FRAME_HEADER_SIZE || !vp8l_check_signature(data) {
        return None;
    }
    let bits =
        data[1] as u64 | (data[2] as u64) << 8 | (data[3] as u64) << 16 | (data[4] as u64) << 24;
    let w = (bits & 0x3fff) as i32 + 1;
    let h = ((bits >> 14) & 0x3fff) as i32 + 1;
    let a = ((bits >> 28) & 1) as i32;
    // version bits are validated by the signature check (data[4] >> 5 == 0)
    Some((w, h, a))
}

// C: src/dec/webp_dec.c:ParseRIFF. Returns (status, riff_size) and advances `data`.
fn parse_riff(data: &mut &[u8], have_all_data: bool, riff_size: &mut usize) -> VP8StatusCode {
    *riff_size = 0;
    if data.len() >= RIFF_HEADER_SIZE && &data[..4] == b"RIFF" {
        if &data[8..12] != b"WEBP" {
            return VP8StatusCode::BitstreamError;
        }
        let size = get_le32(&data[TAG_SIZE..]);
        if (size as usize) < TAG_SIZE + CHUNK_HEADER_SIZE {
            return VP8StatusCode::BitstreamError;
        }
        if size > MAX_CHUNK_PAYLOAD {
            return VP8StatusCode::BitstreamError;
        }
        if have_all_data && (size as usize) > data.len() - CHUNK_HEADER_SIZE {
            return VP8StatusCode::NotEnoughData;
        }
        *riff_size = size as usize;
        *data = &data[RIFF_HEADER_SIZE..];
    }
    VP8StatusCode::Ok
}

// C: src/dec/webp_dec.c:ParseVP8X
fn parse_vp8x(
    data: &mut &[u8],
    found_vp8x: &mut bool,
    width_ptr: &mut i32,
    height_ptr: &mut i32,
    flags_ptr: &mut u32,
) -> VP8StatusCode {
    let vp8x_size = CHUNK_HEADER_SIZE + VP8X_CHUNK_SIZE;
    *found_vp8x = false;
    if data.len() < CHUNK_HEADER_SIZE {
        return VP8StatusCode::NotEnoughData;
    }
    if &data[..4] == b"VP8X" {
        let chunk_size = get_le32(&data[TAG_SIZE..]);
        if chunk_size != VP8X_CHUNK_SIZE as u32 {
            return VP8StatusCode::BitstreamError;
        }
        if data.len() < vp8x_size {
            return VP8StatusCode::NotEnoughData;
        }
        let flags = get_le32(&data[8..]);
        let width = 1 + get_le24(&data[12..]);
        let height = 1 + get_le24(&data[15..]);
        if (width as u64) * (height as u64) >= MAX_IMAGE_AREA {
            return VP8StatusCode::BitstreamError;
        }
        *flags_ptr = flags;
        *width_ptr = width;
        *height_ptr = height;
        *data = &data[vp8x_size..];
        *found_vp8x = true;
    }
    VP8StatusCode::Ok
}

// C: src/dec/webp_dec.c:ParseOptionalChunks
fn parse_optional_chunks<'a>(
    data: &mut &'a [u8],
    riff_size: usize,
    alpha_data: &mut Option<&'a [u8]>,
) -> VP8StatusCode {
    let mut buf: &'a [u8] = data;
    let mut total_size: u64 = (TAG_SIZE + CHUNK_HEADER_SIZE + VP8X_CHUNK_SIZE) as u64;
    *alpha_data = None;
    loop {
        *data = buf;
        if buf.len() < CHUNK_HEADER_SIZE {
            return VP8StatusCode::NotEnoughData;
        }
        let chunk_size = get_le32(&buf[TAG_SIZE..]);
        if chunk_size > MAX_CHUNK_PAYLOAD {
            return VP8StatusCode::BitstreamError;
        }
        // chunk_size with padding (uint32_t arithmetic)
        let disk_chunk_size = (CHUNK_HEADER_SIZE as u32)
            .wrapping_add(chunk_size)
            .wrapping_add(1)
            & !1u32;
        total_size += disk_chunk_size as u64;
        if riff_size > 0 && total_size > riff_size as u64 {
            return VP8StatusCode::BitstreamError;
        }
        if &buf[..4] == b"VP8 " || &buf[..4] == b"VP8L" {
            return VP8StatusCode::Ok;
        }
        if buf.len() < disk_chunk_size as usize {
            return VP8StatusCode::NotEnoughData;
        }
        if &buf[..4] == b"ALPH" {
            *alpha_data = Some(&buf[CHUNK_HEADER_SIZE..CHUNK_HEADER_SIZE + chunk_size as usize]);
        }
        buf = &buf[disk_chunk_size as usize..];
    }
}

// C: src/dec/webp_dec.c:ParseVP8Header
fn parse_vp8_header(
    data_ptr: &mut &[u8],
    have_all_data: bool,
    riff_size: usize,
    chunk_size: &mut usize,
    is_lossless: &mut bool,
) -> VP8StatusCode {
    let data = *data_ptr;
    let is_vp8 = &data[..4] == b"VP8 ";
    let is_vp8l = &data[..4] == b"VP8L";
    let minimal_size = TAG_SIZE + CHUNK_HEADER_SIZE;
    if data.len() < CHUNK_HEADER_SIZE {
        return VP8StatusCode::NotEnoughData;
    }
    if is_vp8 || is_vp8l {
        let size = get_le32(&data[TAG_SIZE..]) as usize;
        if riff_size >= minimal_size && size > riff_size - minimal_size {
            return VP8StatusCode::BitstreamError;
        }
        if have_all_data && size > data.len() - CHUNK_HEADER_SIZE {
            return VP8StatusCode::NotEnoughData;
        }
        *chunk_size = size;
        *data_ptr = &data[CHUNK_HEADER_SIZE..];
        *is_lossless = is_vp8l;
    } else {
        *is_lossless = vp8l_check_signature(data);
        *chunk_size = if have_all_data {
            data.len()
        } else {
            CHUNK_SIZE_UNKNOWN
        };
    }
    VP8StatusCode::Ok
}

// C: src/dec/webp_dec.c:ParseHeadersInternal. `feat` always plays the role of the (all non-NULL) output
// pointers of GetFeatures; WebPParseHeaders ignores everything but `has_animation`.
fn parse_headers_internal<'a>(
    data_param: &'a [u8],
    feat: &mut WebPBitstreamFeatures,
    headers: Option<&mut WebPHeaderStructure<'a>>,
) -> VP8StatusCode {
    let mut data = data_param;
    let mut canvas_width = 0;
    let mut canvas_height = 0;
    let mut image_width;
    let mut image_height;
    let mut found_vp8x = false;
    let have_all_data = headers.as_ref().is_some_and(|h| h.have_all_data);
    let headers_present = headers.is_some();

    if data.len() < RIFF_HEADER_SIZE {
        return VP8StatusCode::NotEnoughData;
    }
    let mut hdrs = WebPHeaderStructure::new(data_param);

    // Skip over RIFF header.
    let status = parse_riff(&mut data, have_all_data, &mut hdrs.riff_size);
    if status != VP8StatusCode::Ok {
        return status;
    }
    let found_riff = hdrs.riff_size > 0;

    let mut status;
    // Skip over VP8X.
    {
        let mut flags = 0u32;
        status = parse_vp8x(
            &mut data,
            &mut found_vp8x,
            &mut canvas_width,
            &mut canvas_height,
            &mut flags,
        );
        if status != VP8StatusCode::Ok {
            return status;
        }
        let animation_present = flags & ANIMATION_FLAG != 0;
        if !found_riff && found_vp8x {
            return VP8StatusCode::BitstreamError;
        }
        feat.has_alpha = (flags & ALPHA_FLAG != 0) as i32;
        feat.has_animation = animation_present as i32;
        feat.format = 0;

        image_width = canvas_width;
        image_height = canvas_height;
        if found_vp8x && animation_present && !headers_present {
            status = VP8StatusCode::Ok;
            return return_width_height(
                status,
                found_vp8x,
                headers_present,
                &hdrs,
                feat,
                image_width,
                image_height,
            );
        }
    }

    macro_rules! ret {
        ($st:expr) => {
            return return_width_height(
                $st,
                found_vp8x,
                headers_present,
                &hdrs,
                feat,
                image_width,
                image_height,
            )
        };
    }

    if data.len() < TAG_SIZE {
        ret!(VP8StatusCode::NotEnoughData);
    }

    // Skip over optional chunks if data started with "RIFF + VP8X" or "ALPH".
    if (found_riff && found_vp8x) || (!found_riff && !found_vp8x && &data[..4] == b"ALPH") {
        let mut local_alpha: Option<&'a [u8]> = None;
        status = parse_optional_chunks(&mut data, hdrs.riff_size, &mut local_alpha);
        hdrs.alpha_data = local_alpha;
        if status != VP8StatusCode::Ok {
            ret!(status);
        }
    }

    // Skip over VP8/VP8L header.
    status = parse_vp8_header(
        &mut data,
        have_all_data,
        hdrs.riff_size,
        &mut hdrs.compressed_size,
        &mut hdrs.is_lossless,
    );
    if status != VP8StatusCode::Ok {
        ret!(status);
    }
    if hdrs.compressed_size != CHUNK_SIZE_UNKNOWN
        && hdrs.compressed_size > MAX_CHUNK_PAYLOAD as usize
    {
        return VP8StatusCode::BitstreamError;
    }

    if feat.has_animation == 0 {
        feat.format = if hdrs.is_lossless { 2 } else { 1 };
    }

    if !hdrs.is_lossless {
        if data.len() < VP8_FRAME_HEADER_SIZE {
            ret!(VP8StatusCode::NotEnoughData);
        }
        // Validates raw VP8 data.
        match vp8_get_info(data, hdrs.compressed_size) {
            Some((w, h)) => {
                image_width = w;
                image_height = h;
            }
            None => return VP8StatusCode::BitstreamError,
        }
    } else {
        if data.len() < VP8L_FRAME_HEADER_SIZE {
            ret!(VP8StatusCode::NotEnoughData);
        }
        // Validates raw VP8L data.
        match vp8l_get_info(data) {
            Some((w, h, a)) => {
                image_width = w;
                image_height = h;
                feat.has_alpha = a;
            }
            None => return VP8StatusCode::BitstreamError,
        }
    }
    // Validates image size coherency.
    if found_vp8x && (canvas_width != image_width || canvas_height != image_height) {
        return VP8StatusCode::BitstreamError;
    }
    if let Some(h) = headers {
        let have = hdrs.have_all_data;
        *h = hdrs.clone();
        h.offset = data_param.len() - data.len();
        let _ = have;
    }
    ret!(VP8StatusCode::Ok)
}

// C: the `ReturnWidthHeight:` tail of ParseHeadersInternal.
fn return_width_height(
    status: VP8StatusCode,
    found_vp8x: bool,
    headers_present: bool,
    hdrs: &WebPHeaderStructure,
    feat: &mut WebPBitstreamFeatures,
    image_width: i32,
    image_height: i32,
) -> VP8StatusCode {
    if status == VP8StatusCode::Ok
        || (status == VP8StatusCode::NotEnoughData && found_vp8x && !headers_present)
    {
        // If the data did not contain a VP8X/VP8L chunk the only definitive way to set this is by looking for
        // alpha data (from an ALPH chunk).
        feat.has_alpha |= hdrs.alpha_data.is_some() as i32;
        feat.width = image_width;
        feat.height = image_height;
        VP8StatusCode::Ok
    } else {
        status
    }
}

// C: src/dec/webp_dec.c:WebPParseHeaders
pub fn webp_parse_headers<'a>(headers: &mut WebPHeaderStructure<'a>) -> VP8StatusCode {
    let mut feat = WebPBitstreamFeatures::default();
    let data = headers.data;
    let mut status = parse_headers_internal(data, &mut feat, Some(headers));
    if status == VP8StatusCode::Ok || status == VP8StatusCode::NotEnoughData {
        // The WebPDemux API + libwebp can be used to decode individual uncomposited frames.
        if feat.has_animation != 0 {
            status = VP8StatusCode::UnsupportedFeature;
        }
    }
    status
}

// ---- GetFeatures / GetInfo ----

/// C: `WebPGetFeatures` (the fields are written as the C parser writes them, also on failure).
pub fn webp_get_features(data: &[u8], features: &mut WebPBitstreamFeatures) -> VP8StatusCode {
    *features = WebPBitstreamFeatures::default();
    let mut f = WebPBitstreamFeatures::default();
    let st = parse_headers_internal(data, &mut f, None);
    *features = f;
    st
}

/// C: `WebPGetInfo`: `Some((width, height))` when the header is valid.
pub fn webp_get_info(data: &[u8]) -> Option<(i32, i32)> {
    let mut f = WebPBitstreamFeatures::default();
    if webp_get_features(data, &mut f) != VP8StatusCode::Ok {
        return None;
    }
    Some((f.width, f.height))
}

// ---- Cropping and rescaling ----

fn check_crop_dimensions_basic(x: i32, y: i32, w: i32, h: i32) -> bool {
    !(x < 0 || y < 0 || w <= 0 || h <= 0)
}

// C: src/dec/webp_dec.c:WebPCheckCropDimensions
pub fn webp_check_crop_dimensions(
    image_width: i32,
    image_height: i32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
) -> bool {
    check_crop_dimensions_basic(x, y, w, h)
        && !(x >= image_width
            || w > image_width
            || w > image_width.wrapping_sub(x)
            || y >= image_height
            || h > image_height
            || h > image_height.wrapping_sub(y))
}

// C: src/dec/webp_dec.c:WebPIoInitFromOptions
pub fn webp_io_init_from_options(
    options: Option<&WebPDecoderOptions>,
    io: &mut VP8Io,
    src_colorspace: i32,
) -> bool {
    let (w_full, h_full) = (io.width, io.height);
    let (mut x, mut y, mut w, mut h) = (0, 0, w_full, h_full);

    io.use_cropping = options.is_some_and(|o| o.use_cropping != 0) as i32;
    if io.use_cropping != 0 {
        let o = options.unwrap();
        w = o.crop_width;
        h = o.crop_height;
        x = o.crop_left;
        y = o.crop_top;
        if !webp_is_rgb_mode(src_colorspace) {
            // only snap for YUV420
            x &= !1;
            y &= !1;
        }
        if !webp_check_crop_dimensions(w_full, h_full, x, y, w, h) {
            return false; // out of frame boundary error
        }
    }
    io.crop_left = x;
    io.crop_top = y;
    io.crop_right = x.wrapping_add(w);
    io.crop_bottom = y.wrapping_add(h);
    io.mb_w = w;
    io.mb_h = h;

    io.use_scaling = options.is_some_and(|o| o.use_scaling != 0) as i32;
    if io.use_scaling != 0 {
        let o = options.unwrap();
        match webp_rescaler_get_scaled_dimensions(w, h, o.scaled_width, o.scaled_height) {
            Some((sw, sh)) => {
                io.scaled_width = sw;
                io.scaled_height = sh;
            }
            None => return false,
        }
    }

    io.bypass_filtering = options.is_some_and(|o| o.bypass_filtering != 0) as i32;

    // Fancy upsampler (FANCY_UPSAMPLING is defined)
    io.fancy_upsampling = options.is_none_or(|o| o.no_fancy_upsampling == 0) as i32;

    if io.use_scaling != 0 {
        // disable filter (only for large downscaling ratio).
        io.bypass_filtering |=
            ((io.scaled_width < w_full * 3 / 4) && (io.scaled_height < h_full * 3 / 4)) as i32;
        io.fancy_upsampling = 0;
    }
    true
}

// ---- "Into" decoding variants ----

// C: src/dec/webp_dec.c:DecodeInto
fn decode_into(data: &[u8], params: &mut WebPDecParams) -> VP8StatusCode {
    let mut headers = WebPHeaderStructure::new(data);
    headers.have_all_data = true;
    let status = webp_parse_headers(&mut headers); // Process Pre-VP8 chunks.
    if status != VP8StatusCode::Ok {
        return status;
    }

    let mut io = VP8Io::new();
    if !VP8InitIo(&mut io) {
        return VP8StatusCode::InvalidParam;
    }
    debug_assert!(headers.offset + headers.compressed_size <= data.len());
    io.data = &data[headers.offset..headers.offset + headers.compressed_size];

    let mut status;
    if !headers.is_lossless {
        status = decode_lossy(&headers, &mut io, params);
    } else {
        status = decode_lossless(&mut io, params);
    }

    if status != VP8StatusCode::Ok {
        webp_free_dec_buffer(params.output);
    } else if params.options.is_some_and(|o| o.flip != 0) {
        // This restores the original stride values if options->flip was used during allocation.
        status = webp_flip_buffer(params.output);
    }
    status
}

fn decode_lossy<'a>(
    headers: &WebPHeaderStructure<'a>,
    io: &mut VP8Io<'a>,
    params: &mut WebPDecParams,
) -> VP8StatusCode {
    let mut dec = VP8Decoder::new();
    dec.alpha_data = headers.alpha_data;

    // Decode bitstream header, update io.width/io.height.
    if !vp8_get_headers(&mut dec, io) {
        dec.status // An error occurred. Grab error status.
    } else {
        // Allocate/check output buffers.
        let mut st = webp_allocate_dec_buffer(io.width, io.height, params.options, params.output);
        if st == VP8StatusCode::Ok {
            // This change must be done before calling VP8Decode()
            dec.mt_method = vp8_get_thread_method(
                params.options.is_some_and(|o| o.use_threads != 0),
                io.width,
                io.height,
            );
            let dopts = params.options.map(|o| VP8DitheringOptions {
                dithering_strength: o.dithering_strength,
                alpha_dithering_strength: o.alpha_dithering_strength,
            });
            vp8_init_dithering(dopts.as_ref(), &mut dec);
            // The hooks are `params` itself (WebPInitCustomIo).
            let ok = {
                let hooks: &mut dyn VP8IoHooks = params;
                vp8_decode(&mut dec, io, hooks)
            };
            if !ok {
                st = if params.status != VP8StatusCode::Ok {
                    params.status
                } else {
                    dec.status
                };
            }
        }
        st
    }
}

fn decode_lossless<'a>(io: &mut VP8Io<'a>, params: &mut WebPDecParams) -> VP8StatusCode {
    let mut dec = vp8l_new();
    if !vp8l_decode_header(&mut dec, io) {
        return dec.status; // An error occurred. Grab error status.
    }
    // Allocate/check output buffers.
    let status = webp_allocate_dec_buffer(io.width, io.height, params.options, params.output);
    if status == VP8StatusCode::Ok && !vp8l_decode_image(&mut dec, io, params) {
        return dec.status;
    }
    status
}

// C: src/dec/webp_dec.c:WebPInitDecoderConfigInternal
pub fn webp_init_decoder_config(config: &mut WebPDecoderConfig) -> bool {
    *config = WebPDecoderConfig::default();
    true
}

// C: src/dec/webp_dec.c:WebPValidateDecoderConfig
pub fn webp_validate_decoder_config(config: &WebPDecoderConfig) -> bool {
    if !is_valid_colorspace(config.output.colorspace) {
        return false;
    }
    let options = &config.options;
    // Check for cropping.
    if options.use_cropping != 0
        && !check_crop_dimensions_basic(
            options.crop_left,
            options.crop_top,
            options.crop_width,
            options.crop_height,
        )
    {
        return false;
    }
    // Check for scaling.
    if options.use_scaling != 0
        && (options.scaled_width < 0
            || options.scaled_height < 0
            || (options.scaled_width == 0 && options.scaled_height == 0))
    {
        return false;
    }
    // In case the WebPBitstreamFeatures has been filled in, check further.
    if config.input.width > 0 || config.input.height > 0 {
        let mut width = config.input.width;
        let mut height = config.input.height;
        if options.use_cropping != 0 {
            if !webp_check_crop_dimensions(
                width,
                height,
                options.crop_left,
                options.crop_top,
                options.crop_width,
                options.crop_height,
            ) {
                return false;
            }
            width = options.crop_width;
            height = options.crop_height;
        }
        if options.use_scaling != 0
            && webp_rescaler_get_scaled_dimensions(
                width,
                height,
                options.scaled_width,
                options.scaled_height,
            )
            .is_none()
        {
            return false;
        }
    }
    // Check for dithering.
    (0..=100).contains(&options.dithering_strength)
        && (0..=100).contains(&options.alpha_dithering_strength)
}

// C: src/dec/webp_dec.c:WebPDecode
pub fn webp_decode(data: &[u8], config: &mut WebPDecoderConfig) -> VP8StatusCode {
    let status = webp_get_features(data, &mut config.input);
    if status != VP8StatusCode::Ok {
        if status == VP8StatusCode::NotEnoughData {
            return VP8StatusCode::BitstreamError; // Not-enough-data treated as error.
        }
        return status;
    }
    let options = config.options;
    if webp_avoid_slow_memory(&config.output, Some(&config.input)) {
        // decoding to slow memory: use a temporary in-mem buffer to decode into.
        let mut in_mem = WebPDecBuffer {
            colorspace: config.output.colorspace,
            width: config.input.width,
            height: config.input.height,
            ..Default::default()
        };
        let mut params = WebPDecParams::new(&mut in_mem, Some(&options));
        let mut status = decode_into(data, &mut params);
        drop(params);
        if status == VP8StatusCode::Ok {
            // do the slow-copy
            status = webp_copy_dec_buffer_pixels(&in_mem, &mut config.output);
        }
        webp_free_dec_buffer(&mut in_mem);
        status
    } else {
        let mut params = WebPDecParams::new(&mut config.output, Some(&options));
        decode_into(data, &mut params)
    }
}

// ---- simple API ----

/// Result of the allocating simple decoders (RGB-like modes): tightly packed rows (`stride` bytes apart).
#[derive(Clone, Debug)]
pub struct DecodedImage {
    pub width: i32,
    pub height: i32,
    pub stride: i32,
    pub data: Vec<u8>,
}

/// Result of [`decode_yuv`].
#[derive(Clone, Debug)]
pub struct DecodedYuv {
    pub width: i32,
    pub height: i32,
    pub stride: i32,
    pub uv_stride: i32,
    pub y: Vec<u8>,
    pub u: Vec<u8>,
    pub v: Vec<u8>,
}

// C: src/dec/webp_dec.c:Decode (RGB-like modes)
fn decode_rgb_like(mode: i32, data: &[u8]) -> Option<DecodedImage> {
    let mut output = WebPDecBuffer {
        colorspace: mode,
        ..Default::default()
    };
    let (w, h) = webp_get_info(data)?;
    output.width = w;
    output.height = h;
    let mut params = WebPDecParams::new(&mut output, None);
    if decode_into(data, &mut params) != VP8StatusCode::Ok {
        return None;
    }
    drop(params);
    let stride = output.rgba.stride;
    Some(DecodedImage {
        width: w,
        height: h,
        stride,
        data: std::mem::take(&mut output.rgba.rgba),
    })
}

pub fn decode_rgb(data: &[u8]) -> Option<DecodedImage> {
    decode_rgb_like(MODE_RGB, data)
}
pub fn decode_rgba(data: &[u8]) -> Option<DecodedImage> {
    decode_rgb_like(MODE_RGBA, data)
}
pub fn decode_argb(data: &[u8]) -> Option<DecodedImage> {
    decode_rgb_like(MODE_ARGB, data)
}
pub fn decode_bgr(data: &[u8]) -> Option<DecodedImage> {
    decode_rgb_like(MODE_BGR, data)
}
pub fn decode_bgra(data: &[u8]) -> Option<DecodedImage> {
    decode_rgb_like(MODE_BGRA, data)
}

/// C: `WebPDecodeYUV`.
pub fn decode_yuv(data: &[u8]) -> Option<DecodedYuv> {
    let mut output = WebPDecBuffer {
        colorspace: MODE_YUV,
        ..Default::default()
    };
    let (w, h) = webp_get_info(data)?;
    output.width = w;
    output.height = h;
    let mut params = WebPDecParams::new(&mut output, None);
    if decode_into(data, &mut params) != VP8StatusCode::Ok {
        return None;
    }
    drop(params);
    let b = std::mem::take(&mut output.yuva);
    Some(DecodedYuv {
        width: w,
        height: h,
        stride: b.y_stride,
        uv_stride: b.u_stride,
        y: b.y,
        u: b.u,
        v: b.v,
    })
}

// C: src/dec/webp_dec.c:DecodeIntoRGBABuffer
fn decode_into_rgba_buffer(mode: i32, data: &[u8], rgba: &mut [u8], stride: i32) -> bool {
    if rgba.is_empty() {
        return false;
    }
    let mut buf = WebPDecBuffer {
        colorspace: mode,
        is_external_memory: 1,
        ..Default::default()
    };
    buf.rgba = WebPRGBABuffer {
        rgba: vec![0u8; rgba.len()],
        offset: 0,
        stride,
        size: rgba.len(),
    };
    let mut params = WebPDecParams::new(&mut buf, None);
    if decode_into(data, &mut params) != VP8StatusCode::Ok {
        return false;
    }
    drop(params);
    rgba.copy_from_slice(&buf.rgba.rgba);
    true
}

pub fn decode_rgb_into(data: &[u8], output: &mut [u8], stride: i32) -> bool {
    decode_into_rgba_buffer(MODE_RGB, data, output, stride)
}
pub fn decode_rgba_into(data: &[u8], output: &mut [u8], stride: i32) -> bool {
    decode_into_rgba_buffer(MODE_RGBA, data, output, stride)
}
pub fn decode_argb_into(data: &[u8], output: &mut [u8], stride: i32) -> bool {
    decode_into_rgba_buffer(MODE_ARGB, data, output, stride)
}
pub fn decode_bgr_into(data: &[u8], output: &mut [u8], stride: i32) -> bool {
    decode_into_rgba_buffer(MODE_BGR, data, output, stride)
}
pub fn decode_bgra_into(data: &[u8], output: &mut [u8], stride: i32) -> bool {
    decode_into_rgba_buffer(MODE_BGRA, data, output, stride)
}

/// C: `WebPDecodeYUVInto`.
#[allow(clippy::too_many_arguments)]
pub fn decode_yuv_into(
    data: &[u8],
    luma: &mut [u8],
    luma_stride: i32,
    u: &mut [u8],
    u_stride: i32,
    v: &mut [u8],
    v_stride: i32,
) -> bool {
    if luma.is_empty() {
        return false;
    }
    let mut out = WebPDecBuffer {
        colorspace: MODE_YUV,
        is_external_memory: 1,
        ..Default::default()
    };
    out.yuva = WebPYUVABuffer {
        y: vec![0; luma.len()],
        u: vec![0; u.len()],
        v: vec![0; v.len()],
        y_stride: luma_stride,
        y_size: luma.len(),
        u_stride,
        u_size: u.len(),
        v_stride,
        v_size: v.len(),
        ..Default::default()
    };
    let mut params = WebPDecParams::new(&mut out, None);
    if decode_into(data, &mut params) != VP8StatusCode::Ok {
        return false;
    }
    drop(params);
    luma.copy_from_slice(&out.yuva.y);
    u.copy_from_slice(&out.yuva.u);
    v.copy_from_slice(&out.yuva.v);
    true
}
