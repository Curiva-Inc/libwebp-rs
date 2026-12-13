// Port of examples/gif2webp.c.
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! `gif2webp`: converts an (animated) GIF to WebP.

use crate::util::{get_float, get_int, read_file, write_file};
use crate::{err, out, Ctx};
use webp::enc::config::{webp_validate_config, WebPConfig};
use webp::enc::picture::{webp_picture_alloc, webp_picture_free, webp_picture_init};
use webp::enc::picture_rescale::webp_picture_copy;
use webp::enc::webp::webp_get_encoder_version;
use webp::mux::anim_encode::{
    webp_anim_encoder_get_error, webp_anim_encoder_new, webp_anim_encoder_options_init,
    WebPAnimEncoder, WebPAnimEncoderOptions,
};
use webp::mux::muxedit::{webp_mux_assemble, webp_mux_set_animation_params, webp_mux_set_chunk};
use webp::mux::muxinternal::{webp_get_mux_version, WebPData, WebPMuxAnimParams, WebPMuxError};
use webp::mux::muxread::{webp_mux_create, webp_mux_get_animation_params};
use webp::sharpyuv::sharpyuv::sharp_yuv_get_version;
use webp_imageio::gifdec::{
    gif_blend_frames, gif_clear_pic, gif_copy_pixels, gif_display_error, gif_dispose_frame,
    gif_get_background_color, gif_read_frame, gif_read_graphics_extension, gif_read_loop_count,
    gif_read_metadata, GifDisposeMethod, GifFrameRect, GIF_INDEX_INVALID,
};
use webp_imageio::giflib::{
    dgif_open_file_handle, dgif_open_file_name, GifFileType, GifRecordType,
    APPLICATION_EXT_FUNC_CODE, COMMENT_EXT_FUNC_CODE, GIF_ERROR, GIF_OK, GRAPHICS_EXT_FUNC_CODE,
    PLAINTEXT_EXT_FUNC_CODE,
};

// C: kErrorMessages / ErrorString
fn error_string(e: WebPMuxError) -> &'static str {
    match e {
        WebPMuxError::NotFound => "WEBP_MUX_NOT_FOUND",
        WebPMuxError::InvalidArgument => "WEBP_MUX_INVALID_ARGUMENT",
        WebPMuxError::BadData => "WEBP_MUX_BAD_DATA",
        WebPMuxError::MemoryError => "WEBP_MUX_MEMORY_ERROR",
        WebPMuxError::NotEnoughData => "WEBP_MUX_NOT_ENOUGH_DATA",
        WebPMuxError::Ok => "WEBP_MUX_OK",
    }
}

const METADATA_ICC: i32 = 1 << 0;
const METADATA_XMP: i32 = 1 << 1;
const METADATA_ALL: i32 = METADATA_ICC | METADATA_XMP;

// C: gif2webp.c:Help
fn help(ctx: &mut Ctx) {
    out!(ctx, "Usage:\n");
    out!(ctx, " gif2webp [options] gif_file -o webp_file\n");
    out!(ctx, "Options:\n");
    out!(ctx, "  -h / -help ............. this help\n");
    out!(
        ctx,
        "  -lossy ................. encode image using lossy compression\n"
    );
    out!(
        ctx,
        "  -mixed ................. for each frame in the image, pick lossy\n                           or lossless compression heuristically\n"
    );
    out!(
        ctx,
        "  -near_lossless <int> ... use near-lossless image preprocessing\n                           (0..100=off), default=100\n"
    );
    out!(
        ctx,
        "  -sharp_yuv ............. use sharper (and slower) RGB->YUV conversion\n                           (lossy only)\n"
    );
    out!(
        ctx,
        "  -q <float> ............. quality factor (0:small..100:big)\n"
    );
    out!(
        ctx,
        "  -m <int> ............... compression method (0=fast, 6=slowest), default=4\n"
    );
    out!(
        ctx,
        "  -min_size .............. minimize output size (default:off)\n                           lossless compression by default; can be\n                           combined with -q, -m, -lossy or -mixed\n                           options\n"
    );
    out!(
        ctx,
        "  -kmin <int> ............ min distance between key frames\n"
    );
    out!(
        ctx,
        "  -kmax <int> ............ max distance between key frames\n"
    );
    out!(
        ctx,
        "  -f <int> ............... filter strength (0=off..100)\n"
    );
    out!(
        ctx,
        "  -metadata <string> ..... comma separated list of metadata to\n"
    );
    out!(ctx, "                           ");
    out!(ctx, "copy from the input to the output if present\n");
    out!(ctx, "                           ");
    out!(ctx, "Valid values: all, none, icc, xmp (default)\n");
    out!(
        ctx,
        "  -loop_compatibility .... use compatibility mode for Chrome\n"
    );
    out!(
        ctx,
        "                           version prior to M62 (inclusive)\n"
    );
    out!(
        ctx,
        "  -mt .................... use multi-threading if available\n"
    );
    out!(ctx, "\n");
    out!(
        ctx,
        "  -version ............... print version number and exit\n"
    );
    out!(ctx, "  -v ..................... verbose\n");
    out!(ctx, "  -quiet ................. don't print anything\n");
    out!(ctx, "\n");
}

