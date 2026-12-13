//! Shared helpers for the demux differential tests: C/Rust state dumps and a tiny RIFF assembler.
#![allow(dead_code)]
use webp::demux::demux::*;
use webp_difftest::Rng;
use webp_oracle as _;

extern "C" {
    fn shim_demux_dump(
        data: *const u8,
        size: usize,
        partial: i32,
        out: *mut i32,
        cap: usize,
    ) -> isize;
    fn shim_demux_version() -> i32;
}

pub fn c_version() -> i32 {
    unsafe { shim_demux_version() }
}

/// Serialised demuxer state from the ORIGINAL C library (see crates/webp-oracle/c/shim_demux.c).
pub fn c_dump(data: &[u8], partial: bool) -> Vec<i32> {
    let mut out = vec![0i32; 1 << 15];
    let n = unsafe {
        shim_demux_dump(
            data.as_ptr(),
            data.len(),
            partial as i32,
            out.as_mut_ptr(),
            out.len(),
        )
    };
    assert!(n >= 0, "C dump overflowed its buffer ({n})");
    out.truncate(n as usize);
    out
}

const FOURCCS: [&[u8; 4]; 9] = [
    b"ICCP", b"EXIF", b"XMP ", b"ANIM", b"ALPH", b"VP8 ", b"VP8L", b"FOOO", b"BARR",
];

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

