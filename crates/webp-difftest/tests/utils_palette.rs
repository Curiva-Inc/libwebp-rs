//! Differential tests: `webp::utils::palette` against the original C `palette.c` (through the flat shims in
//! crates/webp-oracle/c/shim_utils_palette.c).
use webp::utils::palette::{
    get_color_palette, palette_sort, prepare_map_to_palette, search_color_no_idx, PaletteImage,
    PaletteSorting,
};
use webp_difftest::Rng;
use webp_oracle as _;

extern "C" {
    fn shim_search_color(sorted: *const u32, color: u32, n: i32) -> i32;
    fn shim_prepare_map(palette: *const u32, n: u32, sorted: *mut u32, idx_map: *mut u32);
    fn shim_get_color_palette(
        argb: *const u32,
        stride: i32,
        w: i32,
        h: i32,
        with_palette: i32,
        out: *mut u32,
    ) -> i32;
    fn shim_webp_get_color_palette(
        argb: *const u32,
        stride: i32,
        w: i32,
        h: i32,
        with_palette: i32,
        out: *mut u32,
    ) -> i32;
    fn shim_palette_sort(
        method: i32,
        argb: *const u32,
        stride: i32,
        w: i32,
        h: i32,
        sorted: *const u32,
        n: u32,
        out: *mut u32,
    ) -> i32;
}

struct Pic {
    argb: Vec<u32>,
    stride: i32,
    w: i32,
    h: i32,
}

impl Pic {
    fn img(&self) -> PaletteImage<'_> {
        PaletteImage {
            argb: &self.argb,
            argb_stride: self.stride,
            width: self.w,
            height: self.h,
        }
    }
}

/// A picture over `ncolors` distinct colors (all of them occur when the picture is large enough), with the
/// stride padded by junk pixels that must be ignored.
fn make_pic(rng: &mut Rng, ncolors: usize, w: i32, h: i32, kind: u32) -> Pic {
    let mut pal: Vec<u32> = Vec::new();
    while pal.len() < ncolors {
        let c = match rng.range(4) {
            0 => rng.next() as u32,
            1 => (rng.range(256) << 24) | 0x00ff_ffff,
            2 => {
                0xff00_0000
                    | ((rng.range(8) * 0x20) << 16)
                    | (rng.range(8) * 0x20) << 8
                    | rng.range(8) * 0x20
            }
            _ => (rng.next() as u32) & 0xff00_00ff,
        };
        if !pal.contains(&c) {
            pal.push(c);
        }
    }
    let stride = w + rng.range(5) as i32;
    let mut argb = vec![0u32; (stride * h) as usize];
    for y in 0..h {
        for x in 0..stride {
            let v = if x >= w {
                rng.next() as u32 // padding junk, must not be read
            } else {
                let idx = match kind {
                    0 => rng.range(ncolors as u32) as usize,
                    1 => ((x + y * w) as usize) % ncolors, // cyclic scan: ordered neighbours
                    2 => ((x / 3 + y / 2) as usize * 7) % ncolors, // blocky
                    _ => {
                        // mostly runs with occasional jumps
                        let base = ((x / 4 + y) as usize) % ncolors;
                        if rng.range(8) == 0 {
                            rng.range(ncolors as u32) as usize
                        } else {
                            base
                        }
                    }
                };
                pal[idx]
            };
            argb[(y * stride + x) as usize] = v;
        }
    }
    Pic { argb, stride, w, h }
}

fn c_get_palette(p: &Pic, with: bool) -> (i32, Vec<u32>) {
    let mut out = vec![0xdeadbeefu32; 256];
    let n = unsafe {
        shim_get_color_palette(
            p.argb.as_ptr(),
            p.stride,
            p.w,
            p.h,
            with as i32,
            out.as_mut_ptr(),
        )
    };
    let n2 = unsafe {
        shim_webp_get_color_palette(
            p.argb.as_ptr(),
            p.stride,
            p.w,
            p.h,
            with as i32,
            vec![0u32; 256].as_mut_ptr(),
        )
    };
    assert_eq!(n, n2);
    (n, out)
}

fn rust_get_palette(p: &Pic, with: bool) -> (i32, Vec<u32>) {
    let mut out = vec![0xdeadbeefu32; 256];
    let n = get_color_palette(&p.img(), if with { Some(&mut out) } else { None });
    let n2 = webp::utils::misc::webp_get_color_palette(&p.img(), None);
    assert_eq!(
        n2,
        if with {
            get_color_palette(&p.img(), None)
        } else {
            n
        }
    );
    (n, out)
}

