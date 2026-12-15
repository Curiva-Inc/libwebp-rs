//! RGB images of the harness: PPM / BMP readers and the frame comparison.

use crate::common::Res;
use std::fmt;
use std::fs;
use std::path::Path;

/// 8-bit RGB, row-major, top row first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Img {
    pub w: usize,
    pub h: usize,
    pub data: Vec<u8>,
}

impl Img {
    pub fn new(w: usize, h: usize, data: Vec<u8>) -> Img {
        assert_eq!(data.len(), w * h * 3);
        Img { w, h, data }
    }

    /// `frame[1:, 1:]`: the image without its first row and column.
    pub fn crop_1_1(&self) -> Img {
        if self.w == 0 || self.h == 0 {
            return self.clone();
        }
        let (w, h) = (self.w - 1, self.h - 1);
        let mut data = Vec::with_capacity(w * h * 3);
        for y in 1..self.h {
            data.extend_from_slice(&self.data[(y * self.w + 1) * 3..(y * self.w + self.w) * 3]);
        }
        Img { w, h, data }
    }

    /// True if the image has at least `n` distinct pixel values.
    pub fn has_at_least_colors(&self, n: usize) -> bool {
        let mut set = std::collections::HashSet::new();
        for p in self.data.as_chunks::<3>().0 {
            set.insert(*p);
            if set.len() >= n {
                return true;
            }
        }
        false
    }

    /// Binary PPM (P6) bytes.
    pub fn to_ppm(&self) -> Vec<u8> {
        let mut v = format!("P6\n{} {}\n255\n", self.w, self.h).into_bytes();
        v.extend_from_slice(&self.data);
        v
    }
}

/// Result of comparing two frames.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Diff {
    Exact,
    /// Shapes differ, as (height, width).
    Size((usize, usize), (usize, usize)),
    /// Number of differing pixels and the largest absolute channel difference.
    Pixels(usize, u8),
}

impl Diff {
    pub fn is_exact(&self) -> bool {
        *self == Diff::Exact
    }
}

impl fmt::Display for Diff {
    /// Same text as the Python harness printed for its tuples.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Diff::Exact => write!(f, "('exact',)"),
            Diff::Size(a, b) => write!(f, "('size', ({}, {}, 3), ({}, {}, 3))", a.0, a.1, b.0, b.1),
            Diff::Pixels(n, m) => write!(f, "('diff', {n}, {m})"),
        }
    }
}

pub fn diff_stats(a: &Img, b: &Img) -> Diff {
    if (a.h, a.w) != (b.h, b.w) {
        return Diff::Size((a.h, a.w), (b.h, b.w));
    }
    let mut n = 0;
    let mut max = 0u8;
    for (pa, pb) in a.data.as_chunks::<3>().0.iter().zip(b.data.as_chunks::<3>().0) {
        let m = pa.iter().zip(pb).map(|(x, y)| x.abs_diff(*y)).max().unwrap_or(0);
        if m > 0 {
            n += 1;
            max = max.max(m);
        }
    }
    if n == 0 {
        Diff::Exact
    } else {
        Diff::Pixels(n, max)
    }
}

/// Parses a binary PPM (P6, maxval 255).
pub fn parse_ppm(b: &[u8]) -> Res<Img> {
    let mut pos = 0;
    let mut line = || -> Res<&[u8]> {
        let start = pos;
        let end = b[start..].iter().position(|&c| c == b'\n').ok_or("truncated PPM header")? + start;
        pos = end + 1;
        Ok(&b[start..end])
    };
    if line()?.trim_ascii() != b"P6" {
        return Err("not a P6 PPM".into());
    }
    let dims = String::from_utf8_lossy(line()?).to_string();
    let mut it = dims.split_whitespace().map(|s| s.parse::<usize>());
    let (Some(Ok(w)), Some(Ok(h))) = (it.next(), it.next()) else { return Err("bad PPM size".into()) };
    if line()?.trim_ascii() != b"255" {
        return Err("PPM maxval is not 255".into());
    }
    let body = &b[pos..];
    if body.len() != w * h * 3 {
        return Err(format!("PPM body is {} bytes, expected {}", body.len(), w * h * 3));
    }
    Ok(Img::new(w, h, body.to_vec()))
}

pub fn read_ppm(path: &Path) -> Res<Img> {
    parse_ppm(&fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?)
}

