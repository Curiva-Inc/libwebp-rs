// Software-window layer for vwebp / vwebp_sdl (replaces the C's OpenGL/GLUT and SDL2 calls).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! Window layer built on `minifb` (a software-rendered window; a third-party dependency of this crate only, behind
//! the `gui` feature), compiled with `--features gui`. Exercised under Xvfb by `cargo xtask-env test-viewer-gui` (`crates/xtask-env/src/gui`).
//!
//! DEVIATIONS from the C: the screen size comes from Xlib on X11 (`x11-dl`) and is assumed to be 1920x1080 elsewhere
//! (minifb cannot query it); minifb draws the frame buffer itself, so there is no GLUT/OpenGL (the `SoftGl` model
//! stands in for it); the SDL `linear` render-scale hint is not applied (the SDL window is not resizable, as in the
//! C, so nothing is ever scaled).

use crate::gl::SoftGl;
use crate::vwebp::{Effect, Viewer};
use crate::webp_to_sdl::SdlImage;
use minifb::{InputCallback, Key, Window, WindowOptions};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};
use webp_tools::{err, Ctx};

/// `glutGet(GLUT_SCREEN_WIDTH / GLUT_SCREEN_HEIGHT)`.
#[cfg(all(unix, not(target_os = "macos")))]
#[allow(unsafe_code)]
fn screen_size() -> Option<(i32, i32)> {
    let xlib = x11_dl::xlib::Xlib::open().ok()?;
    // SAFETY: the function pointers come from a successfully opened libX11; the display pointer is checked for
    // null before use and closed exactly once; no pointer escapes this block.
    unsafe {
        let dpy = (xlib.XOpenDisplay)(std::ptr::null());
        if dpy.is_null() {
            return None;
        }
        let screen = (xlib.XDefaultScreen)(dpy);
        let size = (
            (xlib.XDisplayWidth)(dpy, screen),
            (xlib.XDisplayHeight)(dpy, screen),
        );
        (xlib.XCloseDisplay)(dpy);
        Some(size)
    }
}

#[cfg(not(all(unix, not(target_os = "macos"))))]
fn screen_size() -> Option<(i32, i32)> {
    None
}

/// Characters typed into the window, as `glutKeyboardFunc` receives them (the layout's character, so `Q` and `q`
/// are different keys and a key press shorter than one frame is not lost).
struct CharQueue(Rc<RefCell<Vec<u32>>>);

impl InputCallback for CharQueue {
    fn add_char(&mut self, c: u32) {
        self.0.borrow_mut().push(c);
    }
}

/// The event loop standing in for `glutMainLoop`; pass it to [`crate::vwebp::main_with`].
pub fn run_window(ctx: &mut Ctx, v: &mut Viewer<'_>, filename: &str) -> i32 {
    let (screen_w, screen_h) = screen_size().unwrap_or((1920, 1080));
    let mut gl = SoftGl::new(screen_w, screen_h);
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
    let typed = Rc::new(RefCell::new(Vec::new()));
    window.set_input_callback(Box::new(CharQueue(typed.clone())));
    while window.is_open() {
        // Escape is also reported through the key state (the character callback may not see it).
        let escape = window.is_key_pressed(Key::Escape, minifb::KeyRepeat::No);
        for c in std::mem::take(&mut *typed.borrow_mut()) {
            // glutKeyboardFunc delivers ASCII characters only.
            if c < 128 {
                v.handle_key(ctx, c as u8);
            }
        }
        if escape {
            v.handle_key(ctx, 27);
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
            v.handle_display(&mut gl);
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
    // SDL_CreateWindowAndRenderer(width, height, 0, ...): a fixed-size window.
    let opts = WindowOptions {
        resize: false,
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
    let typed = Rc::new(RefCell::new(Vec::new()));
    window.set_input_callback(Box::new(CharQueue(typed.clone())));
    // The SDL texture is ABGR8888 without blending: alpha is ignored.
    let buf: Vec<u32> = img
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| ((p[0] as u32) << 16) | ((p[1] as u32) << 8) | p[2] as u32)
        .collect();
    let mut q_down = false;
    while window.is_open() {
        // SDL_KEYUP of SDLK_q (the key, whatever the shift state). A tap shorter than a frame is seen through the
        // character callback and counts as released as soon as the key is up.
        if !typed
            .borrow_mut()
            .drain(..)
            .all(|c| c != 'q' as u32 && c != 'Q' as u32)
        {
            q_down = true;
        }
        if window.is_key_down(Key::Q) {
            q_down = true;
        } else if q_down {
            break;
        }
        if window.update_with_buffer(&buf, w, h).is_err() {
            break;
        }
    }
    true
}
