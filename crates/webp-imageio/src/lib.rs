//! Port of libwebp's `imageio/` layer (image readers and writers) and the `examples/example_util` helpers used
//! by the CLI tools. Module names mirror the C file names.
// `unsafe` is only allowed in the oracle glue and in the Windows-only WIC modules (COM FFI).
#![cfg_attr(not(any(feature = "oracle", windows)), forbid(unsafe_code))]
#![cfg_attr(any(feature = "oracle", windows), deny(unsafe_code))]

pub mod anim_util;
pub mod example_util;
pub mod image_dec;
pub mod image_enc;
pub mod gifdec;
pub mod giflib;
pub mod imageio_util;
pub mod jpegdec;
pub mod metadata;
pub mod pngdec;
pub mod pnmdec;
pub mod tiffdec;
pub mod webpdec;

// Windows Imaging Component (Windows only; COM through hand-written FFI, no extra dependency).
#[cfg(windows)]
pub mod wic_win32;
#[cfg(windows)]
pub mod wicdec;
#[cfg(windows)]
pub mod wicenc;

#[cfg(feature = "oracle")]
#[allow(unsafe_code)]
pub mod oracle;
