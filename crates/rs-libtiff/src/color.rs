//! `tif_color.c`: CIE L*a*b* and YCbCr to RGB conversions (same float/fixed-point arithmetic).

const SHIFT: i32 = 16;
const ONE_HALF: i32 = 1 << (SHIFT - 1);
pub(crate) const CIELAB_TABLE_RANGE: usize = 1500;

fn fix(x: f32) -> i32 {
    ((x as f64) * (1i64 << SHIFT) as f64 + 0.5) as i32
}

/// `CLAMP(f, min, max)` for floats (NaN maps to `min`).
#[allow(clippy::neg_cmp_op_on_partial_ord)] // the negated form is what gives NaN -> min
fn clamp_f(f: f32, min: f32, max: f32) -> f32 {
    if !(f >= min) {
        min
    } else if f > max {
        max
    } else {
        f
    }
}

fn clamp_w(v: f32, vmin: f32, vmax: f32) -> f32 {
    if v < vmin {
        vmin
    } else if v > vmax {
        vmax
    } else {
        v
    }
}

#[allow(clippy::neg_cmp_op_on_partial_ord)] // C `!(fabs(x - y) > 0.0)`: true for NaN as well
fn float_eq(x: f32, y: f32) -> bool {
    !((x - y).abs() > 0.0)
}

fn code2v(c: i32, rb: f32, rw: f32, cr: f32) -> f32 {
    ((c.wrapping_sub(rb as i32)) as f32 * cr) / (if !float_eq(rw, rb) { rw - rb } else { 1.0f32 })
}

/// `TIFFYCbCrToRGB`.
pub(crate) struct YCbCrToRgb {
    pub cr_r: Vec<i32>,
    pub cb_b: Vec<i32>,
    pub cr_g: Vec<i32>,
    pub cb_g: Vec<i32>,
    pub y_tab: Vec<i32>,
}

impl YCbCrToRgb {
    /// `TIFFYCbCrToRGBInit`.
    pub(crate) fn new(luma: &[f32], rbw: &[f32]) -> YCbCrToRgb {
        let (lr, lg, lb) = (luma[0], luma[1], luma[2]);
        let mut t = YCbCrToRgb {
            cr_r: vec![0; 256],
            cb_b: vec![0; 256],
            cr_g: vec![0; 256],
            cb_g: vec![0; 256],
            y_tab: vec![0; 256],
        };
        let f1 = 2.0f32 - 2.0f32 * lr;
        let d1 = fix(clamp_f(f1, 0.0, 2.0));
        let f2 = lr * f1 / lg;
        let d2 = -fix(clamp_f(f2, 0.0, 2.0));
        let f3 = 2.0f32 - 2.0f32 * lb;
        let d3 = fix(clamp_f(f3, 0.0, 2.0));
        let f4 = lb * f3 / lg;
        let d4 = -fix(clamp_f(f4, 0.0, 2.0));
        let mut x = -128i32;
        #[allow(clippy::explicit_counter_loop)] // mirrors the C loop (x and i advance together)
        for i in 0..256usize {
            let cr = clamp_w(code2v(x, rbw[4] - 128.0, rbw[5] - 128.0, 127.0), -128.0 * 32.0, 128.0 * 32.0) as i32;
            let cb = clamp_w(code2v(x, rbw[2] - 128.0, rbw[3] - 128.0, 127.0), -128.0 * 32.0, 128.0 * 32.0) as i32;
            t.cr_r[i] = d1.wrapping_mul(cr).wrapping_add(ONE_HALF) >> SHIFT;
            t.cb_b[i] = d3.wrapping_mul(cb).wrapping_add(ONE_HALF) >> SHIFT;
            t.cr_g[i] = d2.wrapping_mul(cr);
            t.cb_g[i] = d4.wrapping_mul(cb).wrapping_add(ONE_HALF);
            t.y_tab[i] = clamp_w(code2v(x + 128, rbw[0], rbw[1], 255.0), -128.0 * 32.0, 128.0 * 32.0) as i32;
            x += 1;
        }
        t
    }

    /// `TIFFYCbCrtoRGB`.
    #[inline]
    pub(crate) fn to_rgb(&self, y: u32, cb: i32, cr: i32) -> (u32, u32, u32) {
        let y = y.min(255) as usize;
        let cb = cb.clamp(0, 255) as usize;
        let cr = cr.clamp(0, 255) as usize;
        let c = |i: i32| i.clamp(0, 255) as u32;
        let r = c(self.y_tab[y].wrapping_add(self.cr_r[cr]));
        let g = c(self.y_tab[y].wrapping_add(self.cb_g[cb].wrapping_add(self.cr_g[cr]) >> SHIFT));
        let b = c(self.y_tab[y].wrapping_add(self.cb_b[cb]));
        (r, g, b)
    }
}

/// `TIFFDisplay` for sRGB (`display_sRGB` of `tif_getimage.c`).
pub(crate) struct Display {
    pub mat: [[f32; 3]; 3],
    pub ycr: f32,
    pub ycg: f32,
    pub ycb: f32,
    pub vrwr: u32,
    pub vrwg: u32,
    pub vrwb: u32,
    pub y0r: f32,
    pub y0g: f32,
    pub y0b: f32,
    pub gamma_r: f32,
    pub gamma_g: f32,
    pub gamma_b: f32,
}

