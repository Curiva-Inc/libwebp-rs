// Port of examples/webpinfo.c.
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! `webpinfo`: dumps the chunk structure of a WebP file.

use crate::util::read_file;
use crate::{err, out, Ctx};
use webp::dec::buffer::WebPBitstreamFeatures;
use webp::dec::vp8::webp_get_decoder_version;
use webp::dec::webp::webp_get_features;
use webp::mux::muxinternal::{ALPHA_FLAG, ANIMATION_FLAG, EXIF_FLAG, ICCP_FLAG, XMP_FLAG};
use webp::types::*;

const K_FORMATS: [&str; 3] = ["Unknown", "Lossy", "Lossless"];
const K_LOSSLESS_TRANSFORMS: [&str; 4] = [
    "Predictor",
    "Cross Color",
    "Subtract Green",
    "Color Indexing",
];
const K_ALPHA_FILTER_METHODS: [&str; 4] = ["None", "Horizontal", "Vertical", "Gradient"];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Status {
    Ok,
    TruncatedData,
    ParseError,
    InvalidParam,
    BitstreamError,
    MissingData,
    InvalidCommand,
}

const CHUNK_VP8: usize = 0;
const CHUNK_VP8L: usize = 1;
const CHUNK_VP8X: usize = 2;
const CHUNK_ALPHA: usize = 3;
const CHUNK_ANIM: usize = 4;
const CHUNK_ANMF: usize = 5;
const CHUNK_ICCP: usize = 6;
const CHUNK_EXIF: usize = 7;
const CHUNK_XMP: usize = 8;
const CHUNK_UNKNOWN: usize = 9;
const CHUNK_TYPES: usize = CHUNK_UNKNOWN;

const K_TAGS: [&[u8; 4]; CHUNK_TYPES] = [
    b"VP8 ", b"VP8L", b"VP8X", b"ALPH", b"ANIM", b"ANMF", b"ICCP", b"EXIF", b"XMP ",
];

struct ChunkData {
    offset: usize,
    size: usize,
    id: usize,
}

#[derive(Default)]
struct Info {
    canvas_width: i32,
    canvas_height: i32,
    loop_count: i32,
    num_frames: i32,
    chunk_counts: [i32; CHUNK_TYPES],
    anmf_subchunk_counts: [i32; 3],
    bgcolor: u32,
    feature_flags: i32,
    has_alpha: i32,
    frame_width: i32,
    frame_height: i32,
    anim_frame_data_size: usize,
    is_processing_anim_frame: bool,
    seen_alpha_subchunk: bool,
    seen_image_subchunk: bool,
    quiet: bool,
    show_diagnosis: bool,
    show_summary: bool,
    num_warnings: i32,
    parse_bitstream: bool,
}

fn get_le16(d: &[u8]) -> i32 {
    d[0] as i32 | ((d[1] as i32) << 8)
}
fn get_le24(d: &[u8]) -> i32 {
    get_le16(d) | ((d[2] as i32) << 16)
}
fn get_le32(d: &[u8]) -> u32 {
    get_le16(d) as u32 | ((get_le16(&d[2..]) as u32) << 16)
}

struct Mem<'a> {
    buf: &'a [u8],
    start: usize,
    end: usize,
}

fn log_error(ctx: &mut Ctx, w: &Info, msg: &str) {
    if w.show_diagnosis {
        err!(ctx, "Error: {}\n", msg);
    }
}
fn log_warn(ctx: &mut Ctx, w: &mut Info, msg: &str) {
    if w.show_diagnosis {
        err!(ctx, "Warning: {}\n", msg);
    }
    w.num_warnings += 1;
}

// ---- Lossy bitstream analysis.

// C: GetBits (MSB first).
fn get_bits(data: &[u8], nb: usize, val: &mut i32, bit_pos: &mut u64) -> bool {
    *val = 0;
    for _ in 0..nb {
        let p = *bit_pos;
        *bit_pos += 1;
        if (p >> 3) as usize >= data.len() {
            return false;
        }
        let bit = (data[(p >> 3) as usize] & (128 >> (p & 7))) != 0;
        *val = (*val << 1) | bit as i32;
    }
    true
}

fn get_signed_bits(data: &[u8], nb: usize, val: &mut i32, bit_pos: &mut u64) -> bool {
    let mut sign = 0;
    if !get_bits(data, nb, val, bit_pos) {
        return false;
    }
    if !get_bits(data, 1, &mut sign, bit_pos) {
        return false;
    }
    if sign != 0 {
        *val = -*val;
    }
    true
}

macro_rules! get_bits {
    ($ctx:expr, $w:expr, $data:expr, $bp:expr, $v:expr, $n:expr) => {
        if !get_bits($data, $n, &mut $v, $bp) {
            log_error($ctx, $w, "Truncated lossy bitstream.");
            return Status::TruncatedData;
        }
    };
}
macro_rules! get_signed_bits {
    ($ctx:expr, $w:expr, $data:expr, $bp:expr, $v:expr, $n:expr) => {
        if !get_signed_bits($data, $n, &mut $v, $bp) {
            log_error($ctx, $w, "Truncated lossy bitstream.");
            return Status::TruncatedData;
        }
    };
}

