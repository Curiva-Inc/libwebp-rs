// Software-window layer for vwebp / vwebp_sdl (replaces the C's OpenGL/GLUT and SDL2 calls).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! Window layer built on `minifb` (a pure-Rust software-rendered window), compiled with the `gui` feature.
//! UNVERIFIED beyond compiling: it needs a display, which the build host does not have.
//!
//! DEVIATIONS from the C: no GLUT bitmap font (the `print_info` overlay text goes into the window title); the
//! screen size is assumed to be 1920x1080 (minifb cannot query it); the SDL `linear` render-scale hint is not
//! applied (nearest-neighbour stretch).

use crate::gl::SoftGl;
use crate::vwebp::{Effect, Viewer};
use crate::webp_to_sdl::SdlImage;
use minifb::{Key, KeyRepeat, Window, WindowOptions};
use std::time::{Duration, Instant};
use webp_tools::{err, Ctx};

/// The event loop standing in for `glutMainLoop`; pass it to [`crate::vwebp::main_with`].
pub fn run_window(ctx: &mut Ctx, v: &mut Viewer<'_>, filename: &str) -> i32 {
    let mut gl = SoftGl::new(1920, 1080);
    v.start_display(&mut gl, filename);
    let (w, h) = (gl.width.max(1) as usize, gl.height.max(1) as usize);
    let opts = WindowOptions {
        resize: true,
        ..WindowOptions::default()
    };
    let mut window = match Window::new(&gl.title, w, h, opts) {
        Ok(win) => win,
        Err(e) => {
            err!(ctx, "Unable to create window: {}\n", e);
            return 1;
        }
    };
    window.set_target_fps(60);
    let mut timers: Vec<(Instant, u64, i32)> = Vec::new();
    let mut seq = 0u64;
    if v.has_animation {
        v.effects.push(Effect::Timer { ms: 0, what: 0 });
    }
    v.handle_reshape(&mut gl, w as i32, h as i32);
    let mut redisplay = true;
    let keys = [
        (Key::C, b'c'),
        (Key::B, b'b'),
        (Key::I, b'i'),
        (Key::D, b'd'),
        (Key::Q, b'q'),
        (Key::Escape, 27u8),
    ];
    while window.is_open() {
        for (k, ascii) in keys {
            if window.is_key_pressed(k, KeyRepeat::No) {
                v.handle_key(ctx, ascii);
            }
        }
        let (nw, nh) = window.get_size();
        if (nw as i32, nh as i32) != (gl.width, gl.height) && nw > 0 && nh > 0 {
            v.handle_reshape(&mut gl, nw as i32, nh as i32);
            redisplay = true;
        }
        let now = Instant::now();
        while let Some(i) = timers.iter().position(|t| t.0 <= now) {
            let (_, _, what) = timers.remove(i);
            v.decode_callback(ctx, what);
        }
        for e in std::mem::take(&mut v.effects) {
            match e {
                Effect::PostRedisplay => redisplay = true,
                Effect::Timer { ms, what } => {
                    timers.push((Instant::now() + Duration::from_millis(ms as u64), seq, what));
                    seq += 1;
                }
                Effect::Quit => return 0,
            }
        }
        if redisplay {
            redisplay = false;
            gl.overlay.clear();
            v.handle_display(&mut gl);
            let mut title = gl.title.clone();
            for l in &gl.overlay {
                title.push_str("  |  ");
                title.push_str(l);
            }
            window.set_title(&title);
        }
        if window
            .update_with_buffer(&gl.fb, gl.width as usize, gl.height as usize)
            .is_err()
        {
            return 1;
        }
    }
    0
}

/// `vwebp_sdl`'s window: shows `img` until `q` is released or the window is closed (C: `ProcessEvents`).
pub fn show_image(ctx: &mut Ctx, img: &SdlImage, title: &str) -> bool {
    let (w, h) = (img.width as usize, img.height as usize);
    let opts = WindowOptions {
        resize: true,
        ..WindowOptions::default()
    };
    let mut window = match Window::new(title, w, h, opts) {
        Ok(win) => win,
        Err(_) => {
            err!(ctx, "Unable to create window or renderer!\n");
            return false;
        }
    };
    window.set_target_fps(30);
    // The SDL texture is ABGR8888 without blending: alpha is ignored.
    let buf: Vec<u32> = img
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| ((p[0] as u32) << 16) | ((p[1] as u32) << 8) | p[2] as u32)
        .collect();
    while window.is_open() {
        if window.is_key_released(Key::Q) {
            break;
        }
        if window.update_with_buffer(&buf, w, h).is_err() {
            break;
        }
    }
    true
}
