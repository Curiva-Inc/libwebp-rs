// Port of examples/webpmux.c.
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! `webpmux`: get/set/strip/duration/frame/info on WebP containers.

use crate::util::{get_int, get_ints, init_command_line_arguments, read_file};
use crate::{err, out, Ctx};
use webp::dec::buffer::WebPBitstreamFeatures;
use webp::dec::webp::webp_get_features;
use webp::mux::muxedit::*;
use webp::mux::muxinternal::*;
use webp::mux::muxread::*;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Nil,
    Get,
    Set,
    Strip,
    Info,
    Duration,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SubType {
    Nil,
    Anmf,
    Loop,
    Bgcolor,
}

#[derive(Clone)]
struct FeatureArg {
    subtype: SubType,
    filename: Option<String>,
    params: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Feature {
    Nil,
    Exif,
    Xmp,
    Iccp,
    Anmf,
    Duration,
    Loop,
    Bgcolor,
}

fn fourcc_of(f: Feature) -> &'static [u8; 4] {
    match f {
        Feature::Exif => b"EXIF",
        Feature::Xmp => b"XMP ",
        Feature::Iccp => b"ICCP",
        _ => b"ANMF",
    }
}
fn description_of(f: Feature) -> &'static str {
    match f {
        Feature::Exif => "EXIF metadata",
        Feature::Xmp => "XMP metadata",
        Feature::Iccp => "ICC profile",
        _ => "Animation frame",
    }
}

struct Config {
    cmd_args: Vec<String>,
    action_type: Action,
    input: Option<String>,
    output: Option<String>,
    type_: Feature,
    args: Vec<FeatureArg>,
    arg_count: i32,
    /// Set when `-h` / `-version` ran (the C code calls exit(0)).
    exit: bool,
}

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

fn display_info(ctx: &mut Ctx, mux: &WebPMux) -> WebPMuxError {
    let (mut width, mut height) = (0, 0);
    let _ = webp_mux_get_canvas_size(mux, &mut width, &mut height);
    out!(ctx, "Canvas size: {} x {}\n", width, height);
    let mut flag = 0u32;
    let err = webp_mux_get_features(mux, &mut flag);
    if err != WebPMuxError::Ok {
        err!(ctx, "Failed to retrieve features\n");
        return err;
    }
    if flag == 0 {
        out!(ctx, "No features present.\n");
        return err;
    }
    out!(ctx, "Features present:");
    if flag & ANIMATION_FLAG != 0 {
        out!(ctx, " animation");
    }
    if flag & ICCP_FLAG != 0 {
        out!(ctx, " ICC profile");
    }
    if flag & EXIF_FLAG != 0 {
        out!(ctx, " EXIF metadata");
    }
    if flag & XMP_FLAG != 0 {
        out!(ctx, " XMP metadata");
    }
    if flag & ALPHA_FLAG != 0 {
        out!(ctx, " transparency");
    }
    out!(ctx, "\n");
    if flag & ANIMATION_FLAG != 0 {
        let type_str = "frame";
        let mut params = WebPMuxAnimParams::default();
        let _ = webp_mux_get_animation_params(mux, &mut params);
        out!(
            ctx,
            "Background color : 0x{:08X}  Loop Count : {}\n",
            params.bgcolor,
            params.loop_count
        );
        let mut n_frames = 0;
        let _ = webp_mux_num_chunks(mux, WebPChunkId::Anmf, &mut n_frames);
        out!(ctx, "Number of {}s: {}\n", type_str, n_frames);
        if n_frames > 0 {
            out!(ctx, "No.: width height alpha x_offset y_offset ");
            out!(ctx, "duration   dispose blend ");
            out!(ctx, "image_size  compression\n");
            for i in 1..=n_frames {
                let mut frame = WebPMuxFrameInfo::default();
                let err = webp_mux_get_frame(mux, i as u32, &mut frame);
                if err == WebPMuxError::Ok {
                    let mut features = WebPBitstreamFeatures::default();
                    let _ = webp_get_features(frame.bitstream.as_slice(), &mut features);
                    out!(
                        ctx,
                        "{:3}: {:5} {:5} {:>5} {:8} {:8} ",
                        i,
                        features.width,
                        features.height,
                        if features.has_alpha != 0 { "yes" } else { "no" },
                        frame.x_offset,
                        frame.y_offset
                    );
                    let dispose = if frame.dispose_method == WebPMuxAnimDispose::NONE {
                        "none"
                    } else {
                        "background"
                    };
                    let blend = if frame.blend_method == WebPMuxAnimBlend::BLEND {
                        "yes"
                    } else {
                        "no"
                    };
                    out!(ctx, "{:8} {:>10} {:>5} ", frame.duration, dispose, blend);
                    out!(
                        ctx,
                        "{:10} {:>11}\n",
                        frame.bitstream.size() as i32,
                        match features.format {
                            1 => "lossy",
                            2 => "lossless",
                            _ => "undefined",
                        }
                    );
                }
                if err != WebPMuxError::Ok {
                    err!(ctx, "Failed to retrieve {}#{}\n", type_str, i);
                    return err;
                }
            }
        }
    }
    for (bit, fourcc, label) in [
        (ICCP_FLAG, b"ICCP", "Size of the ICC profile data"),
        (EXIF_FLAG, b"EXIF", "Size of the EXIF metadata"),
        (XMP_FLAG, b"XMP ", "Size of the XMP metadata"),
    ] {
        if flag & bit != 0 {
            let mut d = WebPData::default();
            let _ = webp_mux_get_chunk(mux, fourcc, &mut d);
            out!(ctx, "{}: {}\n", label, d.size() as i32);
        }
    }
    if (flag & ALPHA_FLAG) != 0 && (flag & ANIMATION_FLAG) == 0 {
        let mut image = WebPMuxFrameInfo::default();
        let err = webp_mux_get_frame(mux, 1, &mut image);
        if err == WebPMuxError::Ok {
            out!(
                ctx,
                "Size of the image (with alpha): {}\n",
                image.bitstream.size() as i32
            );
        } else {
            err!(ctx, "Failed to retrieve the image\n");
            return err;
        }
    }
    WebPMuxError::Ok
}

