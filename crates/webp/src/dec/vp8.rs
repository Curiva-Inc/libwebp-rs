// Port of libwebp src/dec/vp8_dec.c (VP8 frame header parsing, residual decoding, main decode loop).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
#![allow(clippy::needless_range_loop)] // loops mirror the C index loops

use super::frame::{vp8_enter_critical, vp8_exit_critical, vp8_init_frame, vp8_process_row};
use super::io::{VP8Io, VP8IoHooks};
use super::quant::vp8_parse_quant;
use super::tree::{vp8_parse_intra_mode_row, vp8_parse_proba, vp8_reset_proba, K_BANDS};
use super::vp8i::*;
use crate::dsp::dec::vp8_transform_wht;
use crate::types::{VP8StatusCode, VP8_FRAME_HEADER_SIZE};
use crate::utils::bit_reader::VP8BitReader;

//------------------------------------------------------------------------------

// C: src/dec/vp8_dec.c:WebPGetDecoderVersion
pub fn webp_get_decoder_version() -> i32 {
    (DEC_MAJ_VERSION << 16) | (DEC_MIN_VERSION << 8) | DEC_REV_VERSION
}

//------------------------------------------------------------------------------
// VP8Decoder

// C: src/dec/vp8_dec.c:SetOk
pub fn vp8_set_ok(dec: &mut VP8Decoder) {
    dec.status = VP8StatusCode::Ok;
    dec.error_msg = "OK";
}

// C: src/dec/vp8_dec.c:VP8Status
pub fn vp8_status(dec: &VP8Decoder) -> VP8StatusCode {
    dec.status
}

// C: src/dec/vp8_dec.c:VP8StatusMessage
pub fn vp8_status_message(dec: &VP8Decoder) -> &'static str {
    dec.error_msg
}

// C: src/dec/vp8_dec.c:VP8SetError. Always returns false (C: 0).
pub fn vp8_set_error(dec: &mut VP8Decoder, error: VP8StatusCode, msg: &'static str) -> bool {
    // VP8_STATUS_SUSPENDED is only meaningful in incremental decoding.
    debug_assert!(dec.incremental || error != VP8StatusCode::Suspended);
    // The oldest error reported takes precedence over the new one.
    if dec.status == VP8StatusCode::Ok {
        dec.status = error;
        dec.error_msg = msg;
        dec.ready = false;
    }
    false
}

//------------------------------------------------------------------------------

// C: src/dec/vp8_dec.c:VP8CheckSignature
pub fn vp8_check_signature(data: &[u8]) -> bool {
    data.len() >= 3 && data[0] == 0x9d && data[1] == 0x01 && data[2] == 0x2a
}

// C: src/dec/vp8_dec.c:VP8GetInfo
/// Returns `Some((width, height))` when the header is valid (C returns 1 and fills the out-parameters).
pub fn vp8_get_info(data: &[u8], chunk_size: usize) -> Option<(i32, i32)> {
    if data.len() < VP8_FRAME_HEADER_SIZE {
        return None; // not enough data
    }
    // check signature
    if !vp8_check_signature(&data[3..]) {
        return None; // Wrong signature.
    }
    let bits = data[0] as u32 | ((data[1] as u32) << 8) | ((data[2] as u32) << 16);
    let key_frame = bits & 1 == 0;
    let w = (((data[7] as i32) << 8) | data[6] as i32) & 0x3fff;
    let h = (((data[9] as i32) << 8) | data[8] as i32) & 0x3fff;

    if !key_frame {
        return None; // Not a keyframe.
    }
    if (bits >> 1) & 7 > 3 {
        return None; // unknown profile
    }
    if (bits >> 4) & 1 == 0 {
        return None; // first frame is invisible!
    }
    if (bits >> 5) as usize >= chunk_size {
        // partition_length
        return None; // inconsistent size information.
    }
    if w == 0 || h == 0 {
        return None; // We don't support a zero width or height.
    }
    Some((w, h))
}