fn parse_lossy_segment_header(ctx: &mut Ctx, w: &Info, data: &[u8], bp: &mut u64) -> Status {
    let mut use_segment = 0;
    get_bits!(ctx, w, data, bp, use_segment, 1);
    out!(ctx, "  Use segment:      {}\n", use_segment);
    if use_segment != 0 {
        let (mut update_map, mut update_data) = (0, 0);
        get_bits!(ctx, w, data, bp, update_map, 1);
        get_bits!(ctx, w, data, bp, update_data, 1);
        out!(
            ctx,
            "  Update map:       {}\n  Update data:      {}\n",
            update_map,
            update_data
        );
        if update_data != 0 {
            let mut a_delta = 0;
            let mut quantizer = [0i32; 4];
            let mut filter_strength = [0i32; 4];
            get_bits!(ctx, w, data, bp, a_delta, 1);
            out!(ctx, "  Absolute delta:   {}\n", a_delta);
            for q in quantizer.iter_mut() {
                let mut bit = 0;
                get_bits!(ctx, w, data, bp, bit, 1);
                if bit != 0 {
                    get_signed_bits!(ctx, w, data, bp, *q, 7);
                }
            }
            for f in filter_strength.iter_mut() {
                let mut bit = 0;
                get_bits!(ctx, w, data, bp, bit, 1);
                if bit != 0 {
                    get_signed_bits!(ctx, w, data, bp, *f, 6);
                }
            }
            out!(
                ctx,
                "  Quantizer:        {} {} {} {}\n",
                quantizer[0],
                quantizer[1],
                quantizer[2],
                quantizer[3]
            );
            out!(
                ctx,
                "  Filter strength:  {} {} {} {}\n",
                filter_strength[0],
                filter_strength[1],
                filter_strength[2],
                filter_strength[3]
            );
        }
        if update_map != 0 {
            let mut prob_segment = [255i32; 3];
            for p in prob_segment.iter_mut() {
                let mut bit = 0;
                get_bits!(ctx, w, data, bp, bit, 1);
                if bit != 0 {
                    get_bits!(ctx, w, data, bp, *p, 8);
                }
            }
            out!(
                ctx,
                "  Prob segment:     {} {} {}\n",
                prob_segment[0],
                prob_segment[1],
                prob_segment[2]
            );
        }
    }
    Status::Ok
}

fn parse_lossy_filter_header(ctx: &mut Ctx, w: &Info, data: &[u8], bp: &mut u64) -> Status {
    let (mut simple_filter, mut level, mut sharpness, mut use_lf_delta) = (0, 0, 0, 0);
    get_bits!(ctx, w, data, bp, simple_filter, 1);
    get_bits!(ctx, w, data, bp, level, 6);
    get_bits!(ctx, w, data, bp, sharpness, 3);
    get_bits!(ctx, w, data, bp, use_lf_delta, 1);
    out!(ctx, "  Simple filter:    {}\n", simple_filter);
    out!(ctx, "  Level:            {}\n", level);
    out!(ctx, "  Sharpness:        {}\n", sharpness);
    out!(ctx, "  Use lf delta:     {}\n", use_lf_delta);
    if use_lf_delta != 0 {
        let mut update = 0;
        get_bits!(ctx, w, data, bp, update, 1);
        out!(ctx, "  Update lf delta:  {}\n", update);
        if update != 0 {
            for _ in 0..8 {
                let mut temp = 0;
                get_bits!(ctx, w, data, bp, temp, 1);
                if temp != 0 {
                    get_bits!(ctx, w, data, bp, temp, 7);
                }
            }
        }
    }
    Status::Ok
}

