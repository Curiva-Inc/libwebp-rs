//! Port-side operations for the decoder harnesses; each mirrors the function of the same name in c/fz_ref.c
//! and produces the same observation.
use crate::obs::Obs;
use webp::dec::buffer::*;
use webp::dec::idec::{webp_i_decode, webp_i_delete};
use webp::dec::webp::*;
use webp::demux::anim_decode::*;
use webp::demux::demux::*;
use webp::types::VP8StatusCode;

fn st(s: VP8StatusCode) -> i64 {
    s as i32 as i64
}

pub fn bpp_of(mode: i32) -> usize {
    match mode {
        MODE_RGB | MODE_BGR => 3,
        MODE_RGBA | MODE_BGRA | MODE_ARGB | MODE_PREMUL_RGBA | MODE_PREMUL_BGRA | MODE_PREMUL_ARGB => 4,
        MODE_RGBA_4444 | MODE_RGB_565 | MODE_PREMUL_RGBA_4444 => 2,
        _ => 0,
    }
}

pub fn opts_from(p: &[i32; 14]) -> WebPDecoderOptions {
    WebPDecoderOptions {
        bypass_filtering: p[0],
        no_fancy_upsampling: p[1],
        use_cropping: p[2],
        crop_left: p[3],
        crop_top: p[4],
        crop_width: p[5],
        crop_height: p[6],
        use_scaling: p[7],
        scaled_width: p[8],
        scaled_height: p[9],
        use_threads: p[10],
        dithering_strength: p[11],
        flip: p[12],
        alpha_dithering_strength: p[13],
    }
}

pub fn opts_to_array(o: &WebPDecoderOptions) -> [i32; 14] {
    [
        o.bypass_filtering,
        o.no_fancy_upsampling,
        o.use_cropping,
        o.crop_left,
        o.crop_top,
        o.crop_width,
        o.crop_height,
        o.use_scaling,
        o.scaled_width,
        o.scaled_height,
        o.use_threads,
        o.dithering_strength,
        o.flip,
        o.alpha_dithering_strength,
    ]
}

pub fn obs_features(o: &mut Obs, s: VP8StatusCode, f: &WebPBitstreamFeatures) {
    o.p("features.status", st(s));
    o.p("features.width", f.width);
    o.p("features.height", f.height);
    o.p("features.has_alpha", f.has_alpha);
    o.p("features.has_animation", f.has_animation);
    o.p("features.format", f.format);
}

pub fn obs_decbuf(o: &mut Obs, b: &WebPDecBuffer) {
    o.p("buf.colorspace", b.colorspace);
    o.p("buf.width", b.width);
    o.p("buf.height", b.height);
    if b.colorspace < MODE_YUV {
        let r = &b.rgba;
        o.rows("buf.rgba", &r.rgba, r.offset, r.stride, b.width as usize * bpp_of(b.colorspace), b.height);
    } else {
        let y = &b.yuva;
        let (uvw, uvh) = ((b.width + 1) / 2, (b.height + 1) / 2);
        o.rows("buf.y", &y.y, y.y_off, y.y_stride, b.width as usize, b.height);
        o.rows("buf.u", &y.u, y.u_off, y.u_stride, uvw as usize, uvh);
        o.rows("buf.v", &y.v, y.v_off, y.v_stride, uvw as usize, uvh);
        o.b("buf.has_a", !y.a.is_empty());
        if !y.a.is_empty() {
            o.rows("buf.a", &y.a, y.a_off, y.a_stride, b.width as usize, b.height);
        }
    }
}

pub fn features(d: &[u8]) -> Obs {
    let mut o = Obs::new();
    let mut f = WebPBitstreamFeatures::default();
    let s = webp_get_features(d, &mut f);
    obs_features(&mut o, s, &f);
    let r = webp_get_info(d);
    o.b("info.ok", r.is_some());
    o.p("info.w", r.map_or(0, |x| x.0));
    o.p("info.h", r.map_or(0, |x| x.1));
    o
}

