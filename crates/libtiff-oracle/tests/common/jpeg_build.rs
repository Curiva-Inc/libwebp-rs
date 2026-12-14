#![allow(dead_code)]
//! Test-side builders for JPEG-in-TIFF: a minimal TIFF container writer around arbitrary strile byte strings, and
//! a splitter that turns a complete JPEG stream into a JPEGTables stream plus an abbreviated image stream.

/// One directory of a little-endian classic TIFF whose strips/tiles carry the given JPEG streams.
#[derive(Clone, Debug)]
pub struct Container {
    pub width: u32,
    pub height: u32,
    pub spp: u16,
    pub bps: u16,
    pub photometric: u16,
    pub planar: u16,
    /// Rows per strip (strips) or `None` when tiled.
    pub rps: Option<u32>,
    /// Tile width and length (tiled files).
    pub tile: Option<(u32, u32)>,
    pub ycc: Option<(u16, u16)>,
    pub tables: Option<Vec<u8>>,
    pub compression: u16,
    pub striles: Vec<Vec<u8>>,
}

fn put16(v: &mut Vec<u8>, x: u16) {
    v.extend_from_slice(&x.to_le_bytes());
}
fn put32(v: &mut Vec<u8>, x: u32) {
    v.extend_from_slice(&x.to_le_bytes());
}

struct Entry {
    tag: u16,
    typ: u16,
    count: u32,
    data: Vec<u8>,
}

impl Container {
    pub fn build(&self) -> Vec<u8> {
        let mut out = vec![b'I', b'I', 42, 0, 0, 0, 0, 0];
        let mut offsets = Vec::new();
        for s in &self.striles {
            if out.len() % 2 == 1 {
                out.push(0);
            }
            offsets.push(out.len() as u32);
            out.extend_from_slice(s);
        }
        let mut es: Vec<Entry> = Vec::new();
        let long = |tag, x: u32| Entry { tag, typ: 4, count: 1, data: x.to_le_bytes().to_vec() };
        let short = |tag, x: u16| Entry { tag, typ: 3, count: 1, data: x.to_le_bytes().to_vec() };
        es.push(long(256, self.width));
        es.push(long(257, self.height));
        es.push(Entry { tag: 258, typ: 3, count: self.spp as u32, data: (0..self.spp).flat_map(|_| self.bps.to_le_bytes()).collect() });
        es.push(short(259, self.compression));
        es.push(short(262, self.photometric));
        if self.tile.is_none() {
            es.push(Entry { tag: 273, typ: 4, count: offsets.len() as u32, data: offsets.iter().flat_map(|o| o.to_le_bytes()).collect() });
        }
        es.push(short(277, self.spp));
        if let Some(r) = self.rps {
            es.push(long(278, r));
        }
        if self.tile.is_none() {
            es.push(Entry { tag: 279, typ: 4, count: offsets.len() as u32, data: self.striles.iter().flat_map(|s| (s.len() as u32).to_le_bytes()).collect() });
        }
        es.push(short(284, self.planar));
        if let Some((tw, tl)) = self.tile {
            es.push(long(322, tw));
            es.push(long(323, tl));
            es.push(Entry { tag: 324, typ: 4, count: offsets.len() as u32, data: offsets.iter().flat_map(|o| o.to_le_bytes()).collect() });
            es.push(Entry { tag: 325, typ: 4, count: offsets.len() as u32, data: self.striles.iter().flat_map(|s| (s.len() as u32).to_le_bytes()).collect() });
        }
        if let Some(t) = &self.tables {
            es.push(Entry { tag: 347, typ: 7, count: t.len() as u32, data: t.clone() });
        }
        if let Some((h, v)) = self.ycc {
            es.push(Entry { tag: 530, typ: 3, count: 2, data: [h.to_le_bytes(), v.to_le_bytes()].concat() });
        }
        // out-of-line values first, then the directory
        let mut ifd = Vec::new();
        put16(&mut ifd, es.len() as u16);
        let mut ool: Vec<(usize, Vec<u8>)> = Vec::new();
        for e in &es {
            put16(&mut ifd, e.tag);
            put16(&mut ifd, e.typ);
            put32(&mut ifd, e.count);
            if e.data.len() <= 4 {
                let mut d = e.data.clone();
                d.resize(4, 0);
                ifd.extend_from_slice(&d);
            } else {
                ool.push((ifd.len(), e.data.clone()));
                put32(&mut ifd, 0);
            }
        }
        put32(&mut ifd, 0);
        for (pos, d) in ool {
            if out.len() % 2 == 1 {
                out.push(0);
            }
            let off = out.len() as u32;
            out.extend_from_slice(&d);
            ifd[pos..pos + 4].copy_from_slice(&off.to_le_bytes());
        }
        if out.len() % 2 == 1 {
            out.push(0);
        }
        let ifd_off = out.len() as u32;
        out.extend_from_slice(&ifd);
        out[4..8].copy_from_slice(&ifd_off.to_le_bytes());
        out
    }
}

/// Splits a complete JPEG stream into `(tables stream, abbreviated stream)`: every DQT/DHT segment moves into
/// `SOI + segments + EOI`; everything else (including the entropy-coded data) stays in the image stream.
pub fn split_tables(jpeg: &[u8]) -> (Vec<u8>, Vec<u8>) {
    if jpeg.len() < 2 {
        return (Vec::new(), Vec::new());
    }
    let mut tables = vec![0xFF, 0xD8];
    let mut img = vec![0xFF, 0xD8];
    let mut i = 2;
    while i + 4 <= jpeg.len() && jpeg[i] == 0xFF {
        let m = jpeg[i + 1];
        let len = u16::from_be_bytes([jpeg[i + 2], jpeg[i + 3]]) as usize;
        let end = (i + 2 + len).min(jpeg.len());
        if m == 0xDB || m == 0xC4 {
            tables.extend_from_slice(&jpeg[i..end]);
        } else {
            img.extend_from_slice(&jpeg[i..end]);
        }
        i = end;
        if m == 0xDA {
            break;
        }
    }
    img.extend_from_slice(&jpeg[i..]);
    tables.extend_from_slice(&[0xFF, 0xD9]);
    (tables, img)
}