fn print_help(ctx: &mut Ctx) {
    out!(ctx, "{}", include_str!("help/webpmux.txt"));
}

fn warn_about_odd_offset(ctx: &mut Ctx, info: &WebPMuxFrameInfo) {
    if (info.x_offset | info.y_offset) & 1 != 0 {
        err!(
            ctx,
            "Warning: odd offsets will be snapped to even values ({}, {}) -> ({}, {})\n",
            info.x_offset,
            info.y_offset,
            info.x_offset & !1,
            info.y_offset & !1
        );
    }
}

fn create_mux(ctx: &mut Ctx, filename: &str) -> Option<WebPMux> {
    let data = read_file(ctx, filename)?;
    let bitstream = WebPData::new(data);
    let mux = webp_mux_create(&bitstream, true);
    if mux.is_some() {
        return mux;
    }
    err!(ctx, "Failed to create mux object from file {}.\n", filename);
    None
}

fn write_data(ctx: &mut Ctx, filename: &str, data: &WebPData) -> bool {
    let bytes = data.as_slice();
    if filename == "-" {
        ctx.stdout.extend_from_slice(bytes);
    } else if std::fs::File::create(filename).is_err() {
        err!(ctx, "Error opening output WebP file {}!\n", filename);
        return false;
    } else if std::fs::write(filename, bytes).is_err() {
        err!(ctx, "Error writing file {}!\n", filename);
        return false;
    }
    err!(
        ctx,
        "Saved file {} ({} bytes)\n",
        filename,
        bytes.len() as i32
    );
    true
}

fn write_webp(ctx: &mut Ctx, mux: &mut WebPMux, filename: &str) -> bool {
    let mut webp_data = WebPData::default();
    let e = webp_mux_assemble(mux, &mut webp_data);
    if e != WebPMuxError::Ok {
        err!(
            ctx,
            "Error ({}) assembling the WebP file.\n",
            error_string(e)
        );
        return false;
    }
    write_data(ctx, filename, &webp_data)
}

fn duplicate_mux_header(ctx: &mut Ctx, mux: &WebPMux) -> Option<WebPMux> {
    let mut new_mux = webp_mux_new()?;
    let mut p = WebPMuxAnimParams::default();
    let mut e = webp_mux_get_animation_params(mux, &mut p);
    if e == WebPMuxError::Ok {
        e = webp_mux_set_animation_params(&mut new_mux, &p);
        if e != WebPMuxError::Ok {
            err!(
                ctx,
                "Error ({}) handling animation params.\n",
                error_string(e)
            );
            return None;
        }
    }
    for fourcc in [b"EXIF", b"XMP ", b"ICCP"] {
        let mut metadata = WebPData::default();
        let e = webp_mux_get_chunk(mux, fourcc, &mut metadata);
        if e == WebPMuxError::Ok && metadata.size() > 0 {
            let e = webp_mux_set_chunk(&mut new_mux, fourcc, &metadata, true);
            if e != WebPMuxError::Ok {
                err!(ctx, "Error transferring metadata in DuplicateMuxHeader().");
                return None;
            }
        }
    }
    Some(new_mux)
}