pub fn decode(d: &[u8], opts: &[i32; 14], csp: i32) -> Obs {
    decode_full(d, opts, csp).0
}

/// The observation plus the final status and the output buffer (when the status is OK).
pub fn decode_full(d: &[u8], opts: &[i32; 14], csp: i32) -> (Obs, Option<(VP8StatusCode, WebPDecBuffer)>) {
    let mut o = Obs::new();
    let mut c = WebPDecoderConfig::default();
    let s = webp_get_features(d, &mut c.input);
    obs_features(&mut o, s, &c.input);
    if s != VP8StatusCode::Ok {
        return (o, None);
    }
    c.options = opts_from(opts);
    c.output.colorspace = csp;
    o.b("validate", webp_validate_decoder_config(&c));
    let s = webp_decode(d, &mut c);
    o.p("decode.status", st(s));
    if s == VP8StatusCode::Ok {
        obs_decbuf(&mut o, &c.output);
    }
    let out = c.output.clone();
    webp_free_dec_buffer(&mut c.output);
    (o, Some((s, out)))
}

pub fn idec(d: &[u8], opts: &[i32; 14], csp: i32, mode: i32, step0: usize) -> Obs {
    idec_full(d, opts, csp, mode, step0).0
}

/// The observation plus the last status and (when it is OK) the decoded buffer.
pub fn idec_full(d: &[u8], opts: &[i32; 14], csp: i32, mode: i32, step0: usize) -> (Obs, Option<(VP8StatusCode, WebPDecBuffer)>) {
    let mut o = Obs::new();
    let mut c = WebPDecoderConfig::default();
    let s = webp_get_features(d, &mut c.input);
    obs_features(&mut o, s, &c.input);
    if s != VP8StatusCode::Ok {
        return (o, None);
    }
    c.options = opts_from(opts);
    c.output.colorspace = csp;
    let idec = webp_i_decode(None, Some(c));
    o.b("idec.new", idec.is_some());
    let Some(mut idec) = idec else { return (o, None) };
    let mut final_buf = None;
    let n = d.len();
    let mut status;
    if mode == 0 {
        let mut avail = step0;
        loop {
            if avail > n {
                avail = n;
            }
            status = idec.update(&d[..avail]);
            o.p("idec.status", st(status));
            if status != VP8StatusCode::Suspended || avail == n {
                break;
            }
            avail *= 2;
        }
    } else {
        let mut pos = 0usize;
        let mut ns = step0;
        loop {
            if pos + ns > n {
                ns = n - pos;
            }
            status = idec.append(&d[pos..pos + ns]);
            o.p("idec.status", st(status));
            if status != VP8StatusCode::Suspended || ns == 0 {
                break;
            }
            pos += ns;
            ns *= 2;
        }
    }
    {
        let (area, left, top, width, height) = idec.decoded_area();
        o.b("area.some", area.is_some());
        if area.is_some() {
            o.p("area.left", left);
            o.p("area.top", top);
            o.p("area.w", width);
            o.p("area.h", height);
        }
        let rgb = idec.dec_get_rgb();
        o.b("rgb.some", rgb.is_some());
        if let Some(r) = rgb {
            o.p("rgb.last_y", r.last_y);
            o.p("rgb.width", r.width);
            o.p("rgb.height", r.height);
            o.p("rgb.stride", r.stride);
            o.rows("rgb.rows", r.rgba, r.offset, r.stride, r.width as usize * bpp_of(csp), r.last_y);
        }
        let yuva = idec.dec_get_yuva();
        o.b("yuva.some", yuva.is_some());
        if let Some(y) = yuva {
            o.p("yuva.last_y", y.last_y);
            o.p("yuva.width", y.width);
            o.p("yuva.height", y.height);
            o.p("yuva.stride", y.stride);
            o.p("yuva.uv_stride", y.uv_stride);
            o.b("yuva.has_a", !y.a.is_empty());
            let uvw = ((y.width + 1) / 2) as usize;
            let uvr = (y.last_y + 1) / 2;
            o.rows("yuva.y", y.y, y.y_off, y.stride, y.width as usize, y.last_y);
            if status == VP8StatusCode::Ok {
                // see c/fz_ref.c: chroma rows of a partial decode may be unwritten in the original
                o.rows("yuva.u", y.u, y.u_off, y.uv_stride, uvw, uvr);
                o.rows("yuva.v", y.v, y.v_off, y.uv_stride, uvw, uvr);
            }
            if !y.a.is_empty() {
                o.p("yuva.a_stride", y.a_stride);
                o.rows("yuva.a", y.a, y.a_off, y.a_stride, y.width as usize, y.last_y);
            }
        }
        if status == VP8StatusCode::Ok {
            if let Some(buf) = area {
                obs_decbuf(&mut o, buf);
                final_buf = Some(buf.clone());
            }
        }
    }
    webp_i_delete(idec);
    (o, Some((status, final_buf.unwrap_or_default())))
}

