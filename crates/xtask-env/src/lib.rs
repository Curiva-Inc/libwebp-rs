//! Test-environment tooling of the repository, written in Rust (formerly shell and Python scripts):
//!
//! * [`mips`]: build / run the MIPS oracle (the original C under qemu-user) and the MIPS end-to-end check;
//! * [`viewer_oracle`] and `gui` (feature `x11`): the C oracles and the Xvfb window harness of the viewer;
//! * [`wic`]: the WIC-under-Wine differential run.
//!
//! Dev/test tooling only: nothing here is linked into the port. Run it with `cargo xtask-env <command>`.

pub mod common;
pub mod mips;
pub mod viewer_oracle;
pub mod wic;

#[cfg(feature = "x11")]
pub mod gui;

/// The window-layer tests of the viewer under Xvfb (needs the `x11` feature).
#[cfg(feature = "x11")]
pub use gui::run as test_viewer_gui;
