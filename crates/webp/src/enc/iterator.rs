// Port of libwebp src/enc/iterator_enc.c
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! VP8Iterator: block iterator. See `vp8i.rs` for the pointer -> offset conventions.

use crate::types::EncodingError;

use super::picture::WebPPicture;
use super::quant::VP8_SCAN;
use super::vp8i::*;

//------------------------------------------------------------------------------
// VP8Iterator
//------------------------------------------------------------------------------

// C: src/enc/webp_enc.c WebPReportProgress (not ported there yet: webp.rs is the driver's file).
// Returns false (and sets the error) when the user's hook requests an abort.
pub(crate) fn webp_report_progress(
    pic: &mut WebPPicture,
    percent: i32,
    percent_store: &mut i32,
) -> bool {
    if percent != *percent_store {
        *percent_store = percent;
        if let Some(hook) = pic.progress_hook.clone() {
            if !(hook.borrow_mut())(percent) {
                return pic.set_error(EncodingError::UserAbort);
            }
        }
    }
    true
}

// C: src/enc/iterator_enc.c:21 InitLeft
fn init_left(enc: &VP8Encoder, it: &mut VP8EncIterator) {
    let v = if it.y > 0 { 129 } else { 127 };
    it.yuv_left_mem[Y_LEFT_OFF - 1] = v;
    it.yuv_left_mem[U_LEFT_OFF - 1] = v;
    it.yuv_left_mem[V_LEFT_OFF - 1] = v;
    it.yuv_left_mem[Y_LEFT_OFF..Y_LEFT_OFF + 16].fill(129);
    it.yuv_left_mem[U_LEFT_OFF..U_LEFT_OFF + 8].fill(129);
    it.yuv_left_mem[V_LEFT_OFF..V_LEFT_OFF + 8].fill(129);
    it.left_nz[8] = 0;
    if enc.top_derr.is_some() {
        it.left_derr = [[0; 2]; 2];
    }
}

// C: src/enc/iterator_enc.c:32 InitTop
fn init_top(enc: &mut VP8Encoder) {
    enc.y_top.fill(127);
    enc.uv_top.fill(127);
    let mb_w = enc.mb_w as usize;
    enc.nz[NZ_ORIGIN..NZ_ORIGIN + mb_w].fill(0);
    if let Some(d) = enc.top_derr.as_mut() {
        d[..mb_w].fill([[0; 2]; 2]);
    }
}

// C: src/enc/iterator_enc.c:43 VP8IteratorSetRow
/// Reset iterator position to row `y`.
pub fn vp8_iterator_set_row(enc: &VP8Encoder, it: &mut VP8EncIterator, y: i32) {
    it.x = 0;
    it.y = y;
    // C: it->bw = &enc->parts[y & (enc->num_parts - 1)] (see VP8EncIterator::bw_index)
    it.preds = enc.preds_origin() + (y * 4 * enc.preds_w) as usize;
    it.nz = NZ_ORIGIN;
    it.mb = (y * enc.mb_w) as usize;
    it.y_top = 0;
    it.uv_top = 0;
    it.top_in_scratch = false;
    init_left(enc, it);
}

// C: src/enc/iterator_enc.c:55 VP8IteratorReset (restart a scan)
fn vp8_iterator_reset(enc: &mut VP8Encoder, it: &mut VP8EncIterator) {
    vp8_iterator_set_row(enc, it, 0);
    vp8_iterator_set_count_down(it, enc.mb_w * enc.mb_h); // default
    init_top(enc);
    it.bit_count = [[0; 3]; 4];
    it.do_trellis = 0;
}

// C: src/enc/iterator_enc.c:64 VP8IteratorSetCountDown
/// Set count down (=number of iterations to go).
pub fn vp8_iterator_set_count_down(it: &mut VP8EncIterator, count_down: i32) {
    it.count_down = count_down;
    it.count_down0 = count_down;
}

// C: src/enc/iterator_enc.c:68 VP8IteratorIsDone
/// Returns true if iteration is finished.
pub fn vp8_iterator_is_done(it: &VP8EncIterator) -> bool {
    it.count_down <= 0
}

// C: src/enc/iterator_enc.c:72 VP8IteratorInit
/// Must be called first. `it` is (re)initialised.
pub fn vp8_iterator_init(enc: &mut VP8Encoder, it: &mut VP8EncIterator) {
    it.yuv_out = YUV_OUT_OFF;
    it.yuv_out2 = YUV_OUT2_OFF;
    it.percent0 = enc.percent;
    vp8_iterator_reset(enc, it);
}