/// The same serialisation as `shim_demux_dump`, produced through the Rust port.
pub fn rust_dump(data: &[u8], partial: bool) -> Vec<i32> {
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
    for fcc in FOURCCS {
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

/// Compare both implementations on `data` in both modes; returns the number of comparisons made (2).
pub fn check(name: &str, data: &[u8]) -> usize {
    for partial in [false, true] {
        let c = c_dump(data, partial);
        let r = rust_dump(data, partial);
        if c != r {
            let pos = c
                .iter()
                .zip(r.iter())
                .position(|(a, b)| a != b)
                .unwrap_or(c.len().min(r.len()));
            panic!(
                "demux mismatch: {name} partial={partial} len={} first diff at int #{pos}\n C: {:?}\n R: {:?}\n data[..64]={:02x?}",
                data.len(),
                &c[..c.len().min(pos + 16)],
                &r[..r.len().min(pos + 16)],
                &data[..data.len().min(64)]
            );
        }
    }
    2
}

// ---------------------------------------------------------------------------------------------
// RIFF assembler

pub fn le32(v: u32) -> [u8; 4] {
    v.to_le_bytes()
}
pub fn le24(v: u32) -> [u8; 3] {
    [v as u8, (v >> 8) as u8, (v >> 16) as u8]
}

/// A chunk with correct size and padding.
pub fn chunk(fourcc: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    chunk_sz(fourcc, payload.len() as u32, payload)
}

/// A chunk whose declared size is `size` while `payload` bytes follow (padded to even if the payload is odd).
pub fn chunk_sz(fourcc: &[u8; 4], size: u32, payload: &[u8]) -> Vec<u8> {
    let mut v = fourcc.to_vec();
    v.extend_from_slice(&le32(size));
    v.extend_from_slice(payload);
    if payload.len() & 1 == 1 {
        v.push(0);
    }
    v
}

/// RIFF wrapper with the correct size.
pub fn riff(chunks: &[Vec<u8>]) -> Vec<u8> {
    let body: Vec<u8> = chunks.concat();
    riff_sz(body.len() as u32 + 4, &body)
}

pub fn riff_sz(size: u32, body: &[u8]) -> Vec<u8> {
    let mut v = b"RIFF".to_vec();
    v.extend_from_slice(&le32(size));
    v.extend_from_slice(b"WEBP");
    v.extend_from_slice(body);
    v
}

/// Minimal VP8 key-frame payload (only the 10-byte header is looked at by the demuxer).
pub fn vp8_payload(w: u32, h: u32, extra: usize) -> Vec<u8> {
    let total = 10 + extra;
    // frame tag: key frame (bit0 = 0), version 0, show_frame = 1, first_part_size = 1.
    let tag: u32 = (1 << 4) | (1 << 5);
    let mut v = vec![
        tag as u8,
        (tag >> 8) as u8,
        (tag >> 16) as u8,
        0x9d,
        0x01,
        0x2a,
    ];
    v.extend_from_slice(&(w as u16 & 0x3fff).to_le_bytes());
    v.extend_from_slice(&(h as u16 & 0x3fff).to_le_bytes());
    v.resize(total, 0x55);
    v
}

pub fn vp8l_payload(w: u32, h: u32, alpha: bool, extra: usize) -> Vec<u8> {
    let bits: u32 = ((w - 1) & 0x3fff) | (((h - 1) & 0x3fff) << 14) | ((alpha as u32) << 28);
    let mut v = vec![0x2f];
    v.extend_from_slice(&bits.to_le_bytes());
    v.resize(5 + extra, 0xa5);
    v
}

pub fn vp8_chunk(w: u32, h: u32, extra: usize) -> Vec<u8> {
    chunk(b"VP8 ", &vp8_payload(w, h, extra))
}
pub fn vp8l_chunk(w: u32, h: u32, alpha: bool, extra: usize) -> Vec<u8> {
    chunk(b"VP8L", &vp8l_payload(w, h, alpha, extra))
}
pub fn alph_chunk(len: usize) -> Vec<u8> {
    chunk(b"ALPH", &vec![0x11; len])
}

pub fn vp8x(flags: u32, w: u32, h: u32) -> Vec<u8> {
    let mut p = le32(flags).to_vec();
    p.extend_from_slice(&le24(w.wrapping_sub(1)));
    p.extend_from_slice(&le24(h.wrapping_sub(1)));
    chunk(b"VP8X", &p)
}

pub fn anim(bg: u32, loops: u16) -> Vec<u8> {
    let mut p = le32(bg).to_vec();
    p.extend_from_slice(&loops.to_le_bytes());
    chunk(b"ANIM", &p)
}

/// ANMF with offsets given in pixels (must be even; stored halved), `flags` = bit0 dispose, bit1 no-blend.
pub fn anmf(x: u32, y: u32, w: u32, h: u32, dur: u32, flags: u8, sub: &[Vec<u8>]) -> Vec<u8> {
    let mut p = Vec::new();
    p.extend_from_slice(&le24(x / 2));
    p.extend_from_slice(&le24(y / 2));
    p.extend_from_slice(&le24(w.wrapping_sub(1)));
    p.extend_from_slice(&le24(h.wrapping_sub(1)));
    p.extend_from_slice(&le24(dur));
    p.push(flags);
    p.extend_from_slice(&sub.concat());
    chunk(b"ANMF", &p)
}

pub const F_ANIM: u32 = 0x02;
pub const F_XMP: u32 = 0x04;
pub const F_EXIF: u32 = 0x08;
pub const F_ALPHA: u32 = 0x10;
pub const F_ICCP: u32 = 0x20;

/// A named set of structurally interesting files, valid and broken, built with the assembler.
pub fn handmade() -> Vec<(String, Vec<u8>)> {
    let mut v: Vec<(String, Vec<u8>)> = Vec::new();
    let mut add = |n: &str, d: Vec<u8>| v.push((n.to_string(), d));

    // --- simple files
    add("simple-vp8", riff(&[vp8_chunk(16, 16, 30)]));
    add("simple-vp8l", riff(&[vp8l_chunk(20, 10, false, 30)]));
    add("simple-vp8l-alpha", riff(&[vp8l_chunk(20, 10, true, 30)]));
    add("simple-vp8-odd", riff(&[vp8_chunk(9, 7, 31)]));
    add("raw-vp8", vp8_payload(16, 16, 40));
    add("raw-vp8l", vp8l_payload(33, 12, true, 40));
    add("raw-vp8-chunk", vp8_chunk(16, 16, 40));
    add(
        "raw-alph-vp8",
        [alph_chunk(8), vp8_chunk(16, 16, 40)].concat(),
    );
    add(
        "riff-size-lies-big",
        riff_sz(10_000, &[vp8_chunk(16, 16, 30)].concat()),
    );
    add(
        "riff-size-lies-small",
        riff_sz(12, &[vp8_chunk(16, 16, 30)].concat()),
    );
    add(
        "riff-size-tiny",
        riff_sz(4, &[vp8_chunk(16, 16, 30)].concat()),
    );
    add(
        "riff-size-huge",
        riff_sz(0xffff_fff0, &[vp8_chunk(16, 16, 30)].concat()),
    );
    add(
        "not-webp",
        b"RIFF\x10\0\0\0WAVEfmt 0123456789abcdef".to_vec(),
    );
    add(
        "vp8-oversize-chunk",
        riff(&[chunk_sz(b"VP8 ", 1000, &vp8_payload(16, 16, 30))]),
    );
    add("vp8-zero-dim", riff(&[vp8_chunk(0, 16, 30)]));
    add(
        "two-vp8-simple",
        riff(&[vp8_chunk(16, 16, 30), vp8_chunk(16, 16, 30)]),
    );
    add(
        "vp8-then-junk",
        riff(&[vp8_chunk(16, 16, 30), chunk(b"JUNK", &[1, 2, 3])]),
    );
    add("alph-only", riff(&[alph_chunk(10)]));
    add(
        "simple-alph-vp8",
        riff(&[alph_chunk(10), vp8_chunk(16, 16, 30)]),
    );
    add(
        "simple-alph-vp8l",
        riff(&[alph_chunk(10), vp8l_chunk(16, 16, true, 30)]),
    );

    // --- extended still images
    let still = |flags: u32, w: u32, h: u32, body: &[Vec<u8>]| {
        let mut c = vec![vp8x(flags, w, h)];
        c.extend_from_slice(body);
        riff(&c)
    };
    add("ext-vp8", still(0, 16, 16, &[vp8_chunk(16, 16, 30)]));
    add(
        "ext-vp8-alpha",
        still(F_ALPHA, 16, 16, &[alph_chunk(9), vp8_chunk(16, 16, 30)]),
    );
    add(
        "ext-vp8-alpha-noflag",
        still(0, 16, 16, &[alph_chunk(9), vp8_chunk(16, 16, 30)]),
    );
    add(
        "ext-vp8-alpha-after",
        still(F_ALPHA, 16, 16, &[vp8_chunk(16, 16, 30), alph_chunk(9)]),
    );
    add(
        "ext-vp8l",
        still(F_ALPHA, 20, 10, &[vp8l_chunk(20, 10, true, 30)]),
    );
    add(
        "ext-vp8l-noflag",
        still(0, 20, 10, &[vp8l_chunk(20, 10, true, 30)]),
    );
    add(
        "ext-vp8l-after-alph",
        still(
            F_ALPHA,
            20,
            10,
            &[alph_chunk(4), vp8l_chunk(20, 10, true, 30)],
        ),
    );
    add(
        "ext-size-mismatch",
        still(0, 17, 16, &[vp8_chunk(16, 16, 30)]),
    );
    add(
        "ext-meta-all",
        still(
            F_ICCP | F_EXIF | F_XMP,
            16,
            16,
            &[
                chunk(b"ICCP", &[1; 17]),
                vp8_chunk(16, 16, 30),
                chunk(b"EXIF", &[2; 9]),
                chunk(b"XMP ", &[3; 12]),
                chunk(b"FOOO", &[4; 5]),
                chunk(b"EXIF", &[5; 3]),
            ],
        ),
    );
    add(
        "ext-meta-noflags",
        still(
            0,
            16,
            16,
            &[
                chunk(b"ICCP", &[1; 17]),
                vp8_chunk(16, 16, 30),
                chunk(b"EXIF", &[2; 9]),
                chunk(b"XMP ", &[3; 12]),
            ],
        ),
    );
    add(
        "ext-meta-before-alpha",
        still(
            F_ALPHA | F_EXIF,
            16,
            16,
            &[
                chunk(b"EXIF", &[2; 9]),
                alph_chunk(5),
                vp8_chunk(16, 16, 30),
            ],
        ),
    );
    add("ext-no-image", still(0, 16, 16, &[chunk(b"EXIF", &[2; 9])]));
    add("ext-only-vp8x", riff(&[vp8x(0, 16, 16)]));
    add(
        "ext-bad-flags",
        still(
            0x01 | F_ALPHA,
            16,
            16,
            &[alph_chunk(4), vp8_chunk(16, 16, 30)],
        ),
    );
    add(
        "ext-bad-flags2",
        still(0x40, 16, 16, &[vp8_chunk(16, 16, 30)]),
    );
    add(
        "ext-vp8x-big",
        riff(&[chunk(b"VP8X", &[0; 14]), vp8_chunk(1, 1, 30)]),
    );
    add(
        "ext-vp8x-short",
        riff(&[chunk(b"VP8X", &[0; 8]), vp8_chunk(1, 1, 30)]),
    );
    add(
        "ext-vp8x-odd",
        riff(&[chunk(b"VP8X", &[0; 11]), vp8_chunk(1, 1, 30)]),
    );
    add(
        "ext-huge-canvas",
        still(0, 1 << 24, 1 << 24, &[vp8_chunk(16, 16, 30)]),
    );
    add(
        "ext-two-vp8x",
        riff(&[vp8x(0, 16, 16), vp8x(0, 16, 16), vp8_chunk(16, 16, 30)]),
    );
    add(
        "ext-vp8l-after-alph-in-still-anim",
        still(F_ANIM, 16, 16, &[vp8_chunk(16, 16, 30)]),
    );

    // --- animations
    let a = |flags: u32, cw: u32, ch: u32, frames: Vec<Vec<u8>>| {
        let mut c = vec![vp8x(flags | F_ANIM, cw, ch), anim(0x11223344, 5)];
        c.extend(frames);
        riff(&c)
    };
    let f1 = anmf(0, 0, 16, 16, 100, 0, &[vp8_chunk(16, 16, 30)]);
    let f2 = anmf(4, 2, 8, 8, 50, 3, &[vp8l_chunk(8, 8, true, 20)]);
    let f3 = anmf(2, 2, 10, 6, 70, 1, &[alph_chunk(6), vp8_chunk(10, 6, 30)]);
    add("anim-one", a(0, 16, 16, vec![f1.clone()]));
    add(
        "anim-three",
        a(F_ALPHA, 16, 16, vec![f1.clone(), f2.clone(), f3.clone()]),
    );
    add(
        "anim-no-anim-flag-frames",
        riff(&[vp8x(0, 16, 16), anim(1, 2), f1.clone()]),
    );
    add(
        "anim-no-anim-chunk",
        riff(&[vp8x(F_ANIM, 16, 16), f1.clone()]),
    );
    add("anim-no-frames", riff(&[vp8x(F_ANIM, 16, 16), anim(1, 2)]));
    add(
        "anim-two-anim",
        riff(&[vp8x(F_ANIM, 16, 16), anim(1, 2), anim(3, 4), f1.clone()]),
    );
    add(
        "anim-anim-short",
        riff(&[
            vp8x(F_ANIM, 16, 16),
            chunk(b"ANIM", &[1, 2, 3, 4]),
            f1.clone(),
        ]),
    );
    add(
        "anim-anim-long",
        riff(&[
            vp8x(F_ANIM, 16, 16),
            chunk(b"ANIM", &[1, 2, 3, 4, 5, 6, 7, 8]),
            f1.clone(),
        ]),
    );
    add(
        "anim-out-of-canvas",
        a(
            0,
            16,
            16,
            vec![anmf(10, 0, 8, 8, 5, 0, &[vp8_chunk(8, 8, 30)])],
        ),
    );
    add(
        "anim-out-of-canvas-y",
        a(
            0,
            16,
            16,
            vec![anmf(0, 10, 8, 8, 5, 0, &[vp8_chunk(8, 8, 30)])],
        ),
    );
    add(
        "anim-frame-size-vs-bitstream",
        a(
            0,
            16,
            16,
            vec![anmf(0, 0, 8, 8, 5, 0, &[vp8_chunk(9, 9, 30)])],
        ),
    );
    add(
        "anim-image-in-anim-top",
        riff(&[vp8x(F_ANIM, 16, 16), anim(1, 2), vp8_chunk(16, 16, 30)]),
    );
    add(
        "anim-alph-top",
        riff(&[vp8x(F_ANIM, 16, 16), anim(1, 2), alph_chunk(4), f1.clone()]),
    );
    add(
        "anim-anmf-empty",
        a(0, 16, 16, vec![anmf(0, 0, 16, 16, 5, 0, &[])]),
    );
    add(
        "anim-anmf-junk-sub",
        a(
            0,
            16,
            16,
            vec![anmf(0, 0, 16, 16, 5, 0, &[chunk(b"JUNK", &[1, 2])])],
        ),
    );
    add(
        "anim-anmf-junk-after",
        a(
            0,
            16,
            16,
            vec![anmf(
                0,
                0,
                16,
                16,
                5,
                0,
                &[vp8_chunk(16, 16, 30), chunk(b"JUNK", &[1, 2])],
            )],
        ),
    );
    add(
        "anim-anmf-two-vp8",
        a(
            0,
            16,
            16,
            vec![anmf(
                0,
                0,
                16,
                16,
                5,
                0,
                &[vp8_chunk(16, 16, 30), vp8_chunk(16, 16, 30)],
            )],
        ),
    );
    add(
        "anim-anmf-two-alph",
        a(
            0,
            16,
            16,
            vec![anmf(
                0,
                0,
                16,
                16,
                5,
                0,
                &[alph_chunk(4), alph_chunk(4), vp8_chunk(16, 16, 30)],
            )],
        ),
    );
    add(
        "anim-anmf-alph-vp8l",
        a(
            0,
            16,
            16,
            vec![anmf(
                0,
                0,
                16,
                16,
                5,
                0,
                &[alph_chunk(4), vp8l_chunk(16, 16, true, 30)],
            )],
        ),
    );
    add(
        "anim-anmf-vp8-then-alph",
        a(
            0,
            16,
            16,
            vec![anmf(
                0,
                0,
                16,
                16,
                5,
                0,
                &[vp8_chunk(16, 16, 30), alph_chunk(4)],
            )],
        ),
    );
    add(
        "anim-anmf-alph-only",
        a(0, 16, 16, vec![anmf(0, 0, 16, 16, 5, 0, &[alph_chunk(4)])]),
    );
    add(
        "anim-anmf-tiny",
        riff(&[vp8x(F_ANIM, 16, 16), anim(1, 2), chunk(b"ANMF", &[0; 10])]),
    );
    add(
        "anim-anmf-huge-frame",
        a(
            0,
            16,
            16,
            vec![anmf(0, 0, 1 << 24, 1 << 24, 5, 0, &[vp8_chunk(16, 16, 30)])],
        ),
    );
    add("anim-meta", {
        let mut c = vec![
            vp8x(F_ANIM | F_ICCP | F_EXIF | F_XMP, 16, 16),
            chunk(b"ICCP", &[9; 7]),
            anim(0, 0),
            f1.clone(),
            chunk(b"EXIF", &[8; 6]),
            f2.clone(),
            chunk(b"XMP ", &[7; 5]),
            chunk(b"XMP ", &[6; 4]),
            chunk(b"FOOO", &[1]),
            chunk(b"BARR", &[1, 2]),
            chunk(b"FOOO", &[]),
        ];
        c.push(f3.clone());
        riff(&c)
    });
    add(
        "anim-loop-zero-bg",
        riff(&[vp8x(F_ANIM, 16, 16), anim(0xdeadbeef, 0), f1.clone()]),
    );
    add(
        "anim-loop-max",
        riff(&[vp8x(F_ANIM, 16, 16), anim(0xffffffff, 0xffff), f1.clone()]),
    );
    add(
        "anim-odd-size-pad",
        a(
            0,
            16,
            16,
            vec![anmf(0, 0, 15, 15, 5, 0, &[vp8_chunk(15, 15, 31)])],
        ),
    );
    add(
        "anim-nonanim-ext-with-anmf-canvas-exact",
        riff(&[
            vp8x(0, 16, 16),
            anim(1, 1),
            anmf(0, 0, 16, 16, 5, 0, &[vp8_chunk(16, 16, 30)]),
        ]),
    );
    v
}

/// Random chunk-soup generator over a fixed vocabulary, valid-ish with random corruption.
pub fn random_file(rng: &mut Rng) -> Vec<u8> {
    let mut chunks: Vec<Vec<u8>> = Vec::new();
    let animated = rng.range(3) != 0;
    let mut flags = rng.range(0x40);
    if animated {
        flags |= F_ANIM;
    }
    let cw = 1 + rng.range(40);
    let ch = 1 + rng.range(40);
    if rng.range(10) != 0 {
        chunks.push(vp8x(flags, cw, ch));
    }
    let n = rng.range(7);
    for _ in 0..n {
        let c = match rng.range(11) {
            0 => anim(rng.next() as u32, rng.range(70000) as u16),
            1 | 2 | 3 => {
                let (w, h) = (1 + rng.range(40), 1 + rng.range(40));
                let sub: Vec<Vec<u8>> = (0..rng.range(4))
                    .map(|_| match rng.range(4) {
                        0 => alph_chunk(rng.range(12) as usize),
                        1 => vp8l_chunk(w, h, rng.range(2) == 0, rng.range(20) as usize),
                        2 => vp8_chunk(w, h, rng.range(20) as usize),
                        _ => chunk(b"JUNK", &vec![0; rng.range(5) as usize]),
                    })
                    .collect();
                anmf(
                    2 * rng.range(10),
                    2 * rng.range(10),
                    w,
                    h,
                    rng.range(300),
                    rng.byte(),
                    &sub,
                )
            }
            4 => vp8_chunk(1 + rng.range(40), 1 + rng.range(40), rng.range(20) as usize),
            5 => vp8l_chunk(
                1 + rng.range(40),
                1 + rng.range(40),
                rng.range(2) == 0,
                rng.range(20) as usize,
            ),
            6 => alph_chunk(rng.range(12) as usize),
            7 => chunk(b"ICCP", &vec![1; rng.range(10) as usize]),
            8 => chunk(b"EXIF", &vec![2; rng.range(10) as usize]),
            9 => chunk(b"XMP ", &vec![3; rng.range(10) as usize]),
            _ => chunk(b"FOOO", &vec![4; rng.range(10) as usize]),
        };
        chunks.push(c);
    }
    let mut f = riff(&chunks);
    // random corruption of the RIFF size and a few bytes
    if rng.range(6) == 0 {
        let sz = rng.range(f.len() as u32 + 20);
        f[4..8].copy_from_slice(&le32(sz));
    }
    if rng.range(4) == 0 && f.len() > 12 {
        for _ in 0..1 + rng.range(3) {
            let p = 12 + rng.range(f.len() as u32 - 12) as usize;
            f[p] = rng.byte();
        }
    }
    f
}