fn parse_lossy_header(ctx: &mut Ctx, w: &Info, payload: &[u8]) -> Status {
    let mut data = payload;
    let bits = data[0] as u32 | ((data[1] as u32) << 8) | ((data[2] as u32) << 16);
    let key_frame = (bits & 1) == 0;
    let profile = (bits >> 1) & 7;
    let display = (bits >> 4) & 1;
    let partition0_length = (bits >> 5) as usize;
    let mut bit_position = 0u64;
    let bp = &mut bit_position;
    out!(ctx, "  Parsing lossy bitstream...\n");
    if profile > 3 {
        log_error(ctx, w, "Unknown profile.");
        return Status::BitstreamError;
    }
    if display == 0 {
        log_error(ctx, w, "Frame is not displayable.");
        return Status::BitstreamError;
    }
    data = &data[3..];
    out!(
        ctx,
        "  Key frame:        {}\n  Profile:          {}\n  Display:          Yes\n  Part. 0 length:   {}\n",
        if key_frame { "Yes" } else { "No" },
        profile,
        partition0_length as u32
    );
    if key_frame {
        if !(data[0] == 0x9d && data[1] == 0x01 && data[2] == 0x2a) {
            log_error(ctx, w, "Invalid lossy bitstream signature.");
            return Status::BitstreamError;
        }
        out!(
            ctx,
            "  Width:            {}\n  X scale:          {}\n  Height:           {}\n  Y scale:          {}\n",
            ((((data[4] as i32) << 8) | data[3] as i32) & 0x3fff),
            data[4] >> 6,
            ((((data[6] as i32) << 8) | data[5] as i32) & 0x3fff),
            data[6] >> 6
        );
        data = &data[7..];
    } else {
        log_error(ctx, w, "Non-keyframe detected in lossy bitstream.");
        return Status::BitstreamError;
    }
    let data_size = data.len();
    if partition0_length >= data_size {
        log_error(ctx, w, "Bad partition length.");
        return Status::BitstreamError;
    }
    let (mut colorspace, mut clamp_type) = (0, 0);
    get_bits!(ctx, w, data, bp, colorspace, 1);
    get_bits!(ctx, w, data, bp, clamp_type, 1);
    out!(ctx, "  Color space:      {}\n", colorspace);
    out!(ctx, "  Clamp type:       {}\n", clamp_type);
    let status = parse_lossy_segment_header(ctx, w, data, bp);
    if status != Status::Ok {
        return status;
    }
    let status = parse_lossy_filter_header(ctx, w, data, bp);
    if status != Status::Ok {
        return status;
    }
    {
        let mut part_size = partition0_length;
        let mut num_parts = 0;
        get_bits!(ctx, w, data, bp, num_parts, 2);
        num_parts = 1 << num_parts;
        if ((data_size - partition0_length) as i32) < (num_parts - 1) * 3 {
            log_error(ctx, w, "Truncated lossy bitstream.");
            return Status::TruncatedData;
        }
        let mut part_data_size = data_size - partition0_length - ((num_parts - 1) * 3) as usize;
        out!(ctx, "  Total partitions: {}\n", num_parts);
        for i in 1..num_parts {
            let psize = data[part_size] as usize
                | ((data[part_size + 1] as usize) << 8)
                | ((data[part_size + 2] as usize) << 16);
            if psize > part_data_size {
                log_error(ctx, w, "Truncated partition.");
                return Status::TruncatedData;
            }
            out!(ctx, "  Part. {} length:   {}\n", i, psize as i32);
            part_data_size -= psize;
            part_size += 3;
        }
    }
    {
        let (mut base_q, mut bit) = (0, 0);
        let (mut dq_y1_dc, mut dq_y2_dc, mut dq_y2_ac, mut dq_uv_dc, mut dq_uv_ac) =
            (0, 0, 0, 0, 0);
        get_bits!(ctx, w, data, bp, base_q, 7);
        get_bits!(ctx, w, data, bp, bit, 1);
        if bit != 0 {
            get_signed_bits!(ctx, w, data, bp, dq_y1_dc, 4);
        }
        get_bits!(ctx, w, data, bp, bit, 1);
        if bit != 0 {
            get_signed_bits!(ctx, w, data, bp, dq_y2_dc, 4);
        }
        get_bits!(ctx, w, data, bp, bit, 1);
        if bit != 0 {
            get_signed_bits!(ctx, w, data, bp, dq_y2_ac, 4);
        }
        get_bits!(ctx, w, data, bp, bit, 1);
        if bit != 0 {
            get_signed_bits!(ctx, w, data, bp, dq_uv_dc, 4);
        }
        get_bits!(ctx, w, data, bp, bit, 1);
        if bit != 0 {
            get_signed_bits!(ctx, w, data, bp, dq_uv_ac, 4);
        }
        out!(ctx, "  Base Q:           {}\n", base_q);
        out!(ctx, "  DQ Y1 DC:         {}\n", dq_y1_dc);
        out!(ctx, "  DQ Y2 DC:         {}\n", dq_y2_dc);
        out!(ctx, "  DQ Y2 AC:         {}\n", dq_y2_ac);
        out!(ctx, "  DQ UV DC:         {}\n", dq_uv_dc);
        out!(ctx, "  DQ UV AC:         {}\n", dq_uv_ac);
    }
    if (*bp >> 3) as usize >= partition0_length {
        log_error(ctx, w, "Truncated lossy bitstream.");
        return Status::TruncatedData;
    }
    Status::Ok
}

// ---- Lossless bitstream analysis.

// C: LLGetBits (LSB first).
fn ll_get_bits(data: &[u8], nb: usize, val: &mut i32, bit_pos: &mut u64) -> bool {
    *val = 0;
    let mut i = 0;
    while i < nb {
        let p = *bit_pos;
        *bit_pos += 1;
        if (p >> 3) as usize >= data.len() {
            return false;
        }
        let bit = (data[(p >> 3) as usize] & (1 << (p & 7))) != 0;
        *val |= (bit as i32) << i;
        i += 1;
    }
    true
}

macro_rules! ll_get_bits {
    ($ctx:expr, $w:expr, $data:expr, $bp:expr, $v:expr, $n:expr) => {
        if !ll_get_bits($data, $n, &mut $v, $bp) {
            log_error($ctx, $w, "Truncated lossless bitstream.");
            return Status::TruncatedData;
        }
    };
}

fn parse_lossless_transform(ctx: &mut Ctx, w: &Info, data: &[u8], bp: &mut u64) -> Status {
    let mut use_transform = 0;
    ll_get_bits!(ctx, w, data, bp, use_transform, 1);
    out!(
        ctx,
        "  Use transform:    {}\n",
        if use_transform != 0 { "Yes" } else { "No" }
    );
    if use_transform != 0 {
        let mut type_ = 0;
        ll_get_bits!(ctx, w, data, bp, type_, 2);
        out!(
            ctx,
            "  1st transform:    {} ({})\n",
            K_LOSSLESS_TRANSFORMS[type_ as usize],
            type_
        );
        match type_ {
            PREDICTOR_TRANSFORM | CROSS_COLOR_TRANSFORM => {
                let mut block_size = 0;
                ll_get_bits!(ctx, w, data, bp, block_size, 3);
                block_size = 1 << (block_size + 2);
                out!(ctx, "  Tran. block size: {}\n", block_size);
            }
            COLOR_INDEXING_TRANSFORM => {
                let mut n_colors = 0;
                ll_get_bits!(ctx, w, data, bp, n_colors, 8);
                n_colors += 1;
                out!(ctx, "  No. of colors:    {}\n", n_colors);
            }
            _ => {}
        }
    }
    Status::Ok
}

