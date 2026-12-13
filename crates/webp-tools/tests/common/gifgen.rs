// GIF writer and corpus generator for the gif2webp / anim_dump / anim_diff differential tests.
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
#![allow(dead_code)]

use std::collections::HashMap;

pub type Rgb = [u8; 3];

#[derive(Clone)]
pub struct Frame {
    pub left: u16,
    pub top: u16,
    pub w: u16,
    pub h: u16,
    /// Palette indices in display order (`w * h`).
    pub pix: Vec<u8>,
    pub interlace: bool,
    pub palette: Option<Vec<Rgb>>,
    /// Emit a graphics control extension when any of delay/dispose/transparent is set (or `force_gce`).
    pub delay: u16,
    pub dispose: u8,
    pub transparent: Option<u8>,
    pub force_gce: bool,
    /// Overrides the LZW minimum code size (default: enough bits for the palette in use).
    pub min_code: Option<u8>,
    /// Raw extension blocks written before this image (after its GCE).
    pub extras: Vec<Vec<u8>>,
}

impl Frame {
    pub fn new(w: u16, h: u16, pix: Vec<u8>) -> Self {
        Frame {
            left: 0,
            top: 0,
            w,
            h,
            pix,
            interlace: false,
            palette: None,
            delay: 0,
            dispose: 0,
            transparent: None,
            force_gce: false,
            min_code: None,
            extras: Vec::new(),
        }
    }
    pub fn at(mut self, l: u16, t: u16) -> Self {
        self.left = l;
        self.top = t;
        self
    }
    pub fn delay(mut self, d: u16) -> Self {
        self.delay = d;
        self
    }
    pub fn dispose(mut self, d: u8) -> Self {
        self.dispose = d;
        self
    }
    pub fn transp(mut self, t: u8) -> Self {
        self.transparent = Some(t);
        self
    }
    pub fn interlaced(mut self) -> Self {
        self.interlace = true;
        self
    }
    pub fn local(mut self, p: Vec<Rgb>) -> Self {
        self.palette = Some(p);
        self
    }
}

#[derive(Clone)]
pub struct Gif {
    pub version: &'static str,
    pub w: u16,
    pub h: u16,
    pub gpal: Option<Vec<Rgb>>,
    pub bg: u8,
    /// NETSCAPE2.0 loop count extension (written before the first frame).
    pub loops: Option<u16>,
    pub app_sig: &'static str,
    pub frames: Vec<Frame>,
    /// Raw extension blocks written after the global palette and before the first frame.
    pub pre: Vec<Vec<u8>>,
    pub trailer: bool,
}

impl Gif {
    pub fn new(w: u16, h: u16, gpal: Option<Vec<Rgb>>, frames: Vec<Frame>) -> Self {
        Gif {
            version: "GIF89a",
            w,
            h,
            gpal,
            bg: 0,
            loops: None,
            app_sig: "NETSCAPE2.0",
            frames,
            pre: Vec::new(),
            trailer: true,
        }
    }
}

fn pal_bits(n: usize) -> u8 {
    let mut b = 1;
    while (1usize << b) < n {
        b += 1;
    }
    b
}

fn write_palette(out: &mut Vec<u8>, pal: &[Rgb], bits: u8) {
    for i in 0..(1usize << bits) {
        out.extend_from_slice(&pal.get(i).copied().unwrap_or([0, 0, 0]));
    }
}

struct BitWriter {
    out: Vec<u8>,
    acc: u32,
    n: u32,
}

impl BitWriter {
    fn put(&mut self, code: u32, size: u32) {
        self.acc |= code << self.n;
        self.n += size;
        while self.n >= 8 {
            self.out.push(self.acc as u8);
            self.acc >>= 8;
            self.n -= 8;
        }
    }
}