//------------------------------------------------------------------------------
// Header parsing

// C: src/dec/vp8_dec.c:ResetSegmentHeader
fn reset_segment_header(hdr: &mut VP8SegmentHeader) {
    hdr.use_segment = 0;
    hdr.update_map = 0;
    hdr.absolute_delta = 1;
    hdr.quantizer = [0; NUM_MB_SEGMENTS];
    hdr.filter_strength = [0; NUM_MB_SEGMENTS];
}

// C: src/dec/vp8_dec.c:ParseSegmentHeader (Paragraph 9.3)
fn parse_segment_header(
    br: &mut VP8BitReader,
    hdr: &mut VP8SegmentHeader,
    proba: &mut VP8Proba,
) -> bool {
    hdr.use_segment = br.get_value(1) as i32;
    if hdr.use_segment != 0 {
        hdr.update_map = br.get_value(1) as i32;
        if br.get_value(1) != 0 {
            // update data
            hdr.absolute_delta = br.get_value(1) as i32;
            for q in hdr.quantizer.iter_mut() {
                *q = if br.get_value(1) != 0 {
                    br.get_signed_value(7) as i8
                } else {
                    0
                };
            }
            for f in hdr.filter_strength.iter_mut() {
                *f = if br.get_value(1) != 0 {
                    br.get_signed_value(6) as i8
                } else {
                    0
                };
            }
        }
        if hdr.update_map != 0 {
            for s in proba.segments.iter_mut() {
                *s = if br.get_value(1) != 0 {
                    br.get_value(8) as u8
                } else {
                    255
                };
            }
        }
    } else {
        hdr.update_map = 0;
    }
    !br.eof
}

// C: src/dec/vp8_dec.c:ParsePartitions (Paragraph 9.5)
// Returns Suspended (incremental) / NotEnoughData when 'buf' lacks data, BitstreamError when a partition
// reader cannot be initialised, Ok otherwise.
fn parse_partitions<'a>(dec: &mut VP8Decoder<'a>, buf: &'a [u8]) -> VP8StatusCode {
    let size = buf.len();
    let mut sz = 0usize;
    let mut size_left = size;

    dec.num_parts_minus_one = (1u32 << dec.br.get_value(2)) - 1;
    let last_part = dec.num_parts_minus_one as usize;
    if size < 3 * last_part {
        // we can't even read the sizes with sz[]! That's a failure.
        return VP8StatusCode::NotEnoughData;
    }
    let mut part_start = last_part * 3;
    size_left -= last_part * 3;
    for part in dec.parts.iter_mut().take(last_part) {
        let mut psize =
            buf[sz] as usize | ((buf[sz + 1] as usize) << 8) | ((buf[sz + 2] as usize) << 16);
        if psize > size_left {
            psize = size_left;
        }
        let (r, ok) = VP8BitReader::init(&buf[part_start..part_start + psize]);
        *part = r;
        if !ok {
            return VP8StatusCode::BitstreamError;
        }
        part_start += psize;
        size_left -= psize;
        sz += 3;
    }
    let (r, ok) = VP8BitReader::init(&buf[part_start..part_start + size_left]);
    dec.parts[last_part] = r;
    if !ok {
        return VP8StatusCode::BitstreamError;
    }
    if part_start < size {
        return VP8StatusCode::Ok;
    }
    if dec.incremental {
        VP8StatusCode::Suspended // Init is ok, but there's not enough data
    } else {
        VP8StatusCode::NotEnoughData
    }
}

