//! C: jdmarker.c (marker parsing). No suspension: every `INPUT_*` is a direct read through
//! `Decompress::input_byte`, and the "sync" bookkeeping of the C is implicit.
use crate::msg::*;
use crate::types::*;
use crate::util::*;
use crate::Result;

const M_SOF0: i32 = 0xc0;
const M_SOF1: i32 = 0xc1;
const M_SOF2: i32 = 0xc2;
const M_SOF3: i32 = 0xc3;
const M_SOF5: i32 = 0xc5;
const M_SOF6: i32 = 0xc6;
const M_SOF7: i32 = 0xc7;
const M_JPG: i32 = 0xc8;
const M_SOF9: i32 = 0xc9;
const M_SOF10: i32 = 0xca;
const M_SOF11: i32 = 0xcb;
const M_SOF13: i32 = 0xcd;
const M_SOF14: i32 = 0xce;
const M_SOF15: i32 = 0xcf;
const M_DHT: i32 = 0xc4;
const M_DAC: i32 = 0xcc;
const M_RST0: i32 = 0xd0;
const M_RST7: i32 = 0xd7;
const M_SOI: i32 = 0xd8;
const M_EOI: i32 = 0xd9;
const M_SOS: i32 = 0xda;
const M_DQT: i32 = 0xdb;
const M_DNL: i32 = 0xdc;
const M_DRI: i32 = 0xdd;
const M_APP0: i32 = 0xe0;
const M_APP14: i32 = 0xee;
const M_APP15: i32 = 0xef;
const M_COM: i32 = 0xfe;
const M_TEM: i32 = 0x01;

const APP0_DATA_LEN: usize = 14;
const APP14_DATA_LEN: usize = 12;
const APPN_DATA_LEN: usize = 14;

/// Which routine handles a COM/APPn marker (C: `process_COM` / `process_APPn[]`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Processor {
    /// `skip_variable`
    Skip,
    /// `get_interesting_appn` (examine APP0/APP14, discard)
    Interesting,
    /// `save_marker`
    Save,
}

/// C: `my_marker_reader` (+ the public `saw_SOI`, `saw_SOF`, `next_restart_num`, `discarded_bytes`).
#[derive(Debug, Clone)]
pub struct MarkerReader {
    pub saw_soi: bool,
    pub saw_sof: bool,
    pub next_restart_num: i32,
    pub discarded_bytes: u32,
    pub process_com: Processor,
    pub process_appn: [Processor; 16],
    pub length_limit_com: u32,
    pub length_limit_appn: [u32; 16],
}

impl Default for MarkerReader {
    /// C: `jinit_marker_reader` (by default APP0 and APP14 are examined, everything else skipped).
    fn default() -> Self {
        let mut process_appn = [Processor::Skip; 16];
        process_appn[0] = Processor::Interesting;
        process_appn[14] = Processor::Interesting;
        MarkerReader {
            saw_soi: false,
            saw_sof: false,
            next_restart_num: 0,
            discarded_bytes: 0,
            process_com: Processor::Skip,
            process_appn,
            length_limit_com: 0,
            length_limit_appn: [0; 16],
        }
    }
}

/// C: `reset_marker_reader`.
pub fn reset_marker_reader(cinfo: &mut Decompress) {
    cinfo.comp_info = Vec::new();
    cinfo.input_scan_number = 0;
    cinfo.unread_marker = 0;
    cinfo.marker.saw_soi = false;
    cinfo.marker.saw_sof = false;
    cinfo.marker.discarded_bytes = 0;
}

