//! Differential fuzzing harnesses for the Rust port of libwebp.
//!
//! Each harness in [`harness`] has the logic of one of upstream's `tests/fuzzer/*.cc` harnesses and the
//! libFuzzer entry shape `fn fuzz_one(data: &[u8])`. It runs the operation on the port and, unless
//! [`obs::set_differential`] turned it off, on the original C library, and compares statuses and outputs
//! word by word. A disagreement, a port panic (arithmetic overflow, index out of bounds, assertion) or a
//! violated upstream invariant is raised as an [`obs::Finding`]. The deterministic mutation driver, the
//! corpus loader and the minimiser live in [`driver`], [`mutate`] and [`seeds`].
#![allow(clippy::too_many_arguments, clippy::should_implement_trait, clippy::type_complexity)]

pub mod cref;
pub mod driver;
pub mod harness;
pub mod mutate;
pub mod obs;
pub mod ops_dec;
pub mod ops_enc;
pub mod ops_mux;
pub mod seeds;

