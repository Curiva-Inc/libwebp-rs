//! C: jddctmgr.c (stub)
pub struct InverseDct;
pub enum Idct {
    Lossy(InverseDct),
    Lossless(crate::jdlossls::LosslessDecompressor),
}