// C: src/enc/iterator_enc.c:88 VP8IteratorProgress
/// Report progression based on macroblock rows. Returns false for user-abort request.
pub fn vp8_iterator_progress(enc: &mut VP8Encoder, it: &VP8EncIterator, delta: i32) -> bool {
    if delta != 0 && enc.pic.progress_hook.is_some() {
        let done = it.count_down0 - it.count_down;
        let percent = if it.count_down0 <= 0 {
            it.percent0
        } else {
            it.percent0 + delta * done / it.count_down0
        };
        let mut store = enc.percent;
        let ok = webp_report_progress(enc.pic, percent, &mut store);
        enc.percent = store;
        return ok;
    }
    true
}

//------------------------------------------------------------------------------
// Import the source samples into the cache. Takes care of replicating
// boundary pixels if necessary.

// C: src/enc/iterator_enc.c:107 ImportBlock
// `src` starts at the first source sample of the block, `dst` is the BPS-strided destination.
fn import_block(src: &[u8], src_stride: usize, dst: &mut [u8], w: usize, h: usize, size: usize) {
    for i in 0..h {
        dst[i * BPS..i * BPS + w].copy_from_slice(&src[i * src_stride..i * src_stride + w]);
        if w < size {
            let v = dst[i * BPS + w - 1];
            dst[i * BPS + w..i * BPS + size].fill(v);
        }
    }
    for i in h..size {
        dst.copy_within((i - 1) * BPS..(i - 1) * BPS + size, i * BPS);
    }
}

// C: src/enc/iterator_enc.c:123 ImportLine
// `src[0]` is the first sample; the following ones are `src_stride` apart.
fn import_line(src: &[u8], src_stride: usize, dst: &mut [u8], len: usize, total_len: usize) {
    for i in 0..len {
        dst[i] = src[i * src_stride];
    }
    for i in len..total_len {
        dst[i] = dst[len - 1];
    }
}

// C: src/enc/iterator_enc.c:129 VP8IteratorImport
/// Import uncompressed samples from source. If `import_boundary` (C: `tmp_32 != NULL`), import boundary
/// samples too (top samples go to `it.top_scratch`, and `y_top`/`uv_top` point to it).
pub fn vp8_iterator_import(enc: &VP8Encoder, it: &mut VP8EncIterator, import_boundary: bool) {
    let x = it.x as isize;
    let y = it.y as isize;
    let pic: &WebPPicture = enc.pic;
    let ys = pic.y_stride as isize;
    let uvs = pic.uv_stride as isize;
    let yoff = (y * ys + x) * 16;
    let uoff = (y * uvs + x) * 8;
    let w = (pic.width - it.x * 16).min(16) as usize;
    let h = (pic.height - it.y * 16).min(16) as usize;
    let uv_w = (w + 1) >> 1;
    let uv_h = (h + 1) >> 1;

    import_block(
        &pic.y[yoff as usize..],
        ys as usize,
        &mut it.yuv_mem[Y_OFF_ENC..],
        w,
        h,
        16,
    );
    import_block(
        &pic.u[uoff as usize..],
        uvs as usize,
        &mut it.yuv_mem[U_OFF_ENC..],
        uv_w,
        uv_h,
        8,
    );
    import_block(
        &pic.v[uoff as usize..],
        uvs as usize,
        &mut it.yuv_mem[V_OFF_ENC..],
        uv_w,
        uv_h,
        8,
    );

    if !import_boundary {
        return;
    }

    // Import source (uncompressed) samples into boundary.
    if it.x == 0 {
        init_left(enc, it);
    } else {
        if it.y == 0 {
            it.yuv_left_mem[Y_LEFT_OFF - 1] = 127;
            it.yuv_left_mem[U_LEFT_OFF - 1] = 127;
            it.yuv_left_mem[V_LEFT_OFF - 1] = 127;
        } else {
            it.yuv_left_mem[Y_LEFT_OFF - 1] = pic.y[(yoff - 1 - ys) as usize];
            it.yuv_left_mem[U_LEFT_OFF - 1] = pic.u[(uoff - 1 - uvs) as usize];
            it.yuv_left_mem[V_LEFT_OFF - 1] = pic.v[(uoff - 1 - uvs) as usize];
        }
        let mem = &mut it.yuv_left_mem;
        import_line(
            &pic.y[(yoff - 1) as usize..],
            ys as usize,
            &mut mem[Y_LEFT_OFF..],
            h,
            16,
        );
        import_line(
            &pic.u[(uoff - 1) as usize..],
            uvs as usize,
            &mut mem[U_LEFT_OFF..],
            uv_h,
            8,
        );
        import_line(
            &pic.v[(uoff - 1) as usize..],
            uvs as usize,
            &mut mem[V_LEFT_OFF..],
            uv_h,
            8,
        );
    }

    it.y_top = 0;
    it.uv_top = 16;
    it.top_in_scratch = true;
    if it.y == 0 {
        it.top_scratch.fill(127);
    } else {
        let t = &mut it.top_scratch;
        import_line(&pic.y[(yoff - ys) as usize..], 1, &mut t[0..], w, 16);
        import_line(&pic.u[(uoff - uvs) as usize..], 1, &mut t[16..], uv_w, 8);
        import_line(
            &pic.v[(uoff - uvs) as usize..],
            1,
            &mut t[16 + 8..],
            uv_w,
            8,
        );
    }
}

