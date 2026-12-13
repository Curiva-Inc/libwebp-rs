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
