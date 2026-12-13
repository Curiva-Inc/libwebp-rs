// Port of libwebp src/enc/syntax_enc.c
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! Header syntax writing.
#![allow(
    clippy::needless_range_loop,
    clippy::identity_op,
    clippy::manual_memcpy,
    clippy::manual_checked_ops
)]

use crate::types::{
    EncodingError, CHUNK_HEADER_SIZE, RIFF_HEADER_SIZE, TAG_SIZE, VP8X_CHUNK_SIZE,
    VP8_FRAME_HEADER_SIZE, VP8_MAX_PARTITION0_SIZE, VP8_MAX_PARTITION_SIZE, VP8_SIGNATURE,
};
use crate::utils::bit_writer::VP8BitWriter;
use crate::utils::misc::{put_le24, put_le32};

use super::picture::WebPPicture;
use super::tree::{vp8_code_intra_modes, vp8_write_probas};
use super::vp8i::{VP8EncFilterHeader, VP8Encoder, MAX_NUM_PARTITIONS, NUM_MB_SEGMENTS};

/// C: `ALPHA_FLAG` (mux_types.h).
const ALPHA_FLAG: u32 = 0x10;

//------------------------------------------------------------------------------
// Helper functions

// C: syntax_enc.c IsVP8XNeeded
fn is_vp8x_needed(enc: &VP8Encoder) -> bool {
    enc.has_alpha != 0 // Currently the only case when VP8X is needed.
}

/// C: webp_enc.c `WebPReportProgress`.
///
/// DEVIATION: local copy so that this module does not depend on `enc::webp` (owned by the driver port);
/// behaviour is identical.
pub(crate) fn webp_report_progress(
    pic: &mut WebPPicture,
    percent: i32,
    percent_store: &mut i32,
) -> bool {
    if percent != *percent_store {
        *percent_store = percent;
        if let Some(hook) = pic.progress_hook.clone() {
            if !(hook.borrow_mut())(percent) {
                // user abort requested
                return pic.set_error(EncodingError::UserAbort);
            }
        }
    }
    true // ok
}

/// `pic->writer(data, size, pic)` (a missing writer is a write failure).
fn pic_write(pic: &WebPPicture, data: &[u8]) -> bool {
    match pic.writer.as_ref() {
        Some(w) => (w.borrow_mut())(data),
        None => false,
    }
}

// C: syntax_enc.c PutPaddingByte
fn put_padding_byte(pic: &WebPPicture) -> bool {
    pic_write(pic, &[0u8])
}

//------------------------------------------------------------------------------
// Writers for header's various pieces (in order of appearance)

// C: syntax_enc.c PutRIFFHeader
fn put_riff_header(enc: &VP8Encoder, riff_size: usize) -> EncodingError {
    let mut riff: [u8; RIFF_HEADER_SIZE] = *b"RIFF\0\0\0\0WEBP";
    debug_assert!(riff_size == riff_size as u32 as usize);
    put_le32(&mut riff[TAG_SIZE..], riff_size as u32);
    if !pic_write(enc.pic, &riff) {
        return EncodingError::BadWrite;
    }
    EncodingError::Ok
}

// C: syntax_enc.c PutVP8XHeader
fn put_vp8x_header(enc: &VP8Encoder) -> EncodingError {
    let pic = &enc.pic;
    let mut vp8x = [0u8; CHUNK_HEADER_SIZE + VP8X_CHUNK_SIZE];
    vp8x[..4].copy_from_slice(b"VP8X");
    let mut flags = 0u32;

    debug_assert!(is_vp8x_needed(enc));
    debug_assert!(pic.width >= 1 && pic.height >= 1);

    if enc.has_alpha != 0 {
        flags |= ALPHA_FLAG;
    }

    put_le32(&mut vp8x[TAG_SIZE..], VP8X_CHUNK_SIZE as u32);
    put_le32(&mut vp8x[CHUNK_HEADER_SIZE..], flags);
    put_le24(&mut vp8x[CHUNK_HEADER_SIZE + 4..], pic.width - 1);
    put_le24(&mut vp8x[CHUNK_HEADER_SIZE + 7..], pic.height - 1);
    if !pic_write(pic, &vp8x) {
        return EncodingError::BadWrite;
    }
    EncodingError::Ok
}