pub(crate) const DISPLAY_SRGB: Display = Display {
    mat: [[3.2410, -1.5374, -0.4986], [-0.9692, 1.8760, 0.0416], [0.0556, -0.2040, 1.0570]],
    ycr: 100.0,
    ycg: 100.0,
    ycb: 100.0,
    vrwr: 255,
    vrwg: 255,
    vrwb: 255,
    y0r: 1.0,
    y0g: 1.0,
    y0b: 1.0,
    gamma_r: 2.4,
    gamma_g: 2.4,
    gamma_b: 2.4,
};

/// `TIFFCIELabToRGB`.
pub(crate) struct CieLabToRgb {
    range: i32,
    rstep: f32,
    gstep: f32,
    bstep: f32,
    x0: f32,
    y0: f32,
    z0: f32,
    display: Display,
    yr2r: Vec<f32>,
    yg2g: Vec<f32>,
    yb2b: Vec<f32>,
}

impl CieLabToRgb {
    /// `TIFFCIELabToRGBInit`.
    pub(crate) fn new(display: Display, ref_white: [f32; 3]) -> CieLabToRgb {
        let range = CIELAB_TABLE_RANGE as i32;
        let table = |vrw: u32, gamma: f32| -> Vec<f32> {
            let g = 1.0 / gamma as f64;
            (0..=CIELAB_TABLE_RANGE)
                .map(|i| vrw as f32 * ((i as f64 / range as f64).powf(g) as f32))
                .collect()
        };
        let step = (display.ycr - display.y0r) / range as f32;
        CieLabToRgb {
            range,
            rstep: step,
            gstep: step,
            bstep: step,
            x0: ref_white[0],
            y0: ref_white[1],
            z0: ref_white[2],
            yr2r: table(display.vrwr, display.gamma_r),
            yg2g: table(display.vrwg, display.gamma_g),
            yb2b: table(display.vrwb, display.gamma_b),
            display,
        }
    }

    /// `TIFFCIELabToXYZ`.
    pub(crate) fn lab_to_xyz(&self, l: u32, a: i32, b: i32) -> (f32, f32, f32) {
        self.lab16_to_xyz(l.wrapping_mul(257), a.wrapping_mul(256), b.wrapping_mul(256))
    }

    /// `TIFFCIELab16ToXYZ`.
    pub(crate) fn lab16_to_xyz(&self, l: u32, a: i32, b: i32) -> (f32, f32, f32) {
        let ll = l as f32 * 100.0f32 / 65535.0f32;
        let (y, cby);
        if ll < 8.856f32 {
            y = (ll * self.y0) / 903.292f32;
            cby = 7.787f32 * (y / self.y0) + 16.0f32 / 116.0f32;
        } else {
            cby = (ll + 16.0f32) / 116.0f32;
            y = self.y0 * cby * cby * cby;
        }
        let mut tmp = a as f32 / 256.0f32 / 500.0f32 + cby;
        let x = if tmp < 0.2069f32 {
            self.x0 * (tmp - 0.13793f32) / 7.787f32
        } else {
            self.x0 * tmp * tmp * tmp
        };
        tmp = cby - b as f32 / 256.0f32 / 200.0f32;
        let z = if tmp < 0.2069f32 {
            self.z0 * (tmp - 0.13793f32) / 7.787f32
        } else {
            self.z0 * tmp * tmp * tmp
        };
        (x, y, z)
    }

    /// `TIFFXYZToRGB`.
    pub(crate) fn xyz_to_rgb(&self, x: f32, y: f32, z: f32) -> (u32, u32, u32) {
        let m = &self.display.mat;
        let m = [m[0][0], m[0][1], m[0][2], m[1][0], m[1][1], m[1][2], m[2][0], m[2][1], m[2][2]];
        let mut yr = m[0] * x + m[1] * y + m[2] * z;
        let mut yg = m[3] * x + m[4] * y + m[5] * z;
        let mut yb = m[6] * x + m[7] * y + m[8] * z;
        // TIFFmax(A,B) is (A > B ? A : B); TIFFmin(A,B) is (A < B ? A : B)
        let mx = |a: f32, b: f32| if a > b { a } else { b };
        let mn = |a: f32, b: f32| if a < b { a } else { b };
        yr = mx(yr, self.display.y0r);
        yg = mx(yg, self.display.y0g);
        yb = mx(yb, self.display.y0b);
        yr = mn(yr, self.display.ycr);
        yg = mn(yg, self.display.ycg);
        yb = mn(yb, self.display.ycb);
        let rint = |r: f32| -> u32 {
            if r > 0.0 {
                (r + 0.5f32) as u32
            } else {
                (r - 0.5f32) as i64 as u32
            }
        };
        let rng = self.range as usize;
        let mut i = ((yr - self.display.y0r) / self.rstep) as usize;
        i = i.min(rng);
        let r = rint(self.yr2r[i]);
        i = ((yg - self.display.y0g) / self.gstep) as usize;
        i = i.min(rng);
        let g = rint(self.yg2g[i]);
        i = ((yb - self.display.y0b) / self.bstep) as usize;
        i = i.min(rng);
        let b = rint(self.yb2b[i]);
        (r.min(self.display.vrwr), g.min(self.display.vrwg), b.min(self.display.vrwb))
    }
}
