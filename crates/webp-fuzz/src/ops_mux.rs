//! Port-side mux / demux operations (mirrors of fz_c_mux_read / fz_c_mux_edit).
use crate::obs::Obs;
use webp::demux::demux::*;
use webp::mux::muxedit::*;
use webp::mux::muxinternal::*;
use webp::mux::muxread::*;

pub const FOURCCS: [&[u8; 4]; 10] =
    [b"VP8X", b"ICCP", b"ANIM", b"EXIF", b"XMP ", b"ANMF", b"ALPH", b"VP8 ", b"VP8L", b"FUZZ"];

fn obs_data(o: &mut Obs, d: &WebPData) {
    o.b("data.some", d.bytes.is_some());
    if let Some(b) = &d.bytes {
        o.bytes("data", b);
    }
}

fn obs_frameinfo(o: &mut Obs, f: &WebPMuxFrameInfo) {
    obs_data(o, &f.bitstream);
    o.p("frame.x", f.x_offset);
    o.p("frame.y", f.y_offset);
    o.p("frame.duration", f.duration);
    o.p("frame.id", f.id as i32);
    o.p("frame.dispose", f.dispose_method.0);
    o.p("frame.blend", f.blend_method.0);
}

pub fn mux_read(d: &[u8], copy: bool, flags: &[i32; 10], max_frames: i32) -> Obs {
    let mut o = Obs::new();
    let wd = WebPData::new(d.to_vec());
    let mux = webp_mux_create(&wd, copy);
    o.b("create", mux.is_some());
    let Some(mut mux) = mux else { return o };
    for name in [b"EXIF", b"ICCP", b"FUZZ"] {
        let mut chunk = WebPData::default();
        o.p("get_chunk", webp_mux_get_chunk(&mux, name, &mut chunk) as i32);
        obs_data(&mut o, &chunk);
    }
    let mut fl = 0u32;
    o.p("features", webp_mux_get_features(&mux, &mut fl) as i32);
    o.p("features.flags", fl);
    let (mut w, mut h) = (0, 0);
    o.p("canvas", webp_mux_get_canvas_size(&mux, &mut w, &mut h) as i32);
    o.p("canvas.w", w);
    o.p("canvas.h", h);
    let mut params = WebPMuxAnimParams::default();
    o.p("anim", webp_mux_get_animation_params(&mux, &mut params) as i32);
    o.p("anim.bgcolor", params.bgcolor);
    o.p("anim.loop", params.loop_count);
    for i in 0..max_frames {
        let mut info = WebPMuxFrameInfo::default();
        let st = webp_mux_get_frame(&mux, i as u32 + 1, &mut info);
        o.p("get_frame", st as i32);
        if st == WebPMuxError::Ok {
            obs_frameinfo(&mut o, &info);
        } else if st == WebPMuxError::NotFound {
            break;
        }
    }
    if d.len() > 20 {
        let custom = WebPData::new(d[4..].to_vec());
        for (ci, fcc) in FOURCCS.iter().enumerate() {
            for _ in 0..flags[ci] {
                o.p("set_chunk", webp_mux_set_chunk(&mut mux, fcc, &custom, false) as i32);
            }
        }
    }
    let mut assembled = WebPData::default();
    o.p("assemble", webp_mux_assemble(&mut mux, &mut assembled) as i32);
    obs_data(&mut o, &assembled);
    for id in 0..=10 {
        let mut num = 0;
        o.p("num_chunks", webp_mux_num_chunks(&mux, WebPChunkId::from_i32(id).unwrap(), &mut num) as i32);
        o.p("num", num);
    }
    o
}

pub fn mux_edit(d: &[u8], flags: &[i32; 10], ints: &[i32; 11], bgcolor: u32) -> Obs {
    let mut o = Obs::new();
    let mux = webp_mux_new();
    o.b("new", mux.is_some());
    let Some(mut mux) = mux else { return o };
    let copy_data = ints[9] != 0;
    'end: {
        let st = webp_mux_set_canvas_size(&mut mux, ints[0], ints[1]);
        o.p("canvas", st as i32);
        if st != WebPMuxError::Ok {
            break 'end;
        }
        let st = webp_mux_set_animation_params(&mut mux, &WebPMuxAnimParams { bgcolor, loop_count: ints[2] });
        o.p("anim", st as i32);
        if st != WebPMuxError::Ok {
            break 'end;
        }
        let wd = WebPData::new(d.to_vec());
        let st = if ints[8] != 0 {
            webp_mux_set_image(&mut mux, &wd, copy_data)
        } else {
            let fi = WebPMuxFrameInfo {
                bitstream: wd,
                x_offset: ints[3],
                y_offset: ints[4],
                duration: ints[5],
                id: WebPChunkId::Anmf,
                dispose_method: if ints[6] != 0 { WebPMuxAnimDispose::BACKGROUND } else { WebPMuxAnimDispose::NONE },
                blend_method: if ints[7] != 0 { WebPMuxAnimBlend::NO_BLEND } else { WebPMuxAnimBlend::BLEND },
            };
            webp_mux_push_frame(&mut mux, &fi, copy_data)
        };
        o.p("image", st as i32);
        if st != WebPMuxError::Ok {
            break 'end;
        }
        if d.len() > 20 {
            let custom = WebPData::new(d[4..].to_vec());
            for (ci, fcc) in FOURCCS.iter().enumerate() {
                if flags[ci] == 1 {
                    let st = webp_mux_set_chunk(&mut mux, fcc, &custom, copy_data);
                    o.p("set_chunk", st as i32);
                    if st != WebPMuxError::Ok {
                        break 'end;
                    }
                } else if flags[ci] == 2 {
                    let st = webp_mux_delete_chunk(&mut mux, fcc);
                    o.p("delete_chunk", st as i32);
                    if st != WebPMuxError::Ok {
                        break 'end;
                    }
                }
            }
        }
        if ints[10] > 0 {
            let st = webp_mux_delete_frame(&mut mux, ints[10] as u32);
            o.p("delete_frame", st as i32);
            if st != WebPMuxError::Ok {
                break 'end;
            }
        }
        let mut assembled = WebPData::default();
        let st = webp_mux_assemble(&mut mux, &mut assembled);
        o.p("assemble", st as i32);
        if st == WebPMuxError::Ok {
            obs_data(&mut o, &assembled);
            let demux = webp_demux(assembled.as_slice());
            o.b("demux", demux.is_some());
        }
    }
    o
}

