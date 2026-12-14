//! C: jdmaster.c (stub)
#[derive(Default)]
pub struct Master {
    /// C: `cinfo->master->lossless`.
    pub lossless: bool,
    /// C: `cinfo->master->jpeg_data_precision`.
    pub jpeg_data_precision: i32,
}