/// Uncompressed 24/32-bit BMP as written by SDL_SaveBMP; returns RGB (top row first).
pub fn parse_bmp(b: &[u8]) -> Res<Img> {
    if b.len() < 34 {
        return Err("BMP too short".into());
    }
    let u32at = |o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap());
    let off = u32at(10) as usize;
    let w = u32at(18) as i32;
    let h = u32at(22) as i32;
    let bpp = u16::from_le_bytes(b[28..30].try_into().unwrap()) as usize;
    let comp = u32at(30);
    if comp != 0 && comp != 3 {
        return Err(format!("BMP compression {comp}"));
    }
    if bpp != 24 && bpp != 32 {
        return Err(format!("BMP depth {bpp}"));
    }
    let (w, ah) = (w.unsigned_abs() as usize, h.unsigned_abs() as usize);
    let bytespp = bpp / 8;
    let stride = (w * bytespp + 3) & !3;
    if b.len() < off + stride * ah {
        return Err("BMP pixel data truncated".into());
    }
    let mut data = vec![0u8; w * ah * 3];
    for row in 0..ah {
        let src_row = &b[off + row * stride..off + row * stride + w * bytespp];
        let dst_y = if h > 0 { ah - 1 - row } else { row };
        for x in 0..w {
            let p = &src_row[x * bytespp..];
            let o = (dst_y * w + x) * 3;
            data[o] = p[2];
            data[o + 1] = p[1];
            data[o + 2] = p[0];
        }
    }
    Ok(Img::new(w, ah, data))
}

pub fn read_bmp(path: &Path) -> Res<Img> {
    parse_bmp(&fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn img(w: usize, h: usize, f: impl Fn(usize, usize) -> [u8; 3]) -> Img {
        let mut d = Vec::new();
        for y in 0..h {
            for x in 0..w {
                d.extend_from_slice(&f(x, y));
            }
        }
        Img::new(w, h, d)
    }

    #[test]
    fn diff_stats_cases() {
        let a = img(3, 2, |x, y| [x as u8, y as u8, 7]);
        assert_eq!(diff_stats(&a, &a.clone()), Diff::Exact);
        let mut b = a.clone();
        b.data[4] = 10; // pixel (1,0), green channel 0 -> 10
        b.data[9] = 12; // pixel (0,1), red channel 0 -> 12
        assert_eq!(diff_stats(&a, &b), Diff::Pixels(2, 12));
        assert_eq!(diff_stats(&a, &img(2, 3, |_, _| [0; 3])), Diff::Size((2, 3), (3, 2)));
        assert_eq!(Diff::Exact.to_string(), "('exact',)");
        assert_eq!(Diff::Pixels(2, 10).to_string(), "('diff', 2, 10)");
        assert_eq!(Diff::Size((2, 3), (3, 2)).to_string(), "('size', (2, 3, 3), (3, 2, 3))");
    }

    #[test]
    fn crop_drops_first_row_and_column() {
        let a = img(3, 3, |x, y| [x as u8, y as u8, 0]);
        let c = a.crop_1_1();
        assert_eq!((c.w, c.h), (2, 2));
        assert_eq!(&c.data[..3], [1, 1, 0]);
        assert_eq!(&c.data[9..12], [2, 2, 0]);
    }

    #[test]
    fn color_count() {
        assert!(!img(4, 4, |_, _| [1, 2, 3]).has_at_least_colors(2));
        assert!(img(4, 4, |x, y| [x as u8, y as u8, 0]).has_at_least_colors(8));
    }

    #[test]
    fn ppm_roundtrip_and_errors() {
        let a = img(3, 2, |x, y| [x as u8 * 40, y as u8 * 90, 5]);
        assert_eq!(parse_ppm(&a.to_ppm()).unwrap(), a);
        assert!(parse_ppm(b"P5\n1 1\n255\nx").is_err());
        assert!(parse_ppm(b"P6\n2 2\n255\nxx").is_err());
    }

    #[test]
    fn bmp_24_bottom_up_and_32_top_down() {
        let build = |bpp: u16, h: i32, rows: &[Vec<u8>]| {
            let mut b = vec![0u8; 54];
            b[0] = b'B';
            b[1] = b'M';
            b[10..14].copy_from_slice(&54u32.to_le_bytes());
            b[18..22].copy_from_slice(&2i32.to_le_bytes());
            b[22..26].copy_from_slice(&h.to_le_bytes());
            b[28..30].copy_from_slice(&bpp.to_le_bytes());
            for r in rows {
                b.extend_from_slice(r);
            }
            b
        };
        // 2x2, 24-bit: stride 8 (6 + 2 pad); stored BGR, bottom row first.
        let bottom = vec![1, 2, 3, 4, 5, 6, 0, 0];
        let top = vec![7, 8, 9, 10, 11, 12, 0, 0];
        let im = parse_bmp(&build(24, 2, &[bottom, top])).unwrap();
        assert_eq!(&im.data[..6], [9, 8, 7, 12, 11, 10], "top row is the last stored row");
        assert_eq!(&im.data[6..], [3, 2, 1, 6, 5, 4]);
        // 32-bit, negative height = top-down.
        let r0 = vec![1, 2, 3, 0, 4, 5, 6, 0];
        let r1 = vec![7, 8, 9, 0, 10, 11, 12, 0];
        let im = parse_bmp(&build(32, -2, &[r0, r1])).unwrap();
        assert_eq!(&im.data[..6], [3, 2, 1, 6, 5, 4]);
        assert!(parse_bmp(&[0u8; 10]).is_err());
    }
}