/// Mini `sscanf` support: `%d` / `%u` (leading whitespace skipped, optional sign). Returns the value and new pos.
fn scan_int(b: &[u8], mut pos: usize) -> Option<(i64, usize)> {
    while pos < b.len() && matches!(b[pos], b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r') {
        pos += 1;
    }
    let mut neg = false;
    if pos < b.len() && (b[pos] == b'+' || b[pos] == b'-') {
        neg = b[pos] == b'-';
        pos += 1;
    }
    let s = pos;
    let mut v: i128 = 0;
    while pos < b.len() && b[pos].is_ascii_digit() {
        v = (v * 10 + (b[pos] - b'0') as i128).min(1 << 70);
        pos += 1;
    }
    if pos == s {
        return None;
    }
    let v = if neg { -v } else { v };
    Some((v as i64, pos))
}

// C: ParseFrameArgs, sscanf(args, "+%d+%d+%d+%d%c%c+%d", ...).
fn parse_frame_args(ctx: &mut Ctx, args: &str, info: &mut WebPMuxFrameInfo) -> bool {
    let b = args.as_bytes();
    let mut dispose_method = 0i32;
    let mut plus_minus = 0u8;
    let mut blend_method = 0u8;
    let mut pos = 0usize;
    let mut n = 0;
    // Each step: expect literal '+', then conversion.
    'scan: {
        for step in 0..4 {
            if pos >= b.len() || b[pos] != b'+' {
                break 'scan;
            }
            pos += 1;
            let Some((v, np)) = scan_int(b, pos) else {
                break 'scan;
            };
            pos = np;
            match step {
                0 => info.duration = v as i32,
                1 => info.x_offset = v as i32,
                2 => info.y_offset = v as i32,
                _ => dispose_method = v as i32,
            }
            n += 1;
        }
        if pos >= b.len() {
            break 'scan;
        }
        plus_minus = b[pos];
        pos += 1;
        n += 1;
        if pos >= b.len() {
            break 'scan;
        }
        blend_method = b[pos];
        pos += 1;
        n += 1;
        if pos >= b.len() || b[pos] != b'+' {
            break 'scan;
        }
        pos += 1;
        if scan_int(b, pos).is_some() {
            n += 1;
        }
    }
    match n {
        1 => {
            info.x_offset = 0;
            info.y_offset = 0;
            dispose_method = 0;
            plus_minus = b'+';
            blend_method = b'b';
        }
        3 => {
            dispose_method = 0;
            plus_minus = b'+';
            blend_method = b'b';
        }
        4 => {
            plus_minus = b'+';
            blend_method = b'b';
        }
        6 => {}
        _ => return false,
    }
    warn_about_odd_offset(ctx, info);
    info.dispose_method = WebPMuxAnimDispose(dispose_method);
    if blend_method != b'b' {
        return false;
    }
    if plus_minus != b'-' && plus_minus != b'+' {
        return false;
    }
    info.blend_method = if plus_minus == b'+' {
        WebPMuxAnimBlend::BLEND
    } else {
        WebPMuxAnimBlend::NO_BLEND
    };
    true
}

// C: ParseBgcolorArgs, sscanf(args, "%u,%u,%u,%u", ...).
fn parse_bgcolor_args(args: &str) -> Option<u32> {
    let b = args.as_bytes();
    let mut pos = 0;
    let mut v = [0u32; 4];
    for (i, slot) in v.iter_mut().enumerate() {
        if i > 0 {
            if pos >= b.len() || b[pos] != b',' {
                return None;
            }
            pos += 1;
        }
        let (x, np) = scan_int(b, pos)?;
        pos = np;
        *slot = x as u32;
    }
    if v.iter().any(|&x| x >= 256) {
        return None;
    }
    Some((v[0] << 24) | (v[1] << 16) | (v[2] << 8) | v[3])
}

fn count_occurrences(args: &[String], arg: &str) -> i32 {
    args.iter().filter(|a| a.as_str() == arg).count() as i32
}