/// C: `CompareDecBuffers` of upstream's fuzz_utils (row-wise, ignoring stride padding).
pub fn dec_buffers_equal(a: &WebPDecBuffer, b: &WebPDecBuffer) -> bool {
    if a.colorspace != b.colorspace || a.width != b.width || a.height != b.height {
        return false;
    }
    let (mut oa, mut ob) = (Obs::new(), Obs::new());
    obs_decbuf(&mut oa, a);
    obs_decbuf(&mut ob, b);
    oa.v == ob.v
}

pub fn simple(d: &[u8], value: u8) -> Obs {
    let mut o = Obs::new();
    let Some((w, h)) = webp_get_info(d) else {
        o.p("info", 0);
        return o;
    };
    o.p("info", 1);
    o.p("w", w);
    o.p("h", h);
    if value < 0x16 || value < 0x2b || value < 0x40 || value < 0x55 || value < 0x6a {
        let (img, bpp) = if value < 0x16 {
            (decode_rgba(d), 4)
        } else if value < 0x2b {
            (decode_bgra(d), 4)
        } else if value < 0x40 {
            (decode_argb(d), 4)
        } else if value < 0x55 {
            (decode_rgb(d), 3)
        } else {
            (decode_bgr(d), 3)
        };
        o.b("ok", img.is_some());
        if let Some(i) = img {
            o.p("w", i.width);
            o.p("h", i.height);
            o.bytes("pixels", &i.data[..i.width as usize * i.height as usize * bpp]);
        }
    } else if value < 0x7f {
        let r = decode_yuv(d);
        o.b("ok", r.is_some());
        if let Some(y) = r {
            o.p("w", y.width);
            o.p("h", y.height);
            o.p("stride", y.stride);
            o.p("uv_stride", y.uv_stride);
            o.rows("y", &y.y, 0, y.stride, y.width as usize, y.height);
            o.rows("u", &y.u, 0, y.uv_stride, ((y.width + 1) / 2) as usize, (y.height + 1) / 2);
            o.rows("v", &y.v, 0, y.uv_stride, ((y.width + 1) / 2) as usize, (y.height + 1) / 2);
        }
    } else if value < 0xe8 {
        let stride = (if value < 0xbe { 4 } else { 3 }) * w;
        let mut buf_size = stride as usize * h as usize;
        if value.is_multiple_of(0x10) {
            buf_size -= 1;
        }
        let mut buf = vec![0u8; buf_size];
        let ok = if value < 0x94 {
            decode_rgba_into(d, &mut buf, stride)
        } else if value < 0xa9 {
            decode_argb_into(d, &mut buf, stride)
        } else if value < 0xbe {
            decode_bgr_into(d, &mut buf, stride)
        } else if value < 0xd3 {
            decode_rgb_into(d, &mut buf, stride)
        } else {
            decode_bgra_into(d, &mut buf, stride)
        };
        o.b("ok", ok);
        if ok {
            o.bytes("pixels", &buf);
        }
    } else {
        let mut luma_size = w as usize * h as usize;
        let uv_stride = (w + 1) / 2;
        let mut u_size = uv_stride as usize * (h as usize + 1) / 2;
        let mut v_size = u_size;
        if value.is_multiple_of(0x10) {
            if d.len() & 1 != 0 {
                luma_size -= 1;
            }
            if d.len() & 2 != 0 {
                u_size -= 1;
            }
            if d.len() & 4 != 0 {
                v_size -= 1;
            }
        }
        let (mut l, mut u, mut v) = (vec![0u8; luma_size], vec![0u8; u_size], vec![0u8; v_size]);
        let ok = decode_yuv_into(d, &mut l, w, &mut u, uv_stride, &mut v, uv_stride);
        o.b("ok", ok);
        if ok {
            o.bytes("luma", &l);
            o.bytes("u", &u);
            o.bytes("v", &v);
        }
    }
    o
}

