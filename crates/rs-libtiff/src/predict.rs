//! `tif_predict.c`: the horizontal-differencing and floating-point predictors (decode side).
use crate::consts::*;
use crate::swab::*;
use crate::tiff::*;

/// Which accumulate function `PredictorSetupDecode` selected.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) enum AccFn {
    #[default]
    None,
    Acc8,
    Acc16,
    Acc32,
    Acc64,
    SwabAcc16,
    SwabAcc32,
    SwabAcc64,
    Fp,
}

#[derive(Clone, Debug)]
pub(crate) struct PredState {
    pub predictor: u16,
    pub stride: i64,
    pub rowsize: i64,
    pub accfn: AccFn,
    /// True once `PredictorSetupDecode` installed the predictor wrappers
    /// (only for predictor 2 and 3).
    pub wrapped: bool,
}

impl Default for PredState {
    fn default() -> Self {
        PredState { predictor: 1, stride: 0, rowsize: 0, accfn: AccFn::None, wrapped: false }
    }
}

/// `PredictorSetup`.
pub(crate) fn predictor_setup(t: &mut Tiff) -> bool {
    let module = "PredictorSetup";
    let td = &t.dir;
    match t.pred.predictor {
        1 => return true,
        2 => {
            if td.bitspersample != 8 && td.bitspersample != 16 && td.bitspersample != 32 && td.bitspersample != 64 {
                t.err(
                    module,
                    format!("Horizontal differencing \"Predictor\" not supported with {}-bit samples", td.bitspersample),
                );
                return false;
            }
        }
        3 => {
            if td.sampleformat as u32 != SAMPLEFORMAT_IEEEFP {
                t.err(
                    module,
                    format!("Floating point \"Predictor\" not supported with {} data format", td.sampleformat),
                );
                return false;
            }
            if td.bitspersample != 16 && td.bitspersample != 24 && td.bitspersample != 32 && td.bitspersample != 64 {
                t.err(
                    module,
                    format!("Floating point \"Predictor\" not supported with {}-bit samples", td.bitspersample),
                );
                return false;
            }
        }
        p => {
            t.err(module, format!("\"Predictor\" value {} not supported", p));
            return false;
        }
    }
    t.pred.stride = if t.dir.planarconfig == PLANARCONFIG_CONTIG as u16 { t.dir.samplesperpixel as i64 } else { 1 };
    t.pred.rowsize = if t.is_tiled() { t.tile_row_size() } else { t.scanline_size() };
    t.pred.rowsize != 0
}

/// The predictor part of `PredictorSetupDecode` (after the codec's own setup succeeded).
pub(crate) fn predictor_setup_decode(t: &mut Tiff) -> bool {
    if !predictor_setup(t) {
        return false;
    }
    let swab = t.flags & F_SWAB != 0;
    match t.pred.predictor {
        2 => {
            t.pred.accfn = match t.dir.bitspersample {
                8 => AccFn::Acc8,
                16 => AccFn::Acc16,
                32 => AccFn::Acc32,
                64 => AccFn::Acc64,
                _ => AccFn::None,
            };
            t.pred.wrapped = true;
            if swab {
                match t.pred.accfn {
                    AccFn::Acc16 => {
                        t.pred.accfn = AccFn::SwabAcc16;
                        t.postdecode = PostDecode::None;
                    }
                    AccFn::Acc32 => {
                        t.pred.accfn = AccFn::SwabAcc32;
                        t.postdecode = PostDecode::None;
                    }
                    AccFn::Acc64 => {
                        t.pred.accfn = AccFn::SwabAcc64;
                        t.postdecode = PostDecode::None;
                    }
                    _ => {}
                }
            }
        }
        3 => {
            t.pred.accfn = AccFn::Fp;
            t.pred.wrapped = true;
            if swab {
                t.postdecode = PostDecode::None;
            }
        }
        _ => {}
    }
    true
}

fn hor_acc8(t: &Tiff, cp: &mut [u8], cc: i64) -> bool {
    let stride = t.pred.stride;
    if cc % stride != 0 {
        t.err("horAcc8", "(cc%stride)!=0".into());
        return false;
    }
    if cc > stride {
        let s = stride as usize;
        for i in 0..(cc as usize - s) {
            cp[i + s] = cp[i + s].wrapping_add(cp[i]);
        }
    }
    true
}

fn hor_acc16(t: &Tiff, cp: &mut [u8], cc: i64) -> bool {
    let stride = t.pred.stride;
    let wc = cc / 2;
    if cc % (2 * stride) != 0 {
        t.err("horAcc16", "cc%(2*stride))!=0".into());
        return false;
    }
    if wc > stride {
        let s = stride as usize;
        for i in 0..(wc as usize - s) {
            let a = u16::from_ne_bytes([cp[2 * (i + s)], cp[2 * (i + s) + 1]]);
            let b = u16::from_ne_bytes([cp[2 * i], cp[2 * i + 1]]);
            let v = a.wrapping_add(b).to_ne_bytes();
            cp[2 * (i + s)] = v[0];
            cp[2 * (i + s) + 1] = v[1];
        }
    }
    true
}