// C: ValidateCommandLine. Returns the number of feature arguments, or None on error.
fn validate_command_line(ctx: &mut Ctx, args: &[String]) -> Option<i32> {
    for (opt, msg) in [
        ("-get", "ERROR: Multiple '-get' arguments specified.\n"),
        ("-set", "ERROR: Multiple '-set' arguments specified.\n"),
        ("-strip", "ERROR: Multiple '-strip' arguments specified.\n"),
        ("-info", "ERROR: Multiple '-info' arguments specified.\n"),
        ("-o", "ERROR: Multiple output files specified.\n"),
    ] {
        if count_occurrences(args, opt) > 1 {
            err!(ctx, "{}", msg);
            return None;
        }
    }
    let num_frame_args = count_occurrences(args, "-frame");
    let num_loop_args = count_occurrences(args, "-loop");
    let num_bgcolor_args = count_occurrences(args, "-bgcolor");
    let num_durations_args = count_occurrences(args, "-duration");
    if num_loop_args > 1 {
        err!(ctx, "ERROR: Multiple loop counts specified.\n");
        return None;
    }
    if num_bgcolor_args > 1 {
        err!(ctx, "ERROR: Multiple background colors specified.\n");
        return None;
    }
    if num_frame_args == 0 && num_loop_args + num_bgcolor_args > 0 {
        err!(
            ctx,
            "ERROR: Loop count and background color are relevant only in case of animation.\n"
        );
        return None;
    }
    if num_durations_args > 0 && num_frame_args != 0 {
        err!(
            ctx,
            "ERROR: Can not combine -duration and -frame commands.\n"
        );
        return None;
    }
    Some(if num_durations_args > 0 {
        num_durations_args
    } else if num_frame_args == 0 {
        1
    } else {
        num_frame_args + num_loop_args + num_bgcolor_args
    })
}

