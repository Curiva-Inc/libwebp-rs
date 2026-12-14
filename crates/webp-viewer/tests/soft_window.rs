// Headless smoke tests of the software window model (SoftGl) driven by the viewer core, and of the vwebp_sdl /
// webp_to_sdl helpers. There is no display on the build host: the `gui` layer itself is only compile-checked.
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
use webp::dec::webp::decode_rgba;
use webp_difftest::corpus;
use webp_tools::Ctx;
use webp_viewer::gl::{Gl, SoftGl};
use webp_viewer::vwebp::main_with;
use webp_viewer::vwebp_sdl;
use webp_viewer::webp_to_sdl::webp_to_sdl_decode;

fn render_still(path: &str, extra: &[&str]) -> (Vec<u32>, i32, i32) {
    let mut args = vec![path.to_string()];
    args.extend(extra.iter().map(|s| s.to_string()));
    let mut ctx = Ctx::new(b"");
    let mut gl = SoftGl::new(1920, 1080);
    let code = main_with(&mut ctx, &args, &mut |_ctx, v, name| {
        v.start_display(&mut gl, name);
        let (w, h) = (gl.width, gl.height);
        v.handle_reshape(&mut gl, w, h);
        v.handle_display(&mut gl);
        0
    });
    assert_eq!(code, 0);
    assert_eq!(gl.presented, 1);
    (gl.fb.clone(), gl.width, gl.height)
}

#[test]
fn soft_window_composites_a_still_over_the_checkerboard() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("vwebp-soft");
    std::fs::create_dir_all(&dir).unwrap();
    let mut checked_alpha = 0;
    let mut cases = 0;
    for (i, (_name, data)) in corpus(53).iter().enumerate().take(40) {
        let p = dir.join(format!("s{i}.webp"));
        std::fs::write(&p, data).unwrap();
        let img = decode_rgba(data).expect("corpus decodes");
        let (fb, w, h) = render_still(p.to_str().unwrap(), &[]);
        assert_eq!((w, h), (img.width, img.height));
        for y in 0..h {
            for x in 0..w {
                let px = &img.data[(y * img.stride + x * 4) as usize..][..4];
                let (bx, by) = (x & !7, y & !7); // 8x8 squares drawn from their top-left corner
                let checker = 128 + 64 * (((bx + by) & 8) == 0) as i32;
                let got = fb[(y * w + x) as usize];
                let chan = |s: u8, shift: u32| {
                    let e =
                        (s as i32 * px[3] as i32 + checker * (255 - px[3] as i32)) as f64 / 255.0;
                    let g = ((got >> shift) & 0xff) as i32;
                    assert!(
                        (g as f64 - e).abs() <= 1.0,
                        "pixel ({x},{y}) channel {shift}: got {g}, expected {e} (a={})",
                        px[3]
                    );
                };
                chan(px[0], 16);
                chan(px[1], 8);
                chan(px[2], 0);
                if px[3] != 255 {
                    checked_alpha += 1;
                }
            }
        }
        cases += 1;
    }
    println!(
        "soft window stills: {cases} images composited, {checked_alpha} non-opaque pixels checked"
    );
    assert!(checked_alpha > 100);
}

#[test]
fn soft_window_scales_to_a_resized_viewport_and_draws_bg_color() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("vwebp-soft");
    std::fs::create_dir_all(&dir).unwrap();
    let (_, data) = &corpus(53)[3];
    let p = dir.join("scale.webp");
    std::fs::write(&p, data).unwrap();
    let path = p.to_str().unwrap().to_string();
    let mut ctx = Ctx::new(b"");
    let mut gl = SoftGl::new(1920, 1080);
    main_with(
        &mut ctx,
        &[path, "-usebgcolor".into()],
        &mut |_c, v, name| {
            v.start_display(&mut gl, name);
            v.handle_reshape(&mut gl, 2 * v.canvas_width, 2 * v.canvas_height);
            v.handle_display(&mut gl);
            0
        },
    );
    assert_eq!((gl.width, gl.height), (gl.viewport()[2], gl.viewport()[3]));
    assert_eq!(gl.fb.len(), (gl.width * gl.height) as usize);
    assert!(gl.fb.iter().any(|&p| p != 0));
}