/// LZW-compresses `pix` (GIF flavour, code size grows like giflib/compress) and returns the data sub-blocks
/// (without the leading minimum-code-size byte, with the terminating empty block).
pub fn lzw_blocks(pix: &[u8], mcs: u8) -> Vec<u8> {
    let clear = 1u32 << mcs;
    let eof = clear + 1;
    let mut bw = BitWriter {
        out: Vec::new(),
        acc: 0,
        n: 0,
    };
    let mut code_size = mcs as u32 + 1;
    let mut next = eof + 1;
    let mut dict: HashMap<(u32, u8), u32> = HashMap::new();
    bw.put(clear, code_size);
    if !pix.is_empty() {
        let mut prefix = pix[0] as u32;
        for &p in &pix[1..] {
            if let Some(&c) = dict.get(&(prefix, p)) {
                prefix = c;
                continue;
            }
            bw.put(prefix, code_size);
            if next >= (1 << code_size) && code_size < 12 {
                code_size += 1;
            }
            if next < 4096 {
                dict.insert((prefix, p), next);
                next += 1;
            } else {
                bw.put(clear, code_size);
                dict.clear();
                code_size = mcs as u32 + 1;
                next = eof + 1;
            }
            prefix = p as u32;
        }
        bw.put(prefix, code_size);
        if next >= (1 << code_size) && code_size < 12 {
            code_size += 1;
        }
    }
    bw.put(eof, code_size);
    if bw.n > 0 {
        bw.out.push(bw.acc as u8);
    }
    let mut v = Vec::new();
    for chunk in bw.out.chunks(255) {
        v.push(chunk.len() as u8);
        v.extend_from_slice(chunk);
    }
    v.push(0);
    v
}

fn interlace_order(h: usize) -> Vec<usize> {
    let mut rows = Vec::new();
    for (off, jump) in [(0, 8), (4, 8), (2, 4), (1, 2)] {
        let mut y = off;
        while y < h {
            rows.push(y);
            y += jump;
        }
    }
    rows
}

/// Builds a sub-block chain `[len, bytes...]*, 0` from `data`.
pub fn sub_blocks(data: &[u8]) -> Vec<u8> {
    let mut v = Vec::new();
    for c in data.chunks(255) {
        v.push(c.len() as u8);
        v.extend_from_slice(c);
    }
    v.push(0);
    v
}

/// A raw extension: `0x21 label [sub-blocks]`.
pub fn extension(label: u8, blocks: &[&[u8]]) -> Vec<u8> {
    let mut v = vec![0x21, label];
    for b in blocks {
        v.push(b.len() as u8);
        v.extend_from_slice(b);
    }
    v.push(0);
    v
}

pub fn encode(g: &Gif) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(g.version.as_bytes());
    out.extend_from_slice(&g.w.to_le_bytes());
    out.extend_from_slice(&g.h.to_le_bytes());
    let gbits = g.gpal.as_ref().map(|p| pal_bits(p.len().max(2)));
    let flags = match gbits {
        Some(b) => 0x80 | 0x70 | (b - 1),
        None => 0x70,
    };
    out.push(flags);
    out.push(g.bg);
    out.push(0);
    if let (Some(p), Some(b)) = (&g.gpal, gbits) {
        write_palette(&mut out, p, b);
    }
    for e in &g.pre {
        out.extend_from_slice(e);
    }
    if let Some(l) = g.loops {
        out.push(0x21);
        out.push(0xff);
        out.push(11);
        out.extend_from_slice(g.app_sig.as_bytes());
        out.push(3);
        out.push(1);
        out.extend_from_slice(&l.to_le_bytes());
        out.push(0);
    }
    for f in &g.frames {
        if f.delay != 0 || f.dispose != 0 || f.transparent.is_some() || f.force_gce {
            out.push(0x21);
            out.push(0xf9);
            out.push(4);
            out.push((f.dispose << 2) | f.transparent.is_some() as u8);
            out.extend_from_slice(&f.delay.to_le_bytes());
            out.push(f.transparent.unwrap_or(0));
            out.push(0);
        }
        for e in &f.extras {
            out.extend_from_slice(e);
        }
        out.push(0x2c);
        out.extend_from_slice(&f.left.to_le_bytes());
        out.extend_from_slice(&f.top.to_le_bytes());
        out.extend_from_slice(&f.w.to_le_bytes());
        out.extend_from_slice(&f.h.to_le_bytes());
        let lbits = f.palette.as_ref().map(|p| pal_bits(p.len().max(2)));
        let mut fl = 0u8;
        if let Some(b) = lbits {
            fl |= 0x80 | (b - 1);
        }
        if f.interlace {
            fl |= 0x40;
        }
        out.push(fl);
        if let (Some(p), Some(b)) = (&f.palette, lbits) {
            write_palette(&mut out, p, b);
        }
        let bits = lbits.or(gbits).unwrap_or(8);
        let mcs = f.min_code.unwrap_or(bits.max(2));
        out.push(mcs);
        let pix: Vec<u8> = if f.interlace {
            let w = f.w as usize;
            let mut v = Vec::with_capacity(f.pix.len());
            for y in interlace_order(f.h as usize) {
                v.extend_from_slice(&f.pix[y * w..(y + 1) * w]);
            }
            v
        } else {
            f.pix.clone()
        };
        out.extend_from_slice(&lzw_blocks(&pix, mcs));
    }
    if g.trailer {
        out.push(0x3b);
    }
    out
}