// C: src/dec/vp8_dec.c:ParseFilterHeader (Paragraph 9.4)
fn parse_filter_header(br: &mut VP8BitReader, dec: &mut VP8Decoder) -> bool {
    let hdr = &mut dec.filter_hdr;
    hdr.simple = br.get_value(1) as i32;
    hdr.level = br.get_value(6) as i32;
    hdr.sharpness = br.get_value(3) as i32;
    hdr.use_lf_delta = br.get_value(1) as i32;
    if hdr.use_lf_delta != 0 && br.get_value(1) != 0 {
        // update lf-delta?
        for d in hdr.ref_lf_delta.iter_mut() {
            if br.get_value(1) != 0 {
                *d = br.get_signed_value(6);
            }
        }
        for d in hdr.mode_lf_delta.iter_mut() {
            if br.get_value(1) != 0 {
                *d = br.get_signed_value(6);
            }
        }
    }
    dec.filter_type = if hdr.level == 0 {
        0
    } else if hdr.simple != 0 {
        1
    } else {
        2
    };
    !br.eof
}

// C: src/dec/vp8_dec.c:VP8GetHeaders (topmost call)
pub fn vp8_get_headers<'a>(dec: &mut VP8Decoder<'a>, io: &mut VP8Io<'a>) -> bool {
    vp8_set_ok(dec);
    let mut buf: &'a [u8] = io.data;
    if buf.len() < 4 {
        return vp8_set_error(dec, VP8StatusCode::NotEnoughData, "Truncated header.");
    }

    // Paragraph 9.1
    {
        let bits = buf[0] as u32 | ((buf[1] as u32) << 8) | ((buf[2] as u32) << 16);
        let frm_hdr = &mut dec.frm_hdr;
        frm_hdr.key_frame = (bits & 1 == 0) as u8;
        frm_hdr.profile = ((bits >> 1) & 7) as u8;
        frm_hdr.show = ((bits >> 4) & 1) as u8;
        frm_hdr.partition_length = bits >> 5;
        if frm_hdr.profile > 3 {
            return vp8_set_error(
                dec,
                VP8StatusCode::BitstreamError,
                "Incorrect keyframe parameters.",
            );
        }
        if frm_hdr.show == 0 {
            return vp8_set_error(
                dec,
                VP8StatusCode::UnsupportedFeature,
                "Frame not displayable.",
            );
        }
        buf = &buf[3..];
    }

    if dec.frm_hdr.key_frame != 0 {
        // Paragraph 9.2
        if buf.len() < 7 {
            return vp8_set_error(
                dec,
                VP8StatusCode::NotEnoughData,
                "cannot parse picture header",
            );
        }
        if !vp8_check_signature(buf) {
            return vp8_set_error(dec, VP8StatusCode::BitstreamError, "Bad code word");
        }
        let pic_hdr = &mut dec.pic_hdr;
        pic_hdr.width = ((((buf[4] as u32) << 8) | buf[3] as u32) & 0x3fff) as u16;
        pic_hdr.xscale = buf[4] >> 6; // ratio: 1, 5/4 5/3 or 2
        pic_hdr.height = ((((buf[6] as u32) << 8) | buf[5] as u32) & 0x3fff) as u16;
        pic_hdr.yscale = buf[6] >> 6;
        buf = &buf[7..];

        dec.mb_w = (pic_hdr.width as i32 + 15) >> 4;
        dec.mb_h = (pic_hdr.height as i32 + 15) >> 4;

        // Setup default output area (can be later modified during io->setup())
        io.width = pic_hdr.width as i32;
        io.height = pic_hdr.height as i32;
        // IMPORTANT! use some sane dimensions in crop* and scaled* fields.
        // So they can be used interchangeably without always testing for 'use_cropping'.
        io.use_cropping = 0;
        io.crop_top = 0;
        io.crop_left = 0;
        io.crop_right = io.width;
        io.crop_bottom = io.height;
        io.use_scaling = 0;
        io.scaled_width = io.width;
        io.scaled_height = io.height;

        io.mb_w = io.width; // for soundness
        io.mb_h = io.height; // ditto

        vp8_reset_proba(&mut dec.proba);
        reset_segment_header(&mut dec.segment_hdr);
    }

    // Check if we have all the partition #0 available, and initialize dec->br
    // to read this partition (and this partition only).
    let part_len = dec.frm_hdr.partition_length as usize;
    if part_len > buf.len() {
        return vp8_set_error(dec, VP8StatusCode::NotEnoughData, "bad partition length");
    }

    let (r, ok) = VP8BitReader::init(&buf[..part_len]);
    dec.br = r;
    if !ok {
        return vp8_set_error(
            dec,
            VP8StatusCode::BitstreamError,
            "cannot initialize bitreader",
        );
    }
    buf = &buf[part_len..];

    // The partition-0 reader is detached while it is parsed (C passes `&dec->br`).
    let mut br = std::mem::replace(&mut dec.br, super::vp8i::empty_bit_reader());
    if dec.frm_hdr.key_frame != 0 {
        dec.pic_hdr.colorspace = br.get_value(1) as u8;
        dec.pic_hdr.clamp_type = br.get_value(1) as u8;
    }
    if !parse_segment_header(&mut br, &mut dec.segment_hdr, &mut dec.proba) {
        dec.br = br;
        return vp8_set_error(
            dec,
            VP8StatusCode::BitstreamError,
            "cannot parse segment header",
        );
    }
    // Filter specs
    if !parse_filter_header(&mut br, dec) {
        dec.br = br;
        return vp8_set_error(
            dec,
            VP8StatusCode::BitstreamError,
            "cannot parse filter header",
        );
    }
    dec.br = br;
    let status = parse_partitions(dec, buf);
    if status != VP8StatusCode::Ok {
        return vp8_set_error(dec, status, "cannot parse partitions");
    }

    // quantizer change
    vp8_parse_quant(dec);

    // Frame buffer marking
    if dec.frm_hdr.key_frame == 0 {
        return vp8_set_error(dec, VP8StatusCode::UnsupportedFeature, "Not a key frame.");
    }

    let mut br = std::mem::replace(&mut dec.br, super::vp8i::empty_bit_reader());
    br.get_value(1); // ignore the value of 'update_proba'
    vp8_parse_proba(&mut br, dec);
    dec.br = br;

    // sanitized state
    dec.ready = true;
    true
}