// C: ParseCommandLine. Returns `ok` exactly as the C code does (the "too few/many arguments" paths leave it 1).
fn parse_command_line(ctx: &mut Ctx, config: &mut Config) -> bool {
    let mut i = 0usize;
    let mut feature_arg_index = 0usize;
    let argv = config.cmd_args.clone();
    let argc = argv.len();
    macro_rules! arg {
        () => {{
            if config.args.len() <= feature_arg_index {
                config.args.resize(
                    feature_arg_index + 1,
                    FeatureArg {
                        subtype: SubType::Nil,
                        filename: None,
                        params: None,
                    },
                );
            }
            feature_arg_index
        }};
    }
    macro_rules! at_least {
        ($n:expr) => {
            if argc < i + $n {
                err!(ctx, "ERROR: Too few arguments for '{}'.\n", argv[i]);
                return true;
            }
        };
    }
    macro_rules! fail {
        ($($a:tt)*) => {{ err!(ctx, $($a)*); return false; }};
    }
    while i < argc {
        if argv[i].starts_with('-') {
            let a = argv[i].as_str();
            match a {
                "-set" => {
                    if config.action_type == Action::Nil {
                        config.action_type = Action::Set;
                    } else {
                        fail!("ERROR: Multiple actions specified.\n");
                    }
                    i += 1;
                }
                "-duration" => {
                    at_least!(2);
                    if config.action_type == Action::Nil || config.action_type == Action::Duration {
                        config.action_type = Action::Duration;
                    } else {
                        fail!("ERROR: Multiple actions specified.\n");
                    }
                    if config.type_ == Feature::Nil || config.type_ == Feature::Duration {
                        config.type_ = Feature::Duration;
                    } else {
                        fail!("ERROR: Multiple features specified.\n");
                    }
                    let k = arg!();
                    config.args[k].params = Some(argv[i + 1].clone());
                    feature_arg_index += 1;
                    i += 2;
                }
                "-get" => {
                    if config.action_type == Action::Nil {
                        config.action_type = Action::Get;
                    } else {
                        fail!("ERROR: Multiple actions specified.\n");
                    }
                    i += 1;
                }
                "-strip" => {
                    if config.action_type == Action::Nil {
                        config.action_type = Action::Strip;
                    } else {
                        fail!("ERROR: Multiple actions specified.\n");
                    }
                    i += 1;
                }
                "-frame" => {
                    at_least!(3);
                    if config.action_type == Action::Nil || config.action_type == Action::Set {
                        config.action_type = Action::Set;
                    } else {
                        fail!("ERROR: Multiple actions specified.\n");
                    }
                    if config.type_ == Feature::Nil || config.type_ == Feature::Anmf {
                        config.type_ = Feature::Anmf;
                    } else {
                        fail!("ERROR: Multiple features specified.\n");
                    }
                    let k = arg!();
                    config.args[k].subtype = SubType::Anmf;
                    config.args[k].filename = Some(argv[i + 1].clone());
                    config.args[k].params = Some(argv[i + 2].clone());
                    feature_arg_index += 1;
                    i += 3;
                }
                "-loop" | "-bgcolor" => {
                    at_least!(2);
                    if config.action_type == Action::Nil || config.action_type == Action::Set {
                        config.action_type = Action::Set;
                    } else {
                        fail!("ERROR: Multiple actions specified.\n");
                    }
                    if config.type_ == Feature::Nil || config.type_ == Feature::Anmf {
                        config.type_ = Feature::Anmf;
                    } else {
                        fail!("ERROR: Multiple features specified.\n");
                    }
                    let k = arg!();
                    config.args[k].subtype = if a == "-loop" {
                        SubType::Loop
                    } else {
                        SubType::Bgcolor
                    };
                    config.args[k].params = Some(argv[i + 1].clone());
                    feature_arg_index += 1;
                    i += 2;
                }
                "-o" => {
                    at_least!(2);
                    config.output = Some(argv[i + 1].clone());
                    i += 2;
                }
                "-info" => {
                    // CHECK_NUM_ARGS_EXACTLY(2)
                    at_least!(2);
                    if argc > i + 2 {
                        err!(ctx, "ERROR: Too many arguments for '{}'.\n", argv[i]);
                        return true;
                    }
                    if config.action_type != Action::Nil {
                        fail!("ERROR: Multiple actions specified.\n");
                    } else {
                        config.action_type = Action::Info;
                        config.arg_count = 0;
                        config.input = Some(argv[i + 1].clone());
                    }
                    i += 2;
                }
                "-h" | "-help" => {
                    print_help(ctx);
                    config.exit = true;
                    return true;
                }
                "-version" => {
                    let v = webp_get_mux_version();
                    out!(
                        ctx,
                        "{}.{}.{}\n",
                        (v >> 16) & 0xff,
                        (v >> 8) & 0xff,
                        v & 0xff
                    );
                    config.exit = true;
                    return true;
                }
                "--" => {
                    if i + 1 < argc {
                        i += 1;
                        if config.input.is_none() {
                            config.input = Some(argv[i].clone());
                        } else {
                            fail!("ERROR at '{}': Multiple input files specified.\n", argv[i]);
                        }
                    }
                    break;
                }
                _ => fail!("ERROR: Unknown option: '{}'.\n", argv[i]),
            }
        } else {
            let mut is_input = feature_arg_index as i32 == config.arg_count;
            if config.action_type == Action::Nil {
                fail!("ERROR: Action must be specified before other arguments.\n");
            }
            if !is_input {
                let a = argv[i].as_str();
                if a == "icc" || a == "exif" || a == "xmp" {
                    if config.type_ == Feature::Nil {
                        config.type_ = match a {
                            "icc" => Feature::Iccp,
                            "exif" => Feature::Exif,
                            _ => Feature::Xmp,
                        };
                    } else {
                        fail!("ERROR: Multiple features specified.\n");
                    }
                    if config.action_type == Action::Set {
                        at_least!(2);
                        let k = arg!();
                        config.args[k].filename = Some(argv[i + 1].clone());
                        feature_arg_index += 1;
                        i += 2;
                    } else {
                        config.arg_count = 0;
                        i += 1;
                    }
                } else if a == "frame" && config.action_type == Action::Get {
                    at_least!(2);
                    config.type_ = Feature::Anmf;
                    let k = arg!();
                    config.args[k].params = Some(argv[i + 1].clone());
                    feature_arg_index += 1;
                    i += 2;
                } else if a == "loop" && config.action_type == Action::Set {
                    at_least!(2);
                    config.type_ = Feature::Loop;
                    let k = arg!();
                    config.args[k].params = Some(argv[i + 1].clone());
                    feature_arg_index += 1;
                    i += 2;
                } else if a == "bgcolor" && config.action_type == Action::Set {
                    at_least!(2);
                    config.type_ = Feature::Bgcolor;
                    let k = arg!();
                    config.args[k].params = Some(argv[i + 1].clone());
                    feature_arg_index += 1;
                    i += 2;
                } else {
                    is_input = true;
                }
            }
            if is_input {
                if config.input.is_none() {
                    config.input = Some(argv[i].clone());
                } else {
                    fail!("ERROR at '{}': Multiple input files specified.\n", argv[i]);
                }
                i += 1;
            }
        }
    }
    true
}