/// C: `jpeg_save_markers`.
pub fn jpeg_save_markers(
    cinfo: &mut Decompress,
    marker_code: i32,
    mut length_limit: u32,
) -> Result<()> {
    // max_alloc_chunk (1e9) - sizeof(struct jpeg_marker_struct) (32 on LP64)
    let maxlength: i64 = 1_000_000_000 - 32;
    if length_limit as i64 > maxlength {
        length_limit = maxlength as u32;
    }
    let processor;
    if length_limit != 0 {
        processor = Processor::Save;
        if marker_code == M_APP0 && length_limit < APP0_DATA_LEN as u32 {
            length_limit = APP0_DATA_LEN as u32;
        } else if marker_code == M_APP14 && length_limit < APP14_DATA_LEN as u32 {
            length_limit = APP14_DATA_LEN as u32;
        }
    } else {
        processor = if marker_code == M_APP0 || marker_code == M_APP14 {
            Processor::Interesting
        } else {
            Processor::Skip
        };
    }
    if marker_code == M_COM {
        cinfo.marker.process_com = processor;
        cinfo.marker.length_limit_com = length_limit;
    } else if (M_APP0..=M_APP15).contains(&marker_code) {
        cinfo.marker.process_appn[(marker_code - M_APP0) as usize] = processor;
        cinfo.marker.length_limit_appn[(marker_code - M_APP0) as usize] = length_limit;
    } else {
        return Err(cinfo.errexit(JERR_UNKNOWN_MARKER, &[marker_code]));
    }
    Ok(())
}

fn input_2bytes(cinfo: &mut Decompress) -> Result<u32> {
    let hi = cinfo.input_byte()? as u32;
    let lo = cinfo.input_byte()? as u32;
    Ok((hi << 8) + lo)
}

// C: jdmarker.c:get_soi
fn get_soi(cinfo: &mut Decompress) -> Result<()> {
    if cinfo.marker.saw_soi {
        return Err(cinfo.errexit(JERR_SOI_DUPLICATE, &[]));
    }
    for i in 0..NUM_ARITH_TBLS {
        cinfo.arith_dc_L[i] = 0;
        cinfo.arith_dc_U[i] = 1;
        cinfo.arith_ac_K[i] = 5;
    }
    cinfo.restart_interval = 0;
    cinfo.jpeg_color_space = JCS_UNKNOWN;
    cinfo.CCIR601_sampling = false;
    cinfo.saw_JFIF_marker = false;
    cinfo.JFIF_major_version = 1;
    cinfo.JFIF_minor_version = 1;
    cinfo.density_unit = 0;
    cinfo.X_density = 1;
    cinfo.Y_density = 1;
    cinfo.saw_Adobe_marker = false;
    cinfo.Adobe_transform = 0;
    cinfo.marker.saw_soi = true;
    Ok(())
}

// C: jdmarker.c:get_sof
fn get_sof(cinfo: &mut Decompress, is_prog: bool, is_lossless: bool, is_arith: bool) -> Result<()> {
    if cinfo.marker.saw_sof {
        return Err(cinfo.errexit(JERR_SOF_DUPLICATE, &[]));
    }
    cinfo.progressive_mode = is_prog;
    cinfo.master.lossless = is_lossless;
    cinfo.arith_code = is_arith;

    let mut length = input_2bytes(cinfo)? as i64;
    cinfo.data_precision = cinfo.input_byte()? as i32;
    cinfo.master.jpeg_data_precision = cinfo.data_precision;
    cinfo.image_height = input_2bytes(cinfo)?;
    cinfo.image_width = input_2bytes(cinfo)?;
    cinfo.num_components = cinfo.input_byte()? as i32;
    length -= 8;

    if cinfo.image_height == 0 || cinfo.image_width == 0 || cinfo.num_components <= 0 {
        return Err(cinfo.errexit(JERR_EMPTY_IMAGE, &[]));
    }
    if length != (cinfo.num_components * 3) as i64 {
        return Err(cinfo.errexit(JERR_BAD_LENGTH, &[]));
    }
    if cinfo.comp_info.is_empty() {
        cinfo.comp_info = vec![ComponentInfo::default(); cinfo.num_components as usize];
    }
    for ci in 0..cinfo.num_components as usize {
        let id = cinfo.input_byte()? as i32;
        let c = cinfo.input_byte()? as i32;
        let q = cinfo.input_byte()? as i32;
        let compptr = &mut cinfo.comp_info[ci];
        compptr.component_index = ci as i32;
        compptr.component_id = id;
        compptr.h_samp_factor = (c >> 4) & 15;
        compptr.v_samp_factor = c & 15;
        compptr.quant_tbl_no = q;
    }
    cinfo.marker.saw_sof = true;
    Ok(())
}

