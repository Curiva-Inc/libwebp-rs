//! C: jdicc.c (`jpeg_read_icc_profile`).
use crate::msg::*;
use crate::types::*;
use crate::Result;

const ICC_MARKER: u8 = 0xE2;
const ICC_OVERHEAD_LEN: usize = 14;

// C: jdicc.c:marker_is_icc
fn marker_is_icc(m: &SavedMarker) -> bool {
    m.marker == ICC_MARKER && m.data.len() >= ICC_OVERHEAD_LEN && &m.data[..12] == b"ICC_PROFILE\0"
}

/// C: `jpeg_read_icc_profile`. `Ok(None)` is the C `FALSE` return (no profile, or a bogus one after a warning).
pub fn jpeg_read_icc_profile(cinfo: &mut Decompress) -> Result<Option<Vec<u8>>> {
    if cinfo.global_state < DSTATE_READY {
        return Err(cinfo.errexit(JERR_BAD_STATE, &[cinfo.global_state]));
    }
    let mut num_markers: i32 = 0;
    let mut marker_present = [false; 256];
    let mut data_length = [0usize; 256];
    let mut data_offset = [0usize; 256];
    for i in 0..cinfo.marker_list.len() {
        let m = &cinfo.marker_list[i];
        if marker_is_icc(m) {
            if num_markers == 0 {
                num_markers = m.data[13] as i32;
            } else if num_markers != m.data[13] as i32 {
                cinfo.warn(JWRN_BOGUS_ICC, &[]);
                return Ok(None);
            }
            let seq_no = m.data[12] as i32;
            if seq_no <= 0 || seq_no > num_markers {
                cinfo.warn(JWRN_BOGUS_ICC, &[]);
                return Ok(None);
            }
            if marker_present[seq_no as usize] {
                cinfo.warn(JWRN_BOGUS_ICC, &[]);
                return Ok(None);
            }
            marker_present[seq_no as usize] = true;
            data_length[seq_no as usize] = m.data.len() - ICC_OVERHEAD_LEN;
        }
    }
    if num_markers == 0 {
        return Ok(None);
    }
    let mut total_length = 0usize;
    for seq_no in 1..=num_markers as usize {
        if !marker_present[seq_no] {
            cinfo.warn(JWRN_BOGUS_ICC, &[]);
            return Ok(None);
        }
        data_offset[seq_no] = total_length;
        total_length += data_length[seq_no];
    }
    if total_length == 0 {
        cinfo.warn(JWRN_BOGUS_ICC, &[]);
        return Ok(None);
    }
    let mut icc = vec![0u8; total_length];
    for m in &cinfo.marker_list {
        if marker_is_icc(m) {
            let seq_no = m.data[12] as usize;
            let off = data_offset[seq_no];
            let len = data_length[seq_no];
            icc[off..off + len].copy_from_slice(&m.data[ICC_OVERHEAD_LEN..ICC_OVERHEAD_LEN + len]);
        }
    }
    Ok(Some(icc))
}