fn parse_lossless_header(ctx: &mut Ctx, w: &Info, payload: &[u8]) -> Status {
    let mut data = payload;
    let mut bit_position = 0u64;
    let bp = &mut bit_position;
    out!(ctx, "  Parsing lossless bitstream...\n");
    if data.len() < VP8L_FRAME_HEADER_SIZE {
        log_error(ctx, w, "Truncated lossless bitstream.");
        return Status::TruncatedData;
    }
    if data[0] != VP8L_MAGIC_BYTE {
        log_error(ctx, w, "Invalid lossless bitstream signature.");
        return Status::BitstreamError;
    }
    data = &data[1..];
    {
        let (mut width, mut height, mut has_alpha, mut version) = (0, 0, 0, 0);
        ll_get_bits!(ctx, w, data, bp, width, 14);
        ll_get_bits!(ctx, w, data, bp, height, 14);
        ll_get_bits!(ctx, w, data, bp, has_alpha, 1);
        ll_get_bits!(ctx, w, data, bp, version, 3);
        width += 1;
        height += 1;
        out!(ctx, "  Width:            {}\n", width);
        out!(ctx, "  Height:           {}\n", height);
        out!(ctx, "  Alpha:            {}\n", has_alpha);
        out!(ctx, "  Version:          {}\n", version);
    }
    parse_lossless_transform(ctx, w, data, bp)
}

fn parse_alpha_header(ctx: &mut Ctx, w: &mut Info, payload: &[u8]) -> Status {
    let data = payload;
    if data.len() <= ALPHA_HEADER_LEN {
        log_error(ctx, w, "Truncated ALPH chunk.");
        return Status::TruncatedData;
    }
    out!(ctx, "  Parsing ALPH chunk...\n");
    let compression_method = (data[0] & 0x03) as i32;
    let filter = ((data[0] >> 2) & 0x03) as usize;
    let pre_processing = ((data[0] >> 4) & 0x03) as i32;
    let reserved_bits = (data[0] >> 6) & 0x03;
    out!(ctx, "  Compression:      {}\n", compression_method);
    out!(
        ctx,
        "  Filter:           {} ({})\n",
        K_ALPHA_FILTER_METHODS[filter],
        filter
    );
    out!(ctx, "  Pre-processing:   {}\n", pre_processing);
    if compression_method > ALPHA_LOSSLESS_COMPRESSION {
        log_error(ctx, w, "Invalid Alpha compression method.");
        return Status::BitstreamError;
    }
    if pre_processing > ALPHA_PREPROCESSED_LEVELS {
        log_error(ctx, w, "Invalid Alpha pre-processing method.");
        return Status::BitstreamError;
    }
    if reserved_bits != 0 {
        log_warn(ctx, w, "Reserved bits in ALPH chunk header are not all 0.");
    }
    let data = &data[ALPHA_HEADER_LEN..];
    if compression_method == ALPHA_LOSSLESS_COMPRESSION {
        let mut bit_pos = 0u64;
        let status = parse_lossless_transform(ctx, w, data, &mut bit_pos);
        if status != Status::Ok {
            return status;
        }
    }
    Status::Ok
}

// ---- Chunk parsing.

fn parse_riff_header(ctx: &mut Ctx, w: &mut Info, mem: &mut Mem) -> Status {
    let min_size = RIFF_HEADER_SIZE + CHUNK_HEADER_SIZE;
    if mem.end - mem.start < min_size {
        log_error(ctx, w, "Truncated data detected when parsing RIFF header.");
        return Status::TruncatedData;
    }
    let b = &mem.buf[mem.start..];
    if &b[..4] != b"RIFF" || &b[CHUNK_HEADER_SIZE..CHUNK_HEADER_SIZE + 4] != b"WEBP" {
        log_error(ctx, w, "Corrupted RIFF header.");
        return Status::ParseError;
    }
    let mut riff_size = get_le32(&b[TAG_SIZE..]) as usize;
    if riff_size < CHUNK_HEADER_SIZE {
        log_error(ctx, w, "RIFF size is too small.");
        return Status::ParseError;
    }
    if riff_size > MAX_CHUNK_PAYLOAD as usize {
        log_error(ctx, w, "RIFF size is over limit.");
        return Status::ParseError;
    }
    riff_size += CHUNK_HEADER_SIZE;
    if !w.quiet {
        out!(ctx, "RIFF HEADER:\n");
        out!(ctx, "  File size: {:6}\n", riff_size as i32);
    }
    if riff_size < mem.end {
        log_warn(ctx, w, "RIFF size is smaller than the file size.");
        mem.end = riff_size;
    } else if riff_size > mem.end {
        log_error(ctx, w, "Truncated data detected when parsing RIFF payload.");
        return Status::TruncatedData;
    }
    mem.start += RIFF_HEADER_SIZE;
    Status::Ok
}

fn parse_chunk(ctx: &mut Ctx, w: &Info, mem: &mut Mem, cd: &mut ChunkData) -> Status {
    *cd = ChunkData {
        offset: 0,
        size: 0,
        id: 0,
    };
    if mem.end - mem.start < CHUNK_HEADER_SIZE {
        log_error(ctx, w, "Truncated data detected when parsing chunk header.");
        return Status::TruncatedData;
    }
    let chunk_start_offset = mem.start;
    let fourcc = &mem.buf[mem.start..mem.start + 4];
    let payload_size = get_le32(&mem.buf[mem.start + 4..]);
    mem.start += 8;
    let payload_size_padded = payload_size.wrapping_add(payload_size & 1);
    let chunk_size = CHUNK_HEADER_SIZE + payload_size_padded as usize;
    if payload_size > MAX_CHUNK_PAYLOAD {
        log_error(ctx, w, "Size of chunk payload is over limit.");
        return Status::InvalidParam;
    }
    if payload_size_padded as usize > mem.end - mem.start {
        log_error(
            ctx,
            w,
            "Truncated data detected when parsing chunk payload.",
        );
        return Status::TruncatedData;
    }
    let mut i = 0;
    while i < CHUNK_TYPES {
        if K_TAGS[i] == fourcc {
            break;
        }
        i += 1;
    }
    cd.offset = chunk_start_offset;
    cd.size = chunk_size;
    cd.id = i;
    if cd.id == CHUNK_ANMF {
        if payload_size != payload_size_padded {
            log_error(ctx, w, "ANMF chunk size should always be even.");
            return Status::ParseError;
        }
        mem.start += if payload_size as usize >= ANMF_CHUNK_SIZE {
            ANMF_CHUNK_SIZE
        } else {
            payload_size_padded as usize
        };
    } else {
        mem.start += payload_size_padded as usize;
    }
    Status::Ok
}