//------------------------------------------------------------------------------
// Residual decoding (Paragraph 13.2 / 13.3)

static K_CAT3: [u8; 3] = [173, 148, 140];
static K_CAT4: [u8; 4] = [176, 155, 140, 135];
static K_CAT5: [u8; 5] = [180, 157, 141, 134, 130];
static K_CAT6: [u8; 11] = [254, 254, 243, 230, 196, 177, 153, 140, 133, 130, 129];
static K_CAT3456: [&[u8]; 4] = [&K_CAT3, &K_CAT4, &K_CAT5, &K_CAT6];
static K_ZIGZAG: [u8; 16] = [0, 1, 4, 8, 5, 2, 3, 6, 9, 12, 13, 10, 7, 11, 14, 15];

// C: src/dec/vp8_dec.c:GetLargeValue (see section 13-2 of RFC 6386)
#[inline(always)]
fn get_large_value(br: &mut VP8BitReader, p: &VP8ProbaArray) -> i32 {
    let v;
    if br.get_bit(p[3] as i32) == 0 {
        if br.get_bit(p[4] as i32) == 0 {
            v = 2;
        } else {
            v = 3 + br.get_bit(p[5] as i32);
        }
    } else if br.get_bit(p[6] as i32) == 0 {
        if br.get_bit(p[7] as i32) == 0 {
            v = 5 + br.get_bit(159);
        } else {
            let mut t = 7 + 2 * br.get_bit(165);
            t += br.get_bit(145);
            v = t;
        }
    } else {
        let bit1 = br.get_bit(p[8] as i32);
        let bit0 = br.get_bit(p[9 + bit1 as usize] as i32);
        let cat = (2 * bit1 + bit0) as usize;
        let mut t = 0;
        for &tab in K_CAT3456[cat] {
            t = 2 * t + br.get_bit(tab as i32);
        }
        v = t + 3 + (8 << cat);
    }
    v
}