// ---------------------------------------------------------------------------------------------------------
// Demuxer dump (the same serialisation as shim_demux_dump in crates/webp-oracle/c/shim_demux.c, which the
// difftest crate also uses).

const DUMP_FOURCCS: [&[u8; 4]; 9] = [b"ICCP", b"EXIF", b"XMP ", b"ANIM", b"ALPH", b"VP8 ", b"VP8L", b"FOOO", b"BARR"];

fn push_frame(o: &mut Vec<i32>, it: &WebPIterator, base: &[u8]) {
    o.extend_from_slice(&[
        it.frame_num,
        it.num_frames,
        it.x_offset,
        it.y_offset,
        it.width,
        it.height,
        it.duration,
        it.dispose_method as i32,
        it.complete,
        it.has_alpha,
        it.blend_method as i32,
        (it.fragment.as_ptr() as usize).wrapping_sub(base.as_ptr() as usize) as i32,
        it.fragment.len() as i32,
    ]);
}

fn push_chunk(o: &mut Vec<i32>, it: &WebPChunkIterator, base: &[u8]) {
    o.extend_from_slice(&[
        it.chunk_num,
        it.num_chunks,
        (it.chunk.as_ptr() as usize).wrapping_sub(base.as_ptr() as usize) as i32,
        it.chunk.len() as i32,
    ]);
}

pub fn demux_dump(data: &[u8], partial: bool) -> Vec<i32> {
    let mut o = Vec::new();
    let mut state = DemuxState::ParseError;
    let dmux = webp_demux_internal(data, partial, Some(&mut state), WEBP_DEMUX_ABI_VERSION);
    o.push(dmux.is_some() as i32);
    o.push(state as i32);
    let Some(dmux) = dmux else { return o };
    for f in [
        FormatFeature::FormatFlags,
        FormatFeature::CanvasWidth,
        FormatFeature::CanvasHeight,
        FormatFeature::LoopCount,
        FormatFeature::BackgroundColor,
        FormatFeature::FrameCount,
    ] {
        o.push(webp_demux_get_i(&dmux, f) as i32);
    }
    let nframes = webp_demux_get_i(&dmux, FormatFeature::FrameCount) as i32;
    let mut it = WebPIterator::default();
    let mut ok = webp_demux_get_frame(&dmux, 1, &mut it);
    o.push(ok as i32);
    while ok {
        push_frame(&mut o, &it, data);
        ok = webp_demux_next_frame(&mut it);
        o.push(ok as i32);
    }
    webp_demux_release_iterator(&mut it);
    for i in 0..=(nframes as usize + 2) {
        let n = i as i32 - 1;
        let ok = webp_demux_get_frame(&dmux, n, &mut it);
        o.push(ok as i32);
        if ok {
            push_frame(&mut o, &it, data);
        }
        if i == nframes as usize + 2 || i == 0 {
            let a = webp_demux_next_frame(&mut it);
            o.push(a as i32);
            if a {
                push_frame(&mut o, &it, data);
            }
            let a = webp_demux_prev_frame(&mut it);
            o.push(a as i32);
            if a {
                push_frame(&mut o, &it, data);
            }
        }
        webp_demux_release_iterator(&mut it);
    }
    let mut ok = webp_demux_get_frame(&dmux, 0, &mut it);
    o.push(ok as i32);
    while ok {
        push_frame(&mut o, &it, data);
        ok = webp_demux_prev_frame(&mut it);
        o.push(ok as i32);
    }
    webp_demux_release_iterator(&mut it);
    for fcc in DUMP_FOURCCS {
        let mut ci = WebPChunkIterator::default();
        for n in -1..=4 {
            let ok = webp_demux_get_chunk(&dmux, fcc, n, &mut ci);
            o.push(ok as i32);
            if ok {
                push_chunk(&mut o, &ci, data);
                let ok = webp_demux_next_chunk(&mut ci);
                o.push(ok as i32);
                if ok {
                    push_chunk(&mut o, &ci, data);
                }
                let ok = webp_demux_prev_chunk(&mut ci);
                o.push(ok as i32);
                if ok {
                    push_chunk(&mut o, &ci, data);
                }
            }
            webp_demux_release_chunk_iterator(&mut ci);
        }
        let mut ok = webp_demux_get_chunk(&dmux, fcc, 1, &mut ci);
        while ok {
            push_chunk(&mut o, &ci, data);
            ok = webp_demux_next_chunk(&mut ci);
            o.push(ok as i32);
        }
        webp_demux_release_chunk_iterator(&mut ci);
    }
    o
}