fn hor_acc32(t: &Tiff, cp: &mut [u8], cc: i64) -> bool {
    let stride = t.pred.stride;
    let wc = cc / 4;
    if cc % (4 * stride) != 0 {
        t.err("horAcc32", "cc%(4*stride))!=0".into());
        return false;
    }
    if wc > stride {
        let s = stride as usize;
        for i in 0..(wc as usize - s) {
            let a = u32::from_ne_bytes(cp[4 * (i + s)..4 * (i + s) + 4].try_into().unwrap());
            let b = u32::from_ne_bytes(cp[4 * i..4 * i + 4].try_into().unwrap());
            cp[4 * (i + s)..4 * (i + s) + 4].copy_from_slice(&a.wrapping_add(b).to_ne_bytes());
        }
    }
    true
}

fn hor_acc64(t: &Tiff, cp: &mut [u8], cc: i64) -> bool {
    let stride = t.pred.stride;
    let wc = cc / 8;
    if cc % (8 * stride) != 0 {
        t.err("horAcc64", "cc%(8*stride))!=0".into());
        return false;
    }
    if wc > stride {
        let s = stride as usize;
        for i in 0..(wc as usize - s) {
            let a = u64::from_ne_bytes(cp[8 * (i + s)..8 * (i + s) + 8].try_into().unwrap());
            let b = u64::from_ne_bytes(cp[8 * i..8 * i + 8].try_into().unwrap());
            cp[8 * (i + s)..8 * (i + s) + 8].copy_from_slice(&a.wrapping_add(b).to_ne_bytes());
        }
    }
    true
}

fn fp_acc(t: &Tiff, cp: &mut [u8], cc: i64) -> bool {
    let stride = t.pred.stride;
    let bps = (t.dir.bitspersample / 8) as i64;
    let wc = cc / bps;
    if cc % (bps * stride) != 0 {
        t.err("fpAcc", "cc%(bps*stride))!=0".into());
        return false;
    }
    let ccu = cc as usize;
    let s = stride as usize;
    if ccu > s {
        for i in 0..(ccu - s) {
            cp[i + s] = cp[i + s].wrapping_add(cp[i]);
        }
    }
    let tmp = cp[..ccu].to_vec();
    let wc = wc as usize;
    let bps = bps as usize;
    for count in 0..wc {
        for byte in 0..bps {
            // little-endian host
            cp[bps * count + byte] = tmp[(bps - byte - 1) * wc + count];
        }
    }
    true
}

fn dec_p(t: &Tiff, buf: &mut [u8], cc: i64) -> bool {
    match t.pred.accfn {
        AccFn::Acc8 => hor_acc8(t, buf, cc),
        AccFn::Acc16 => hor_acc16(t, buf, cc),
        AccFn::Acc32 => hor_acc32(t, buf, cc),
        AccFn::Acc64 => hor_acc64(t, buf, cc),
        AccFn::SwabAcc16 => {
            swab_array_of_short(&mut buf[..(cc as usize / 2) * 2]);
            hor_acc16(t, buf, cc)
        }
        AccFn::SwabAcc32 => {
            swab_array_of_long(&mut buf[..(cc as usize / 4) * 4]);
            hor_acc32(t, buf, cc)
        }
        AccFn::SwabAcc64 => {
            swab_array_of_long8(&mut buf[..(cc as usize / 8) * 8]);
            hor_acc64(t, buf, cc)
        }
        AccFn::Fp => fp_acc(t, buf, cc),
        AccFn::None => false,
    }
}

/// `PredictorDecodeRow`'s post-step (the codec's row decode already ran).
pub(crate) fn decode_row_post(t: &Tiff, op: &mut [u8], occ: i64) -> bool {
    dec_p(t, op, occ)
}

/// `PredictorDecodeTile`'s post-step (used for strips and tiles).
pub(crate) fn decode_tile_post(t: &Tiff, op: &mut [u8], occ0: i64) -> bool {
    let rowsize = t.pred.rowsize;
    if occ0 % rowsize != 0 {
        t.err("PredictorDecodeTile", "occ0%rowsize != 0".into());
        return false;
    }
    let mut off = 0usize;
    let mut occ = occ0;
    while occ > 0 {
        if !dec_p(t, &mut op[off..], rowsize) {
            return false;
        }
        occ -= rowsize;
        off += rowsize as usize;
    }
    true
}
