#![allow(dead_code)]
//! Shared helpers for the differential tests: port-side wrappers that mirror the shim entry points.

use rs_libtiff::{set_sinks, take_captured, Sink, Tiff, V};

pub struct PortRgba {
    pub status: i32,
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u32>,
    pub log: Vec<String>,
}

pub fn capture_begin() {
    set_sinks(Sink::Capture, Sink::Capture);
    let _ = take_captured();
}

/// Mirrors `lt_rgba` of the shim on `rs-libtiff`.
pub fn port_rgba(data: &[u8], orientation: u16, stop: bool) -> PortRgba {
    capture_begin();
    let mut res = PortRgba { status: -1, width: 0, height: 0, pixels: Vec::new(), log: Vec::new() };
    if let Some(mut t) = Tiff::open_mem(data) {
        let iw = match t.get_field(rs_libtiff::consts::TIFFTAG_IMAGEWIDTH) {
            Some(V::U32(x)) => x,
            _ => 0,
        };
        let ih = match t.get_field(rs_libtiff::consts::TIFFTAG_IMAGELENGTH) {
            Some(V::U32(x)) => x,
            _ => 0,
        };
        if iw == 0 || ih == 0 || (iw as u64) * (ih as u64) > (1u64 << 28) {
            res.status = -2;
        } else {
            res.width = iw;
            res.height = ih;
            res.pixels = vec![0u32; iw as usize * ih as usize];
            res.status = t.read_rgba_image_oriented(iw, ih, &mut res.pixels, orientation, stop) as i32;
        }
    }
    res.log = take_captured();
    res
}

/// `tif_dir.c`/`tif_dirread.c` messages embed `__FILE__:__LINE__` in a few places; the path prefix of the C
/// build is dropped and line numbers are not compared.
pub fn norm_log(lines: &[String]) -> Vec<String> {
    lines
        .iter()
        .map(|l| {
            let mut s = l.clone();
            // "<path>/tif_dir.c:1993: " style prefixes
            while let Some(i) = s.find(".c:") {
                let start = s[..i].rfind(|c: char| c == '/' || c == ' ' || c == '|').map(|p| p + 1).unwrap_or(0);
                let rest = &s[i + 3..];
                let digits = rest.chars().take_while(|c| c.is_ascii_digit()).count();
                if digits == 0 {
                    break;
                }
                s = format!("{}{}.c:N{}", &s[..start], &s[start..i], &s[i + 3 + digits..]);
                // avoid looping on the rewritten text
                break;
            }
            s
        })
        .collect()
}