//------------------------------------------------------------------------------
// Copy back the compressed samples into user space if requested.

// C: src/enc/iterator_enc.c:182 ExportBlock
fn export_block(src: &[u8], dst: &mut [u8], dst_stride: usize, w: usize, h: usize) {
    for j in 0..h {
        dst[j * dst_stride..j * dst_stride + w].copy_from_slice(&src[j * BPS..j * BPS + w]);
    }
}

// C: src/enc/iterator_enc.c:190 VP8IteratorExport
/// Export decimated samples (only if `config->show_compressed`).
pub fn vp8_iterator_export(enc: &mut VP8Encoder, it: &VP8EncIterator) {
    if enc.config.show_compressed != 0 {
        let x = it.x as isize;
        let y = it.y as isize;
        let out = it.yuv_out;
        let pic = &mut *enc.pic;
        let ys = pic.y_stride as isize;
        let uvs = pic.uv_stride as isize;
        let yoff = ((y * ys + x) * 16) as usize;
        let uoff = ((y * uvs + x) * 8) as usize;
        let mut w = pic.width - it.x * 16;
        let mut h = pic.height - it.y * 16;
        if w > 16 {
            w = 16;
        }
        if h > 16 {
            h = 16;
        }

        // Luma plane
        export_block(
            &it.yuv_mem[out + Y_OFF_ENC..],
            &mut pic.y[yoff..],
            ys as usize,
            w as usize,
            h as usize,
        );

        {
            // U/V planes
            let uv_w = ((w + 1) >> 1) as usize;
            let uv_h = ((h + 1) >> 1) as usize;
            export_block(
                &it.yuv_mem[out + U_OFF_ENC..],
                &mut pic.u[uoff..],
                uvs as usize,
                uv_w,
                uv_h,
            );
            export_block(
                &it.yuv_mem[out + V_OFF_ENC..],
                &mut pic.v[uoff..],
                uvs as usize,
                uv_w,
                uv_h,
            );
        }
    }
}

//------------------------------------------------------------------------------
// Non-zero contexts setup/teardown

// Nz bits:
//  0  1  2  3  Y
//  4  5  6  7
//  8  9 10 11
// 12 13 14 15
// 16 17        U
// 18 19
// 20 21        V
// 22 23
// 24           DC-intra16

#[inline(always)]
fn bit(nz: u32, n: u32) -> i32 {
    ((nz >> n) & 1) as i32
}

// C: src/enc/iterator_enc.c:241 VP8IteratorNzToBytes
/// Convert packed context to byte array.
pub fn vp8_iterator_nz_to_bytes(enc: &VP8Encoder, it: &mut VP8EncIterator) {
    let tnz = enc.nz[it.nz];
    let lnz = enc.nz[it.nz - 1];
    let top_nz = &mut it.top_nz;
    let left_nz = &mut it.left_nz;

    // Top-Y
    top_nz[0] = bit(tnz, 12);
    top_nz[1] = bit(tnz, 13);
    top_nz[2] = bit(tnz, 14);
    top_nz[3] = bit(tnz, 15);
    // Top-U
    top_nz[4] = bit(tnz, 18);
    top_nz[5] = bit(tnz, 19);
    // Top-V
    top_nz[6] = bit(tnz, 22);
    top_nz[7] = bit(tnz, 23);
    // DC
    top_nz[8] = bit(tnz, 24);

    // left-Y
    left_nz[0] = bit(lnz, 3);
    left_nz[1] = bit(lnz, 7);
    left_nz[2] = bit(lnz, 11);
    left_nz[3] = bit(lnz, 15);
    // left-U
    left_nz[4] = bit(lnz, 17);
    left_nz[5] = bit(lnz, 19);
    // left-V
    left_nz[6] = bit(lnz, 21);
    left_nz[7] = bit(lnz, 23);
    // left-DC is special, iterated separately
}