// ---- Chunk analysis.

fn process_vp8x_chunk(ctx: &mut Ctx, cd: &ChunkData, buf: &[u8], w: &mut Info) -> Status {
    let data = &buf[cd.offset + CHUNK_HEADER_SIZE..];
    if w.chunk_counts[CHUNK_VP8] != 0
        || w.chunk_counts[CHUNK_VP8L] != 0
        || w.chunk_counts[CHUNK_VP8X] != 0
    {
        log_error(
            ctx,
            w,
            "Already seen a VP8/VP8L/VP8X chunk when parsing VP8X chunk.",
        );
        return Status::ParseError;
    }
    if cd.size != VP8X_CHUNK_SIZE + CHUNK_HEADER_SIZE {
        log_error(ctx, w, "Corrupted VP8X chunk.");
        return Status::ParseError;
    }
    w.chunk_counts[CHUNK_VP8X] += 1;
    w.feature_flags = data[0] as i32;
    w.canvas_width = 1 + get_le24(&data[4..]);
    w.canvas_height = 1 + get_le24(&data[7..]);
    if !w.quiet {
        out!(
            ctx,
            "  ICCP: {}\n  Alpha: {}\n  EXIF: {}\n  XMP: {}\n  Animation: {}\n",
            (w.feature_flags as u32 & ICCP_FLAG != 0) as i32,
            (w.feature_flags as u32 & ALPHA_FLAG != 0) as i32,
            (w.feature_flags as u32 & EXIF_FLAG != 0) as i32,
            (w.feature_flags as u32 & XMP_FLAG != 0) as i32,
            (w.feature_flags as u32 & ANIMATION_FLAG != 0) as i32
        );
        out!(
            ctx,
            "  Canvas size {} x {}\n",
            w.canvas_width,
            w.canvas_height
        );
    }
    if w.canvas_width as i64 > MAX_CANVAS_SIZE as i64 {
        log_warn(ctx, w, "Canvas width is out of range in VP8X chunk.");
    }
    if w.canvas_height as i64 > MAX_CANVAS_SIZE as i64 {
        log_warn(ctx, w, "Canvas height is out of range in VP8X chunk.");
    }
    if w.canvas_width as u64 * w.canvas_height as u64 > MAX_IMAGE_AREA {
        log_warn(ctx, w, "Canvas area is out of range in VP8X chunk.");
    }
    Status::Ok
}

fn process_anim_chunk(ctx: &mut Ctx, cd: &ChunkData, buf: &[u8], w: &mut Info) -> Status {
    let data = &buf[cd.offset + CHUNK_HEADER_SIZE..];
    if w.chunk_counts[CHUNK_VP8X] == 0 {
        log_error(ctx, w, "ANIM chunk detected before VP8X chunk.");
        return Status::ParseError;
    }
    if cd.size != ANIM_CHUNK_SIZE + CHUNK_HEADER_SIZE {
        log_error(ctx, w, "Corrupted ANIM chunk.");
        return Status::ParseError;
    }
    w.bgcolor = get_le32(data);
    w.loop_count = get_le16(&data[4..]);
    w.chunk_counts[CHUNK_ANIM] += 1;
    if !w.quiet {
        out!(
            ctx,
            "  Background color:(ARGB) {:02x} {:02x} {:02x} {:02x}\n",
            (w.bgcolor >> 24) & 0xff,
            (w.bgcolor >> 16) & 0xff,
            (w.bgcolor >> 8) & 0xff,
            w.bgcolor & 0xff
        );
        out!(ctx, "  Loop count      : {}\n", w.loop_count);
    }
    if w.loop_count as u32 > MAX_LOOP_COUNT {
        log_warn(ctx, w, "Loop count is out of range in ANIM chunk.");
    }
    Status::Ok
}

fn process_anmf_chunk(ctx: &mut Ctx, cd: &ChunkData, buf: &[u8], w: &mut Info) -> Status {
    let data = &buf[cd.offset + CHUNK_HEADER_SIZE..];
    if w.is_processing_anim_frame {
        log_error(ctx, w, "ANMF chunk detected within another ANMF chunk.");
        return Status::ParseError;
    }
    if w.chunk_counts[CHUNK_ANIM] == 0 {
        log_error(ctx, w, "ANMF chunk detected before ANIM chunk.");
        return Status::ParseError;
    }
    if cd.size <= CHUNK_HEADER_SIZE + ANMF_CHUNK_SIZE {
        log_error(ctx, w, "Truncated data detected when parsing ANMF chunk.");
        return Status::TruncatedData;
    }
    let offset_x = 2 * get_le24(data);
    let offset_y = 2 * get_le24(&data[3..]);
    let width = 1 + get_le24(&data[6..]);
    let height = 1 + get_le24(&data[9..]);
    let duration = get_le24(&data[12..]);
    let temp = data[15];
    let dispose = temp & 1;
    let blend = (temp >> 1) & 1;
    w.chunk_counts[CHUNK_ANMF] += 1;
    if !w.quiet {
        out!(
            ctx,
            "  Offset_X: {}\n  Offset_Y: {}\n  Width: {}\n  Height: {}\n  Duration: {}\n  Dispose: {}\n  Blend: {}\n",
            offset_x,
            offset_y,
            width,
            height,
            duration,
            dispose,
            blend
        );
    }
    if duration as u32 > MAX_DURATION {
        log_error(ctx, w, "Invalid duration parameter in ANMF chunk.");
        return Status::InvalidParam;
    }
    if offset_x as u32 > MAX_POSITION_OFFSET || offset_y as u32 > MAX_POSITION_OFFSET {
        log_error(ctx, w, "Invalid offset parameters in ANMF chunk.");
        return Status::InvalidParam;
    }
    if offset_x as u64 + width as u64 > w.canvas_width as u64
        || offset_y as u64 + height as u64 > w.canvas_height as u64
    {
        log_error(ctx, w, "Frame exceeds canvas in ANMF chunk.");
        return Status::InvalidParam;
    }
    w.is_processing_anim_frame = true;
    w.seen_alpha_subchunk = false;
    w.seen_image_subchunk = false;
    w.frame_width = width;
    w.frame_height = height;
    w.anim_frame_data_size = cd.size - CHUNK_HEADER_SIZE - ANMF_CHUNK_SIZE;
    Status::Ok
}