fn validate_config(ctx: &mut Ctx, config: &Config) -> bool {
    if config.action_type == Action::Nil {
        err!(ctx, "ERROR: No action specified.\n");
        return false;
    }
    if config.type_ == Feature::Nil && config.action_type != Action::Info {
        err!(ctx, "ERROR: No feature specified.\n");
        return false;
    }
    if config.input.is_none()
        && (config.action_type != Action::Set || config.type_ != Feature::Anmf)
    {
        err!(ctx, "ERROR: No input file specified.\n");
        return false;
    }
    if config.output.is_none() && config.action_type != Action::Info {
        err!(ctx, "ERROR: No output file specified.\n");
        return false;
    }
    true
}

fn initialize_config(ctx: &mut Ctx, argv: &[String]) -> Option<Config> {
    let cmd_args = init_command_line_arguments(ctx, argv)?;
    let mut config = Config {
        cmd_args,
        action_type: Action::Nil,
        input: None,
        output: None,
        type_: Feature::Nil,
        args: Vec::new(),
        arg_count: 0,
        exit: false,
    };
    let Some(n) = validate_command_line(ctx, &config.cmd_args) else {
        err!(ctx, "Exiting due to command-line parsing error.\n");
        return None;
    };
    config.arg_count = n;
    config.args = vec![
        FeatureArg {
            subtype: SubType::Nil,
            filename: None,
            params: None
        };
        n as usize
    ];
    if !parse_command_line(ctx, &mut config) || (!config.exit && !validate_config(ctx, &config)) {
        err!(ctx, "Exiting due to command-line parsing error.\n");
        return None;
    }
    Some(config)
}

fn get_frame(ctx: &mut Ctx, mux: &WebPMux, config: &Config) -> bool {
    let mut parse_error = false;
    let num = get_int(
        ctx,
        config.args[0].params.as_deref().unwrap_or(""),
        10,
        &mut parse_error,
    );
    if num < 0 {
        err!(ctx, "ERROR: Frame/Fragment index must be non-negative.\n");
        return false;
    }
    if parse_error {
        return false;
    }
    let mut info = WebPMuxFrameInfo::default();
    let mut e = webp_mux_get_frame(mux, num as u32, &mut info);
    if e == WebPMuxError::Ok && info.id != WebPChunkId::Anmf {
        e = WebPMuxError::NotFound;
    }
    if e != WebPMuxError::Ok {
        err!(
            ctx,
            "ERROR ({}): Could not get frame {}.\n",
            error_string(e),
            num
        );
        return false;
    }
    let Some(mut mux_single) = webp_mux_new() else {
        err!(
            ctx,
            "ERROR ({}): Could not allocate a mux object.\n",
            error_string(WebPMuxError::MemoryError)
        );
        return false;
    };
    let e = webp_mux_set_image(&mut mux_single, &info.bitstream, true);
    if e != WebPMuxError::Ok {
        err!(
            ctx,
            "ERROR ({}): Could not create single image mux object.\n",
            error_string(e)
        );
        return false;
    }
    write_webp(ctx, &mut mux_single, config.output.as_deref().unwrap_or(""))
}

