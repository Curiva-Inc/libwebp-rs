//! Shared helpers for the enc_vp8frame_* tests: a plain-field `VP8Encoder` builder.
#![allow(dead_code)]
use webp::enc::config::WebPConfig;
use webp::enc::picture::WebPPicture;
use webp::enc::token::VP8TBuffer;
use webp::enc::vp8i::*;
use webp::utils::bit_writer::VP8BitWriter;

/// Builds a zero-state encoder (all counters 0, no alpha, no lf_stats) with the C-equivalent buffers sized for
/// `mb_w x mb_h` macroblocks (`preds` has the `1 + preds_w` origin offset, `nz`/`y_top` as `VP8NewEncoder`).
pub fn new_enc<'a>(
    config: &'a WebPConfig,
    pic: &'a mut WebPPicture,
    mb_w: i32,
    mb_h: i32,
) -> VP8Encoder<'a> {
    let preds_w = 4 * mb_w + 1;
    let preds_h = 4 * mb_h + 1;
    VP8Encoder {
        config,
        pic,
        filter_hdr: VP8EncFilterHeader::default(),
        segment_hdr: VP8EncSegmentHeader::default(),
        profile: 0,
        mb_w,
        mb_h,
        preds_w,
        num_parts: 1,
        bw: VP8BitWriter::default(),
        parts: std::array::from_fn(|_| VP8BitWriter::default()),
        tokens: VP8TBuffer::init(0),
        percent: 0,
        has_alpha: 0,
        alpha_data: Vec::new(),
        alpha_data_size: 0,
        alpha_worker: Default::default(),
        alpha_result: None,
        dqm: std::array::from_fn(|_| VP8SegmentInfo::default()),
        base_quant: 0,
        alpha: 0,
        uv_alpha: 0,
        dq_y1_dc: 0,
        dq_y2_dc: 0,
        dq_y2_ac: 0,
        dq_uv_dc: 0,
        dq_uv_ac: 0,
        proba: VP8EncProba::default(),
        sse: [0; 4],
        sse_count: 0,
        coded_size: 0,
        residual_bytes: [[0; 4]; 3],
        block_count: [0; 3],
        method: 0,
        rd_opt_level: VP8RDLevel::None,
        max_i4_header_bits: 0,
        mb_header_limit: 0,
        thread_level: 0,
        do_search: 0,
        use_tokens: 0,
        mb_info: vec![VP8MBInfo::default(); (mb_w * mb_h) as usize],
        preds: vec![0u8; (preds_w * preds_h) as usize],
        nz: vec![0u32; (mb_w + 2) as usize],
        y_top: vec![0u8; (mb_w * 16 * 2 + 64) as usize],
        uv_top: vec![0u8; (mb_w * 16 + 64) as usize],
        lf_stats: None,
        top_derr: None,
    }
}