// C: jdmarker.c:get_sos
fn get_sos(cinfo: &mut Decompress) -> Result<()> {
    if !cinfo.marker.saw_sof {
        return Err(cinfo.errexit(JERR_SOS_NO_SOF, &[]));
    }
    let length = input_2bytes(cinfo)? as i64;
    let n = cinfo.input_byte()? as i32;
    if length != (n * 2 + 6) as i64 || n < 1 || n > MAX_COMPS_IN_SCAN as i32 {
        return Err(cinfo.errexit(JERR_BAD_LENGTH, &[]));
    }
    cinfo.comps_in_scan = n;
    // C: cur_comp_info[i] = NULL for all i, then filled in scan order.
    let mut cur: [Option<usize>; MAX_COMPS_IN_SCAN] = [None; MAX_COMPS_IN_SCAN];
    for i in 0..n as usize {
        let cc = cinfo.input_byte()? as i32;
        let c = cinfo.input_byte()? as i32;
        let mut found = None;
        let lim = (cinfo.num_components as usize).min(MAX_COMPS_IN_SCAN);
        for ci in 0..lim {
            // NB: the C tests cur_comp_info[ci] (indexed by component, not scan position).
            if cc == cinfo.comp_info[ci].component_id && cur[ci].is_none() {
                found = Some(ci);
                break;
            }
        }
        let Some(ci) = found else {
            return Err(cinfo.errexit(JERR_BAD_COMPONENT_ID, &[cc]));
        };
        cur[i] = Some(ci);
        cinfo.comp_info[ci].dc_tbl_no = (c >> 4) & 15;
        cinfo.comp_info[ci].ac_tbl_no = c & 15;
        for pi in 0..i {
            if cur[pi] == Some(ci) {
                return Err(cinfo.errexit(JERR_BAD_COMPONENT_ID, &[cc]));
            }
        }
    }
    for i in 0..MAX_COMPS_IN_SCAN {
        cinfo.cur_comp_info[i] = cur[i].unwrap_or(0);
    }
    cinfo.Ss = cinfo.input_byte()? as i32;
    cinfo.Se = cinfo.input_byte()? as i32;
    let c = cinfo.input_byte()? as i32;
    cinfo.Ah = (c >> 4) & 15;
    cinfo.Al = c & 15;
    cinfo.marker.next_restart_num = 0;
    cinfo.input_scan_number += 1;
    Ok(())
}

// C: jdmarker.c:get_dac
fn get_dac(cinfo: &mut Decompress) -> Result<()> {
    let mut length = input_2bytes(cinfo)? as i64;
    length -= 2;
    while length > 0 {
        let index = cinfo.input_byte()? as i32;
        let val = cinfo.input_byte()? as i32;
        length -= 2;
        if index < 0 || index >= (2 * NUM_ARITH_TBLS) as i32 {
            return Err(cinfo.errexit(JERR_DAC_INDEX, &[index]));
        }
        if index >= NUM_ARITH_TBLS as i32 {
            cinfo.arith_ac_K[index as usize - NUM_ARITH_TBLS] = val as u8;
        } else {
            let i = index as usize;
            cinfo.arith_dc_L[i] = (val & 0x0F) as u8;
            cinfo.arith_dc_U[i] = (val >> 4) as u8;
            if cinfo.arith_dc_L[i] > cinfo.arith_dc_U[i] {
                return Err(cinfo.errexit(JERR_DAC_VALUE, &[val]));
            }
        }
    }
    if length != 0 {
        return Err(cinfo.errexit(JERR_BAD_LENGTH, &[]));
    }
    Ok(())
}