// ---- Deterministic content.

pub struct Rng(pub u64);

impl Rng {
    pub fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 16) as u32
    }
    pub fn below(&mut self, n: u32) -> u32 {
        self.next() % n.max(1)
    }
}

pub fn palette(n: usize, seed: u64) -> Vec<Rgb> {
    let mut r = Rng(seed | 1);
    (0..n)
        .map(|i| {
            [
                (r.next() as u8).wrapping_add((i * 7) as u8),
                (r.next() as u8) ^ (i as u8),
                r.next() as u8,
            ]
        })
        .collect()
}

/// Blocky image with a gradient; indices below `ncolors`.
pub fn blocks(w: usize, h: usize, ncolors: usize, seed: u64) -> Vec<u8> {
    let mut r = Rng(seed | 1);
    let mut v = vec![0u8; w * h];
    let (bw, bh) = (3 + r.below(6) as usize, 2 + r.below(5) as usize);
    let cols: Vec<u8> = (0..64).map(|_| r.below(ncolors as u32) as u8).collect();
    for y in 0..h {
        for x in 0..w {
            let b = (x / bw + 7 * (y / bh)) % cols.len();
            let mut c = cols[b];
            if r.below(23) == 0 {
                c = r.below(ncolors as u32) as u8;
            }
            v[y * w + x] = c;
        }
    }
    v
}

/// A moving rectangle on a flat background for sub-rectangle animations.
pub fn sprite(w: usize, h: usize, color: u8, noise_colors: usize, seed: u64) -> Vec<u8> {
    let mut r = Rng(seed | 1);
    (0..w * h)
        .map(|i| {
            if (i % w + i / w).is_multiple_of(5) {
                (r.below(noise_colors as u32)) as u8
            } else {
                color
            }
        })
        .collect()
}

pub fn named(name: &str, g: &Gif) -> (String, Vec<u8>) {
    (name.to_string(), encode(g))
}