/// C: gif2webp.c:main. Returns the exit code.
pub fn main(ctx: &mut Ctx, argv: &[String]) -> i32 {
    let argc = argv.len() + 1;
    let mut verbose = false;
    let mut gif_error = GIF_ERROR;
    let mut ok = false;
    let mut in_file: Option<&str> = None;
    let mut out_file: Option<&str> = None;
    let mut gif: Option<GifFileType> = None;
    let mut frame_duration = 0;
    let mut frame_timestamp = 0;
    let mut orig_dispose = GifDisposeMethod::None;
    let mut transparent_index = GIF_INDEX_INVALID;

    let mut frame = webp_picture_init(); // Frame rectangle only (not disposed).
    let mut curr_canvas = webp_picture_init(); // Not disposed.
    let mut prev_canvas = webp_picture_init(); // Disposed.

    let mut enc: Option<WebPAnimEncoder> = None;
    let mut enc_options = WebPAnimEncoderOptions::default();
    let mut config = WebPConfig::default();

    let mut frame_number = 0; // Whether we are processing the first frame.
    let mut quiet = false;
    let mut webp_data = WebPData::default();

    let mut keep_metadata = METADATA_XMP; // ICC not output by default.
    let mut icc_data = WebPData::default();
    let mut stored_icc = false; // Whether we have already stored an ICC profile.
    let mut xmp_data = WebPData::default();
    let mut stored_xmp = false; // Whether we have already stored an XMP profile.
    let mut loop_count = 0; // default: infinite
    let mut stored_loop_count = false; // Whether we have found an explicit loop count.
    let mut loop_compatibility = false;

    let mut default_kmin = true; // Whether to use default kmin value.
    let mut default_kmax = true;

    if !webp_anim_encoder_options_init(Some(&mut enc_options)) {
        err!(ctx, "Error! Version mismatch!\n");
        return 1;
    }
    config.lossless = 1; // Use lossless compression by default.

    if argc == 1 {
        help(ctx);
        return 1;
    }

    let mut c = 1;
    while c < argc {
        let mut parse_error = false;
        let a = argv[c - 1].as_str();
        let has_next = c < argc - 1;
        if a == "-h" || a == "-help" {
            help(ctx);
            return 0;
        } else if a == "-o" && has_next {
            c += 1;
            out_file = Some(&argv[c - 1]);
        } else if a == "-lossy" {
            config.lossless = 0;
        } else if a == "-mixed" {
            enc_options.allow_mixed = 1;
            config.lossless = 0;
        } else if a == "-near_lossless" && has_next {
            c += 1;
            config.near_lossless = get_int(ctx, &argv[c - 1], 0, &mut parse_error);
        } else if a == "-sharp_yuv" {
            config.use_sharp_yuv = 1;
        } else if a == "-loop_compatibility" {
            loop_compatibility = true;
        } else if a == "-q" && has_next {
            c += 1;
            config.quality = get_float(ctx, &argv[c - 1], &mut parse_error);
        } else if a == "-m" && has_next {
            c += 1;
            config.method = get_int(ctx, &argv[c - 1], 0, &mut parse_error);
        } else if a == "-min_size" {
            enc_options.minimize_size = 1;
        } else if a == "-kmax" && has_next {
            c += 1;
            enc_options.kmax = get_int(ctx, &argv[c - 1], 0, &mut parse_error);
            default_kmax = false;
        } else if a == "-kmin" && has_next {
            c += 1;
            enc_options.kmin = get_int(ctx, &argv[c - 1], 0, &mut parse_error);
            default_kmin = false;
        } else if a == "-f" && has_next {
            c += 1;
            config.filter_strength = get_int(ctx, &argv[c - 1], 0, &mut parse_error);
        } else if a == "-metadata" && has_next {
            const TOKENS: [(&str, i32); 4] = [
                ("all", METADATA_ALL),
                ("none", 0),
                ("icc", METADATA_ICC),
                ("xmp", METADATA_XMP),
            ];
            c += 1;
            let arg = argv[c - 1].as_bytes();
            let end = arg.len();
            let mut start = 0usize;
            keep_metadata = 0;
            while start < end {
                let token = arg[start..]
                    .iter()
                    .position(|&b| b == b',')
                    .map_or(end, |p| start + p);
                let mut known = false;
                for (name, flag) in TOKENS {
                    if token - start == name.len() && &arg[start..token] == name.as_bytes() {
                        if flag != 0 {
                            keep_metadata |= flag;
                        } else {
                            keep_metadata = 0;
                        }
                        known = true;
                        break;
                    }
                }
                if !known {
                    err!(
                        ctx,
                        "Error! Unknown metadata type '{}'\n",
                        String::from_utf8_lossy(&arg[start..token])
                    );
                    help(ctx);
                    return 1;
                }
                start = token + 1;
            }
        } else if a == "-mt" {
            config.thread_level += 1;
        } else if a == "-version" {
            let enc_version = webp_get_encoder_version();
            let mux_version = webp_get_mux_version();
            let sv = sharp_yuv_get_version();
            out!(
                ctx,
                "WebP Encoder version: {}.{}.{}\nWebP Mux version: {}.{}.{}\n",
                (enc_version >> 16) & 0xff,
                (enc_version >> 8) & 0xff,
                enc_version & 0xff,
                (mux_version >> 16) & 0xff,
                (mux_version >> 8) & 0xff,
                mux_version & 0xff
            );
            out!(
                ctx,
                "libsharpyuv: {}.{}.{}\n",
                (sv >> 24) & 0xff,
                (sv >> 16) & 0xff,
                sv & 0xffff
            );
            return 0;
        } else if a == "-quiet" {
            quiet = true;
            enc_options.verbose = 0;
        } else if a == "-v" {
            verbose = true;
            enc_options.verbose = 1;
        } else if a == "--" {
            if has_next {
                c += 1;
                in_file = Some(&argv[c - 1]);
            }
            break;
        } else if a.starts_with('-') {
            err!(ctx, "Error! Unknown option '{}'\n", a);
            help(ctx);
            return 1;
        } else {
            in_file = Some(a);
        }

        if parse_error {
            help(ctx);
            return 1;
        }
        c += 1;
    }

    // Appropriate default kmin, kmax values for lossy and lossless.
    if default_kmin {
        enc_options.kmin = if config.lossless != 0 { 9 } else { 3 };
    }
    if default_kmax {
        enc_options.kmax = if config.lossless != 0 { 17 } else { 5 };
    }

    'end: {
        if !webp_validate_config(&config) {
            err!(ctx, "Error! Invalid configuration.\n");
            break 'end;
        }

        let Some(in_file) = in_file else {
            err!(ctx, "No input file specified!\n");
            help(ctx);
            break 'end;
        };

        // Start the decoder object
        gif = if in_file == "-" {
            // C: DGifOpenFileHandle(STDIN_FILENO)
            let data = read_file(ctx, "-").unwrap_or_default();
            dgif_open_file_handle(data, &mut gif_error)
        } else {
            dgif_open_file_name(in_file, &mut gif_error)
        };
        let Some(gif) = gif.as_mut() else {
            break 'end;
        };

        // Loop over GIF images
        let mut done = false;
        while !done {
            let mut ty = GifRecordType::Undefined;
            if gif.dgif_get_record_type(&mut ty) == GIF_ERROR {
                break 'end;
            }

            match ty {
                GifRecordType::ImageDesc => {
                    let mut gif_rect = GifFrameRect::default();

                    if gif.dgif_get_image_desc() == GIF_ERROR {
                        break 'end;
                    }

                    if frame_number == 0 {
                        if verbose {
                            out!(ctx, "Canvas screen: {} x {}\n", gif.swidth, gif.sheight);
                        }
                        // Fix some broken GIF global headers that report 0 x 0 screen dimension.
                        if gif.swidth == 0 || gif.sheight == 0 {
                            gif.image.left = 0;
                            gif.image.top = 0;
                            gif.swidth = gif.image.width;
                            gif.sheight = gif.image.height;
                            if gif.swidth <= 0 || gif.sheight <= 0 {
                                break 'end;
                            }
                            if verbose {
                                out!(
                                    ctx,
                                    "Fixed canvas screen dimension to: {} x {}\n",
                                    gif.swidth,
                                    gif.sheight
                                );
                            }
                        }
                        // Allocate current buffer.
                        frame.width = gif.swidth;
                        frame.height = gif.sheight;
                        frame.use_argb = 1;
                        if !webp_picture_alloc(&mut frame) {
                            break 'end;
                        }
                        gif_clear_pic(&mut frame, None);
                        match (webp_picture_copy(&frame), webp_picture_copy(&frame)) {
                            (Ok(cc), Ok(pc)) => {
                                curr_canvas = cc;
                                prev_canvas = pc;
                            }
                            _ => {
                                err!(ctx, "Error allocating canvas.\n");
                                break 'end;
                            }
                        }

                        // Background color.
                        ctx.sync();
                        enc_options.anim_params.bgcolor = gif_get_background_color(
                            gif.scolor_map.as_ref(),
                            gif.sbackground_color,
                            transparent_index,
                        );

                        // Initialize encoder.
                        enc = webp_anim_encoder_new(
                            curr_canvas.width,
                            curr_canvas.height,
                            Some(&enc_options),
                        );
                        if enc.is_none() {
                            err!(
                                ctx,
                                "Error! Could not create encoder object. Possibly due to a memory error.\n"
                            );
                            break 'end;
                        }
                    }

                    // Some even more broken GIF can have sub-rect with zero width/height.
                    if gif.image.width == 0 || gif.image.height == 0 {
                        gif.image.width = gif.swidth;
                        gif.image.height = gif.sheight;
                    }

                    ctx.sync();
                    if !gif_read_frame(gif, transparent_index, &mut gif_rect, &mut frame) {
                        break 'end;
                    }
                    // Blend frame rectangle with previous canvas to compose full canvas. Note that
                    // 'curr_canvas' is same as 'prev_canvas' at this point.
                    gif_blend_frames(&frame, &gif_rect, &mut curr_canvas);

                    let added = enc.as_mut().is_some_and(|e| {
                        e.add(Some(&mut curr_canvas), frame_timestamp, Some(&config))
                    });
                    if !added {
                        err!(
                            ctx,
                            "Error while adding frame #{}: {}\n",
                            frame_number,
                            webp_anim_encoder_get_error(enc.as_ref()).unwrap_or("(null)")
                        );
                        break 'end;
                    } else {
                        frame_number += 1;
                    }

                    // Update canvases.
                    gif_dispose_frame(orig_dispose, &gif_rect, &prev_canvas, &mut curr_canvas);
                    gif_copy_pixels(&curr_canvas, &mut prev_canvas);

                    // Force frames with a small or no duration to 100ms to be consistent with web browsers
                    // and other transcoding tools. This also avoids incorrect durations between frames when
                    // padding frames are discarded.
                    if frame_duration <= 10 {
                        frame_duration = 100;
                    }

                    // Update timestamp (for next frame).
                    frame_timestamp += frame_duration;

                    // In GIF, graphic control extensions are optional for a frame, so we may not get one
                    // before reading the next frame. To handle this case, we reset frame properties to
                    // reasonable defaults for the next frame.
                    orig_dispose = GifDisposeMethod::None;
                    frame_duration = 0;
                    transparent_index = GIF_INDEX_INVALID;
                }
                GifRecordType::Extension => {
                    let mut extension = 0;
                    let mut data: Option<Vec<u8>> = None;
                    if gif.dgif_get_extension(&mut extension, &mut data) == GIF_ERROR {
                        break 'end;
                    }
                    if data.is_none() {
                        continue;
                    }

                    match extension {
                        COMMENT_EXT_FUNC_CODE => {} // Do nothing for now.
                        GRAPHICS_EXT_FUNC_CODE => {
                            if !gif_read_graphics_extension(
                                data.as_deref().unwrap_or(&[]),
                                &mut frame_duration,
                                &mut orig_dispose,
                                &mut transparent_index,
                            ) {
                                break 'end;
                            }
                        }
                        PLAINTEXT_EXT_FUNC_CODE => {}
                        APPLICATION_EXT_FUNC_CODE => {
                            let d = data.clone().unwrap_or_default();
                            if d[0] != 11 {
                                // Chunk is too short
                            } else if d.get(1..12) == Some(b"NETSCAPE2.0")
                                || d.get(1..12) == Some(b"ANIMEXTS1.0")
                            {
                                if !gif_read_loop_count(gif, &mut data, &mut loop_count) {
                                    break 'end;
                                }
                                if verbose {
                                    err!(ctx, "Loop count: {}\n", loop_count);
                                }
                                stored_loop_count = if loop_compatibility {
                                    loop_count != 0
                                } else {
                                    true
                                };
                            } else {
                                // An extension containing metadata. We only store the first encountered chunk
                                // of each type, and only if requested by the user.
                                let is_xmp = (keep_metadata & METADATA_XMP) != 0
                                    && !stored_xmp
                                    && d.get(1..12) == Some(b"XMP DataXMP");
                                let is_icc = (keep_metadata & METADATA_ICC) != 0
                                    && !stored_icc
                                    && d.get(1..12) == Some(b"ICCRGBG1012");
                                if is_xmp || is_icc {
                                    if !gif_read_metadata(
                                        gif,
                                        &mut data,
                                        if is_xmp { &mut xmp_data } else { &mut icc_data },
                                    ) {
                                        break 'end;
                                    }
                                    if is_icc {
                                        stored_icc = true;
                                    } else if is_xmp {
                                        stored_xmp = true;
                                    }
                                }
                            }
                        }
                        _ => {} // skip
                    }
                    while data.is_some() {
                        if gif.dgif_get_extension_next(&mut data) == GIF_ERROR {
                            break 'end;
                        }
                    }
                }
                GifRecordType::Terminate => {
                    done = true;
                }
                _ => {
                    if verbose {
                        err!(ctx, "Skipping over unknown record type {}\n", 0);
                    }
                }
            }
        }

        // Last NULL frame.
        if !enc
            .as_mut()
            .is_some_and(|e| e.add(None, frame_timestamp, None))
        {
            err!(ctx, "Error flushing WebP muxer.\n");
            err!(
                ctx,
                "{}\n",
                webp_anim_encoder_get_error(enc.as_ref()).unwrap_or("(null)")
            );
            break 'end;
        }

        if !enc.as_mut().is_some_and(|e| e.assemble(&mut webp_data)) {
            err!(
                ctx,
                "{}\n",
                webp_anim_encoder_get_error(enc.as_ref()).unwrap_or("(null)")
            );
            break 'end;
        }
        // If there's only one frame, we don't need to handle loop count.
        if frame_number == 1 {
            loop_count = 0;
        } else if !loop_compatibility {
            if !stored_loop_count {
                // if no loop-count element is seen, the default is '1' (loop-once) and we need to signal it
                // explicitly in WebP. Note however that in case there's a single frame, we still don't need
                // to store it.
                if frame_number > 1 {
                    stored_loop_count = true;
                    loop_count = 1;
                }
            } else if loop_count > 0 && loop_count < 65535 {
                // adapt GIF's semantic to WebP's (except in the infinite-loop case)
                loop_count += 1;
            }
        }
        // loop_count of 0 is the default (infinite), so no need to signal it
        if loop_count == 0 {
            stored_loop_count = false;
        }

        if stored_loop_count || stored_icc || stored_xmp {
            // Re-mux to add loop count and/or metadata as needed.
            let Some(mut mux) = webp_mux_create(&webp_data, true) else {
                err!(ctx, "ERROR: Could not re-mux to add loop count/metadata.\n");
                break 'end;
            };
            webp_data.clear();

            if stored_loop_count {
                // Update loop count.
                let mut new_params = WebPMuxAnimParams::default();
                let e = webp_mux_get_animation_params(&mux, &mut new_params);
                if e != WebPMuxError::Ok {
                    err!(
                        ctx,
                        "ERROR ({}): Could not fetch loop count.\n",
                        error_string(e)
                    );
                    break 'end;
                }
                new_params.loop_count = loop_count;
                let e = webp_mux_set_animation_params(&mut mux, &new_params);
                if e != WebPMuxError::Ok {
                    err!(
                        ctx,
                        "ERROR ({}): Could not update loop count.\n",
                        error_string(e)
                    );
                    break 'end;
                }
            }

            if stored_icc {
                // Add ICCP chunk.
                let e = webp_mux_set_chunk(&mut mux, b"ICCP", &icc_data, true);
                if verbose {
                    err!(ctx, "ICC size: {}\n", icc_data.size() as i32);
                }
                if e != WebPMuxError::Ok {
                    err!(
                        ctx,
                        "ERROR ({}): Could not set ICC chunk.\n",
                        error_string(e)
                    );
                    break 'end;
                }
            }

            if stored_xmp {
                // Add XMP chunk.
                let e = webp_mux_set_chunk(&mut mux, b"XMP ", &xmp_data, true);
                if verbose {
                    err!(ctx, "XMP size: {}\n", xmp_data.size() as i32);
                }
                if e != WebPMuxError::Ok {
                    err!(
                        ctx,
                        "ERROR ({}): Could not set XMP chunk.\n",
                        error_string(e)
                    );
                    break 'end;
                }
            }

            let e = webp_mux_assemble(&mut mux, &mut webp_data);
            if e != WebPMuxError::Ok {
                err!(
                    ctx,
                    "ERROR ({}): Could not assemble when re-muxing to add loop count/metadata.\n",
                    error_string(e)
                );
                break 'end;
            }
        }

        if let Some(out_file) = out_file {
            if !write_file(ctx, out_file, webp_data.as_slice()) {
                err!(ctx, "Error writing output file: {}\n", out_file);
                break 'end;
            }
            if !quiet {
                if out_file == "-" {
                    err!(ctx, "Saved {} bytes to STDIO\n", webp_data.size() as i32);
                } else {
                    err!(
                        ctx,
                        "Saved output file ({} bytes): {}\n",
                        webp_data.size() as i32,
                        out_file
                    );
                }
            }
        } else if !quiet {
            err!(
                ctx,
                "Nothing written; use -o flag to save the result ({} bytes).\n",
                webp_data.size() as i32
            );
        }

        // All OK.
        ok = true;
        gif_error = GIF_OK;
    }

    webp_picture_free(&mut frame);
    webp_picture_free(&mut curr_canvas);
    webp_picture_free(&mut prev_canvas);

    if gif_error != GIF_OK {
        ctx.sync();
        gif_display_error(gif.as_ref(), gif_error);
    }

    if ok {
        0
    } else {
        1
    }
}