// C: syntax_enc.c PutAlphaChunk
fn put_alpha_chunk(enc: &VP8Encoder) -> EncodingError {
    let pic = &enc.pic;
    let mut alpha_chunk_hdr = [0u8; CHUNK_HEADER_SIZE];
    alpha_chunk_hdr[..4].copy_from_slice(b"ALPH");

    debug_assert!(enc.has_alpha != 0);

    // Alpha chunk header.
    put_le32(&mut alpha_chunk_hdr[TAG_SIZE..], enc.alpha_data_size);
    if !pic_write(pic, &alpha_chunk_hdr) {
        return EncodingError::BadWrite;
    }

    // Alpha chunk data.
    if !pic_write(pic, &enc.alpha_data[..enc.alpha_data_size as usize]) {
        return EncodingError::BadWrite;
    }

    // Padding.
    if (enc.alpha_data_size & 1) != 0 && !put_padding_byte(pic) {
        return EncodingError::BadWrite;
    }
    EncodingError::Ok
}

// C: syntax_enc.c PutVP8Header
fn put_vp8_header(pic: &WebPPicture, vp8_size: usize) -> EncodingError {
    let mut vp8_chunk_hdr = [0u8; CHUNK_HEADER_SIZE];
    vp8_chunk_hdr[..4].copy_from_slice(b"VP8 ");
    debug_assert!(vp8_size == vp8_size as u32 as usize);
    put_le32(&mut vp8_chunk_hdr[TAG_SIZE..], vp8_size as u32);
    if !pic_write(pic, &vp8_chunk_hdr) {
        return EncodingError::BadWrite;
    }
    EncodingError::Ok
}

// C: syntax_enc.c PutVP8FrameHeader
fn put_vp8_frame_header(pic: &WebPPicture, profile: i32, size0: usize) -> EncodingError {
    let mut vp8_frm_hdr = [0u8; VP8_FRAME_HEADER_SIZE];

    if size0 >= VP8_MAX_PARTITION0_SIZE {
        // partition #0 is too big to fit
        return EncodingError::Partition0Overflow;
    }

    // Paragraph 9.1.
    let bits: u32 = ((profile as u32) << 1)                  // profile (3b)
        | (1 << 4)                                 // visible (1b)
        | ((size0 as u32) << 5); // partition length (19b)
    vp8_frm_hdr[0] = (bits & 0xff) as u8;
    vp8_frm_hdr[1] = ((bits >> 8) & 0xff) as u8;
    vp8_frm_hdr[2] = ((bits >> 16) & 0xff) as u8;
    // signature
    vp8_frm_hdr[3] = ((VP8_SIGNATURE >> 16) & 0xff) as u8;
    vp8_frm_hdr[4] = ((VP8_SIGNATURE >> 8) & 0xff) as u8;
    vp8_frm_hdr[5] = (VP8_SIGNATURE & 0xff) as u8;
    // dimensions
    vp8_frm_hdr[6] = (pic.width & 0xff) as u8;
    vp8_frm_hdr[7] = (pic.width >> 8) as u8;
    vp8_frm_hdr[8] = (pic.height & 0xff) as u8;
    vp8_frm_hdr[9] = (pic.height >> 8) as u8;

    if !pic_write(pic, &vp8_frm_hdr) {
        return EncodingError::BadWrite;
    }
    EncodingError::Ok
}

// C: syntax_enc.c PutWebPHeaders
fn put_webp_headers(enc: &mut VP8Encoder, size0: usize, vp8_size: usize, riff_size: usize) -> bool {
    let mut err = put_riff_header(enc, riff_size); // RIFF header.
    if err == EncodingError::Ok && is_vp8x_needed(enc) {
        err = put_vp8x_header(enc); // VP8X.
    }
    if err == EncodingError::Ok && enc.has_alpha != 0 {
        err = put_alpha_chunk(enc); // Alpha.
    }
    if err == EncodingError::Ok {
        err = put_vp8_header(enc.pic, vp8_size); // VP8 header.
    }
    if err == EncodingError::Ok {
        err = put_vp8_frame_header(enc.pic, enc.profile, size0); // VP8 frame header.
    }
    if err == EncodingError::Ok {
        return true; // All OK.
    }
    enc.pic.set_error(err)
}