/// The valid-GIF corpus: palettes, transparency, interlacing, disposal methods 0-3, sub-rectangles, loop counts,
/// local/global colour maps, odd sizes, version quirks, metadata extensions.
pub fn corpus() -> Vec<(String, Vec<u8>)> {
    let mut v = Vec::new();

    // Static images with various palette sizes.
    for (i, n) in [2usize, 3, 4, 16, 64, 256].iter().enumerate() {
        let (w, h) = (37 + 3 * i as u16, 29 + i as u16);
        let pix = blocks(w as usize, h as usize, *n, 100 + i as u64);
        let g = Gif::new(
            w,
            h,
            Some(palette(*n, 7 + i as u64)),
            vec![Frame::new(w, h, pix)],
        );
        v.push(named(&format!("static_pal{n}"), &g));
    }
    // 87a, no extensions at all.
    {
        let pix = blocks(20, 15, 8, 5);
        let mut g = Gif::new(20, 15, Some(palette(8, 3)), vec![Frame::new(20, 15, pix)]);
        g.version = "GIF87a";
        v.push(named("gif87a", &g));
    }
    // Tiny sizes.
    for (i, (w, h)) in [(1u16, 1u16), (1, 50), (50, 1), (2, 3), (7, 9)]
        .iter()
        .enumerate()
    {
        let pix = blocks(*w as usize, *h as usize, 4, 40 + i as u64);
        let g = Gif::new(*w, *h, Some(palette(4, 9)), vec![Frame::new(*w, *h, pix)]);
        v.push(named(&format!("tiny_{w}x{h}"), &g));
    }
    // Interlaced, odd heights.
    for (i, h) in [31u16, 8, 3, 1, 17].iter().enumerate() {
        let w = 23u16;
        let pix = blocks(w as usize, *h as usize, 16, 70 + i as u64);
        let g = Gif::new(
            w,
            *h,
            Some(palette(16, 5)),
            vec![Frame::new(w, *h, pix).interlaced().delay(5)],
        );
        v.push(named(&format!("interlaced_h{h}"), &g));
    }
    // Full-canvas animation, global palette, varying delays, loop count variants.
    let delays = [0u16, 3, 10, 11, 50, 200, 7];
    for (k, loops) in [None, Some(0u16), Some(1), Some(3), Some(65534), Some(65535)]
        .iter()
        .enumerate()
    {
        let (w, h) = (40u16, 30u16);
        let frames: Vec<Frame> = (0..5)
            .map(|i| {
                Frame::new(
                    w,
                    h,
                    blocks(w as usize, h as usize, 32, 200 + i as u64 + 10 * k as u64),
                )
                .delay(delays[(i + k) % delays.len()])
            })
            .collect();
        let mut g = Gif::new(w, h, Some(palette(32, 11)), frames);
        g.loops = *loops;
        v.push(named(
            &format!("anim_full_loop{}", loops.map_or(-1, |x| x as i32)),
            &g,
        ));
    }
    // ANIMEXTS1.0 signature.
    {
        let (w, h) = (24u16, 24u16);
        let frames: Vec<Frame> = (0..3)
            .map(|i| Frame::new(w, h, blocks(24, 24, 8, 300 + i)).delay(20))
            .collect();
        let mut g = Gif::new(w, h, Some(palette(8, 2)), frames);
        g.loops = Some(2);
        g.app_sig = "ANIMEXTS1.0";
        v.push(named("anim_animexts", &g));
    }
    // Sub-rectangle animation with every disposal method, transparency and a background colour.
    for dispose_seq in [
        [0u8, 0, 0, 0, 0, 0],
        [1, 1, 1, 1, 1, 1],
        [2, 2, 2, 2, 2, 2],
        [3, 3, 3, 3, 3, 3],
        [1, 2, 3, 0, 2, 3],
        [3, 1, 3, 2, 3, 0],
        [2, 3, 3, 3, 1, 2],
    ] {
        let (w, h) = (64u16, 48u16);
        let mut frames = vec![Frame::new(w, h, blocks(64, 48, 16, 900)).delay(10)];
        for (i, d) in dispose_seq.iter().enumerate() {
            let (fw, fh) = (10 + 3 * i as u16, 8 + 2 * i as u16);
            let mut f = Frame::new(
                fw,
                fh,
                sprite(fw as usize, fh as usize, 3, 16, 500 + i as u64),
            )
            .at(2 + 5 * i as u16, 1 + 4 * i as u16)
            .delay(4 + i as u16 * 3)
            .dispose(*d);
            if i % 2 == 0 {
                f = f.transp(3);
            }
            frames.push(f);
        }
        let mut g = Gif::new(w, h, Some(palette(16, 21)), frames);
        g.bg = 2;
        g.loops = Some(0);
        let tag: String = dispose_seq.iter().map(|d| d.to_string()).collect();
        v.push(named(&format!("anim_rects_disp{tag}"), &g));
    }
    // Transparent background index equal to the transparent colour; opaque frames covering previous ones.
    {
        let (w, h) = (30u16, 30u16);
        let frames = vec![
            Frame::new(w, h, blocks(30, 30, 8, 1))
                .transp(0)
                .delay(5)
                .dispose(2),
            Frame::new(12, 12, sprite(12, 12, 1, 8, 2))
                .at(5, 5)
                .transp(0)
                .delay(5)
                .dispose(1),
            Frame::new(30, 30, blocks(30, 30, 8, 3)).delay(5).dispose(3),
            Frame::new(8, 8, sprite(8, 8, 2, 8, 4))
                .at(20, 20)
                .delay(5)
                .dispose(2),
        ];
        let mut g = Gif::new(w, h, Some(palette(8, 4)), frames);
        g.bg = 0;
        v.push(named("anim_transparent_bg", &g));
    }
    // Local colour maps only (no global one), mixed with a global one.
    {
        let (w, h) = (26u16, 20u16);
        let frames: Vec<Frame> = (0..4)
            .map(|i| {
                Frame::new(w, h, blocks(26, 20, 8 << (i % 2), 600 + i))
                    .local(palette(8 << (i % 2), 30 + i))
                    .delay(6)
            })
            .collect();
        v.push(named(
            "anim_local_only",
            &Gif::new(w, h, None, frames.clone()),
        ));
        let mut frames2 = frames;
        frames2[1].palette = None;
        frames2[1].pix = blocks(26, 20, 8, 77);
        v.push(named(
            "anim_local_mixed",
            &Gif::new(w, h, Some(palette(8, 31)), frames2),
        ));
    }
    // Animated + interlaced frames, plus sub-rect interlaced.
    {
        let (w, h) = (31u16, 27u16);
        let frames = vec![
            Frame::new(w, h, blocks(31, 27, 16, 11))
                .interlaced()
                .delay(8),
            Frame::new(13, 11, blocks(13, 11, 16, 12))
                .at(9, 7)
                .interlaced()
                .delay(8)
                .transp(5),
            Frame::new(31, 9, blocks(31, 9, 16, 13))
                .at(0, 18)
                .delay(8)
                .dispose(2),
        ];
        v.push(named(
            "anim_interlaced",
            &Gif::new(w, h, Some(palette(16, 1)), frames),
        ));
    }
    // Big-ish animation.
    {
        let (w, h) = (120u16, 90u16);
        let mut frames = vec![Frame::new(w, h, blocks(120, 90, 64, 1)).delay(5)];
        for i in 1..14u16 {
            let (fw, fh) = (30 + i, 20 + i);
            frames.push(
                Frame::new(
                    fw,
                    fh,
                    sprite(fw as usize, fh as usize, 1, 64, 40 + i as u64),
                )
                .at(3 * i, 2 * i)
                .delay(2 + i % 5)
                .dispose((i % 4) as u8)
                .transp(if i % 3 == 0 { 1 } else { 255 }),
            );
        }
        frames[1].transparent = Some(1);
        let mut g = Gif::new(w, h, Some(palette(64, 99)), frames);
        g.loops = Some(1);
        v.push(named("anim_big", &g));
    }
    // Metadata extensions: comment, plain text, XMP and ICC application blocks.
    {
        let (w, h) = (16u16, 16u16);
        let text = b"<x:xmpmeta>hello xmp metadata that is long enough, and then some more text to chunk</x:xmpmeta>";
        let mut xmp = vec![0x21, 0xff, 11];
        xmp.extend_from_slice(b"XMP DataXMP");
        // XMP in GIF: the sub-block length bytes are payload; the packet ends with the 257-byte magic trailer.
        for ch in text.chunks(40) {
            xmp.push(ch.len() as u8);
            xmp.extend_from_slice(ch);
        }
        xmp.push(0x01);
        for b in (1..=255u8).rev() {
            xmp.push(b);
        }
        xmp.push(0x00);
        xmp.push(0x00);
        let mut icc = vec![0x21, 0xff, 11];
        icc.extend_from_slice(b"ICCRGBG1012");
        icc.extend_from_slice(&sub_blocks(&[7u8; 300]));
        let comment = extension(0xfe, &[b"a comment"]);
        let plain = extension(0x01, &[&[0u8; 12], b"text"]);
        let frames = vec![
            Frame::new(w, h, blocks(16, 16, 4, 1)).delay(10),
            Frame::new(w, h, blocks(16, 16, 4, 2)).delay(10),
        ];
        let mut g = Gif::new(w, h, Some(palette(4, 3)), frames);
        g.loops = Some(2);
        g.pre = vec![comment.clone(), plain.clone(), icc.clone(), xmp.clone()];
        v.push(named("anim_metadata", &g));
        let mut g2 = g.clone();
        g2.pre = vec![xmp.clone(), icc.clone(), xmp, icc];
        v.push(named("anim_metadata_dup", &g2));
        let mut g3 = g.clone();
        g3.pre = vec![
            extension(0xff, &[b"SOMEAPP1.0"]),
            extension(0xaa, &[b"unknown"]),
        ];
        v.push(named("anim_unknown_ext", &g3));
    }
    // Metadata extensions without payload / with a short payload, and a long animation.
    {
        let (w, h) = (16u16, 16u16);
        let frames = vec![
            Frame::new(w, h, blocks(16, 16, 4, 1)).delay(10),
            Frame::new(w, h, blocks(16, 16, 4, 2)).delay(10),
        ];
        let mut empty_xmp = vec![0x21, 0xff, 11];
        empty_xmp.extend_from_slice(b"XMP DataXMP");
        empty_xmp.push(0);
        let mut empty_icc = vec![0x21, 0xff, 11];
        empty_icc.extend_from_slice(b"ICCRGBG1012");
        empty_icc.push(0);
        let mut short_xmp = vec![0x21, 0xff, 11];
        short_xmp.extend_from_slice(b"XMP DataXMP");
        short_xmp.extend_from_slice(&[3, b'a', b'b', b'c', 0]);
        let mut icc_multi = vec![0x21, 0xff, 11];
        icc_multi.extend_from_slice(b"ICCRGBG1012");
        icc_multi.extend_from_slice(&sub_blocks(
            &(0..700u32).map(|i| i as u8).collect::<Vec<_>>(),
        ));
        for (n, pre) in [
            ("empty_xmp", vec![empty_xmp]),
            ("empty_icc", vec![empty_icc]),
            ("short_xmp", vec![short_xmp]),
            ("icc_multi", vec![icc_multi]),
        ] {
            let mut g = Gif::new(w, h, Some(palette(4, 3)), frames.clone());
            g.pre = pre;
            v.push(named(&format!("anim_metadata_{n}"), &g));
        }
        let (w, h) = (64u16, 48u16);
        let mut frames = vec![Frame::new(w, h, blocks(64, 48, 16, 5)).delay(3)];
        for i in 1..120u16 {
            let (fw, fh) = (8 + i % 13, 6 + i % 7);
            frames.push(
                Frame::new(
                    fw,
                    fh,
                    sprite(
                        fw as usize,
                        fh as usize,
                        (i % 16) as u8,
                        16,
                        1000 + i as u64,
                    ),
                )
                .at(i % 40, i % 30)
                .delay(1 + i % 7)
                .dispose((i % 4) as u8)
                .transp(if i % 5 == 0 { 3 } else { 255 }),
            );
        }
        let mut g = Gif::new(w, h, Some(palette(16, 77)), frames);
        g.loops = Some(7);
        v.push(named("anim_many_frames", &g));
    }
    // Broken headers: 0x0 canvas, zero-sized sub-frame, frame beyond the canvas, missing trailer.
    {
        let pix = blocks(21, 17, 4, 1);
        let g = Gif::new(
            0,
            0,
            Some(palette(4, 3)),
            vec![Frame::new(21, 17, pix.clone()).delay(5)],
        );
        v.push(named("broken_canvas_0x0", &g));
        let mut g = Gif::new(
            0,
            5,
            Some(palette(4, 3)),
            vec![
                Frame::new(21, 17, pix.clone()),
                Frame::new(21, 17, pix.clone()),
            ],
        );
        g.loops = Some(1);
        v.push(named("broken_canvas_0x5", &g));
        let g = Gif::new(
            21,
            17,
            Some(palette(4, 3)),
            vec![Frame::new(0, 0, vec![]).delay(3)],
        );
        v.push(named("broken_zero_subframe", &g));
        let g = Gif::new(
            21,
            17,
            Some(palette(4, 3)),
            vec![Frame::new(21, 17, pix.clone()), Frame::new(0, 0, vec![])],
        );
        v.push(named("broken_zero_subframe_second", &g));
        let g = Gif::new(
            10,
            10,
            Some(palette(4, 3)),
            vec![Frame::new(21, 17, pix.clone())],
        );
        v.push(named("frame_larger_than_canvas", &g));
        let g = Gif::new(
            30,
            30,
            Some(palette(4, 3)),
            vec![Frame::new(10, 10, blocks(10, 10, 4, 1)).at(25, 25)],
        );
        v.push(named("frame_outside_canvas", &g));
        let mut g = Gif::new(
            21,
            17,
            Some(palette(4, 3)),
            vec![Frame::new(21, 17, pix.clone()).delay(5)],
        );
        g.trailer = false;
        v.push(named("no_trailer", &g));
        let mut g = Gif::new(
            21,
            17,
            Some(palette(4, 3)),
            vec![Frame::new(21, 17, pix.clone())],
        );
        g.bg = 200;
        v.push(named("bg_out_of_range", &g));
        let mut g = Gif::new(
            21,
            17,
            None,
            vec![Frame::new(21, 17, pix.clone()).local(palette(4, 1))],
        );
        g.bg = 3;
        v.push(named("no_global_palette_bg", &g));
        let g = Gif::new(21, 17, None, vec![Frame::new(21, 17, pix.clone())]);
        v.push(named("no_palette_at_all", &g));
        let g = Gif::new(0, 0, Some(palette(4, 3)), vec![]);
        v.push(named("no_frames", &g));
        let g = Gif::new(21, 17, Some(palette(4, 3)), vec![]);
        v.push(named("no_frames_canvas", &g));
    }
    // Colour indices beyond the palette, odd minimum code sizes, transparent index outside the palette.
    {
        let (w, h) = (20u16, 12u16);
        let mut f = Frame::new(w, h, blocks(20, 12, 8, 5));
        f.min_code = Some(3);
        let g = Gif::new(w, h, Some(palette(4, 3)), vec![f]);
        v.push(named("index_beyond_palette", &g));
        let mut f = Frame::new(w, h, blocks(20, 12, 4, 5));
        f.min_code = Some(8);
        let g = Gif::new(w, h, Some(palette(4, 3)), vec![f]);
        v.push(named("mincode8_pal4", &g));
        let mut f = Frame::new(w, h, blocks(20, 12, 4, 5)).transp(200).delay(9);
        f.min_code = Some(2);
        let g = Gif::new(w, h, Some(palette(4, 3)), vec![f]);
        v.push(named("transparent_outside_palette", &g));
        let mut f = Frame::new(w, h, vec![0; 240]);
        f.min_code = Some(1);
        let g = Gif::new(w, h, Some(palette(2, 3)), vec![f]);
        v.push(named("mincode1", &g));
        let mut f = Frame::new(w, h, blocks(20, 12, 4, 5));
        f.min_code = Some(9);
        let g = Gif::new(w, h, Some(palette(4, 3)), vec![f]);
        v.push(named("mincode9_bad", &g));
        let mut f = Frame::new(w, h, blocks(20, 12, 4, 5));
        f.min_code = Some(12);
        let g = Gif::new(w, h, Some(palette(4, 3)), vec![f]);
        v.push(named("mincode12_bad", &g));
        let mut f = Frame::new(w, h, blocks(20, 12, 2, 5));
        f.min_code = Some(0);
        let g = Gif::new(w, h, Some(palette(2, 3)), vec![f]);
        v.push(named("mincode0", &g));
    }
    // Long runs (LZW table overflow / clear codes) on a larger image.
    {
        let (w, h) = (200u16, 120u16);
        let mut r = Rng(5);
        let pix: Vec<u8> = (0..w as usize * h as usize)
            .map(|_| r.below(256) as u8)
            .collect();
        let g = Gif::new(
            w,
            h,
            Some(palette(256, 8)),
            vec![Frame::new(w, h, pix).delay(10)],
        );
        v.push(named("noise_256", &g));
        let pix2: Vec<u8> = (0..w as usize * h as usize)
            .map(|i| ((i / 37) % 3) as u8)
            .collect();
        let g = Gif::new(w, h, Some(palette(4, 8)), vec![Frame::new(w, h, pix2)]);
        v.push(named("long_runs", &g));
    }
    v
}

