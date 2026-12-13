// Port of examples/img2webp.c.
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! `img2webp`: assembles a sequence of images into an animated WebP.

use crate::util::{get_float, get_int, init_command_line_arguments, read_file, write_file};
use crate::{err, out, Ctx};
use webp::enc::config::{webp_validate_config, WebPConfig};
use webp::enc::picture::{webp_picture_free, webp_picture_init};
use webp::enc::webp::webp_get_encoder_version;
use webp::mux::anim_encode::{
    webp_anim_encoder_new, webp_anim_encoder_options_init, WebPAnimEncoderOptions,
};
use webp::mux::muxedit::{webp_mux_assemble, webp_mux_set_animation_params};
use webp::mux::muxinternal::{
    webp_get_mux_version, WebPData, WebPMuxAnimParams, WebPMuxError, ANIMATION_FLAG,
};
use webp::mux::muxread::{webp_mux_create, webp_mux_get_animation_params, webp_mux_get_features};
use webp::sharpyuv::sharpyuv::sharp_yuv_get_version;
use webp_imageio::image_dec::{webp_get_enabled_input_file_formats, webp_read_image};

fn help(ctx: &mut Ctx) {
    out!(ctx, "{}", include_str!("help/img2webp.txt"));
    out!(
        ctx,
        "\nSupported input formats:\n  {}\n",
        webp_get_enabled_input_file_formats()
    );
}

// C: img2webp.c:ReadImage
fn read_image(ctx: &mut Ctx, filename: &str, pic: &mut webp::enc::picture::WebPPicture) -> bool {
    let Some(data) = read_file(ctx, filename) else {
        return false;
    };
    ctx.sync();
    webp_read_image(&data, pic, true, true, None)
}

// C: img2webp.c:SetLoopCount
fn set_loop_count(ctx: &mut Ctx, loop_count: i32, webp_data: &mut WebPData) -> bool {
    let Some(mut mux) = webp_mux_create(webp_data, true) else {
        return false;
    };
    let mut ok;
    'end: {
        let mut features = 0u32;
        ok = webp_mux_get_features(&mux, &mut features) == WebPMuxError::Ok;
        if !ok || features & ANIMATION_FLAG == 0 {
            break 'end;
        }
        let mut new_params = WebPMuxAnimParams::default();
        ok = webp_mux_get_animation_params(&mux, &mut new_params) == WebPMuxError::Ok;
        if ok {
            new_params.loop_count = loop_count;
            ok = webp_mux_set_animation_params(&mut mux, &new_params) == WebPMuxError::Ok;
        }
        if ok {
            webp_data.clear();
            ok = webp_mux_assemble(&mut mux, webp_data) == WebPMuxError::Ok;
        }
    }
    if !ok {
        err!(ctx, "Error during loop-count setting\n");
    }
    ok
}