fn process_image_chunk(ctx: &mut Ctx, cd: &ChunkData, buf: &[u8], w: &mut Info) -> Status {
    let data = &buf[cd.offset..cd.offset + cd.size];
    let mut features = WebPBitstreamFeatures::default();
    let vp8_status = webp_get_features(data, &mut features);
    if vp8_status != VP8StatusCode::Ok {
        log_error(ctx, w, "VP8/VP8L bitstream error.");
        return Status::BitstreamError;
    }
    if !w.quiet {
        out!(
            ctx,
            "  Width: {}\n  Height: {}\n  Alpha: {}\n  Animation: {}\n  Format: {} ({})\n",
            features.width,
            features.height,
            features.has_alpha,
            features.has_animation,
            K_FORMATS[features.format as usize],
            features.format
        );
    }
    if w.is_processing_anim_frame {
        w.anmf_subchunk_counts[if cd.id == CHUNK_VP8 { 0 } else { 1 }] += 1;
        if cd.id == CHUNK_VP8L && w.seen_alpha_subchunk {
            log_error(
                ctx,
                w,
                "Both VP8L and ALPH sub-chunks are present in an ANMF chunk.",
            );
            return Status::ParseError;
        }
        if w.frame_width != features.width || w.frame_height != features.height {
            log_error(
                ctx,
                w,
                "Frame size in VP8/VP8L sub-chunk differs from ANMF header.",
            );
            return Status::ParseError;
        }
        if w.seen_image_subchunk {
            log_error(ctx, w, "Consecutive VP8/VP8L sub-chunks in an ANMF chunk.");
            return Status::ParseError;
        }
        w.seen_image_subchunk = true;
    } else {
        if w.chunk_counts[CHUNK_VP8] != 0 || w.chunk_counts[CHUNK_VP8L] != 0 {
            log_error(ctx, w, "Multiple VP8/VP8L chunks detected.");
            return Status::ParseError;
        }
        if cd.id == CHUNK_VP8L && w.chunk_counts[CHUNK_ALPHA] != 0 {
            log_warn(ctx, w, "Both VP8L and ALPH chunks are detected.");
        }
        if w.chunk_counts[CHUNK_ANIM] != 0 || w.chunk_counts[CHUNK_ANMF] != 0 {
            log_error(
                ctx,
                w,
                "VP8/VP8L chunk and ANIM/ANMF chunk are both detected.",
            );
            return Status::ParseError;
        }
        if w.chunk_counts[CHUNK_VP8X] != 0 {
            if w.canvas_width != features.width || w.canvas_height != features.height {
                log_error(
                    ctx,
                    w,
                    "Image size in VP8/VP8L chunk differs from VP8X chunk.",
                );
                return Status::ParseError;
            }
        } else {
            w.canvas_width = features.width;
            w.canvas_height = features.height;
            if w.canvas_width < 1
                || w.canvas_height < 1
                || w.canvas_width as i64 > MAX_CANVAS_SIZE as i64
                || w.canvas_height as i64 > MAX_CANVAS_SIZE as i64
                || w.canvas_width as u64 * w.canvas_height as u64 > MAX_IMAGE_AREA
            {
                log_warn(ctx, w, "Invalid parameters in VP8/VP8L chunk.");
            }
        }
        w.chunk_counts[cd.id] += 1;
    }
    w.num_frames += 1;
    w.has_alpha |= features.has_alpha;
    if w.parse_bitstream {
        let is_lossy = cd.id == CHUNK_VP8;
        let payload = &buf[cd.offset + CHUNK_HEADER_SIZE..cd.offset + cd.size];
        let status = if is_lossy {
            parse_lossy_header(ctx, w, payload)
        } else {
            parse_lossless_header(ctx, w, payload)
        };
        if status != Status::Ok {
            return status;
        }
    }
    Status::Ok
}

