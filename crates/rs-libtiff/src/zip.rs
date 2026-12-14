//! `tif_zip.c`: Deflate / AdobeDeflate decoding on top of the [`crate::traits::Inflater`] trait.
use crate::tiff::*;
use crate::traits::{Inflater, InflateStatus};

#[derive(Default)]
pub(crate) struct ZipState {
    pub read_error: bool,
    pub inited: bool,
    pub stream: Option<Box<dyn Inflater>>,
}

fn safe_msg(s: &ZipState) -> String {
    s.stream.as_ref().and_then(|x| x.msg()).unwrap_or_default()
}

/// `ZIPSetupDecode`.
pub(crate) fn setup_decode(t: &mut Tiff) -> bool {
    if !t.codec_state.zip.inited {
        let inf = t.inflater.take().or_else(crate::traits::new_inflater);
        match inf {
            Some(i) => {
                t.codec_state.zip.stream = Some(i);
                t.codec_state.zip.inited = true;
            }
            None => {
                t.err(
                    "ZIPSetupDecode",
                    "Deflate decoding is not yet wired in rs-libtiff: no Inflater registered".into(),
                );
                return false;
            }
        }
    }
    true
}

/// `ZIPPreDecode`.
pub(crate) fn pre_decode(t: &mut Tiff) -> bool {
    if !t.codec_state.zip.inited {
        let _ = crate::codecs::setup_decode_inner(t);
        if !t.codec_state.zip.inited {
            return false;
        }
    }
    let ok = t.codec_state.zip.stream.as_mut().map(|s| s.reset()).unwrap_or(false);
    if ok {
        t.codec_state.zip.read_error = false;
    }
    ok
}

/// `ZIPDecode`.
pub(crate) fn decode(t: &mut Tiff, op: &mut [u8], occ0: i64) -> i32 {
    let module = "ZIPDecode";
    if t.codec_state.zip.read_error {
        for b in op[..occ0 as usize].iter_mut() {
            *b = 0;
        }
        t.err(module, format!("ZIPDecode: Scanline {} cannot be read due to previous error", t.dir.row));
        return 0;
    }
    let mut occ = occ0;
    let mut out_pos = 0usize;
    let mut in_pos = t.rawcp;
    let max = i32::MAX as u64;
    loop {
        let avail_in_before = (t.rawcc.max(0) as u64).min(max) as usize;
        let avail_out_before = (occ.max(0) as u64).min(max) as usize;
        let step = {
            let raw = std::mem::take(&mut t.rawdata);
            let st = t.codec_state.zip.stream.as_mut().unwrap();
            let r = st.inflate(&raw[in_pos..in_pos + avail_in_before], &mut op[out_pos..out_pos + avail_out_before]);
            t.rawdata = raw;
            r
        };
        in_pos += step.consumed;
        out_pos += step.produced;
        t.rawcc -= step.consumed as i64;
        occ -= step.produced as i64;
        match step.status {
            InflateStatus::StreamEnd => break,
            InflateStatus::DataError => {
                for b in &mut op[out_pos..out_pos + occ as usize] {
                    *b = 0;
                }
                let m = safe_msg(&t.codec_state.zip);
                t.err(module, format!("Decoding error at scanline {}, {}", t.dir.row, m));
                t.codec_state.zip.read_error = true;
                return 0;
            }
            InflateStatus::Ok => {}
            InflateStatus::Other(_) => {
                for b in &mut op[out_pos..out_pos + occ as usize] {
                    *b = 0;
                }
                let m = safe_msg(&t.codec_state.zip);
                t.err(module, format!("ZLib error: {}", m));
                t.codec_state.zip.read_error = true;
                return 0;
            }
        }
        if occ <= 0 {
            break;
        }
    }
    if occ != 0 {
        t.err(
            module,
            format!("Not enough data at scanline {} (short {} bytes)", t.dir.row, occ as u64),
        );
        for b in &mut op[out_pos..out_pos + occ as usize] {
            *b = 0;
        }
        t.codec_state.zip.read_error = true;
        return 0;
    }
    t.rawcp = in_pos;
    1
}
