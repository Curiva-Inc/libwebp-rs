//! C: jddctmgr.c (IDCT manager: selects the IDCT routine per component and builds the multiplier tables).
//!
//! DEVIATION: the C stores function pointers writing through `JSAMPARRAY` row pointers; here every IDCT writes an
//! N x N block into a contiguous scratch buffer (stride N) and the caller copies the rows to their destination rows.
use crate::jdlossls::LosslessDecompressor;
use crate::jidct;
use crate::msg::*;
use crate::types::*;
use crate::util::*;
use crate::Result;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Kind {
    #[default]
    None,
    Islow,
    Ifast,
    Float,
    /// Scaled IDCT producing an N x N block (N = 1..=7, 9..=16).
    Scaled(u8),
}

/// C: `my_idct_controller`.
#[derive(Debug, Default)]
pub struct InverseDct {
    /// C: `cur_method[]` (-1 = multiplier table not set up).
    cur_method: [i32; MAX_COMPONENTS],
    kind: [Kind; MAX_COMPONENTS],
}

/// C: `cinfo->idct` slot: the lossy IDCT manager or the lossless decompressor (jdlossls.c).
pub enum Idct {
    Lossy(InverseDct),
    Lossless(LosslessDecompressor),
}

impl Idct {
    /// C: `idct->start_pass`.
    pub fn start_pass(&mut self, cinfo: &mut Decompress) -> Result<()> {
        match self {
            Idct::Lossy(i) => i.start_pass(cinfo),
            Idct::Lossless(l) => l.start_pass(cinfo),
        }
    }
}

const ZERO_I: [i32; DCTSIZE2] = [0; DCTSIZE2];
const ZERO_F: [f32; DCTSIZE2] = [0.0; DCTSIZE2];

// C: jddctmgr.c:aanscales (scaled up by 14 bits)
const AANSCALES: [i16; DCTSIZE2] = [
    16384, 22725, 21407, 19266, 16384, 12873, 8867, 4520, 22725, 31521, 29692, 26722, 22725, 17855,
    12299, 6270, 21407, 29692, 27969, 25172, 21407, 16819, 11585, 5906, 19266, 26722, 25172, 22654,
    19266, 15137, 10426, 5315, 16384, 22725, 21407, 19266, 16384, 12873, 8867, 4520, 12873, 17855,
    16819, 15137, 12873, 10114, 6967, 3552, 8867, 12299, 11585, 10426, 8867, 6967, 4799, 2446,
    4520, 6270, 5906, 5315, 4520, 3552, 2446, 1247,
];

const AANSCALEFACTOR: [f64; DCTSIZE] = [
    1.0,
    1.387039845,
    1.306562965,
    1.175875602,
    1.0,
    0.785694958,
    0.541196100,
    0.275899379,
];

impl InverseDct {
    /// C: `start_pass` (jddctmgr.c): select the IDCT per component and build matching multiplier tables.
    pub fn start_pass(&mut self, cinfo: &mut Decompress) -> Result<()> {
        for ci in 0..cinfo.num_components as usize {
            let scaled = cinfo.comp_info[ci].DCT_scaled_size;
            let (kind, method) = match scaled {
                1 | 2 | 3 | 4 | 5 | 6 | 7 | 9 | 10 | 11 | 12 | 13 | 14 | 15 | 16 => {
                    (Kind::Scaled(scaled as u8), JDCT_ISLOW)
                }
                8 => match cinfo.dct_method {
                    JDCT_ISLOW => (Kind::Islow, JDCT_ISLOW),
                    JDCT_IFAST => (Kind::Ifast, JDCT_IFAST),
                    JDCT_FLOAT => (Kind::Float, JDCT_FLOAT),
                    _ => return Err(cinfo.errexit(JERR_NOT_COMPILED, &[])),
                },
                _ => return Err(cinfo.errexit(JERR_BAD_DCTSIZE, &[scaled])),
            };
            self.kind[ci] = kind;
            if !cinfo.comp_info[ci].component_needed || self.cur_method[ci] == method {
                continue;
            }
            let qtbl = match cinfo.comp_info[ci].quant_table {
                Some(q) => q,
                None => continue,
            };
            self.cur_method[ci] = method;
            cinfo.comp_info[ci].dct_table = match method {
                JDCT_ISLOW => {
                    let mut t = Box::new([0i32; DCTSIZE2]);
                    for i in 0..DCTSIZE2 {
                        t[i] = qtbl.quantval[i] as i32;
                    }
                    DctTable::Int(t)
                }
                JDCT_IFAST => {
                    let mut t = Box::new([0i32; DCTSIZE2]);
                    for i in 0..DCTSIZE2 {
                        // DESCALE(MULTIPLY16V16(q, aanscales), CONST_BITS - IFAST_SCALE_BITS), CONST_BITS 14, IFAST_SCALE_BITS 2
                        let x = (qtbl.quantval[i] as i64) * (AANSCALES[i] as i64);
                        t[i] = ((x + (1 << 11)) >> 12) as i32;
                    }
                    DctTable::Int(t)
                }
                _ => {
                    let mut t = Box::new([0f32; DCTSIZE2]);
                    let mut i = 0;
                    for row in 0..DCTSIZE {
                        for col in 0..DCTSIZE {
                            t[i] = ((qtbl.quantval[i] as f64)
                                * AANSCALEFACTOR[row]
                                * AANSCALEFACTOR[col]) as f32;
                            i += 1;
                        }
                    }
                    DctTable::Float(t)
                }
            };
        }
        Ok(())
    }

