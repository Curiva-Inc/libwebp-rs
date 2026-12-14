// The overlay font of vwebp: freeglut's GLUT_BITMAP_9_BY_15.
// Glyph data: Copyright (c) 1999-2000 Pawel W. Olszta, MIT licence (LICENSE.freeglut).
//! `GLUT_BITMAP_9_BY_15` as used by `examples/vwebp.c:PrintString` (the pinned source calls it for the `-info`
//! overlay). The table in `font_data.rs` is generated from freeglut's `src/fg_font_data.c`
//! (see `cargo xtask gen-font-9x15`); [`text_width`] is `glutBitmapLength`.

pub use crate::font_data::{GLYPHS, HEIGHT, XORIG, YORIG};

/// Advance in pixels of `text` (sum of the glyph advances; byte 0 has no glyph).
pub fn text_width(text: &str) -> i32 {
    text.bytes()
        .filter(|&b| b != 0)
        .map(|b| i32::from(GLYPHS[b as usize][0]))
        .sum()
}