/// Hostile variants of `base`: truncations, bit flips, byte insertions/deletions.
pub fn hostile(
    name: &str,
    base: &[u8],
    seed: u64,
    flips: usize,
    truncs: usize,
) -> Vec<(String, Vec<u8>)> {
    let mut v = Vec::new();
    let n = base.len();
    for k in 0..truncs {
        let at = if k == 0 {
            0
        } else {
            (n * k) / (truncs + 1) + (k % 3)
        };
        v.push((format!("{name}_trunc{at}"), base[..at.min(n)].to_vec()));
    }
    for k in 0..4 {
        v.push((
            format!("{name}_cut_end{k}"),
            base[..n.saturating_sub(k + 1)].to_vec(),
        ));
    }
    let mut r = Rng(seed | 1);
    for k in 0..flips {
        let mut b = base.to_vec();
        let nflip = 1 + r.below(3) as usize;
        for _ in 0..nflip {
            // Concentrate on the headers half of the time.
            let pos = if r.below(2) == 0 {
                r.below(40.min(n as u32))
            } else {
                r.below(n as u32)
            } as usize;
            b[pos] ^= 1 << r.below(8);
        }
        v.push((format!("{name}_flip{k}"), b));
    }
    for k in 0..3 {
        let mut b = base.to_vec();
        let pos = r.below(n as u32) as usize;
        if k == 0 {
            b.insert(pos, r.next() as u8);
        } else if k == 1 {
            b.remove(pos);
        } else {
            b[pos] = 0xff;
            b.truncate((pos + 3).min(n));
        }
        v.push((format!("{name}_edit{k}"), b));
    }
    v
}
