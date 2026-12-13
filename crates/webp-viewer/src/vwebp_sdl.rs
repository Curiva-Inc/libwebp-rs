// Port of extras/vwebp_sdl.c.
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! `vwebp_sdl`: shows each file named on the command line in a window until `q` is released. The SDL layer is the
//! `show` callback (see `gui::show_image`).

use crate::webp_to_sdl::{webp_to_sdl_decode, SdlImage};
use webp_tools::util::read_file;
use webp_tools::{err, out, Ctx};

/// Shows one image and returns once the user asked to move on (C: `WebPToSDL` rendering + `ProcessEvents`).
pub type ShowFn<'f> = dyn FnMut(&mut Ctx, &SdlImage, &str) -> bool + 'f;

/// C: vwebp_sdl.c:main with SDL support. `program` is argv[0].
pub fn main_with(ctx: &mut Ctx, args: &[String], program: &str, show: &mut ShowFn<'_>) -> i32 {
    if args.is_empty() {
        err!(
            ctx,
            "Usage: {} [-h] image.webp [more_files.webp...]\n",
            program
        );
        return 1;
    }
    for file in args {
        if file == "-h" {
            out!(
                ctx,
                "Usage: {} [-h] image.webp [more_files.webp...]\n",
                program
            );
            return 0;
        }
        let Some(webp) = read_file(ctx, file) else {
            err!(ctx, "Error opening file: {}\n", file);
            return 1;
        };
        if webp.len() != webp.len() as i32 as usize {
            err!(ctx, "File too large.\n");
            return 1;
        }
        let Some(img) = webp_to_sdl_decode(ctx, &webp) else {
            err!(ctx, "Error decoding file {}\n", file);
            return 1;
        };
        if !show(ctx, &img, file) {
            return 1;
        }
    }
    0
}

/// C: vwebp_sdl.c:main when built without SDL (`WEBP_HAVE_SDL` undefined).
pub fn main_headless(ctx: &mut Ctx, program: &str) -> i32 {
    err!(ctx, "SDL support not enabled in {}.\n", program);
    0
}