// C: src/dec/vp8_dec.c:GetCoeffsFast
// Returns the position of the last non-zero coeff plus one. `prob` is `bands_ptr[t]` of C: the band of
// position n is `prob[K_BANDS[n]]`. `out` is the 16-coefficient block (C `out`).
fn get_coeffs(
    br: &mut VP8BitReader,
    prob: &[VP8BandProbas; NUM_BANDS],
    ctx: usize,
    dq: &QuantT,
    mut n: usize,
    out: &mut [i16],
) -> i32 {
    let mut p: &VP8ProbaArray = &prob[K_BANDS[n] as usize].probas[ctx];
    while n < 16 {
        if br.get_bit(p[0] as i32) == 0 {
            return n as i32; // previous coeff was last non-zero coeff
        }
        while br.get_bit(p[1] as i32) == 0 {
            // sequence of zero coeffs
            n += 1;
            p = &prob[K_BANDS[n] as usize].probas[0];
            if n == 16 {
                return 16;
            }
        }
        // non zero coeff
        let p_ctx = &prob[K_BANDS[n + 1] as usize].probas;
        let v;
        if br.get_bit(p[2] as i32) == 0 {
            v = 1;
            p = &p_ctx[1];
        } else {
            v = get_large_value(br, p);
            p = &p_ctx[2];
        }
        out[K_ZIGZAG[n] as usize] = br.get_signed(v).wrapping_mul(dq[(n > 0) as usize]) as i16;
        n += 1;
    }
    16
}

// C: src/dec/vp8_dec.c:NzCodeBits
#[inline]
fn nz_code_bits(mut nz_coeffs: u32, nz: i32, dc_nz: i32) -> u32 {
    nz_coeffs <<= 2;
    nz_coeffs |= if nz > 3 {
        3
    } else if nz > 1 {
        2
    } else {
        dc_nz as u32
    };
    nz_coeffs
}