#[test]
fn window_creation_downscales_to_the_screen() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("vwebp-soft");
    std::fs::create_dir_all(&dir).unwrap();
    let (_, data) = &corpus(53)[0];
    let p = dir.join("down.webp");
    std::fs::write(&p, data).unwrap();
    let mut ctx = Ctx::new(b"");
    let mut gl = SoftGl::new(16, 16);
    main_with(
        &mut ctx,
        &[p.to_str().unwrap().into()],
        &mut |_c, v, name| {
            v.start_display(&mut gl, name);
            assert!(gl.width <= 16 && gl.height <= 16);
            assert!(gl.title.ends_with(" - WebP viewer"));
            0
        },
    );
}

#[test]
fn vwebp_sdl_matches_the_c_source_literals() {
    let c = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../oracle/libwebp/extras/vwebp_sdl.c"
    ))
    .unwrap();
    for lit in [
        "Usage: %s [-h] image.webp [more_files.webp...]\\n",
        "Error opening file: %s\\n",
        "File too large.\\n",
        "Error decoding file %s\\n",
        "SDL support not enabled in %s.\\n",
    ] {
        assert!(c.contains(lit), "{lit}");
    }
    let mut ctx = Ctx::new(b"");
    assert_eq!(
        vwebp_sdl::main_with(&mut ctx, &[], "vwebp_sdl", &mut |_, _, _| true),
        1
    );
    assert_eq!(
        String::from_utf8_lossy(&ctx.stderr),
        "Usage: vwebp_sdl [-h] image.webp [more_files.webp...]\n"
    );
    let mut ctx = Ctx::new(b"");
    assert_eq!(
        vwebp_sdl::main_with(&mut ctx, &["-h".into()], "vwebp_sdl", &mut |_, _, _| true),
        0
    );
    assert_eq!(
        String::from_utf8_lossy(&ctx.stdout),
        "Usage: vwebp_sdl [-h] image.webp [more_files.webp...]\n"
    );
    let mut ctx = Ctx::new(b"");
    assert_eq!(vwebp_sdl::main_headless(&mut ctx, "vwebp_sdl"), 0);
    assert_eq!(
        String::from_utf8_lossy(&ctx.stderr),
        "SDL support not enabled in vwebp_sdl.\n"
    );
    // files: shown once each, decode failure and missing file are errors
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("vwebp-soft");
    let (_, data) = &corpus(53)[1];
    let good = dir.join("sdl-good.webp");
    std::fs::write(&good, data).unwrap();
    let bad = dir.join("sdl-bad.webp");
    std::fs::write(&bad, b"nope nope nope nope").unwrap();
    let mut shown = 0;
    let mut ctx = Ctx::new(b"");
    let code = vwebp_sdl::main_with(
        &mut ctx,
        &[good.to_str().unwrap().into(), good.to_str().unwrap().into()],
        "p",
        &mut |_, img, _| {
            assert_eq!(img.rgba.len(), (img.width * img.height * 4) as usize);
            shown += 1;
            true
        },
    );
    assert_eq!((code, shown), (0, 2));
    let mut ctx = Ctx::new(b"");
    assert_eq!(
        vwebp_sdl::main_with(
            &mut ctx,
            &[bad.to_str().unwrap().into()],
            "p",
            &mut |_, _, _| true
        ),
        1
    );
    assert!(String::from_utf8_lossy(&ctx.stderr).contains("Error decoding file"));
    assert!(webp_to_sdl_decode(&mut Ctx::new(b""), b"short").is_none());
}

// ---- overlay font and blending -------------------------------------------------------------------------------

/// The glyph table is generated from freeglut's source; check the whole table against that source when it has been
/// fetched (cargo xtask fetch-freeglut), by parsing the C array initialisers independently of the generator.
#[test]
fn font_table_matches_freeglut_source() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../third_party/freeglut/src/fg_font_data.c");
    let Ok(src) = std::fs::read_to_string(&path) else {
        eprintln!("SKIPPED font_table_matches_freeglut_source: run `cargo xtask fetch-freeglut`");
        assert!(std::env::var("REQUIRE_GUI_TESTS").is_err());
        return;
    };
    let mut seen = 0;
    for line in src.lines() {
        let Some(rest) = line.strip_prefix("static const GLubyte Fixed9x15_Character_") else {
            continue;
        };
        let (idx, rest) = rest.split_once("[]").unwrap();
        let body = rest.split_once('{').unwrap().1.split_once('}').unwrap().0;
        let vals: Vec<u8> = body.split(',').map(|v| v.trim().parse().unwrap()).collect();
        assert_eq!(
            vals.as_slice(),
            &webp_viewer::font::GLYPHS[idx.parse::<usize>().unwrap()][..]
        );
        seen += 1;
    }
    assert_eq!(seen, 256);
    assert_eq!(webp_viewer::font::HEIGHT, 16);
    assert_eq!(webp_viewer::font::text_width("Dimension:"), 90);
}