#[test]
fn utils_palette_get_color_palette() {
    let mut rng = Rng(0x70616c);
    let mut cases = 0;
    let (mut over, mut under) = (0, 0);
    for case in 0..800 {
        let ncolors = match case % 6 {
            0 => 1,
            1 => 2 + rng.range(10) as usize,
            2 => 200 + rng.range(56) as usize,
            3 => 256,
            4 => 257 + rng.range(40) as usize,
            _ => 1 + rng.range(300) as usize,
        };
        let (w, h) = if ncolors > 200 {
            (20 + rng.range(40) as i32, 20 + rng.range(40) as i32)
        } else {
            (1 + rng.range(40) as i32, 1 + rng.range(40) as i32)
        };
        let kind = rng.range(4);
        let pic = make_pic(&mut rng, ncolors, w, h, kind);
        for with in [true, false] {
            let c = c_get_palette(&pic, with);
            let r = rust_get_palette(&pic, with);
            assert_eq!(c, r, "GetColorPalette mismatch case {case} ncolors {ncolors} {w}x{h} with_palette {with}");
            cases += 1;
            if c.0 > 256 {
                over += 1
            } else {
                under += 1
            }
        }
    }
    // exact boundary: exactly 256 and exactly 257 distinct colors in a 17x16 picture
    for ncol in [255usize, 256, 257] {
        let argb: Vec<u32> = (0..ncol as u32)
            .map(|i| i.wrapping_mul(0x01010101) ^ 0xff000000)
            .collect();
        let pic = Pic {
            argb: argb.clone(),
            stride: ncol as i32,
            w: ncol as i32,
            h: 1,
        };
        assert_eq!(c_get_palette(&pic, true), rust_get_palette(&pic, true));
        cases += 1;
    }
    assert!(over > 20 && under > 300, "over {over} under {under}");
    println!("utils_palette_get_color_palette: {cases} differential cases ({over} over-256, {under} palettes) matched");
}

#[test]
fn utils_palette_prepare_map_and_search() {
    let mut rng = Rng(0x6d6170);
    let mut cases = 0;
    for case in 0..800 {
        let n = match case % 4 {
            0 => 1,
            1 => 2 + rng.range(8) as usize,
            _ => 1 + rng.range(256) as usize,
        };
        let mut pal: Vec<u32> = Vec::new();
        while pal.len() < n {
            let c = match rng.range(3) {
                0 => rng.next() as u32,
                1 => rng.range(300),
                _ => 0xffff_ffff - rng.range(300),
            };
            if !pal.contains(&c) {
                pal.push(c);
            }
        }
        let (mut cs, mut ci) = (vec![0u32; n], vec![0u32; n]);
        unsafe { shim_prepare_map(pal.as_ptr(), n as u32, cs.as_mut_ptr(), ci.as_mut_ptr()) };
        let (mut rs, mut ri) = (vec![0u32; n], vec![0u32; n]);
        prepare_map_to_palette(&pal, n as u32, &mut rs, &mut ri);
        assert_eq!(
            (cs.clone(), ci),
            (rs.clone(), ri),
            "PrepareMapToPalette n={n}"
        );
        cases += 1;
        for &c in &cs {
            assert_eq!(
                unsafe { shim_search_color(cs.as_ptr(), c, n as i32) },
                search_color_no_idx(&cs, c, n as i32)
            );
            cases += 1;
        }
    }
    println!("utils_palette_prepare_map_and_search: {cases} differential cases matched");
}

fn c_sort(method: i32, p: &Pic, sorted: &[u32]) -> (i32, Vec<u32>) {
    let mut out = vec![0xabcd_ef01u32; sorted.len()];
    let ok = unsafe {
        shim_palette_sort(
            method,
            p.argb.as_ptr(),
            p.stride,
            p.w,
            p.h,
            sorted.as_ptr(),
            sorted.len() as u32,
            out.as_mut_ptr(),
        )
    };
    (ok, out)
}

fn rust_sort(method: i32, p: &Pic, sorted: &[u32]) -> (i32, Vec<u32>) {
    let m = match method {
        0 => PaletteSorting::SortedDefault,
        1 => PaletteSorting::MinimizeDelta,
        2 => PaletteSorting::ModifiedZeng,
        3 => PaletteSorting::MinLAFromZeng,
        4 => PaletteSorting::MinLAFromDelta,
        _ => unreachable!(),
    };
    let mut out = vec![0xabcd_ef01u32; sorted.len()];
    let ok = palette_sort(m, &p.img(), sorted, sorted.len() as u32, &mut out);
    (ok as i32, out)
}

