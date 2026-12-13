//! Port of libwebp's `imageio/` layer (image readers and writers) and the `examples/example_util` helpers used
//! by the CLI tools. Module names mirror the C file names.
#![cfg_attr(not(feature = "oracle"), forbid(unsafe_code))]
#![cfg_attr(feature = "oracle", deny(unsafe_code))]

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

#[cfg(feature = "oracle")]
#[allow(unsafe_code)]
pub mod oracle;