    /// C: `idct->inverse_DCT[ci](cinfo, compptr, coef_block, output, col)`: IDCT of one block into `out`
    /// (`N x N`, stride N). Returns N.
    pub fn inverse_dct(
        &self,
        comp: &ComponentInfo,
        ci: usize,
        coef: &Block,
        out: &mut [u8; 256],
    ) -> usize {
        let kind = self.kind[ci];
        let int_tbl = match &comp.dct_table {
            DctTable::Int(t) => &**t,
            _ => &ZERO_I,
        };
        match kind {
            Kind::Float => {
                let t = match &comp.dct_table {
                    DctTable::Float(t) => &**t,
                    _ => &ZERO_F,
                };
                jidct::idct_float(t, coef, out, 8);
                8
            }
            Kind::Ifast => {
                jidct::idct_ifast(int_tbl, coef, out, 8);
                8
            }
            Kind::Islow => {
                jidct::idct_islow(int_tbl, coef, out, 8);
                8
            }
            Kind::Scaled(n) => {
                let n = n as usize;
                match n {
                    1 => jidct::idct_1x1(int_tbl, coef, out, n),
                    2 => jidct::idct_2x2(int_tbl, coef, out, n),
                    3 => jidct::idct_3x3(int_tbl, coef, out, n),
                    4 => jidct::idct_4x4(int_tbl, coef, out, n),
                    5 => jidct::idct_5x5(int_tbl, coef, out, n),
                    6 => jidct::idct_6x6(int_tbl, coef, out, n),
                    7 => jidct::idct_7x7(int_tbl, coef, out, n),
                    9 => jidct::idct_9x9(int_tbl, coef, out, n),
                    10 => jidct::idct_10x10(int_tbl, coef, out, n),
                    11 => jidct::idct_11x11(int_tbl, coef, out, n),
                    12 => jidct::idct_12x12(int_tbl, coef, out, n),
                    13 => jidct::idct_13x13(int_tbl, coef, out, n),
                    14 => jidct::idct_14x14(int_tbl, coef, out, n),
                    15 => jidct::idct_15x15(int_tbl, coef, out, n),
                    _ => jidct::idct_16x16(int_tbl, coef, out, n),
                }
                n
            }
            Kind::None => 0,
        }
    }
}

/// C: `jinit_inverse_dct`.
pub fn jinit_inverse_dct(cinfo: &mut Decompress) -> Result<()> {
    // DEVIATION: the C checks the precision against the 8/12/16-bit instantiation selected by jdmaster.c; every
    // reachable precision matches its instantiation there, so no check fires. This port has only the 8-bit sample
    // path and rejects precision > 8 in `jpeg_read_scanlines`, like the 8-bit C API.
    let mut idct = InverseDct::default();
    for ci in 0..cinfo.num_components as usize {
        // pre-zeroed multiplier table; "not yet set up for any method"
        cinfo.comp_info[ci].dct_table = DctTable::None;
        idct.cur_method[ci] = -1;
    }
    cinfo.idct = Some(Idct::Lossy(idct));
    Ok(())
}