fn process(ctx: &mut Ctx, config: &Config) -> bool {
    let mut mux: Option<WebPMux>;
    let output = config.output.as_deref().unwrap_or("");
    let input = config.input.as_deref().unwrap_or("");
    macro_rules! fail {
        ($($a:tt)*) => {{ err!(ctx, $($a)*); return false; }};
    }
    match config.action_type {
        Action::Get => {
            let Some(m) = create_mux(ctx, input) else {
                return false;
            };
            match config.type_ {
                Feature::Anmf => get_frame(ctx, &m, config),
                Feature::Iccp | Feature::Exif | Feature::Xmp => {
                    let mut chunk = WebPData::default();
                    let e = webp_mux_get_chunk(&m, fourcc_of(config.type_), &mut chunk);
                    if e != WebPMuxError::Ok {
                        fail!(
                            "ERROR ({}): Could not get the {}.\n",
                            error_string(e),
                            description_of(config.type_)
                        );
                    }
                    write_data(ctx, output, &chunk)
                }
                _ => fail!("ERROR: Invalid feature for action 'get'.\n"),
            }
        }
        Action::Set => {
            match config.type_ {
                Feature::Anmf => {
                    let mut params = WebPMuxAnimParams {
                        bgcolor: 0xFFFF_FFFF,
                        loop_count: 0,
                    };
                    let Some(mut m) = webp_mux_new() else {
                        fail!(
                            "ERROR ({}): Could not allocate a mux object.\n",
                            error_string(WebPMuxError::MemoryError)
                        );
                    };
                    for (i, a) in config
                        .args
                        .iter()
                        .enumerate()
                        .take(config.arg_count as usize)
                    {
                        match a.subtype {
                            SubType::Bgcolor => {
                                let Some(bg) =
                                    parse_bgcolor_args(a.params.as_deref().unwrap_or(""))
                                else {
                                    fail!("ERROR: Could not parse the background color \n");
                                };
                                params.bgcolor = bg;
                            }
                            SubType::Loop => {
                                let mut parse_error = false;
                                let loop_count = get_int(
                                    ctx,
                                    a.params.as_deref().unwrap_or(""),
                                    10,
                                    &mut parse_error,
                                );
                                if !(0..=65535).contains(&loop_count) {
                                    fail!("ERROR: Loop count must be in the range 0 to 65535.\n");
                                }
                                if parse_error {
                                    return false;
                                }
                                params.loop_count = loop_count;
                            }
                            SubType::Anmf => {
                                let mut frame = WebPMuxFrameInfo {
                                    id: WebPChunkId::Anmf,
                                    ..Default::default()
                                };
                                let Some(data) =
                                    read_file(ctx, a.filename.as_deref().unwrap_or(""))
                                else {
                                    return false;
                                };
                                frame.bitstream = WebPData::new(data);
                                if !parse_frame_args(
                                    ctx,
                                    a.params.as_deref().unwrap_or(""),
                                    &mut frame,
                                ) {
                                    fail!("ERROR: Could not parse frame properties.\n");
                                }
                                let e = webp_mux_push_frame(&mut m, &frame, true);
                                if e != WebPMuxError::Ok {
                                    fail!(
                                        "ERROR ({}): Could not add a frame at index {}.\n",
                                        error_string(e),
                                        i
                                    );
                                }
                            }
                            SubType::Nil => fail!("ERROR: Invalid subtype for 'frame'"),
                        }
                    }
                    let e = webp_mux_set_animation_params(&mut m, &params);
                    if e != WebPMuxError::Ok {
                        fail!(
                            "ERROR ({}): Could not set animation parameters.\n",
                            error_string(e)
                        );
                    }
                    mux = Some(m);
                }
                Feature::Iccp | Feature::Exif | Feature::Xmp => {
                    let Some(mut m) = create_mux(ctx, input) else {
                        return false;
                    };
                    let Some(data) =
                        read_file(ctx, config.args[0].filename.as_deref().unwrap_or(""))
                    else {
                        return false;
                    };
                    let chunk = WebPData::new(data);
                    let e = webp_mux_set_chunk(&mut m, fourcc_of(config.type_), &chunk, true);
                    if e != WebPMuxError::Ok {
                        fail!(
                            "ERROR ({}): Could not set the {}.\n",
                            error_string(e),
                            description_of(config.type_)
                        );
                    }
                    mux = Some(m);
                }
                Feature::Loop => {
                    let mut params = WebPMuxAnimParams {
                        bgcolor: 0xFFFF_FFFF,
                        loop_count: 0,
                    };
                    let mut parse_error = false;
                    let loop_count = get_int(
                        ctx,
                        config.args[0].params.as_deref().unwrap_or(""),
                        10,
                        &mut parse_error,
                    );
                    if !(0..=65535).contains(&loop_count) || parse_error {
                        fail!("ERROR: Loop count must be in the range 0 to 65535.\n");
                    }
                    let Some(mut m) = create_mux(ctx, input) else {
                        return false;
                    };
                    if webp_mux_get_animation_params(&m, &mut params) != WebPMuxError::Ok {
                        fail!("ERROR: input file does not seem to be an animation.\n");
                    }
                    params.loop_count = loop_count;
                    let e = webp_mux_set_animation_params(&mut m, &params);
                    if e != WebPMuxError::Ok {
                        fail!(
                            "ERROR ({}): Could not set animation parameters.\n",
                            error_string(e)
                        );
                    }
                    mux = Some(m);
                }
                Feature::Bgcolor => {
                    let mut params = WebPMuxAnimParams {
                        bgcolor: 0xFFFF_FFFF,
                        loop_count: 0,
                    };
                    let Some(bgcolor) =
                        parse_bgcolor_args(config.args[0].params.as_deref().unwrap_or(""))
                    else {
                        fail!("ERROR: Could not parse the background color.\n");
                    };
                    let Some(mut m) = create_mux(ctx, input) else {
                        return false;
                    };
                    if webp_mux_get_animation_params(&m, &mut params) != WebPMuxError::Ok {
                        fail!("ERROR: input file does not seem to be an animation.\n");
                    }
                    params.bgcolor = bgcolor;
                    let e = webp_mux_set_animation_params(&mut m, &params);
                    if e != WebPMuxError::Ok {
                        fail!(
                            "ERROR ({}): Could not set animation parameters.\n",
                            error_string(e)
                        );
                    }
                    mux = Some(m);
                }
                _ => fail!("ERROR: Invalid feature for action 'set'.\n"),
            }
            let mut m = mux.take().unwrap();
            write_webp(ctx, &mut m, output)
        }
        Action::Duration => {
            let Some(mut m) = create_mux(ctx, input) else {
                return false;
            };
            let mut num_frames = 0;
            let e = webp_mux_num_chunks(&m, WebPChunkId::Anmf, &mut num_frames);
            if e != WebPMuxError::Ok {
                fail!("ERROR: can not parse the number of frames.\n");
            }
            if num_frames == 0 {
                err!(
                    ctx,
                    "Doesn't look like the source is animated. Skipping duration setting.\n"
                );
                return write_webp(ctx, &mut m, output);
            }
            let Some(mut new_mux) = duplicate_mux_header(ctx, &m) else {
                return true;
            };
            let mut durations = vec![-1i32; num_frames as usize];
            for arg in config.args.iter().take(config.arg_count as usize) {
                let mut args = [0i32; 3];
                let nb_args = get_ints(ctx, arg.params.as_deref().unwrap_or(""), 10, 3, &mut args);
                if nb_args < 1 {
                    return false;
                }
                let duration = args[0];
                if duration < 0 {
                    fail!("ERROR: duration must be strictly positive.\n");
                }
                let (start, end);
                if nb_args == 1 {
                    start = 1;
                    end = num_frames;
                } else {
                    let mut s = args[1];
                    if s <= 0 {
                        s = 1;
                    } else if s > num_frames {
                        s = num_frames;
                    }
                    let mut e = if nb_args >= 3 { args[2] } else { s };
                    if e == 0 || e > num_frames {
                        e = num_frames;
                    }
                    start = s;
                    end = e;
                }
                for k in start..=end {
                    durations[(k - 1) as usize] = duration;
                }
            }
            for i in 1..=num_frames {
                let mut frame = WebPMuxFrameInfo::default();
                let e = webp_mux_get_frame(&m, i as u32, &mut frame);
                if e != WebPMuxError::Ok || frame.id != WebPChunkId::Anmf {
                    fail!("ERROR: can not retrieve frame #{}.\n", i);
                }
                if durations[(i - 1) as usize] >= 0 {
                    frame.duration = durations[(i - 1) as usize];
                }
                let e = webp_mux_push_frame(&mut new_mux, &frame, true);
                if e != WebPMuxError::Ok {
                    fail!("ERROR: error push frame data #{}\n", i);
                }
            }
            write_webp(ctx, &mut new_mux, output)
        }
        Action::Strip => {
            let Some(mut m) = create_mux(ctx, input) else {
                return false;
            };
            if matches!(config.type_, Feature::Iccp | Feature::Exif | Feature::Xmp) {
                let e = webp_mux_delete_chunk(&mut m, fourcc_of(config.type_));
                if e != WebPMuxError::Ok {
                    fail!(
                        "ERROR ({}): Could not strip the {}.\n",
                        error_string(e),
                        description_of(config.type_)
                    );
                }
            } else {
                fail!("ERROR: Invalid feature for action 'strip'.\n");
            }
            write_webp(ctx, &mut m, output)
        }
        Action::Info => {
            let Some(m) = create_mux(ctx, input) else {
                return false;
            };
            display_info(ctx, &m) == WebPMuxError::Ok
        }
        Action::Nil => true,
    }
}

/// C: webpmux.c:main.
pub fn main(ctx: &mut Ctx, argv: &[String]) -> i32 {
    let ok = match initialize_config(ctx, argv) {
        Some(config) => {
            if config.exit {
                return 0;
            }
            process(ctx, &config)
        }
        None => {
            print_help(ctx);
            false
        }
    };
    if ok {
        0
    } else {
        1
    }
}