/// `-info` draws the overlay into the window: magenta (0.9, 0, 0.9) pixels, one per set glyph bit, nothing outside
/// the text rows, and the same picture without the overlay when it is switched off again.
#[test]
fn info_overlay_is_drawn_into_the_window() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("vwebp-soft");
    std::fs::create_dir_all(&dir).unwrap();
    // A window tall enough that the three text lines (10% of the height apart) do not overlap: >= 160 rows.
    let corpus = corpus(53);
    let (_, data) = corpus
        .iter()
        .find(|(_, d)| decode_rgba(d).is_some_and(|i| i.height >= 200 && i.width >= 200))
        .expect("a corpus image of at least 200x200");
    let p = dir.join("info.webp");
    std::fs::write(&p, data).unwrap();
    let path = p.to_str().unwrap().to_string();
    let mut ctx = Ctx::new(b"");
    let mut gl = SoftGl::new(1920, 1080);
    let mut frames: Vec<Vec<u32>> = Vec::new();
    main_with(
        &mut ctx,
        std::slice::from_ref(&path),
        &mut |ctx, v, name| {
            v.start_display(&mut gl, name);
            let (w, h) = (gl.width, gl.height);
            v.handle_reshape(&mut gl, w, h);
            v.handle_display(&mut gl);
            frames.push(gl.fb.clone());
            v.handle_key(ctx, b'i');
            v.handle_display(&mut gl);
            frames.push(gl.fb.clone());
            v.handle_key(ctx, b'i');
            v.handle_display(&mut gl);
            frames.push(gl.fb.clone());
            0
        },
    );
    assert_eq!(frames[0], frames[2]);
    assert_ne!(frames[0], frames[1]);
    let magenta = (230u32 << 16) | 230;
    let (w, h) = (gl.width as usize, gl.height as usize);
    // Every pixel that differs is magenta, and those pixels lie in the top quarter.
    let mut changed = 0;
    for (i, (a, b)) in frames[0].iter().zip(&frames[1]).enumerate() {
        if a != b {
            assert_eq!(*b, magenta);
            assert!(i / w < h / 4, "overlay pixel in row {}", i / w);
            changed += 1;
        }
    }
    let magenta_total = frames[1].iter().filter(|&&p| p == magenta).count();
    assert!(changed > 0 && magenta_total >= changed);
    // The text lines do not overlap, so every set glyph bit of a line that fits in the window is one changed pixel.
    let bits = |s: &str| -> usize {
        s.bytes()
            .map(|b| {
                webp_viewer::font::GLYPHS[b as usize][1..]
                    .iter()
                    .map(|x| x.count_ones() as usize)
                    .sum::<usize>()
            })
            .sum()
    };
    // The file-name line may be wider than the window (it is clipped): count the "Dimension:" line only.
    let (iw, ih) = (gl.width, gl.height);
    let want = bits(&format!("Dimension:{iw} x {ih}"));
    assert!(
        changed >= want,
        "{changed} changed pixels, {want} glyph bits in the dimension line"
    );
}

/// Source-over blending is done in 8-bit fixed point like Mesa's llvmpipe: `div255(s * a) + div255(d * (255 - a))`.
#[test]
fn blending_uses_the_fixed_point_formula() {
    let div255 = |x: u32| (x + (x >> 8) + 128) >> 8;
    let mut gl = SoftGl::new(64, 64);
    gl.create_window(8, 8, "t");
    for dst in [0u8, 128, 192, 255] {
        for a in (0..=255u32).step_by(5).chain([1, 2, 254, 255]) {
            for s in [0u8, 1, 77, 128, 200, 254, 255] {
                gl.clear();
                gl.checker_rect(-100, -100, 100, 100, dst);
                gl.set_row_length(1);
                gl.pixel_zoom(1.0, -1.0);
                gl.raster_pos(-1.0, 1.0);
                gl.draw_pixels(1, 1, &[s, s, s, a as u8]);
                let want = div255(u32::from(s) * a) + div255(u32::from(dst) * (255 - a));
                let got = gl.fb[0] & 0xff;
                assert_eq!(got, want.min(255), "s={s} a={a} dst={dst}");
            }
        }
    }
}