// C: jdmarker.c:get_dht
fn get_dht(cinfo: &mut Decompress) -> Result<()> {
    let mut length = input_2bytes(cinfo)? as i64;
    length -= 2;
    while length > 16 {
        let mut index = cinfo.input_byte()? as i32;
        let mut bits = [0u8; 17];
        let mut count: i32 = 0;
        for i in 1..=16 {
            bits[i] = cinfo.input_byte()?;
            count += bits[i] as i32;
        }
        length -= 1 + 16;
        if count > 256 || count as i64 > length {
            return Err(cinfo.errexit(JERR_BAD_HUFF_TABLE, &[]));
        }
        let mut huffval = [0u8; 256];
        for i in 0..count as usize {
            huffval[i] = cinfo.input_byte()?;
        }
        length -= count as i64;
        let is_ac = index & 0x10 != 0;
        if is_ac {
            index -= 0x10;
        }
        if !(0..NUM_HUFF_TBLS as i32).contains(&index) {
            return Err(cinfo.errexit(JERR_DHT_INDEX, &[index]));
        }
        let slot = if is_ac {
            &mut cinfo.ac_huff_tbl_ptrs[index as usize]
        } else {
            &mut cinfo.dc_huff_tbl_ptrs[index as usize]
        };
        let t = slot.get_or_insert_with(|| {
            Box::new(JHuffTbl {
                bits: [0; 17],
                huffval: [0; 256],
                sent_table: false,
            })
        });
        t.bits = bits;
        t.huffval = huffval;
    }
    if length != 0 {
        return Err(cinfo.errexit(JERR_BAD_LENGTH, &[]));
    }
    Ok(())
}

// C: jdmarker.c:get_dqt
fn get_dqt(cinfo: &mut Decompress) -> Result<()> {
    let mut length = input_2bytes(cinfo)? as i64;
    length -= 2;
    while length > 0 {
        let mut n = cinfo.input_byte()? as i32;
        let prec = n >> 4;
        n &= 0x0F;
        if n >= NUM_QUANT_TBLS as i32 {
            return Err(cinfo.errexit(JERR_DQT_INDEX, &[n]));
        }
        if cinfo.quant_tbl_ptrs[n as usize].is_none() {
            cinfo.quant_tbl_ptrs[n as usize] = Some(Box::new(JQuantTbl {
                quantval: [0; DCTSIZE2],
                sent_table: false,
            }));
        }
        for i in 0..DCTSIZE2 {
            let tmp = if prec != 0 {
                input_2bytes(cinfo)?
            } else {
                cinfo.input_byte()? as u32
            };
            if let Some(q) = cinfo.quant_tbl_ptrs[n as usize].as_mut() {
                q.quantval[JPEG_NATURAL_ORDER[i] as usize] = tmp as u16;
            }
        }
        length -= DCTSIZE2 as i64 + 1;
        if prec != 0 {
            length -= DCTSIZE2 as i64;
        }
    }
    if length != 0 {
        return Err(cinfo.errexit(JERR_BAD_LENGTH, &[]));
    }
    Ok(())
}

// C: jdmarker.c:get_dri
fn get_dri(cinfo: &mut Decompress) -> Result<()> {
    let length = input_2bytes(cinfo)?;
    if length != 4 {
        return Err(cinfo.errexit(JERR_BAD_LENGTH, &[]));
    }
    cinfo.restart_interval = input_2bytes(cinfo)?;
    Ok(())
}