fn process_alph_chunk(ctx: &mut Ctx, cd: &ChunkData, buf: &[u8], w: &mut Info) -> Status {
    if w.is_processing_anim_frame {
        w.anmf_subchunk_counts[2] += 1;
        if w.seen_alpha_subchunk {
            log_error(ctx, w, "Consecutive ALPH sub-chunks in an ANMF chunk.");
            return Status::ParseError;
        }
        w.seen_alpha_subchunk = true;
        if w.seen_image_subchunk {
            log_error(
                ctx,
                w,
                "ALPHA sub-chunk detected after VP8 sub-chunk in an ANMF chunk.",
            );
            return Status::ParseError;
        }
    } else {
        if w.chunk_counts[CHUNK_ANIM] != 0 || w.chunk_counts[CHUNK_ANMF] != 0 {
            log_error(ctx, w, "ALPHA chunk and ANIM/ANMF chunk are both detected.");
            return Status::ParseError;
        }
        if w.chunk_counts[CHUNK_VP8X] == 0 {
            log_error(ctx, w, "ALPHA chunk detected before VP8X chunk.");
            return Status::ParseError;
        }
        if w.chunk_counts[CHUNK_VP8] != 0 {
            log_error(ctx, w, "ALPHA chunk detected after VP8 chunk.");
            return Status::ParseError;
        }
        if w.chunk_counts[CHUNK_ALPHA] != 0 {
            log_error(ctx, w, "Multiple ALPHA chunks detected.");
            return Status::ParseError;
        }
        w.chunk_counts[CHUNK_ALPHA] += 1;
    }
    w.has_alpha = 1;
    if w.parse_bitstream {
        let payload = &buf[cd.offset + CHUNK_HEADER_SIZE..cd.offset + cd.size];
        let status = parse_alpha_header(ctx, w, payload);
        if status != Status::Ok {
            return status;
        }
    }
    Status::Ok
}

fn process_iccp_chunk(ctx: &mut Ctx, w: &mut Info) -> Status {
    if w.chunk_counts[CHUNK_VP8X] == 0 {
        log_error(ctx, w, "ICCP chunk detected before VP8X chunk.");
        return Status::ParseError;
    }
    if w.chunk_counts[CHUNK_VP8] != 0
        || w.chunk_counts[CHUNK_VP8L] != 0
        || w.chunk_counts[CHUNK_ANIM] != 0
    {
        log_error(ctx, w, "ICCP chunk detected after image data.");
        return Status::ParseError;
    }
    w.chunk_counts[CHUNK_ICCP] += 1;
    Status::Ok
}

fn process_chunk(ctx: &mut Ctx, cd: &ChunkData, buf: &[u8], w: &mut Info) -> Status {
    let id = cd.id;
    if cd.id == CHUNK_UNKNOWN {
        // snprintf(error_message, 50, ...) truncates to 49 characters.
        let mut msg = format!(
            "Unknown chunk at offset {:6}, length {:6}",
            cd.offset as i32, cd.size as i32
        );
        msg.truncate(49);
        log_warn(ctx, w, &msg);
    } else if !w.quiet {
        out!(
            ctx,
            "Chunk {} at offset {:6}, length {:6}\n",
            String::from_utf8_lossy(K_TAGS[cd.id]),
            cd.offset as i32,
            cd.size as i32
        );
    }
    let status = match id {
        CHUNK_VP8 | CHUNK_VP8L => process_image_chunk(ctx, cd, buf, w),
        CHUNK_VP8X => process_vp8x_chunk(ctx, cd, buf, w),
        CHUNK_ALPHA => process_alph_chunk(ctx, cd, buf, w),
        CHUNK_ANIM => process_anim_chunk(ctx, cd, buf, w),
        CHUNK_ANMF => process_anmf_chunk(ctx, cd, buf, w),
        CHUNK_ICCP => process_iccp_chunk(ctx, w),
        CHUNK_EXIF | CHUNK_XMP => {
            w.chunk_counts[id] += 1;
            Status::Ok
        }
        _ => Status::Ok,
    };
    if status != Status::Ok {
        return status;
    }
    if w.is_processing_anim_frame && id != CHUNK_ANMF {
        if w.anim_frame_data_size == cd.size {
            if !w.seen_image_subchunk {
                log_error(ctx, w, "No VP8/VP8L chunk detected in an ANMF chunk.");
                return Status::ParseError;
            }
            w.is_processing_anim_frame = false;
        } else if w.anim_frame_data_size > cd.size {
            w.anim_frame_data_size -= cd.size;
        } else {
            log_error(ctx, w, "Truncated data detected when parsing ANMF chunk.");
            return Status::TruncatedData;
        }
    }
    status
}

fn validate(ctx: &mut Ctx, w: &mut Info) -> Status {
    if w.num_frames < 1 {
        log_error(ctx, w, "No image/frame detected.");
        return Status::MissingData;
    }
    if w.chunk_counts[CHUNK_VP8X] != 0 {
        let fl = w.feature_flags as u32;
        let iccp = fl & ICCP_FLAG != 0;
        let exif = fl & EXIF_FLAG != 0;
        let xmp = fl & XMP_FLAG != 0;
        let animation = fl & ANIMATION_FLAG != 0;
        let alpha = fl & ALPHA_FLAG != 0;
        if !alpha && w.has_alpha != 0 {
            log_error(ctx, w, "Unexpected alpha data detected.");
            return Status::ParseError;
        }
        if alpha && w.has_alpha == 0 {
            log_warn(ctx, w, "Alpha flag is set with no alpha data present.");
        }
        if iccp && w.chunk_counts[CHUNK_ICCP] == 0 {
            log_error(ctx, w, "Missing ICCP chunk.");
            return Status::MissingData;
        }
        if exif && w.chunk_counts[CHUNK_EXIF] == 0 {
            log_error(ctx, w, "Missing EXIF chunk.");
            return Status::MissingData;
        }
        if xmp && w.chunk_counts[CHUNK_XMP] == 0 {
            log_error(ctx, w, "Missing XMP chunk.");
            return Status::MissingData;
        }
        if !iccp && w.chunk_counts[CHUNK_ICCP] != 0 {
            log_error(ctx, w, "Unexpected ICCP chunk detected.");
            return Status::ParseError;
        }
        if !exif && w.chunk_counts[CHUNK_EXIF] != 0 {
            log_error(ctx, w, "Unexpected EXIF chunk detected.");
            return Status::ParseError;
        }
        if !xmp && w.chunk_counts[CHUNK_XMP] != 0 {
            log_error(ctx, w, "Unexpected XMP chunk detected.");
            return Status::ParseError;
        }
        if w.is_processing_anim_frame {
            return Status::MissingData;
        }
        if !animation && w.num_frames > 1 {
            log_error(ctx, w, "More than 1 frame detected in non-animation file.");
            return Status::ParseError;
        }
        if animation && (w.chunk_counts[CHUNK_ANIM] == 0 || w.chunk_counts[CHUNK_ANMF] == 0) {
            log_error(ctx, w, "No ANIM/ANMF chunk detected in animation file.");
            return Status::ParseError;
        }
    }
    Status::Ok
}