// C: src/enc/iterator_enc.c:276 VP8IteratorBytesToNz
pub fn vp8_iterator_bytes_to_nz(enc: &mut VP8Encoder, it: &VP8EncIterator) {
    let mut nz: u32 = 0;
    let top_nz = &it.top_nz;
    let left_nz = &it.left_nz;
    let u = |v: i32, s: u32| (v as u32) << s;
    // top
    nz |= u(top_nz[0], 12) | u(top_nz[1], 13);
    nz |= u(top_nz[2], 14) | u(top_nz[3], 15);
    nz |= u(top_nz[4], 18) | u(top_nz[5], 19);
    nz |= u(top_nz[6], 22) | u(top_nz[7], 23);
    nz |= u(top_nz[8], 24); // we propagate the _top_ bit, esp. for intra4
                            // left. left_nz[3], [5] and [7] are already set, as top_nz[3], [5], [7].
    nz |= u(left_nz[0], 3) | u(left_nz[1], 7);
    nz |= u(left_nz[2], 11);
    nz |= u(left_nz[4], 17) | u(left_nz[6], 21);

    enc.nz[it.nz] = nz;
}

//------------------------------------------------------------------------------
// Advance to the next position, doing the bookkeeping.

// C: src/enc/iterator_enc.c:299 VP8IteratorSaveBoundary
/// Save the `yuv_out` boundary values to `top`/`left` arrays for next iterations.
pub fn vp8_iterator_save_boundary(enc: &mut VP8Encoder, it: &mut VP8EncIterator) {
    let out = it.yuv_out;
    let ysrc = out + Y_OFF_ENC;
    let uvsrc = out + U_OFF_ENC;
    // C reads `it->y_top` / `it->uv_top`, which point into `enc` (iterator used for coding, not analysis).
    debug_assert!(!it.top_in_scratch);
    if it.x < enc.mb_w - 1 {
        // left
        for i in 0..16 {
            it.yuv_left_mem[Y_LEFT_OFF + i] = it.yuv_mem[ysrc + 15 + i * BPS];
        }
        for i in 0..8 {
            it.yuv_left_mem[U_LEFT_OFF + i] = it.yuv_mem[uvsrc + 7 + i * BPS];
            it.yuv_left_mem[V_LEFT_OFF + i] = it.yuv_mem[uvsrc + 15 + i * BPS];
        }
        // top-left (before 'top'!)
        it.yuv_left_mem[Y_LEFT_OFF - 1] = enc.y_top[it.y_top + 15];
        it.yuv_left_mem[U_LEFT_OFF - 1] = enc.uv_top[it.uv_top + 7];
        it.yuv_left_mem[V_LEFT_OFF - 1] = enc.uv_top[it.uv_top + 8 + 7];
    }
    if it.y < enc.mb_h - 1 {
        // top
        enc.y_top[it.y_top..it.y_top + 16]
            .copy_from_slice(&it.yuv_mem[ysrc + 15 * BPS..ysrc + 15 * BPS + 16]);
        enc.uv_top[it.uv_top..it.uv_top + 16]
            .copy_from_slice(&it.yuv_mem[uvsrc + 7 * BPS..uvsrc + 7 * BPS + 16]);
    }
}

// C: src/enc/iterator_enc.c:326 VP8IteratorNext
/// Go to next macroblock. Returns false if finished.
pub fn vp8_iterator_next(enc: &VP8Encoder, it: &mut VP8EncIterator) -> bool {
    it.x += 1;
    if it.x == enc.mb_w {
        let y = it.y + 1;
        vp8_iterator_set_row(enc, it, y);
    } else {
        it.preds += 4;
        it.mb += 1;
        it.nz += 1;
        it.y_top += 16;
        it.uv_top += 16;
    }
    it.count_down -= 1;
    0 < it.count_down
}

//------------------------------------------------------------------------------
// Helper function to set mode properties

// C: src/enc/iterator_enc.c:342 VP8SetIntra16Mode
pub fn vp8_set_intra16_mode(enc: &mut VP8Encoder, it: &VP8EncIterator, mode: i32) {
    let mut preds = it.preds;
    for _ in 0..4 {
        enc.preds[preds..preds + 4].fill(mode as u8);
        preds += enc.preds_w as usize;
    }
    enc.mb_info[it.mb].type_ = 1;
}