// C: jdmarker.c:examine_app0
fn examine_app0(cinfo: &mut Decompress, data: &[u8], _remaining: i64) {
    let datalen = data.len();
    if datalen >= APP0_DATA_LEN
        && data[0] == 0x4A
        && data[1] == 0x46
        && data[2] == 0x49
        && data[3] == 0x46
        && data[4] == 0
    {
        cinfo.saw_JFIF_marker = true;
        cinfo.JFIF_major_version = data[5];
        cinfo.JFIF_minor_version = data[6];
        cinfo.density_unit = data[7];
        cinfo.X_density = ((data[8] as u16) << 8) + data[9] as u16;
        cinfo.Y_density = ((data[10] as u16) << 8) + data[11] as u16;
        if cinfo.JFIF_major_version != 1 {
            let (a, b) = (
                cinfo.JFIF_major_version as i32,
                cinfo.JFIF_minor_version as i32,
            );
            cinfo.warn(JWRN_JFIF_MAJOR, &[a, b]);
        }
    }
    // other branches only emit trace messages
}

// C: jdmarker.c:examine_app14
fn examine_app14(cinfo: &mut Decompress, data: &[u8], _remaining: i64) {
    if data.len() >= APP14_DATA_LEN
        && data[0] == 0x41
        && data[1] == 0x64
        && data[2] == 0x6F
        && data[3] == 0x62
        && data[4] == 0x65
    {
        cinfo.saw_Adobe_marker = true;
        cinfo.Adobe_transform = data[11];
    }
}

// C: jdmarker.c:get_interesting_appn
fn get_interesting_appn(cinfo: &mut Decompress) -> Result<()> {
    let mut length = input_2bytes(cinfo)? as i64;
    length -= 2;
    let numtoread = if length >= APPN_DATA_LEN as i64 {
        APPN_DATA_LEN
    } else if length > 0 {
        length as usize
    } else {
        0
    };
    let mut b = [0u8; APPN_DATA_LEN];
    for slot in b.iter_mut().take(numtoread) {
        *slot = cinfo.input_byte()?;
    }
    length -= numtoread as i64;
    match cinfo.unread_marker {
        M_APP0 => examine_app0(cinfo, &b[..numtoread], length),
        M_APP14 => examine_app14(cinfo, &b[..numtoread], length),
        m => return Err(cinfo.errexit(JERR_UNKNOWN_MARKER, &[m])),
    }
    if length > 0 {
        cinfo.skip_input_data(length)?;
    }
    Ok(())
}

// C: jdmarker.c:save_marker
fn save_marker(cinfo: &mut Decompress) -> Result<()> {
    // C: only the length read happens before the first INPUT_SYNC; the copy loop syncs before every refill, so a
    // failing refill leaves the position wherever the copy had got to.
    let mut length = synced(cinfo, input_2bytes)? as i64;
    length -= 2;
    let mut data: Vec<u8> = Vec::new();
    let mut saved = false;
    let mut data_length = 0usize;
    let mut original_length = 0u32;
    if length >= 0 {
        let mut limit = if cinfo.unread_marker == M_COM {
            cinfo.marker.length_limit_com
        } else {
            cinfo.marker.length_limit_appn[(cinfo.unread_marker - M_APP0) as usize]
        };
        if (length as u32) < limit {
            limit = length as u32;
        }
        data_length = limit as usize;
        original_length = length as u32;
        saved = true;
    }
    // Copy bytes, refilling when the buffer runs dry (error or fake EOI, like MAKE_BYTE_AVAIL).
    while data.len() < data_length {
        if cinfo.bytes_in_buffer() == 0 {
            cinfo.fill_input_buffer()?;
        }
        let take = (data_length - data.len()).min(cinfo.bytes_in_buffer());
        let pos = cinfo.src.pos;
        data.extend_from_slice(&cinfo.src.data[pos..pos + take]);
        cinfo.src.pos += take;
    }
    let mut remaining = 0i64;
    if saved {
        remaining = original_length as i64 - data_length as i64;
        length = remaining;
    }
    let marker = cinfo.unread_marker;
    match marker {
        M_APP0 => examine_app0(cinfo, &data, length),
        M_APP14 => examine_app14(cinfo, &data, length),
        _ => {}
    }
    if saved {
        cinfo.marker_list.push(SavedMarker {
            marker: marker as u8,
            original_length,
            data,
        });
    }
    let _ = remaining;
    if length > 0 {
        cinfo.skip_input_data(length)?;
    }
    Ok(())
}

