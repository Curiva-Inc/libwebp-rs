// Port of examples/vwebp.c and extras/{extras,vwebp_sdl,webp_to_sdl}.c.
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! Rust port of the `vwebp` viewer and of the `extras/` helpers it ships with. The viewer is split in a headless
//! core ([`vwebp`], [`gl`]) and an optional software-window layer (`gui`, behind the `gui` cargo feature).
#![forbid(unsafe_code)]

pub mod extras;
pub mod gl;
#[cfg(feature = "gui")]
pub mod gui;
pub mod risk_table;
pub mod vwebp;
pub mod vwebp_sdl;
pub mod webp_to_sdl;
