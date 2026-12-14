// Port of the drawing calls of examples/vwebp.c (OpenGL/GLUT) as a small trait.
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! The C draws through OpenGL/GLUT; here the same operations go through [`Gl`]. [`SoftGl`] rasterises them into a
//! software frame buffer (what the optional `gui` window shows); [`RecordingGl`] logs them as text so the call
//! sequence can be compared with the original C source compiled against a recording GLUT stub.

use std::fmt::Write as _;

/// The GL/GLUT operations `vwebp.c` performs. Coordinates follow the C: `scissor_begin` takes window coordinates
/// with the origin at the bottom left, `raster_pos` takes normalised device coordinates.
pub trait Gl {
    /// `glutGet(GLUT_SCREEN_WIDTH/HEIGHT)`.
    fn screen_size(&self) -> (i32, i32);
    /// `glutInitWindowSize` + `glutCreateWindow`: also makes the viewport `(0, 0, w, h)`.
    fn create_window(&mut self, width: i32, height: i32, title: &str);
    /// `glViewport(0, 0, w, h)`.
    fn set_viewport(&mut self, width: i32, height: i32);
    /// `glGetIntegerv(GL_VIEWPORT)`: x, y, width, height.
    fn viewport(&self) -> [i32; 4];
    /// `glClear(GL_COLOR_BUFFER_BIT)` with clear colour (0, 0, 0, 0).
    fn clear(&mut self);
    /// `glColor3ub(g, g, g); glRecti(x, y, x2, y2)` under the window-coordinate orthographic projection.
    fn checker_rect(&mut self, x: i32, y: i32, x2: i32, y2: i32, gray: u8);
    /// `glColor4f(rgba); glRecti(-1, -1, 1, 1)` under the identity projection (blended).
    fn ndc_fill(&mut self, rgba: [f32; 4]);
    /// `glEnable(GL_SCISSOR_TEST); glScissor(x, y, w, h)`.
    fn scissor_begin(&mut self, x: i32, y: i32, w: i32, h: i32);
    /// `glDisable(GL_SCISSOR_TEST)`.
    fn scissor_end(&mut self);
    /// `glPixelZoom`.
    fn pixel_zoom(&mut self, zx: f32, zy: f32);
    /// `glRasterPos2f`.
    fn raster_pos(&mut self, x: f32, y: f32);
    /// `glPixelStorei(GL_UNPACK_ROW_LENGTH, n)` (in pixels).
    fn set_row_length(&mut self, n: i32);
    /// `glDrawPixels(w, h, GL_RGBA, GL_UNSIGNED_BYTE, rgba)` with blending on; `rgba` starts at the first row.
    fn draw_pixels(&mut self, w: i32, h: i32, rgba: &[u8]);
    /// `glColor4f` followed by the `glutBitmapCharacter` calls of `PrintString`.
    fn text(&mut self, color: [f32; 4], s: &str);
    /// `glutSwapBuffers()`.
    fn present(&mut self);
}

// The pixel a bitmap's origin lands on: the raster position truncated towards minus infinity (what Mesa does for
// glBitmap; checked against it on 3 image sizes, see README).
fn first_pixel(v: f64) -> i32 {
    v.floor() as i32
}