fn show_summary(ctx: &mut Ctx, w: &Info) {
    out!(ctx, "Summary:\n");
    out!(ctx, "Number of frames: {}\n", w.num_frames);
    out!(
        ctx,
        "Chunk type  :  VP8 VP8L VP8X ALPH ANIM ANMF(VP8 /VP8L/ALPH) ICCP EXIF  XMP\n"
    );
    out!(ctx, "Chunk counts: ");
    for i in 0..CHUNK_TYPES {
        out!(ctx, "{:4} ", w.chunk_counts[i]);
        if i == CHUNK_ANMF {
            out!(
                ctx,
                "{:4} {:4} {:4}  ",
                w.anmf_subchunk_counts[0],
                w.anmf_subchunk_counts[1],
                w.anmf_subchunk_counts[2]
            );
        }
    }
    out!(ctx, "\n");
}

fn analyze_webp(ctx: &mut Ctx, w: &mut Info, data: &[u8]) -> Status {
    let mut mem = Mem {
        buf: data,
        start: 0,
        end: data.len(),
    };
    let mut cd = ChunkData {
        offset: 0,
        size: 0,
        id: 0,
    };
    let mut status = parse_riff_header(ctx, w, &mut mem);
    'done: {
        if status != Status::Ok {
            break 'done;
        }
        while status == Status::Ok && mem.end - mem.start > 0 {
            status = parse_chunk(ctx, w, &mut mem, &mut cd);
            if status != Status::Ok {
                break 'done;
            }
            status = process_chunk(ctx, &cd, data, w);
        }
        if status != Status::Ok {
            break 'done;
        }
        if w.show_summary {
            show_summary(ctx, w);
        }
        status = validate(ctx, w);
    }
    if !w.quiet {
        if status == Status::Ok {
            out!(ctx, "No error detected.\n");
        } else {
            out!(ctx, "Errors detected.\n");
        }
        if w.num_warnings > 0 {
            out!(ctx, "There were {} warning(s).\n", w.num_warnings);
        }
    }
    status
}

/// Entry point for the differential fuzz harness (mirrors upstream's `webp_info_fuzzer`: quiet, bitstream
/// parsing on). Returns the status code (the C enum value) followed by the counters of `WebPInfo`, in the
/// order c/fz_tools.c emits them.
pub fn analyze_for_fuzz(data: &[u8]) -> Vec<i64> {
    let mut ctx = Ctx::default();
    let mut w = Info {
        quiet: true,
        show_summary: false,
        show_diagnosis: false,
        parse_bitstream: true,
        ..Default::default()
    };
    let st = analyze_webp(&mut ctx, &mut w, data);
    let mut v = vec![st as i64, w.canvas_width as i64, w.canvas_height as i64, w.loop_count as i64, w.num_frames as i64];
    v.extend(w.chunk_counts.iter().map(|&c| c as i64));
    v.extend(w.anmf_subchunk_counts.iter().map(|&c| c as i64));
    v.extend([
        w.bgcolor as i64,
        w.feature_flags as i64,
        w.has_alpha as i64,
        w.frame_width as i64,
        w.frame_height as i64,
        w.anim_frame_data_size as i64,
        w.num_warnings as i64,
    ]);
    v
}

fn help(ctx: &mut Ctx) {
    out!(ctx, "{}", include_str!("help/webpinfo.txt"));
}

/// C: webpinfo.c:main.
pub fn main(ctx: &mut Ctx, argv: &[String]) -> i32 {
    let argc = argv.len() + 1;
    let (mut quiet, mut show_diag, mut show_sum, mut parse_bitstream) =
        (false, false, false, false);
    let mut status = Status::Ok;
    if argc == 1 {
        help(ctx);
        return 1;
    }
    let mut c = 1;
    while c < argc {
        let a = argv[c - 1].as_str();
        match a {
            "-h" | "-help" | "-H" | "-longhelp" => {
                help(ctx);
                return 0;
            }
            "-quiet" => quiet = true,
            "-diag" => show_diag = true,
            "-summary" => show_sum = true,
            "-bitstream_info" => parse_bitstream = true,
            "-version" => {
                let v = webp_get_decoder_version();
                out!(
                    ctx,
                    "WebP Decoder version: {}.{}.{}\n",
                    (v >> 16) & 0xff,
                    (v >> 8) & 0xff,
                    v & 0xff
                );
                return 0;
            }
            _ => break,
        }
        c += 1;
    }
    if c == argc {
        help(ctx);
        return 1;
    }
    while c < argc {
        let mut w = Info {
            quiet,
            show_diagnosis: show_diag,
            show_summary: show_sum,
            parse_bitstream,
            ..Default::default()
        };
        let in_file = &argv[c - 1];
        let Some(data) = read_file(ctx, in_file) else {
            status = Status::InvalidCommand;
            err!(ctx, "Failed to open input file {}.\n", in_file);
            c += 1;
            continue;
        };
        if !w.quiet {
            out!(ctx, "File: {}\n", in_file);
        }
        status = analyze_webp(ctx, &mut w, &data);
        c += 1;
    }
    if status == Status::Ok {
        0
    } else {
        1
    }
}