// C: jdmarker.c:skip_variable
fn skip_variable(cinfo: &mut Decompress) -> Result<()> {
    let mut length = input_2bytes(cinfo)? as i64;
    length -= 2;
    if length > 0 {
        cinfo.skip_input_data(length)?;
    }
    Ok(())
}

// C: jdmarker.c:next_marker
// The C routine syncs the source position after every discarded byte and every stuffed FF/00 pair, so after an
// error the position is that of the last sync (or the fake-EOI buffer after a refill).
fn next_marker(cinfo: &mut Decompress) -> Result<()> {
    let len0 = cinfo.src.data.len();
    let mut sync = cinfo.src.pos;
    let r = next_marker_inner(cinfo, &mut sync);
    if r.is_err() {
        cinfo.src.pos = if cinfo.src.data.len() > len0 {
            cinfo.src.data.len() - 2
        } else {
            sync
        };
    }
    r
}

fn next_marker_inner(cinfo: &mut Decompress, sync: &mut usize) -> Result<()> {
    let mut c;
    loop {
        c = cinfo.input_byte()? as i32;
        while c != 0xFF {
            cinfo.marker.discarded_bytes = cinfo.marker.discarded_bytes.wrapping_add(1);
            *sync = cinfo.src.pos;
            c = cinfo.input_byte()? as i32;
        }
        loop {
            c = cinfo.input_byte()? as i32;
            if c != 0xFF {
                break;
            }
        }
        if c != 0 {
            break;
        }
        cinfo.marker.discarded_bytes = cinfo.marker.discarded_bytes.wrapping_add(2);
        *sync = cinfo.src.pos;
    }
    if cinfo.marker.discarded_bytes != 0 {
        let d = cinfo.marker.discarded_bytes as i32;
        cinfo.warn(JWRN_EXTRANEOUS_DATA, &[d, c]);
        cinfo.marker.discarded_bytes = 0;
    }
    cinfo.unread_marker = c;
    Ok(())
}

// C: jdmarker.c:first_marker
fn first_marker(cinfo: &mut Decompress) -> Result<()> {
    let c = cinfo.input_byte()? as i32;
    let c2 = cinfo.input_byte()? as i32;
    if c != 0xFF || c2 != M_SOI {
        return Err(cinfo.errexit(JERR_NO_SOI, &[c, c2]));
    }
    cinfo.unread_marker = c2;
    Ok(())
}

/// The C marker routines copy `next_input_byte` into a local (`INPUT_VARS`) and write it back only on success
/// (`INPUT_SYNC`); an `ERREXIT` therefore leaves the source position where the routine started. This helper gives the
/// Rust routines (which advance `src.pos` directly) the same observable position on error.
fn synced<T>(cinfo: &mut Decompress, f: impl FnOnce(&mut Decompress) -> Result<T>) -> Result<T> {
    let pos = cinfo.src.pos;
    let len = cinfo.src.data.len();
    let r = f(cinfo);
    if r.is_err() {
        // After a fake-EOI refill the C source manager points at the 2-byte fake buffer.
        cinfo.src.pos = if cinfo.src.data.len() > len {
            cinfo.src.data.len() - 2
        } else {
            pos
        };
    }
    r
}