fn fnv64(rows: impl Iterator<Item = u8>) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for b in rows {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

// ---------------------------------------------------------------------------------------------------------------

/// Logs every [`Gl`] call as one text line; the format is the one printed by the C recording stub in
/// `tests/c/GL/glut.h`.
#[derive(Default)]
pub struct RecordingGl {
    pub log: String,
    pub screen: (i32, i32),
    viewport: [i32; 4],
    row_length: i32,
}

impl RecordingGl {
    pub fn new(screen_w: i32, screen_h: i32) -> Self {
        RecordingGl {
            screen: (screen_w, screen_h),
            ..Default::default()
        }
    }
    pub fn line(&mut self, s: &str) {
        self.log.push_str(s);
        self.log.push('\n');
    }
}

fn f(x: f32) -> String {
    format!("{:.6}", f64::from(x))
}

impl Gl for RecordingGl {
    fn screen_size(&self) -> (i32, i32) {
        self.screen
    }
    fn create_window(&mut self, width: i32, height: i32, title: &str) {
        self.viewport = [0, 0, width, height];
        self.line(&format!("window {width} {height} {title}"));
    }
    fn set_viewport(&mut self, width: i32, height: i32) {
        self.viewport = [0, 0, width, height];
        self.line(&format!("viewport {width} {height}"));
    }
    fn viewport(&self) -> [i32; 4] {
        self.viewport
    }
    fn clear(&mut self) {
        self.line("clear");
    }
    fn checker_rect(&mut self, x: i32, y: i32, x2: i32, y2: i32, gray: u8) {
        self.line(&format!("rect_px {x} {y} {x2} {y2} {gray}"));
    }
    fn ndc_fill(&mut self, c: [f32; 4]) {
        self.line(&format!(
            "rect_ndc {} {} {} {}",
            f(c[0]),
            f(c[1]),
            f(c[2]),
            f(c[3])
        ));
    }
    fn scissor_begin(&mut self, x: i32, y: i32, w: i32, h: i32) {
        self.line(&format!("scissor {x} {y} {w} {h}"));
    }
    fn scissor_end(&mut self) {
        self.line("scissor_off");
    }
    fn pixel_zoom(&mut self, zx: f32, zy: f32) {
        self.line(&format!("zoom {} {}", f(zx), f(zy)));
    }
    fn raster_pos(&mut self, x: f32, y: f32) {
        self.line(&format!("rasterpos {} {}", f(x), f(y)));
    }
    fn set_row_length(&mut self, n: i32) {
        self.row_length = n;
        self.line(&format!("rowlen {n}"));
    }
    fn draw_pixels(&mut self, w: i32, h: i32, rgba: &[u8]) {
        let stride = self.row_length as usize * 4;
        let hash = fnv64((0..h as usize).flat_map(|j| {
            rgba[j * stride..j * stride + w as usize * 4]
                .iter()
                .copied()
        }));
        self.line(&format!("drawpixels {w} {h} {hash:016x}"));
    }
    fn text(&mut self, c: [f32; 4], s: &str) {
        let mut l = String::new();
        let _ = write!(
            l,
            "text {} {} {} {} \"{}\"",
            f(c[0]),
            f(c[1]),
            f(c[2]),
            f(c[3]),
            s
        );
        self.line(&l);
    }
    fn present(&mut self) {
        self.line("present");
    }
}

// ---------------------------------------------------------------------------------------------------------------

/// Software model of the GL state `vwebp` drives, rasterising into a `0x00RRGGBB` frame buffer with top-left origin.
///
/// DEVIATION: the C relies on the GL implementation for pixel zoom, scissoring and blending; this is a nearest-
/// neighbour model of the same pipeline (window-pixel centres sampled through the zoom, 8-bit blending rounded to
/// nearest), so results can differ from a given GPU by rounding. The overlay text (`glutBitmapCharacter` with
/// `GLUT_BITMAP_9_BY_15`) is drawn into the buffer with freeglut's glyph table ([`crate::font`]); `glBitmap` places
/// each glyph at the raster position truncated to a pixel (as Mesa does) and advances the raster position by the glyph width.
pub struct SoftGl {
    pub screen: (i32, i32),
    pub width: i32,
    pub height: i32,
    pub title: String,
    /// `0x00RRGGBB`, `width * height` entries, row 0 at the top.
    pub fb: Vec<u32>,
    /// The strings of the last presented frame's `text()` calls (`print_info`); the pixels are in `fb`.
    pub overlay: Vec<String>,
    overlay_pending: Vec<String>,
    pub presented: u64,
    scissor: Option<[i32; 4]>, // x, y_top, w, h
    zoom: (f32, f32),
    raster: (f32, f32),
    row_length: i32,
}

impl SoftGl {
    pub fn new(screen_w: i32, screen_h: i32) -> Self {
        SoftGl {
            screen: (screen_w, screen_h),
            width: 0,
            height: 0,
            title: String::new(),
            fb: Vec::new(),
            overlay: Vec::new(),
            overlay_pending: Vec::new(),
            presented: 0,
            scissor: None,
            zoom: (1.0, 1.0),
            raster: (0.0, 0.0),
            row_length: 0,
        }
    }

    fn resize(&mut self, w: i32, h: i32) {
        self.width = w.max(0);
        self.height = h.max(0);
        self.fb = vec![0; self.width as usize * self.height as usize];
    }

    // The raster position in window coordinates (origin bottom left). The viewport transform is done in single
    // precision, as a GL implementation does it: `x * (w / 2) + w / 2`; this decides which side of a pixel centre
    // positions such as -0.95 * 150 + 150 = 7.5 fall on.
    fn raster_window(&self) -> (f64, f64) {
        let half = |n: i32| n as f32 / 2.0;
        let x = self.raster.0 * half(self.width) + half(self.width);
        let y = self.raster.1 * half(self.height) + half(self.height);
        (f64::from(x), f64::from(y))
    }

    // Clip rectangle in top-left window coordinates: x0, y0, x1, y1.
    fn clip(&self) -> [i32; 4] {
        match self.scissor {
            Some([x, y, w, h]) => [
                x.max(0),
                y.max(0),
                (x + w).min(self.width),
                (y + h).min(self.height),
            ],
            None => [0, 0, self.width, self.height],
        }
    }

    // Source-over blending in 8-bit fixed point, as Mesa's llvmpipe does it (checked against it: 180,000 channel
    // values matched): `div255(src * a) + div255(dst * (255 - a))` with `div255(x) = (x + (x >> 8) + 128) >> 8`.
    fn blend(dst: u32, src: [u8; 3], a: u8) -> u32 {
        let div255 = |x: u32| (x + (x >> 8) + 128) >> 8;
        let mut out = 0u32;
        for (i, &s) in src.iter().enumerate() {
            let shift = 16 - 8 * i as u32;
            let d = (dst >> shift) & 0xff;
            let v = div255(u32::from(s) * u32::from(a)) + div255(d * (255 - u32::from(a)));
            out |= v.min(255) << shift;
        }
        out
    }
}

/// A GL colour component in [0, 1] as an 8-bit value (round to nearest).
fn unorm8(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

impl Gl for SoftGl {
    fn screen_size(&self) -> (i32, i32) {
        self.screen
    }
    fn create_window(&mut self, width: i32, height: i32, title: &str) {
        self.title = title.to_string();
        self.resize(width, height);
    }
    fn set_viewport(&mut self, width: i32, height: i32) {
        if (width, height) != (self.width, self.height) {
            self.resize(width, height);
        }
    }
    fn viewport(&self) -> [i32; 4] {
        [0, 0, self.width, self.height]
    }
    fn clear(&mut self) {
        let [x0, y0, x1, y1] = self.clip();
        for y in y0..y1 {
            self.fb[(y * self.width + x0) as usize..(y * self.width + x1.max(x0)) as usize].fill(0);
        }
    }
    fn checker_rect(&mut self, x: i32, y: i32, x2: i32, y2: i32, gray: u8) {
        let [cx0, cy0, cx1, cy1] = self.clip();
        let g = gray as u32;
        let px = (g << 16) | (g << 8) | g;
        for yy in y.max(cy0)..y2.min(cy1) {
            for xx in x.max(cx0)..x2.min(cx1) {
                self.fb[(yy * self.width + xx) as usize] = px;
            }
        }
    }
    fn ndc_fill(&mut self, c: [f32; 4]) {
        let [x0, y0, x1, y1] = self.clip();
        for yy in y0..y1 {
            for xx in x0..x1 {
                let i = (yy * self.width + xx) as usize;
                self.fb[i] = Self::blend(
                    self.fb[i],
                    [unorm8(c[0]), unorm8(c[1]), unorm8(c[2])],
                    unorm8(c[3]),
                );
            }
        }
    }
    fn scissor_begin(&mut self, x: i32, y: i32, w: i32, h: i32) {
        self.scissor = Some([x, self.height - y - h, w, h]);
    }
    fn scissor_end(&mut self) {
        self.scissor = None;
    }
    fn pixel_zoom(&mut self, zx: f32, zy: f32) {
        self.zoom = (zx, zy);
    }
    fn raster_pos(&mut self, x: f32, y: f32) {
        self.raster = (x, y);
    }
    fn set_row_length(&mut self, n: i32) {
        self.row_length = n;
    }
    fn draw_pixels(&mut self, w: i32, h: i32, rgba: &[u8]) {
        let vh = f64::from(self.height);
        // Raster position in top-left window coordinates.
        let (rx, ry) = self.raster_window();
        let (sx, sy) = (rx, vh - ry);
        let (zx, zy) = (f64::from(self.zoom.0), -f64::from(self.zoom.1)); // zy < 0 in the C: rows go down
        if zx <= 0.0 || zy <= 0.0 || w <= 0 || h <= 0 {
            return;
        }
        let stride = self.row_length as usize * 4;
        let [cx0, cy0, cx1, cy1] = self.clip();
        let x_lo = cx0.max(sx.floor() as i32);
        let x_hi = cx1.min((sx + zx * w as f64).ceil() as i32);
        let y_lo = cy0.max(sy.floor() as i32);
        let y_hi = cy1.min((sy + zy * h as f64).ceil() as i32);
        for y in y_lo..y_hi {
            // Tie rule (pixel centre exactly on the boundary between two image rows): the row below the boundary
            // on screen owns the pixel. Mesa's swrast does the same (checked against it, see README).
            let j = ((y as f64 + 0.5 - sy) / zy).floor();
            if j < 0.0 || j >= h as f64 {
                continue;
            }
            let row = &rgba[j as usize * stride..];
            for x in x_lo..x_hi {
                let i = ((x as f64 + 0.5 - sx) / zx).floor();
                if i < 0.0 || i >= w as f64 {
                    continue;
                }
                let p = &row[i as usize * 4..i as usize * 4 + 4];
                let di = (y * self.width + x) as usize;
                self.fb[di] = Self::blend(self.fb[di], [p[0], p[1], p[2]], p[3]);
            }
        }
    }
    fn text(&mut self, color: [f32; 4], s: &str) {
        self.overlay_pending.push(s.to_string());
        // Window coordinates of the raster position, origin at the bottom left.
        let (mut xw, yw) = self.raster_window();
        let px = (u32::from(unorm8(color[0])) << 16)
            | (u32::from(unorm8(color[1])) << 8)
            | u32::from(unorm8(color[2]));
        let [cx0, cy0, cx1, cy1] = self.clip();
        for &byte in s.as_bytes() {
            // freeglut: characters 1..=255 only (the C `char` is unsigned on the platforms we compared on).
            if byte == 0 {
                continue;
            }
            let glyph = &crate::font_data::GLYPHS[byte as usize];
            let (ox, oy) = (
                first_pixel(xw) - crate::font_data::XORIG,
                first_pixel(yw) - crate::font_data::YORIG,
            );
            for row in 0..crate::font_data::HEIGHT {
                let fy = self.height - 1 - (oy + row as i32);
                if fy < cy0 || fy >= cy1 {
                    continue;
                }
                for col in 0..glyph[0] as i32 {
                    let bits = glyph[1 + row * 2 + (col as usize) / 8];
                    if bits & (0x80 >> (col % 8)) == 0 {
                        continue;
                    }
                    let fx = ox + col;
                    if fx >= cx0 && fx < cx1 {
                        self.fb[(fy * self.width + fx) as usize] = px;
                    }
                }
            }
            xw += f64::from(glyph[0]);
        }
    }
    fn present(&mut self) {
        self.presented += 1;
        self.overlay = std::mem::take(&mut self.overlay_pending);
    }
}