// C: src/dec/vp8_dec.c:ParseResiduals
// `mb_x` is `dec->mb_x`; `mb` is `mb_info[mb_x + 1]` and `left_mb` is `mb_info[0]`.
fn parse_residuals(dec: &mut VP8Decoder, token_br: &mut VP8BitReader) -> bool {
    let mb_x = dec.mb_x as usize;
    let bands = &dec.proba.bands;
    let block = &mut dec.mb_data[mb_x];
    let q = dec.dqm[block.segment as usize];
    let mut mb = dec.mb_info[mb_x + 1];
    let mut left_mb = dec.mb_info[0];
    let mut dst = 0usize; // index into block.coeffs
    let mut non_zero_y = 0u32;
    let mut non_zero_uv = 0u32;
    let first: usize;
    let ac_proba: &[VP8BandProbas; NUM_BANDS];

    block.coeffs.fill(0);
    if block.is_i4x4 == 0 {
        // parse DC
        let mut dc = [0i16; 16];
        let ctx = (mb.nz_dc + left_mb.nz_dc) as usize;
        let nz = get_coeffs(token_br, &bands[1], ctx, &q.y2_mat, 0, &mut dc);
        mb.nz_dc = (nz > 0) as u8;
        left_mb.nz_dc = mb.nz_dc;
        if nz > 1 {
            // more than just the DC -> perform the full transform
            vp8_transform_wht(&dc, &mut block.coeffs);
        } else {
            // only DC is non-zero -> inlined simplified transform
            let dc0 = ((dc[0] as i32 + 3) >> 3) as i16;
            for i in (0..16 * 16).step_by(16) {
                block.coeffs[i] = dc0;
            }
        }
        first = 1;
        ac_proba = &bands[0];
    } else {
        first = 0;
        ac_proba = &bands[3];
    }

    let mut tnz = mb.nz & 0x0f;
    let mut lnz = left_mb.nz & 0x0f;
    for _y in 0..4 {
        let mut l = (lnz & 1) as u32;
        let mut nz_coeffs = 0u32;
        for _x in 0..4 {
            let ctx = (l + (tnz & 1) as u32) as usize;
            let nz = get_coeffs(
                token_br,
                ac_proba,
                ctx,
                &q.y1_mat,
                first,
                &mut block.coeffs[dst..dst + 16],
            );
            l = (nz > first as i32) as u32;
            tnz = (tnz >> 1) | ((l << 7) as u8);
            nz_coeffs = nz_code_bits(nz_coeffs, nz, (block.coeffs[dst] != 0) as i32);
            dst += 16;
        }
        tnz >>= 4;
        lnz = (lnz >> 1) | ((l << 7) as u8);
        non_zero_y = (non_zero_y << 8) | nz_coeffs;
    }
    let mut out_t_nz = tnz as u32;
    let mut out_l_nz = (lnz >> 4) as u32;

    let mut ch = 0;
    while ch < 4 {
        let mut nz_coeffs = 0u32;
        let mut tnz = (mb.nz >> (4 + ch)) as u32;
        let mut lnz = (left_mb.nz >> (4 + ch)) as u32;
        for _y in 0..2 {
            let mut l = lnz & 1;
            for _x in 0..2 {
                let ctx = (l + (tnz & 1)) as usize;
                let nz = get_coeffs(
                    token_br,
                    &bands[2],
                    ctx,
                    &q.uv_mat,
                    0,
                    &mut block.coeffs[dst..dst + 16],
                );
                l = (nz > 0) as u32;
                tnz = (tnz >> 1) | (l << 3);
                nz_coeffs = nz_code_bits(nz_coeffs, nz, (block.coeffs[dst] != 0) as i32);
                dst += 16;
            }
            tnz >>= 2;
            lnz = (lnz >> 1) | (l << 5);
        }
        // Note: we don't really need the per-4x4 details for U/V blocks.
        non_zero_uv |= nz_coeffs << (4 * ch);
        out_t_nz |= (tnz << 4) << ch;
        out_l_nz |= (lnz & 0xf0) << ch;
        ch += 2;
    }
    mb.nz = out_t_nz as u8;
    left_mb.nz = out_l_nz as u8;

    block.non_zero_y = non_zero_y;
    block.non_zero_uv = non_zero_uv;

    // We look at the mode-code of each block and check if some blocks have less
    // than three non-zero coeffs (code < 2). This is to avoid dithering flat and empty blocks.
    block.dither = if non_zero_uv & 0xaaaa != 0 {
        0
    } else {
        q.dither as u8
    };

    dec.mb_info[mb_x + 1] = mb;
    dec.mb_info[0] = left_mb;
    (non_zero_y | non_zero_uv) == 0 // will be used for further optimization
}

//------------------------------------------------------------------------------
// Main loop

// C: src/dec/vp8_dec.c:VP8DecodeMB
pub fn vp8_decode_mb(dec: &mut VP8Decoder, token_br: &mut VP8BitReader) -> bool {
    let mb_x = dec.mb_x as usize;
    let mut skip = if dec.use_skip_proba {
        dec.mb_data[mb_x].skip != 0
    } else {
        false
    };

    if !skip {
        skip = parse_residuals(dec, token_br);
    } else {
        dec.mb_info[0].nz = 0;
        dec.mb_info[mb_x + 1].nz = 0;
        let block = &mut dec.mb_data[mb_x];
        if block.is_i4x4 == 0 {
            dec.mb_info[0].nz_dc = 0;
            dec.mb_info[mb_x + 1].nz_dc = 0;
        }
        block.non_zero_y = 0;
        block.non_zero_uv = 0;
        block.dither = 0;
    }

    if dec.filter_type > 0 {
        // store filter info
        let block = &dec.mb_data[mb_x];
        let mut finfo = dec.fstrengths[block.segment as usize][block.is_i4x4 as usize];
        finfo.f_inner |= (!skip) as u8;
        dec.f_info[mb_x] = finfo;
    }

    !token_br.eof
}