/// C: `read_markers`: read markers until SOS or EOI; returns `JPEG_REACHED_SOS` or `JPEG_REACHED_EOI`.
pub fn read_markers(cinfo: &mut Decompress) -> Result<i32> {
    loop {
        if cinfo.unread_marker == 0 {
            if !cinfo.marker.saw_soi {
                synced(cinfo, first_marker)?;
            } else {
                next_marker(cinfo)?;
            }
        }
        let m = cinfo.unread_marker;
        match m {
            M_SOI => synced(cinfo, get_soi)?,
            M_SOF0 | M_SOF1 => synced(cinfo, |c| get_sof(c, false, false, false))?,
            M_SOF2 => synced(cinfo, |c| get_sof(c, true, false, false))?,
            M_SOF3 => synced(cinfo, |c| get_sof(c, false, true, false))?,
            M_SOF9 => synced(cinfo, |c| get_sof(c, false, false, true))?,
            M_SOF10 => synced(cinfo, |c| get_sof(c, true, false, true))?,
            M_SOF11 => synced(cinfo, |c| get_sof(c, false, true, true))?,
            M_SOF5 | M_SOF6 | M_SOF7 | M_JPG | M_SOF13 | M_SOF14 | M_SOF15 => {
                return Err(cinfo.errexit(JERR_SOF_UNSUPPORTED, &[m]));
            }
            M_SOS => {
                synced(cinfo, get_sos)?;
                cinfo.unread_marker = 0;
                return Ok(JPEG_REACHED_SOS);
            }
            M_EOI => {
                cinfo.unread_marker = 0;
                return Ok(JPEG_REACHED_EOI);
            }
            M_DAC => synced(cinfo, get_dac)?,
            M_DHT => synced(cinfo, get_dht)?,
            M_DQT => synced(cinfo, get_dqt)?,
            M_DRI => synced(cinfo, get_dri)?,
            0xe0..=0xef => {
                let p = cinfo.marker.process_appn[(m - M_APP0) as usize];
                run_processor_synced(cinfo, p)?;
            }
            M_COM => {
                let p = cinfo.marker.process_com;
                run_processor_synced(cinfo, p)?;
            }
            0xd0..=0xd7 | M_TEM => {}
            M_DNL => synced(cinfo, skip_variable)?,
            _ => return Err(cinfo.errexit(JERR_UNKNOWN_MARKER, &[m])),
        }
        cinfo.unread_marker = 0;
    }
}

fn run_processor(cinfo: &mut Decompress, p: Processor) -> Result<()> {
    match p {
        Processor::Skip => skip_variable(cinfo),
        Processor::Interesting => get_interesting_appn(cinfo),
        Processor::Save => save_marker(cinfo),
    }
}

fn run_processor_synced(cinfo: &mut Decompress, p: Processor) -> Result<()> {
    match p {
        Processor::Save => run_processor(cinfo, p),
        _ => synced(cinfo, |c| run_processor(c, p)),
    }
}

/// C: `read_restart_marker` (exported for the entropy decoders).
pub fn read_restart_marker(cinfo: &mut Decompress) -> Result<()> {
    if cinfo.unread_marker == 0 {
        next_marker(cinfo)?;
    }
    if cinfo.unread_marker == M_RST0 + cinfo.marker.next_restart_num {
        cinfo.unread_marker = 0;
    } else {
        let desired = cinfo.marker.next_restart_num;
        jpeg_resync_to_restart(cinfo, desired)?;
    }
    cinfo.marker.next_restart_num = (cinfo.marker.next_restart_num + 1) & 7;
    Ok(())
}

/// C: `jpeg_resync_to_restart` (the default `resync_to_restart` of both source managers).
pub fn jpeg_resync_to_restart(cinfo: &mut Decompress, desired: i32) -> Result<()> {
    let mut marker = cinfo.unread_marker;
    cinfo.warn(JWRN_MUST_RESYNC, &[marker, desired]);
    loop {
        let action;
        if marker < M_SOF0 {
            action = 2;
        } else if !(M_RST0..=M_RST7).contains(&marker) {
            action = 3;
        } else if marker == M_RST0 + ((desired + 1) & 7) || marker == M_RST0 + ((desired + 2) & 7) {
            action = 3;
        } else if marker == M_RST0 + ((desired - 1) & 7) || marker == M_RST0 + ((desired - 2) & 7) {
            action = 2;
        } else {
            action = 1;
        }
        match action {
            1 => {
                cinfo.unread_marker = 0;
                return Ok(());
            }
            2 => {
                next_marker(cinfo)?;
                marker = cinfo.unread_marker;
            }
            _ => return Ok(()),
        }
    }
}