pub fn animdec(d: &[u8], use_threads: bool, csp: i32, max_frames: i32) -> Obs {
    let mut o = Obs::new();
    let mut opt = WebPAnimDecoderOptions::default();
    webp_anim_decoder_options_init(&mut opt);
    opt.use_threads = use_threads as i32;
    if csp >= 0 {
        opt.color_mode = csp;
    }
    let dec = webp_anim_decoder_new(d, if csp >= 0 { Some(&opt) } else { None });
    o.b("dec.some", dec.is_some());
    let Some(mut dec) = dec else { return o };
    let info = webp_anim_decoder_get_info(&dec);
    o.p("info.ok", 1);
    o.p("info.canvas_width", info.canvas_width);
    o.p("info.canvas_height", info.canvas_height);
    o.p("info.loop_count", info.loop_count);
    o.p("info.bgcolor", info.bgcolor);
    o.p("info.frame_count", info.frame_count);
    let csize = info.canvas_width as usize * 4 * info.canvas_height as usize;
    for _ in 0..max_frames {
        let more = webp_anim_decoder_has_more_frames(&dec);
        o.b("more", more);
        if !more {
            break;
        }
        let r = webp_anim_decoder_get_next(&mut dec);
        o.b("next.ok", r.is_some());
        let Some((buf, ts)) = r else { break };
        o.p("next.ts", ts);
        o.bytes("next.canvas", &buf[..csize]);
    }
    webp_anim_decoder_reset(&mut dec);
    let r = webp_anim_decoder_get_next(&mut dec);
    o.b("reset.ok", r.is_some());
    if let Some((buf, ts)) = r {
        o.p("reset.ts", ts);
        o.bytes("reset.canvas", &buf[..csize]);
    }
    o
}

pub fn anim_guard(d: &[u8], max_frames: i32) -> Obs {
    let mut o = Obs::new();
    let demux = webp_demux(d);
    o.b("demux.some", demux.is_some());
    let Some(demux) = demux else { return o };
    o.p("canvas_w", webp_demux_get_i(&demux, FormatFeature::CanvasWidth));
    o.p("canvas_h", webp_demux_get_i(&demux, FormatFeature::CanvasHeight));
    o.p("frame_count", webp_demux_get_i(&demux, FormatFeature::FrameCount));
    for i in 0..max_frames {
        let mut it = WebPIterator::default();
        let ok = webp_demux_get_frame(&demux, i + 1, &mut it);
        o.b("frame.ok", ok);
        if !ok {
            break;
        }
        let r = webp_get_info(it.fragment);
        o.b("frame.info", r.is_some());
        o.p("frame.w", r.map_or(0, |x| x.0));
        o.p("frame.h", r.map_or(0, |x| x.1));
        webp_demux_release_iterator(&mut it);
    }
    o
}