/// C: img2webp.c:main. Returns the exit code.
pub fn main(ctx: &mut Ctx, argv: &[String]) -> i32 {
    let Some(cmd_args) = init_command_line_arguments(ctx, argv) else {
        return 1;
    };
    let mut args: Vec<Option<String>> = cmd_args.into_iter().map(Some).collect();
    let argc = args.len();
    let mut output: Option<String> = None;
    let mut verbose = false;
    let mut duration = 100;
    let mut timestamp_ms = 0;
    let mut loop_count = 0;
    let mut anim_config = WebPAnimEncoderOptions::default();
    let mut config = WebPConfig::default();
    let mut have_input = false;
    let mut last_input_index = 0usize;
    let mut ok = true;
    if !webp_anim_encoder_options_init(Some(&mut anim_config)) {
        err!(ctx, "Library version mismatch!\n");
        return 1;
    }
    let mut enc = None;
    let mut webp_data = WebPData::default();
    let mut pic_num = 0;
    let (mut width, mut height) = (0, 0);

    'end: {
        // 1st pass of option parsing
        let mut c = 0;
        while ok && c < argc {
            let a = args[c].clone().unwrap();
            if a.starts_with('-') {
                let mut parse_error = false;
                if a == "-o" && c + 1 < argc {
                    args[c] = None;
                    c += 1;
                    output = args[c].clone();
                } else if a == "-kmin" && c + 1 < argc {
                    args[c] = None;
                    c += 1;
                    anim_config.kmin =
                        get_int(ctx, args[c].as_deref().unwrap(), 0, &mut parse_error);
                } else if a == "-kmax" && c + 1 < argc {
                    args[c] = None;
                    c += 1;
                    anim_config.kmax =
                        get_int(ctx, args[c].as_deref().unwrap(), 0, &mut parse_error);
                } else if a == "-loop" && c + 1 < argc {
                    args[c] = None;
                    c += 1;
                    loop_count = get_int(ctx, args[c].as_deref().unwrap(), 0, &mut parse_error);
                    if loop_count < 0 {
                        err!(ctx, "Invalid non-positive loop-count ({})\n", loop_count);
                        parse_error = true;
                    }
                } else if a == "-min_size" {
                    anim_config.minimize_size = 1;
                } else if a == "-mixed" {
                    anim_config.allow_mixed = 1;
                    config.lossless = 0;
                } else if a == "-near_lossless" && c + 1 < argc {
                    args[c] = None;
                    c += 1;
                    config.near_lossless =
                        get_int(ctx, args[c].as_deref().unwrap(), 0, &mut parse_error);
                } else if a == "-sharp_yuv" {
                    config.use_sharp_yuv = 1;
                } else if a == "-v" {
                    verbose = true;
                } else if a == "-h" || a == "-help" {
                    help(ctx);
                    break 'end;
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
                    break 'end;
                } else {
                    c += 1;
                    continue;
                }
                ok = !parse_error;
                if !ok {
                    break 'end;
                }
                args[c] = None;
            } else {
                have_input = true;
            }
            c += 1;
        }
        if !have_input {
            err!(ctx, "No input file(s) for generating animation!\n");
            ok = false;
            help(ctx);
            break 'end;
        }

        // image-reading pass
        config.lossless = 1;
        let mut pic = webp_picture_init();
        let mut c = 0;
        while ok && c < argc {
            let Some(a) = args[c].clone() else {
                c += 1;
                continue;
            };
            if a.starts_with('-') {
                let mut parse_error = false;
                if a == "-lossy" {
                    if anim_config.allow_mixed == 0 {
                        config.lossless = 0;
                    }
                } else if a == "-lossless" {
                    if anim_config.allow_mixed == 0 {
                        config.lossless = 1;
                    }
                } else if a == "-q" && c + 1 < argc {
                    c += 1;
                    config.quality = get_float(ctx, args[c].as_deref().unwrap(), &mut parse_error);
                } else if a == "-m" && c + 1 < argc {
                    c += 1;
                    config.method = get_int(ctx, args[c].as_deref().unwrap(), 0, &mut parse_error);
                } else if a == "-d" && c + 1 < argc {
                    c += 1;
                    duration = get_int(ctx, args[c].as_deref().unwrap(), 0, &mut parse_error);
                    if duration <= 0 {
                        err!(ctx, "Invalid negative duration ({})\n", duration);
                        parse_error = true;
                    }
                } else if a == "-exact" {
                    config.exact = 1;
                } else if a == "-noexact" {
                    config.exact = 0;
                } else {
                    parse_error = true;
                    err!(ctx, "Unknown option [{}]\n", a);
                }
                ok = !parse_error;
                if !ok {
                    break 'end;
                }
                c += 1;
                continue;
            }

            if !webp_validate_config(&config) {
                ok = false;
                err!(ctx, "Invalid configuration.\n");
                break 'end;
            }

            // read next input image
            ok = read_image(ctx, &a, &mut pic);
            last_input_index = c;
            if !ok {
                break 'end;
            }
            if enc.is_none() {
                width = pic.width;
                height = pic.height;
                enc = webp_anim_encoder_new(width, height, Some(&anim_config));
                ok = enc.is_some();
                if !ok {
                    err!(ctx, "Could not create WebPAnimEncoder object.\n");
                }
            }
            if ok {
                ok = width == pic.width && height == pic.height;
                if !ok {
                    err!(
                        ctx,
                        "Frame #{} dimension mismatched! Got {} x {}. Was expecting {} x {}.\n",
                        pic_num,
                        pic.width,
                        pic.height,
                        width,
                        height
                    );
                }
            }
            if ok {
                ok = enc
                    .as_mut()
                    .unwrap()
                    .add(Some(&mut pic), timestamp_ms, Some(&config));
                if !ok {
                    err!(ctx, "Error while adding frame #{}\n", pic_num);
                }
            }
            webp_picture_free(&mut pic);
            if !ok {
                break 'end;
            }
            if verbose {
                err!(
                    ctx,
                    "Added frame #{:3} at time {:4} (file: {})\n",
                    pic_num,
                    timestamp_ms,
                    a
                );
            }
            timestamp_ms += duration;
            pic_num += 1;
            c += 1;
        }

        for a in args.iter().skip(last_input_index + 1).flatten() {
            err!(
                ctx,
                "Warning: unused option [{}]! Frame options go before the input frame.\n",
                a
            );
        }

        // add a last fake frame to signal the last duration
        ok = ok
            && enc
                .as_mut()
                .is_some_and(|e| e.add(None, timestamp_ms, None));
        ok = ok && enc.as_mut().is_some_and(|e| e.assemble(&mut webp_data));
        if !ok {
            err!(ctx, "Error during final animation assembly.\n");
        }
        if ok && loop_count > 0 {
            ok = set_loop_count(ctx, loop_count, &mut webp_data);
        }
        if ok {
            if let Some(o) = &output {
                ok = write_file(ctx, o, webp_data.as_slice());
                if ok {
                    err!(ctx, "output file: {}     ", o);
                }
            } else {
                err!(ctx, "[no output file specified]   ");
            }
        }
        if ok {
            err!(
                ctx,
                "[{} frames, {} bytes].\n",
                pic_num,
                webp_data.size() as u32
            );
        }
    }
    if ok {
        0
    } else {
        1
    }
}