// C: syntax_enc.c PutSegmentHeader (segmentation header)
fn put_segment_header(bw: &mut VP8BitWriter, enc: &VP8Encoder) {
    let hdr = &enc.segment_hdr;
    let proba = &enc.proba;
    if bw.put_bit_uniform((hdr.num_segments > 1) as i32) != 0 {
        // We always 'update' the quant and filter strength values
        let update_data = 1;
        bw.put_bit_uniform(hdr.update_map);
        if bw.put_bit_uniform(update_data) != 0 {
            // we always use absolute values, not relative ones
            bw.put_bit_uniform(1); // (segment_feature_mode = 1. Paragraph 9.3.)
            for s in 0..NUM_MB_SEGMENTS {
                bw.put_signed_bits(enc.dqm[s].quant, 7);
            }
            for s in 0..NUM_MB_SEGMENTS {
                bw.put_signed_bits(enc.dqm[s].fstrength, 6);
            }
        }
        if hdr.update_map != 0 {
            for s in 0..3 {
                if bw.put_bit_uniform((proba.segments[s] != 255) as i32) != 0 {
                    bw.put_bits(proba.segments[s] as u32, 8);
                }
            }
        }
    }
}

// C: syntax_enc.c PutFilterHeader (filtering parameters header)
fn put_filter_header(bw: &mut VP8BitWriter, hdr: &VP8EncFilterHeader) {
    let use_lf_delta = hdr.i4x4_lf_delta != 0;
    bw.put_bit_uniform(hdr.simple);
    bw.put_bits(hdr.level as u32, 6);
    bw.put_bits(hdr.sharpness as u32, 3);
    if bw.put_bit_uniform(use_lf_delta as i32) != 0 {
        // '0' is the default value for i4x4_lf_delta at frame #0.
        let need_update = hdr.i4x4_lf_delta != 0;
        if bw.put_bit_uniform(need_update as i32) != 0 {
            // we don't use ref_lf_delta => emit four 0 bits
            bw.put_bits(0, 4);
            // we use mode_lf_delta for i4x4
            bw.put_signed_bits(hdr.i4x4_lf_delta, 6);
            bw.put_bits(0, 3); // all others unused
        }
    }
}

// C: syntax_enc.c PutQuant (nominal quantization parameters)
fn put_quant(bw: &mut VP8BitWriter, enc: &VP8Encoder) {
    bw.put_bits(enc.base_quant as u32, 7);
    bw.put_signed_bits(enc.dq_y1_dc, 4);
    bw.put_signed_bits(enc.dq_y2_dc, 4);
    bw.put_signed_bits(enc.dq_y2_ac, 4);
    bw.put_signed_bits(enc.dq_uv_dc, 4);
    bw.put_signed_bits(enc.dq_uv_ac, 4);
}

// C: syntax_enc.c EmitPartitionsSize (partition sizes)
fn emit_partitions_size(enc: &mut VP8Encoder) -> bool {
    let mut buf = [0u8; 3 * (MAX_NUM_PARTITIONS - 1)];
    let mut p = 0usize;
    while p + 1 < enc.num_parts as usize {
        let part_size = enc.parts[p].size();
        if part_size >= VP8_MAX_PARTITION_SIZE {
            return enc.pic.set_error(EncodingError::PartitionOverflow);
        }
        buf[3 * p] = (part_size & 0xff) as u8;
        buf[3 * p + 1] = ((part_size >> 8) & 0xff) as u8;
        buf[3 * p + 2] = ((part_size >> 16) & 0xff) as u8;
        p += 1;
    }
    if p != 0 && !pic_write(enc.pic, &buf[..3 * p]) {
        return enc.pic.set_error(EncodingError::BadWrite);
    }
    true
}

//------------------------------------------------------------------------------

