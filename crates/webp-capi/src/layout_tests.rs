// Checks that the repr(C) structs of `abi.rs` have the size and field offsets the ORIGINAL headers give (a C
// program compiled with `cc` prints them). Mirrors src/webp/{decode,encode,mux,demux}.h; BSD-3-Clause (libwebp).
use crate::abi::*;
use std::mem::{offset_of, size_of};

macro_rules! layout {
    ($out:ident, $cprog:ident, $c:literal, $rs:ty, [$( ($cf:literal, $($rf:tt)+) ),* $(,)?]) => {
        $out += &format!("{} size={}", $c, size_of::<$rs>());
        $cprog += &format!("  printf(\"{} size=%zu\", sizeof({}));\n", $c, $c);
        $(
            $out += &format!(" {}={}", $cf, offset_of!($rs, $($rf)+));
            $cprog += &format!("  printf(\" {}=%zu\", offsetof({}, {}));\n", $cf, $c, $cf);
        )*
        $out += "\n";
        $cprog += "  printf(\"\\n\");\n";
    };
}

#[test]
fn struct_layouts_match_the_c_headers() {
    let mut rust = String::new();
    let mut c = String::from(
        "#include <stddef.h>\n#include <stdio.h>\n#include \"webp/decode.h\"\n#include \"webp/encode.h\"\n#include \"webp/mux.h\"\n#include \"webp/demux.h\"\nint main(void) {\n",
    );
    layout!(
        rust,
        c,
        "WebPRGBABuffer",
        WebPRGBABuffer,
        [("rgba", rgba), ("stride", stride), ("size", size)]
    );
    layout!(
        rust,
        c,
        "WebPYUVABuffer",
        WebPYUVABuffer,
        [
            ("y", y),
            ("u", u),
            ("v", v),
            ("a", a),
            ("y_stride", y_stride),
            ("u_stride", u_stride),
            ("v_stride", v_stride),
            ("a_stride", a_stride),
            ("y_size", y_size),
            ("u_size", u_size),
            ("v_size", v_size),
            ("a_size", a_size)
        ]
    );
    layout!(
        rust,
        c,
        "WebPDecBuffer",
        WebPDecBuffer,
        [
            ("colorspace", colorspace),
            ("width", width),
            ("height", height),
            ("is_external_memory", is_external_memory),
            ("u", u),
            ("pad", pad),
            ("private_memory", private_memory)
        ]
    );
    layout!(
        rust,
        c,
        "WebPBitstreamFeatures",
        WebPBitstreamFeatures,
        [
            ("width", width),
            ("height", height),
            ("has_alpha", has_alpha),
            ("has_animation", has_animation),
            ("format", format),
            ("pad", pad)
        ]
    );
    layout!(
        rust,
        c,
        "WebPDecoderOptions",
        WebPDecoderOptions,
        [
            ("bypass_filtering", bypass_filtering),
            ("no_fancy_upsampling", no_fancy_upsampling),
            ("use_cropping", use_cropping),
            ("crop_left", crop_left),
            ("crop_top", crop_top),
            ("crop_width", crop_width),
            ("crop_height", crop_height),
            ("use_scaling", use_scaling),
            ("scaled_width", scaled_width),
            ("scaled_height", scaled_height),
            ("use_threads", use_threads),
            ("dithering_strength", dithering_strength),
            ("flip", flip),
            ("alpha_dithering_strength", alpha_dithering_strength),
            ("pad", pad)
        ]
    );
    layout!(
        rust,
        c,
        "WebPDecoderConfig",
        WebPDecoderConfig,
        [("input", input), ("output", output), ("options", options)]
    );
    layout!(
        rust,
        c,
        "WebPConfig",
        WebPConfig,
        [
            ("lossless", lossless),
            ("quality", quality),
            ("method", method),
            ("image_hint", image_hint),
            ("target_size", target_size),
            ("target_PSNR", target_psnr),
            ("segments", segments),
            ("sns_strength", sns_strength),
            ("filter_strength", filter_strength),
            ("filter_sharpness", filter_sharpness),
            ("filter_type", filter_type),
            ("autofilter", autofilter),
            ("alpha_compression", alpha_compression),
            ("alpha_filtering", alpha_filtering),
            ("alpha_quality", alpha_quality),
            ("pass", pass),
            ("show_compressed", show_compressed),
            ("preprocessing", preprocessing),
            ("partitions", partitions),
            ("partition_limit", partition_limit),
            ("emulate_jpeg_size", emulate_jpeg_size),
            ("thread_level", thread_level),
            ("low_memory", low_memory),
            ("near_lossless", near_lossless),
            ("exact", exact),
            ("use_delta_palette", use_delta_palette),
            ("use_sharp_yuv", use_sharp_yuv),
            ("qmin", qmin),
            ("qmax", qmax)
        ]
    );
    layout!(
        rust,
        c,
        "WebPAuxStats",
        WebPAuxStats,
        [
            ("coded_size", coded_size),
            ("PSNR", psnr),
            ("block_count", block_count),
            ("header_bytes", header_bytes),
            ("residual_bytes", residual_bytes),
            ("segment_size", segment_size),
            ("segment_quant", segment_quant),
            ("segment_level", segment_level),
            ("alpha_data_size", alpha_data_size),
            ("layer_data_size", layer_data_size),
            ("lossless_features", lossless_features),
            ("histogram_bits", histogram_bits),
            ("transform_bits", transform_bits),
            ("cache_bits", cache_bits),
            ("palette_size", palette_size),
            ("lossless_size", lossless_size),
            ("lossless_hdr_size", lossless_hdr_size),
            ("lossless_data_size", lossless_data_size),
            ("cross_color_transform_bits", cross_color_transform_bits),
            ("pad", pad)
        ]
    );
    layout!(
        rust,
        c,
        "WebPMemoryWriter",
        WebPMemoryWriter,
        [
            ("mem", mem),
            ("size", size),
            ("max_size", max_size),
            ("pad", pad)
        ]
    );
    layout!(
        rust,
        c,
        "WebPPicture",
        WebPPicture,
        [
            ("use_argb", use_argb),
            ("colorspace", colorspace),
            ("width", width),
            ("height", height),
            ("y", y),
            ("u", u),
            ("v", v),
            ("y_stride", y_stride),
            ("uv_stride", uv_stride),
            ("a", a),
            ("a_stride", a_stride),
            ("pad1", pad1),
            ("argb", argb),
            ("argb_stride", argb_stride),
            ("pad2", pad2),
            ("writer", writer),
            ("custom_ptr", custom_ptr),
            ("extra_info_type", extra_info_type),
            ("extra_info", extra_info),
            ("stats", stats),
            ("error_code", error_code),
            ("progress_hook", progress_hook),
            ("user_data", user_data),
            ("pad3", pad3),
            ("pad4", pad4),
            ("pad5", pad5),
            ("pad6", pad6),
            ("memory_", memory_),
            ("memory_argb_", memory_argb_),
            ("pad7", pad7)
        ]
    );
    layout!(
        rust,
        c,
        "WebPData",
        WebPData,
        [("bytes", bytes), ("size", size)]
    );
    layout!(
        rust,
        c,
        "WebPMuxFrameInfo",
        WebPMuxFrameInfo,
        [
            ("bitstream", bitstream),
            ("x_offset", x_offset),
            ("y_offset", y_offset),
            ("duration", duration),
            ("id", id),
            ("dispose_method", dispose_method),
            ("blend_method", blend_method),
            ("pad", pad)
        ]
    );
    layout!(
        rust,
        c,
        "WebPMuxAnimParams",
        WebPMuxAnimParams,
        [("bgcolor", bgcolor), ("loop_count", loop_count)]
    );
    layout!(
        rust,
        c,
        "WebPAnimEncoderOptions",
        WebPAnimEncoderOptions,
        [
            ("anim_params", anim_params),
            ("minimize_size", minimize_size),
            ("kmin", kmin),
            ("kmax", kmax),
            ("allow_mixed", allow_mixed),
            ("verbose", verbose),
            ("padding", padding)
        ]
    );
    layout!(
        rust,
        c,
        "WebPIterator",
        WebPIterator,
        [
            ("frame_num", frame_num),
            ("num_frames", num_frames),
            ("x_offset", x_offset),
            ("y_offset", y_offset),
            ("width", width),
            ("height", height),
            ("duration", duration),
            ("dispose_method", dispose_method),
            ("complete", complete),
            ("fragment", fragment),
            ("has_alpha", has_alpha),
            ("blend_method", blend_method),
            ("pad", pad),
            ("private_", private_)
        ]
    );
    layout!(
        rust,
        c,
        "WebPChunkIterator",
        WebPChunkIterator,
        [
            ("chunk_num", chunk_num),
            ("num_chunks", num_chunks),
            ("chunk", chunk),
            ("pad", pad),
            ("private_", private_)
        ]
    );
    layout!(
        rust,
        c,
        "WebPAnimDecoderOptions",
        WebPAnimDecoderOptions,
        [
            ("color_mode", color_mode),
            ("use_threads", use_threads),
            ("padding", padding)
        ]
    );
    layout!(
        rust,
        c,
        "WebPAnimInfo",
        WebPAnimInfo,
        [
            ("canvas_width", canvas_width),
            ("canvas_height", canvas_height),
            ("loop_count", loop_count),
            ("bgcolor", bgcolor),
            ("frame_count", frame_count),
            ("pad", pad)
        ]
    );
    // Union members: the C names differ (RGBA/YUVA), so they are checked separately.
    c += &format!("  printf(\"union-rgba size=%zu off=%zu\\n\", sizeof(((WebPDecBuffer*)0)->u.RGBA), offsetof(WebPDecBuffer, u.RGBA.size));\n");
    c += &format!("  printf(\"union-yuva size=%zu off=%zu\\n\", sizeof(((WebPDecBuffer*)0)->u.YUVA), offsetof(WebPDecBuffer, u.YUVA.a_size));\n");
    rust += &format!(
        "union-rgba size={} off={}\n",
        size_of::<WebPRGBABuffer>(),
        offset_of!(WebPDecBuffer, u.rgba.size)
    );
    rust += &format!(
        "union-yuva size={} off={}\n",
        size_of::<WebPYUVABuffer>(),
        offset_of!(WebPDecBuffer, u.yuva.a_size)
    );
    c += "  printf(\"abi %x %x %x %x\\n\", WEBP_DECODER_ABI_VERSION, WEBP_ENCODER_ABI_VERSION, WEBP_MUX_ABI_VERSION, WEBP_DEMUX_ABI_VERSION);\n  return 0;\n}\n";
    rust += &format!(
        "abi {:x} {:x} {:x} {:x}\n",
        WEBP_DECODER_ABI_VERSION,
        WEBP_ENCODER_ABI_VERSION,
        WEBP_MUX_ABI_VERSION,
        WEBP_DEMUX_ABI_VERSION
    );

    let dir = std::env::temp_dir().join(format!("webp-capi-layout-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = dir.join("layout.c");
    let exe = dir.join("layout");
    std::fs::write(&src, c).unwrap();
    let inc = concat!(env!("CARGO_MANIFEST_DIR"), "/../../oracle/libwebp/src");
    let out = std::process::Command::new("cc")
        .args(["-w", "-I", inc])
        .arg(&src)
        .arg("-o")
        .arg(&exe)
        .output()
        .expect("cc");
    assert!(
        out.status.success(),
        "cc failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let run = std::process::Command::new(&exe)
        .output()
        .expect("run layout program");
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        rust,
        "struct layouts differ between the C headers (left) and abi.rs (right)"
    );
}