#[test]
fn utils_palette_sort_random() {
    let mut rng = Rng(0x736f7274);
    let mut cases = 0;
    let mut changed = [0usize; 5];
    let mut minla_refined = 0usize;
    let mut zeng: Vec<u32> = Vec::new();
    for case in 0..500 {
        let ncolors = match case % 7 {
            0 => 1,
            1 => 2,
            2 => 3 + rng.range(14) as usize,
            3 => 17 + rng.range(3) as usize, // around the ">17" rule
            4 => 18 + rng.range(60) as usize,
            5 => 256,
            _ => 1 + rng.range(256) as usize,
        };
        // MinLA is O(n^2) per move: keep most pictures small, a few big.
        let (w, h) = if ncolors > 64 {
            (30 + rng.range(30) as i32, 10 + rng.range(10) as i32)
        } else {
            (1 + rng.range(60) as i32, 1 + rng.range(40) as i32)
        };
        let kind = rng.range(4);
        let pic = make_pic(&mut rng, ncolors, w, h, kind);
        let (n, mut sorted) = c_get_palette(&pic, true);
        if n > 256 || n <= 0 {
            continue;
        }
        sorted.truncate(n as usize);
        // a palette that contains 0 exercises the "0 last" rules
        for method in 0..5 {
            let c = c_sort(method, &pic, &sorted);
            let r = rust_sort(method, &pic, &sorted);
            assert_eq!(
                c, r,
                "PaletteSort mismatch: case {case}, method {method}, {n} colors, {w}x{h}"
            );
            if method == 2 {
                zeng = c.1.clone();
            }
            if method == 3 && c.1 != zeng {
                minla_refined += 1;
            }
            if c.1 != sorted {
                changed[method as usize] += 1;
            }
            cases += 1;
        }
    }
    assert!(
        minla_refined > 20,
        "MinLA never moved a color: {minla_refined}"
    );
    assert!(
        changed[1] > 20 && changed[2] > 100 && changed[3] > 100 && changed[4] > 20,
        "{changed:?}"
    );
    println!("utils_palette_sort_random: {cases} differential cases (reordered by method 0..4: {changed:?}, MinLA refined Zeng in {minla_refined}) matched");
}

#[test]
fn utils_palette_sort_edge_cases() {
    let mut cases = 0;
    let mut rng = Rng(5);
    // zero in the palette with >17 colors (moved last), monotonic palettes (gray ramps), single-color pictures
    let mk = |colors: Vec<u32>, w: i32, h: i32, rng: &mut Rng| {
        let n = colors.len();
        let stride = w + 1;
        let argb: Vec<u32> = (0..(stride * h) as usize)
            .map(|i| colors[(i * 7 + rng.range(3) as usize) % n])
            .collect();
        let pic = Pic { argb, stride, w, h };
        let (cnt, mut sorted) = c_get_palette(&pic, true);
        sorted.truncate(cnt as usize);
        (pic, sorted)
    };
    let gray: Vec<u32> = (0..40u32)
        .map(|i| 0xff00_0000 | (i * 6) * 0x01_0101)
        .collect();
    let with_zero: Vec<u32> = std::iter::once(0)
        .chain((1..30u32).map(|i| 0xff00_0000 | i * 0x03_0507))
        .collect();
    let alpha_ramp: Vec<u32> = (0..64u32).map(|i| ((i * 4) << 24) | 0x0010_2030).collect();
    let single = vec![0x1234_5678u32];
    let two = vec![0, 0xffff_ffff];
    for colors in [gray, with_zero, alpha_ramp, single, two] {
        for &(w, h) in &[(1, 1), (5, 9), (40, 3)] {
            let (pic, sorted) = mk(colors.clone(), w, h, &mut rng);
            if sorted.is_empty() {
                continue;
            }
            for method in 0..5 {
                assert_eq!(
                    c_sort(method, &pic, &sorted),
                    rust_sort(method, &pic, &sorted),
                    "edge method {method} {w}x{h} n={}",
                    sorted.len()
                );
                cases += 1;
            }
        }
    }
    // The failing allocation rule: CoOccurrenceBuild needs 2*width entries, so a zero-width picture fails
    // for the methods that build the matrix (methods 2,3,4) and succeeds for 0,1.
    let sorted = vec![1u32, 2, 3];
    let pic = Pic {
        argb: vec![1, 2, 3],
        stride: 3,
        w: 0,
        h: 1,
    };
    for method in 0..5 {
        assert_eq!(
            c_sort(method, &pic, &sorted),
            rust_sort(method, &pic, &sorted),
            "zero-width method {method}"
        );
        cases += 1;
    }
    println!("utils_palette_sort_edge_cases: {cases} differential cases matched");
}
