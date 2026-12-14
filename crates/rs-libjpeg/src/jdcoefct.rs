//! C: jdcoefct.c (stub)
pub struct CoefController;
pub enum Coef {
    Lossy(CoefController),
    Diff(crate::jddiffct::DiffController),
}