// C: src/dec/vp8_dec.c:VP8InitScanline
pub fn vp8_init_scanline(dec: &mut VP8Decoder) {
    dec.mb_info[0].nz = 0;
    dec.mb_info[0].nz_dc = 0;
    dec.intra_l = [B_DC_PRED; 4];
    dec.mb_x = 0;
}

// C: src/dec/vp8_dec.c:ParseFrame
fn parse_frame<'a>(
    dec: &mut VP8Decoder<'a>,
    io: &mut VP8Io<'a>,
    hooks: &mut dyn VP8IoHooks,
) -> bool {
    dec.mb_y = 0;
    while dec.mb_y < dec.br_mb_y {
        // Parse bitstream for this row. The readers are detached while borrowed apart from `dec`
        // (C holds pointers into `dec->br` / `dec->parts[]`).
        let part = (dec.mb_y as u32 & dec.num_parts_minus_one) as usize;
        let mut br = std::mem::replace(&mut dec.br, empty_bit_reader());
        let ok = vp8_parse_intra_mode_row(&mut br, dec);
        dec.br = br;
        if !ok {
            return vp8_set_error(
                dec,
                VP8StatusCode::NotEnoughData,
                "Premature end-of-partition0 encountered.",
            );
        }
        let mut token_br = std::mem::replace(&mut dec.parts[part], empty_bit_reader());
        while dec.mb_x < dec.mb_w {
            if !vp8_decode_mb(dec, &mut token_br) {
                dec.parts[part] = token_br;
                return vp8_set_error(
                    dec,
                    VP8StatusCode::NotEnoughData,
                    "Premature end-of-file encountered.",
                );
            }
            dec.mb_x += 1;
        }
        dec.parts[part] = token_br;
        vp8_init_scanline(dec); // Prepare for next scanline

        // Reconstruct, filter and emit the row.
        if !vp8_process_row(dec, io, hooks) {
            return vp8_set_error(dec, VP8StatusCode::UserAbort, "Output aborted.");
        }
        dec.mb_y += 1;
    }
    true
}

// C: src/dec/vp8_dec.c:VP8Decode (main entry point)
pub fn vp8_decode<'a>(
    dec: &mut VP8Decoder<'a>,
    io: &mut VP8Io<'a>,
    hooks: &mut dyn VP8IoHooks,
) -> bool {
    if !dec.ready && !vp8_get_headers(dec, io) {
        return false;
    }
    debug_assert!(dec.ready);

    // Finish setting up the decoding parameter. Will call io->setup().
    let mut ok = vp8_enter_critical(dec, io, hooks) == VP8StatusCode::Ok;
    if ok {
        // good to go.
        // Will allocate memory and prepare everything.
        ok = vp8_init_frame(dec, io);

        // Main decoding loop
        if ok {
            ok = parse_frame(dec, io, hooks);
        }

        // Exit.
        ok &= vp8_exit_critical(dec, io, hooks);
    }

    if !ok {
        vp8_clear(dec);
        return false;
    }

    dec.ready = false;
    true
}

// C: src/dec/vp8_dec.c:VP8Clear
pub fn vp8_clear(dec: &mut VP8Decoder) {
    // WebPDeallocateAlphaMemory(dec): the alpha decoder object and plane are released.
    crate::dec::alpha::webp_deallocate_alpha_memory(dec);
    // WebPSafeFree(dec->mem)
    dec.intra_t = Vec::new();
    dec.yuv_t = Vec::new();
    dec.mb_info = Vec::new();
    dec.f_info = Vec::new();
    dec.yuv_b = Vec::new();
    dec.mb_data = Vec::new();
    dec.cache_y = Vec::new();
    dec.cache_u = Vec::new();
    dec.cache_v = Vec::new();
    dec.br = empty_bit_reader();
    dec.ready = false;
    // WebPGetWorkerInterface()->End(&dec->worker): dropping the state ends the worker thread.
    dec.mt = None;
}