// C: syntax_enc.c GeneratePartition0
fn generate_partition0(enc: &mut VP8Encoder) -> bool {
    let mb_size = enc.mb_w * enc.mb_h;

    let pos1 = enc.bw.bit_pos();
    let (mut bw, ok) = VP8BitWriter::init((mb_size * 7 / 8) as usize); // ~7 bits per macroblock
    if !ok {
        return enc.pic.set_error(EncodingError::OutOfMemory);
    }
    bw.put_bit_uniform(0); // colorspace
    bw.put_bit_uniform(0); // clamp type

    put_segment_header(&mut bw, enc);
    put_filter_header(&mut bw, &enc.filter_hdr);
    bw.put_bits(
        match enc.num_parts {
            8 => 3,
            4 => 2,
            2 => 1,
            _ => 0,
        },
        2,
    );
    put_quant(&mut bw, enc);
    bw.put_bit_uniform(0); // no proba update
    vp8_write_probas(&mut bw, &enc.proba);
    let pos2 = bw.bit_pos();
    // VP8CodeIntraModes() writes through enc->bw
    enc.bw = bw;
    vp8_code_intra_modes(enc);
    enc.bw.finish();

    let pos3 = enc.bw.bit_pos();

    let alpha_data_size = enc.alpha_data_size as i32;
    if let Some(stats) = enc.pic.stats.as_mut() {
        stats.header_bytes[0] = ((pos2.wrapping_sub(pos1) + 7) >> 3) as i32;
        stats.header_bytes[1] = ((pos3.wrapping_sub(pos2) + 7) >> 3) as i32;
        stats.alpha_data_size = alpha_data_size;
    }
    if enc.bw.error {
        return enc.pic.set_error(EncodingError::OutOfMemory);
    }
    true
}

/// C: `VP8EncFreeBitWriters`.
pub fn vp8_enc_free_bit_writers(enc: &mut VP8Encoder) {
    enc.bw.wipe_out();
    for p in 0..enc.num_parts as usize {
        enc.parts[p].wipe_out();
    }
}

/// C: `VP8EncWrite`. Generates the final bitstream by coding the partition0 and headers, and appending an
/// assembly of all the pre-coded token partitions. Returns true if everything is ok.
pub fn vp8_enc_write(enc: &mut VP8Encoder) -> bool {
    let task_percent = 19;
    let percent_per_part = task_percent / enc.num_parts;
    let final_percent = enc.percent + task_percent;

    // Partition #0 with header and partition sizes
    let mut ok = generate_partition0(enc);
    if !ok {
        return false;
    }

    // Compute VP8 size
    let mut vp8_size = VP8_FRAME_HEADER_SIZE + enc.bw.size() + 3 * (enc.num_parts as usize - 1);
    for p in 0..enc.num_parts as usize {
        vp8_size += enc.parts[p].size();
    }
    let pad = vp8_size & 1;
    vp8_size += pad;

    // Compute RIFF size
    // At the minimum it is: "WEBPVP8 nnnn" + VP8 data size.
    let mut riff_size = TAG_SIZE + CHUNK_HEADER_SIZE + vp8_size;
    if is_vp8x_needed(enc) {
        // Add size for: VP8X header + data.
        riff_size += CHUNK_HEADER_SIZE + VP8X_CHUNK_SIZE;
    }
    if enc.has_alpha != 0 {
        // Add size for: ALPH header + data.
        let padded_alpha_size = enc.alpha_data_size as usize + (enc.alpha_data_size & 1) as usize;
        riff_size += CHUNK_HEADER_SIZE + padded_alpha_size;
    }
    // RIFF size should fit in 32-bits.
    if riff_size as u64 > 0xffff_fffe {
        return enc.pic.set_error(EncodingError::FileTooBig);
    }

    // Emit headers and partition #0
    {
        let part0 = std::mem::take(&mut enc.bw);
        let size0 = part0.size();
        ok = ok
            && put_webp_headers(enc, size0, vp8_size, riff_size)
            && pic_write(enc.pic, &part0.buf()[..size0])
            && emit_partitions_size(enc);
        // part0 dropped here: C VP8BitWriterWipeOut(bw) will free the internal buffer.
        enc.bw.wipe_out();
    }

    // Token partitions
    for p in 0..enc.num_parts as usize {
        let size = enc.parts[p].size();
        if size != 0 {
            ok = ok && pic_write(enc.pic, &enc.parts[p].buf()[..size]);
        }
        enc.parts[p].wipe_out(); // will free the internal buffer.
        let pct = enc.percent + percent_per_part;
        ok = ok && webp_report_progress(enc.pic, pct, &mut enc.percent);
    }

    // Padding byte
    if ok && pad != 0 {
        ok = put_padding_byte(enc.pic);
    }

    enc.coded_size = (CHUNK_HEADER_SIZE + riff_size) as i32;
    ok = ok && webp_report_progress(enc.pic, final_percent, &mut enc.percent);
    if !ok {
        enc.pic.set_error(EncodingError::BadWrite);
    }
    ok
}