// C: src/enc/iterator_enc.c:351 VP8SetIntra4Mode
pub fn vp8_set_intra4_mode(enc: &mut VP8Encoder, it: &VP8EncIterator, modes: &[u8]) {
    let mut preds = it.preds;
    for y in 0..4 {
        enc.preds[preds..preds + 4].copy_from_slice(&modes[y * 4..y * 4 + 4]);
        preds += enc.preds_w as usize;
    }
    enc.mb_info[it.mb].type_ = 0;
}

// C: src/enc/iterator_enc.c:361 VP8SetIntraUVMode
pub fn vp8_set_intra_uv_mode(enc: &mut VP8Encoder, it: &VP8EncIterator, mode: i32) {
    enc.mb_info[it.mb].uv_mode = mode as u8;
}

// C: src/enc/iterator_enc.c:365 VP8SetSkip
pub fn vp8_set_skip(enc: &mut VP8Encoder, it: &VP8EncIterator, skip: i32) {
    enc.mb_info[it.mb].skip = skip as u8;
}

// C: src/enc/iterator_enc.c:369 VP8SetSegment
pub fn vp8_set_segment(enc: &mut VP8Encoder, it: &VP8EncIterator, segment: i32) {
    enc.mb_info[it.mb].segment = segment as u8;
}

//------------------------------------------------------------------------------
// Intra4x4 sub-blocks iteration
//
//  We store and update the boundary samples into an array of 37 pixels. They
//  are updated as we iterate and reconstructs each intra4x4 blocks in turn.
//  The position of the samples has the snake pattern described in iterator_enc.c.

/// C: `VP8TopLeftI4`: position of the top sample to pass to the prediction functions.
const VP8_TOP_LEFT_I4: [u8; 16] = [17, 21, 25, 29, 13, 17, 21, 25, 9, 13, 17, 21, 5, 9, 13, 17];

// C: src/enc/iterator_enc.c:409 VP8IteratorStartI4
pub fn vp8_iterator_start_i4(enc: &VP8Encoder, it: &mut VP8EncIterator) {
    it.i4 = 0; // first 4x4 sub-block
    it.i4_top = VP8_TOP_LEFT_I4[0] as usize;

    // Import the boundary samples
    debug_assert!(!it.top_in_scratch);
    for i in 0..17 {
        // left (C: y_left[15 - i], i == 16 is the top-left corner y_left[-1])
        it.i4_boundary[i] = it.yuv_left_mem[Y_LEFT_OFF + 15 - i];
    }
    for i in 0..16 {
        // top
        it.i4_boundary[17 + i] = enc.y_top[it.y_top + i];
    }
    // top-right samples have a special case on the far right of the picture
    if it.x < enc.mb_w - 1 {
        for i in 16..16 + 4 {
            it.i4_boundary[17 + i] = enc.y_top[it.y_top + i];
        }
    } else {
        // else, replicate the last valid pixel four times
        for i in 16..16 + 4 {
            it.i4_boundary[17 + i] = it.i4_boundary[17 + 15];
        }
    }
    vp8_iterator_nz_to_bytes(enc, it); // import the non-zero context
}

// C: src/enc/iterator_enc.c:451 VP8IteratorRotateI4
/// Returns true if not done. `yuv_out` is the offset (in `it.yuv_mem`) of the luma block being reconstructed
/// (C: `it->yuv_out + Y_OFF_ENC`, `it->yuv_out2 + Y_OFF_ENC`, ...).
pub fn vp8_iterator_rotate_i4(it: &mut VP8EncIterator, yuv_out: usize) -> bool {
    let blk = yuv_out + VP8_SCAN[it.i4 as usize] as usize;
    let top = it.i4_top;

    // Update the cache with 7 fresh samples
    for i in 0..=3 {
        it.i4_boundary[top - 4 + i] = it.yuv_mem[blk + i + 3 * BPS]; // store future top samples
    }
    if (it.i4 & 3) != 3 {
        // if not on the right sub-blocks #3, #7, #11, #15
        for i in 0..=2 {
            // store future left samples
            it.i4_boundary[top + i] = it.yuv_mem[blk + 3 + (2 - i) * BPS];
        }
    } else {
        // else replicate top-right samples, as says the specs.
        for i in 0..=3 {
            it.i4_boundary[top + i] = it.i4_boundary[top + i + 4];
        }
    }
    // move pointers to next sub-block
    it.i4 += 1;
    if it.i4 == 16 {
        // we're done
        return false;
    }

    it.i4_top = VP8_TOP_LEFT_I4[it.i4 as usize] as usize;
    true
}
