//! Differential test of the CIE L*a*b* -> XYZ -> RGB conversions of tif_color.c (2M random inputs).
use libtiff_oracle as _;
use rs_libtiff::color_api::CieLab;
use std::ffi::c_void;

extern "C" {
    fn TIFFCIELabToRGBInit(c: *mut c_void, display: *const c_void, ref_white: *mut f32) -> i32;
    fn TIFFCIELab16ToXYZ(c: *mut c_void, l: u32, a: i32, b: i32, x: *mut f32, y: *mut f32, z: *mut f32);
    fn TIFFXYZToRGB(c: *mut c_void, x: f32, y: f32, z: f32, r: *mut u32, g: *mut u32, b: *mut u32);
}

#[repr(C)]
struct Display {
    mat: [[f32; 3]; 3],
    ycr: f32, ycg: f32, ycb: f32,
    vrwr: u32, vrwg: u32, vrwb: u32,
    y0r: f32, y0g: f32, y0b: f32,
    gr: f32, gg: f32, gb: f32,
}

#[test]
fn cielab_conversions_match_c() {
    let d = Display { mat: [[3.2410, -1.5374, -0.4986], [-0.9692, 1.8760, 0.0416], [0.0556, -0.2040, 1.0570]],
        ycr: 100.0, ycg: 100.0, ycb: 100.0, vrwr: 255, vrwg: 255, vrwb: 255, y0r: 1.0, y0g: 1.0, y0b: 1.0, gr: 2.4, gg: 2.4, gb: 2.4 };
    let mut buf = vec![0u8; 64 * 1024];
    let mut rw = [96.4250f32 / (96.4250 + 100.0 + 82.468) * 100.0 / (100.0 / (96.4250 + 100.0 + 82.468)), 100.0, 82.0];
    let rs = CieLab::new(rw);
    unsafe { TIFFCIELabToRGBInit(buf.as_mut_ptr() as *mut c_void, &d as *const _ as *const c_void, rw.as_mut_ptr()); }
    let mut state = 12345u64;
    let mut bad = 0; let mut badxyz = 0;
    for _ in 0..2_000_000 {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let l = ((state >> 20) & 0xffff) as u32;
        let a = ((state >> 36) & 0xffff) as u16 as i16 as i32;
        let b = ((state >> 8) & 0xffff) as u16 as i16 as i32;
        let (mut x, mut y, mut z) = (0f32, 0f32, 0f32);
        unsafe { TIFFCIELab16ToXYZ(buf.as_mut_ptr() as *mut c_void, l, a, b, &mut x, &mut y, &mut z); }
        let (rx, ry, rz) = rs.lab16_to_xyz(l, a, b);
        if x.to_bits() != rx.to_bits() || y.to_bits() != ry.to_bits() || z.to_bits() != rz.to_bits() {
            badxyz += 1;
            if badxyz < 5 { eprintln!("xyz differ l={l} a={a} b={b}: C {x} {y} {z} rs {rx} {ry} {rz}"); }
        }
        let (mut r, mut g, mut bb) = (0u32, 0u32, 0u32);
        unsafe { TIFFXYZToRGB(buf.as_mut_ptr() as *mut c_void, x, y, z, &mut r, &mut g, &mut bb); }
        let (r2, g2, b2) = rs.xyz_to_rgb(x, y, z);
        if (r, g, bb) != (r2, g2, b2) {
            bad += 1;
            if bad < 5 { eprintln!("rgb differ xyz={x} {y} {z}: C {r} {g} {bb} rs {r2} {g2} {b2}"); }
        }
    }
    eprintln!("CIELab: 2000000 inputs, xyz mismatches {badxyz}, rgb mismatches {bad}");
    assert_eq!((badxyz, bad), (0, 0));
}
