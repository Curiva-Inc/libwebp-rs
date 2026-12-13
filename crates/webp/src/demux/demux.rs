// Port of src/demux/demux.c and src/webp/demux.h (libwebp 1.6.0)
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! WebP container demux: parses a (possibly truncated) RIFF/WebP buffer into frames and
//! metadata chunks. The demuxer borrows the input; frame payloads and chunk payloads are
//! sub-slices of it. Iterators hold frame/chunk numbers, never raw pointers.

use crate::types::{
    mk_fourcc, VP8StatusCode, ANIM_CHUNK_SIZE, ANMF_CHUNK_SIZE, CHUNK_HEADER_SIZE,
    MAX_CHUNK_PAYLOAD, MAX_IMAGE_AREA, RIFF_HEADER_SIZE, TAG_SIZE, VP8L_FRAME_HEADER_SIZE,
    VP8X_CHUNK_SIZE, VP8_FRAME_HEADER_SIZE,
};

// ---- mux_types.h (feature flags, dispose/blend) ----
pub const ANIMATION_FLAG: u32 = 0x02;
pub const XMP_FLAG: u32 = 0x04;
pub const EXIF_FLAG: u32 = 0x08;
pub const ALPHA_FLAG: u32 = 0x10;
pub const ICCP_FLAG: u32 = 0x20;
pub const ALL_VALID_FLAGS: u32 = 0x3e;

/// `WebPMuxAnimDispose`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[repr(i32)]
pub enum MuxAnimDispose {
    #[default]
    None = 0,
    Background = 1,
}

/// `WebPMuxAnimBlend`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[repr(i32)]
pub enum MuxAnimBlend {
    #[default]
    Blend = 0,
    NoBlend = 1,
}

// ---- demux.h ----
pub const WEBP_DEMUX_ABI_VERSION: i32 = 0x0107;
const DMUX_MAJ_VERSION: i32 = 1;
const DMUX_MIN_VERSION: i32 = 6;
const DMUX_REV_VERSION: i32 = 0;

/// `WebPDemuxState`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum DemuxState {
    ParseError = -1,
    ParsingHeader = 0,
    ParsedHeader = 1,
    Done = 2,
}

/// `WebPFormatFeature`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum FormatFeature {
    FormatFlags = 0,
    CanvasWidth = 1,
    CanvasHeight = 2,
    LoopCount = 3,
    BackgroundColor = 4,
    FrameCount = 5,
}

/// `WebPIterator`. `fragment` borrows the demuxed input; `private_` is the owning demuxer.
#[derive(Clone, Debug, Default)]
pub struct WebPIterator<'a> {
    pub frame_num: i32,
    pub num_frames: i32,
    pub x_offset: i32,
    pub y_offset: i32,
    pub width: i32,
    pub height: i32,
    pub duration: i32,
    pub dispose_method: MuxAnimDispose,
    pub complete: i32,
    pub fragment: &'a [u8],
    pub has_alpha: i32,
    pub blend_method: MuxAnimBlend,
    private_: Option<&'a Demuxer<'a>>,
}

/// `WebPChunkIterator`. `chunk` is the payload of the current chunk (empty and `chunk_valid ==
/// false` mirrors a NULL `chunk.bytes`).
#[derive(Clone, Debug, Default)]
pub struct WebPChunkIterator<'a> {
    pub chunk_num: i32,
    pub num_chunks: i32,
    pub chunk: &'a [u8],
    chunk_valid: bool,
    fourcc: [u8; 4],
    private_: Option<&'a Demuxer<'a>>,
}

impl WebPChunkIterator<'_> {
    /// True when `chunk` is a real payload (C: `iter->chunk.bytes != NULL`).
    pub fn has_chunk(&self) -> bool {
        self.chunk_valid
    }
}

// ---- internal structures ----

#[derive(Clone, Debug)]
struct MemBuffer<'a> {
    start: usize,
    end: usize,
    riff_end: usize,
    buf_size: usize,
    buf: &'a [u8],
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct ChunkData {
    offset: usize,
    size: usize,
}

#[derive(Clone, Debug, Default)]
struct Frame {
    x_offset: i32,
    y_offset: i32,
    width: i32,
    height: i32,
    has_alpha: i32,
    duration: i32,
    dispose_method: MuxAnimDispose,
    blend_method: MuxAnimBlend,
    frame_num: i32,
    complete: bool,
    img_components: [ChunkData; 2], // 0=VP8{,L} 1=ALPH
}

#[derive(Clone, Copy, Debug)]
struct Chunk {
    data: ChunkData,
}

/// `WebPDemuxer`.
#[derive(Clone, Debug)]
pub struct Demuxer<'a> {
    mem: MemBuffer<'a>,
    state: DemuxState,
    is_ext_format: bool,
    feature_flags: u32,
    canvas_width: i32,
    canvas_height: i32,
    loop_count: i32,
    bgcolor: u32,
    num_frames: i32,
    frames: Vec<Frame>,
    chunks: Vec<Chunk>, // non-image chunks
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ParseStatus {
    Ok,
    NeedMoreData,
    Error,
}

// C: src/demux/demux.c:107
pub fn webp_get_demux_version() -> i32 {
    (DMUX_MAJ_VERSION << 16) | (DMUX_MIN_VERSION << 8) | DMUX_REV_VERSION
}

// -----------------------------------------------------------------------------
// WebPGetFeatures (the headers == NULL path of ParseHeadersInternal, src/dec/webp_dec.c)
//
// DEVIATION: the demuxer only needs width/height/has_alpha of a chunk or raw bitstream. The
// full `dec::webp` owner (dec-api) was not merged when this was written, so the feature-only
// path of `ParseHeadersInternal` (+ `VP8GetInfo` / `VP8LGetInfo`) is ported here privately.

const CHUNK_SIZE_UNKNOWN: u64 = !0u64;

pub(crate) struct Features {
    pub(crate) width: i32,
    pub(crate) height: i32,
    pub(crate) has_alpha: bool,
}

fn le32(d: &[u8], o: usize) -> u32 {
    let b = |i: usize| d.get(o + i).copied().unwrap_or(0) as u32;
    b(0) | (b(1) << 8) | (b(2) << 16) | (b(3) << 24)
}

fn le24(d: &[u8], o: usize) -> i32 {
    let b = |i: usize| d.get(o + i).copied().unwrap_or(0) as i32;
    b(0) | (b(1) << 8) | (b(2) << 16)
}

fn tag_eq(d: &[u8], o: usize, tag: &[u8; 4]) -> bool {
    d.get(o..o + 4).is_some_and(|s| s == tag)
}

// C: src/dec/vp8_dec.c VP8GetInfo
fn vp8_get_info(data: &[u8], chunk_size: u64) -> Option<(i32, i32)> {
    if data.len() < VP8_FRAME_HEADER_SIZE {
        return None;
    }
    if !(data[3] == 0x9d && data[4] == 0x01 && data[5] == 0x2a) {
        return None;
    }
    let bits = data[0] as u32 | ((data[1] as u32) << 8) | ((data[2] as u32) << 16);
    let key_frame = bits & 1 == 0;
    let w = (((data[7] as i32) << 8) | data[6] as i32) & 0x3fff;
    let h = (((data[9] as i32) << 8) | data[8] as i32) & 0x3fff;
    if !key_frame {
        return None;
    }
    if ((bits >> 1) & 7) > 3 {
        return None;
    }
    if (bits >> 4) & 1 == 0 {
        return None;
    }
    if (bits >> 5) as u64 >= chunk_size {
        return None;
    }
    if w == 0 || h == 0 {
        return None;
    }
    Some((w, h))
}

// C: src/dec/vp8l_dec.c VP8LCheckSignature
fn vp8l_check_signature(data: &[u8]) -> bool {
    data.len() >= VP8L_FRAME_HEADER_SIZE && data[0] == 0x2f && (data[4] >> 5) == 0
}

// C: src/dec/vp8l_dec.c VP8LGetInfo (ReadImageInfo over a 5-byte header never hits eos)
fn vp8l_get_info(data: &[u8]) -> Option<(i32, i32, bool)> {
    if data.len() < VP8L_FRAME_HEADER_SIZE || !vp8l_check_signature(data) {
        return None;
    }
    let bits = data[1] as u32
        | ((data[2] as u32) << 8)
        | ((data[3] as u32) << 16)
        | ((data[4] as u32) << 24);
    let w = (bits & 0x3fff) as i32 + 1;
    let h = ((bits >> 14) & 0x3fff) as i32 + 1;
    let a = (bits >> 28) & 1 != 0;
    Some((w, h, a))
}

// C: src/dec/webp_dec.c WebPGetFeatures -> GetFeatures -> ParseHeadersInternal(headers == NULL)
pub(crate) fn get_features(data: &[u8]) -> Result<Features, VP8StatusCode> {
    use VP8StatusCode as S;
    let mut off = 0usize;
    let mut data_size = data.len();
    if data_size < RIFF_HEADER_SIZE {
        return Err(S::NotEnoughData);
    }
    let mut riff_size = 0usize;
    // ParseRIFF (have_all_data = 0)
    if data_size >= RIFF_HEADER_SIZE && tag_eq(data, 0, b"RIFF") {
        if !tag_eq(data, 8, b"WEBP") {
            return Err(S::BitstreamError);
        }
        let size = le32(data, TAG_SIZE);
        if (size as usize) < TAG_SIZE + CHUNK_HEADER_SIZE {
            return Err(S::BitstreamError);
        }
        if size > MAX_CHUNK_PAYLOAD {
            return Err(S::BitstreamError);
        }
        riff_size = size as usize;
        data_size -= RIFF_HEADER_SIZE;
        off += RIFF_HEADER_SIZE;
    }
    let found_riff = riff_size > 0;

    // ParseVP8X
    let mut found_vp8x = false;
    let (mut canvas_width, mut canvas_height) = (0i32, 0i32);
    let mut flags = 0u32;
    if data_size < CHUNK_HEADER_SIZE {
        return Err(S::NotEnoughData);
    }
    if tag_eq(data, off, b"VP8X") {
        let chunk_size = le32(data, off + TAG_SIZE);
        if chunk_size as usize != VP8X_CHUNK_SIZE {
            return Err(S::BitstreamError);
        }
        let vp8x_size = CHUNK_HEADER_SIZE + VP8X_CHUNK_SIZE;
        if data_size < vp8x_size {
            return Err(S::NotEnoughData);
        }
        flags = le32(data, off + 8);
        canvas_width = 1 + le24(data, off + 12);
        canvas_height = 1 + le24(data, off + 15);
        if canvas_width as u64 * canvas_height as u64 >= MAX_IMAGE_AREA {
            return Err(S::BitstreamError);
        }
        data_size -= vp8x_size;
        off += vp8x_size;
        found_vp8x = true;
    }
    let animation_present = flags & ANIMATION_FLAG != 0;
    if !found_riff && found_vp8x {
        return Err(S::BitstreamError);
    }
    let mut has_alpha = flags & ALPHA_FLAG != 0;
    let mut image_width = canvas_width;
    let mut image_height = canvas_height;
    let mut alpha_found = false;

    let status: VP8StatusCode = 'rw: {
        if found_vp8x && animation_present {
            // headers == NULL: just return the VP8X features.
            break 'rw S::Ok;
        }
        if data_size < TAG_SIZE {
            break 'rw S::NotEnoughData;
        }
        // ParseOptionalChunks
        if (found_riff && found_vp8x) || (!found_riff && !found_vp8x && tag_eq(data, off, b"ALPH"))
        {
            let mut total_size: u64 = (TAG_SIZE + CHUNK_HEADER_SIZE + VP8X_CHUNK_SIZE) as u64;
            let mut buf = off;
            let mut buf_size = data_size;
            loop {
                data_size = buf_size;
                off = buf;
                if buf_size < CHUNK_HEADER_SIZE {
                    break 'rw S::NotEnoughData;
                }
                let chunk_size = le32(data, buf + TAG_SIZE);
                if chunk_size > MAX_CHUNK_PAYLOAD {
                    break 'rw S::BitstreamError;
                }
                let disk_chunk_size = (CHUNK_HEADER_SIZE as u32 + chunk_size + 1) & !1u32;
                total_size += disk_chunk_size as u64;
                if riff_size > 0 && total_size > riff_size as u64 {
                    break 'rw S::BitstreamError;
                }
                if tag_eq(data, buf, b"VP8 ") || tag_eq(data, buf, b"VP8L") {
                    break;
                }
                if buf_size < disk_chunk_size as usize {
                    break 'rw S::NotEnoughData;
                }
                if tag_eq(data, buf, b"ALPH") {
                    alpha_found = true;
                }
                buf += disk_chunk_size as usize;
                buf_size -= disk_chunk_size as usize;
            }
        }
        // ParseVP8Header
        if data_size < CHUNK_HEADER_SIZE {
            break 'rw S::NotEnoughData;
        }
        let is_vp8 = tag_eq(data, off, b"VP8 ");
        let is_vp8l = tag_eq(data, off, b"VP8L");
        let minimal_size = TAG_SIZE + CHUNK_HEADER_SIZE;
        let compressed_size: u64;
        let is_lossless: bool;
        if is_vp8 || is_vp8l {
            let size = le32(data, off + TAG_SIZE);
            if riff_size >= minimal_size && size as usize > riff_size - minimal_size {
                return Err(S::BitstreamError);
            }
            compressed_size = size as u64;
            data_size -= CHUNK_HEADER_SIZE;
            off += CHUNK_HEADER_SIZE;
            is_lossless = is_vp8l;
        } else {
            is_lossless = vp8l_check_signature(&data[off..off + data_size]);
            compressed_size = CHUNK_SIZE_UNKNOWN;
        }
        if compressed_size != CHUNK_SIZE_UNKNOWN && compressed_size > MAX_CHUNK_PAYLOAD as u64 {
            return Err(S::BitstreamError);
        }
        let payload = &data[off..off + data_size];
        if !is_lossless {
            if data_size < VP8_FRAME_HEADER_SIZE {
                break 'rw S::NotEnoughData;
            }
            match vp8_get_info(payload, compressed_size) {
                Some((w, h)) => {
                    image_width = w;
                    image_height = h;
                }
                None => return Err(S::BitstreamError),
            }
        } else {
            if data_size < VP8L_FRAME_HEADER_SIZE {
                break 'rw S::NotEnoughData;
            }
            match vp8l_get_info(payload) {
                Some((w, h, a)) => {
                    image_width = w;
                    image_height = h;
                    has_alpha = a;
                }
                None => return Err(S::BitstreamError),
            }
        }
        if found_vp8x && (canvas_width != image_width || canvas_height != image_height) {
            return Err(S::BitstreamError);
        }
        S::Ok
    };

    if status == S::Ok || (status == S::NotEnoughData && found_vp8x) {
        has_alpha |= alpha_found;
        Ok(Features {
            width: image_width,
            height: image_height,
            has_alpha,
        })
    } else {
        Err(status)
    }
}

// -----------------------------------------------------------------------------
// MemBuffer

impl<'a> MemBuffer<'a> {
    // C: RemapMemBuffer / InitMemBuffer
    fn init(data: &'a [u8]) -> MemBuffer<'a> {
        MemBuffer {
            start: 0,
            end: data.len(),
            riff_end: 0,
            buf_size: data.len(),
            buf: data,
        }
    }

    fn data_size(&self) -> usize {
        self.end.wrapping_sub(self.start)
    }

    fn size_is_invalid(&self, size: usize) -> bool {
        size > self.riff_end.wrapping_sub(self.start)
    }

    fn skip(&mut self, size: usize) {
        self.start = self.start.wrapping_add(size);
    }

    fn rewind(&mut self, size: usize) {
        self.start = self.start.wrapping_sub(size);
    }

    fn byte(&self, o: usize) -> u8 {
        self.buf.get(o).copied().unwrap_or(0)
    }

    fn read_byte(&mut self) -> u8 {
        let b = self.byte(self.start);
        self.skip(1);
        b
    }

    fn read_le16s(&mut self) -> i32 {
        let v = self.byte(self.start) as i32 | ((self.byte(self.start + 1) as i32) << 8);
        self.skip(2);
        v
    }

    fn read_le24s(&mut self) -> i32 {
        let v = le24(self.buf, self.start);
        self.skip(3);
        v
    }

    fn read_le32(&mut self) -> u32 {
        let v = le32(self.buf, self.start);
        self.skip(4);
        v
    }
}

// -----------------------------------------------------------------------------
// Secondary chunk parsing

impl Demuxer<'_> {
    // C: AddFrame
    #[must_use]
    fn add_frame(&mut self, frame: Frame) -> bool {
        if let Some(last) = self.frames.last() {
            if !last.complete {
                return false;
            }
        }
        self.frames.push(frame);
        true
    }
}

fn set_frame_info(
    start_offset: usize,
    size: usize,
    frame_num: i32,
    complete: bool,
    features: &Features,
    frame: &mut Frame,
) {
    frame.img_components[0].offset = start_offset;
    frame.img_components[0].size = size;
    frame.width = features.width;
    frame.height = features.height;
    frame.has_alpha |= features.has_alpha as i32;
    frame.frame_num = frame_num;
    frame.complete = complete;
}

// C: StoreFrame
fn store_frame(
    frame_num: i32,
    min_size: u32,
    mem: &mut MemBuffer,
    frame: &mut Frame,
) -> ParseStatus {
    let mut alpha_chunks = 0;
    let mut image_chunks = 0;
    let mut done = mem.data_size() < CHUNK_HEADER_SIZE || mem.data_size() < min_size as usize;
    let mut status = ParseStatus::Ok;

    if done {
        return ParseStatus::NeedMoreData;
    }

    loop {
        let chunk_start_offset = mem.start;
        let fourcc = mem.read_le32();
        let payload_size = mem.read_le32();

        if payload_size > MAX_CHUNK_PAYLOAD {
            return ParseStatus::Error;
        }

        let payload_size_padded = payload_size + (payload_size & 1);
        let payload_available = if payload_size_padded as usize > mem.data_size() {
            mem.data_size()
        } else {
            payload_size_padded as usize
        };
        let chunk_size = CHUNK_HEADER_SIZE + payload_available;
        if mem.size_is_invalid(payload_size_padded as usize) {
            return ParseStatus::Error;
        }
        if payload_size_padded as usize > mem.data_size() {
            status = ParseStatus::NeedMoreData;
        }

        // 0 = stop here (Done/default), 1 = consumed
        let mut consumed = false;
        if fourcc == mk_fourcc(b'A', b'L', b'P', b'H') {
            if alpha_chunks == 0 {
                alpha_chunks += 1;
                frame.img_components[1].offset = chunk_start_offset;
                frame.img_components[1].size = chunk_size;
                frame.has_alpha = 1;
                frame.frame_num = frame_num;
                mem.skip(payload_available);
                consumed = true;
            }
        } else if fourcc == mk_fourcc(b'V', b'P', b'8', b'L')
            || fourcc == mk_fourcc(b'V', b'P', b'8', b' ')
        {
            if fourcc == mk_fourcc(b'V', b'P', b'8', b'L') && alpha_chunks > 0 {
                return ParseStatus::Error; // VP8L has its own alpha
            }
            if image_chunks == 0 {
                let feat = mem
                    .buf
                    .get(chunk_start_offset..chunk_start_offset + chunk_size)
                    .map(get_features);
                let vp8_status = match &feat {
                    Some(Ok(_)) => VP8StatusCode::Ok,
                    Some(Err(e)) => *e,
                    None => VP8StatusCode::NotEnoughData,
                };
                if status == ParseStatus::NeedMoreData && vp8_status == VP8StatusCode::NotEnoughData
                {
                    return ParseStatus::NeedMoreData;
                } else if vp8_status != VP8StatusCode::Ok {
                    return ParseStatus::Error;
                }
                image_chunks += 1;
                if let Some(Ok(features)) = &feat {
                    set_frame_info(
                        chunk_start_offset,
                        chunk_size,
                        frame_num,
                        status == ParseStatus::Ok,
                        features,
                        frame,
                    );
                }
                mem.skip(payload_available);
                consumed = true;
            }
        }
        if !consumed {
            // Restore fourcc/size when moving up one level in parsing.
            mem.rewind(CHUNK_HEADER_SIZE);
            done = true;
        }

        if mem.start == mem.riff_end {
            done = true;
        } else if mem.data_size() < CHUNK_HEADER_SIZE {
            status = ParseStatus::NeedMoreData;
        }
        if done || status != ParseStatus::Ok {
            break;
        }
    }

    if status == ParseStatus::Ok && image_chunks == 0 {
        ParseStatus::Error
    } else {
        status
    }
}

// C: NewFrame
fn new_frame(mem: &MemBuffer, min_size: u32, actual_size: u32) -> Result<Frame, ParseStatus> {
    if mem.size_is_invalid(min_size as usize) {
        return Err(ParseStatus::Error);
    }
    if actual_size < min_size {
        return Err(ParseStatus::Error);
    }
    if mem.data_size() < min_size as usize {
        return Err(ParseStatus::NeedMoreData);
    }
    Ok(Frame::default())
}

// C: ParseAnimationFrame
fn parse_animation_frame(dmux: &mut Demuxer, frame_chunk_size: u32) -> ParseStatus {
    let is_animation = dmux.feature_flags & ANIMATION_FLAG != 0;
    let mut added_frame = false;
    let mut frame = match new_frame(&dmux.mem, ANMF_CHUNK_SIZE as u32, frame_chunk_size) {
        Ok(f) => f,
        Err(s) => return s,
    };
    let mem = &mut dmux.mem;

    frame.x_offset = 2 * mem.read_le24s();
    frame.y_offset = 2 * mem.read_le24s();
    frame.width = 1 + mem.read_le24s();
    frame.height = 1 + mem.read_le24s();
    frame.duration = mem.read_le24s();
    let bits = mem.read_byte();
    frame.dispose_method = if bits & 1 != 0 {
        MuxAnimDispose::Background
    } else {
        MuxAnimDispose::None
    };
    frame.blend_method = if bits & 2 != 0 {
        MuxAnimBlend::NoBlend
    } else {
        MuxAnimBlend::Blend
    };
    if frame.width as u64 * frame.height as u64 >= MAX_IMAGE_AREA {
        return ParseStatus::Error;
    }

    let start_offset = mem.start;
    let anmf_payload_size = frame_chunk_size - ANMF_CHUNK_SIZE as u32;
    let mut status = store_frame(dmux.num_frames + 1, anmf_payload_size, mem, &mut frame);
    if status != ParseStatus::Error && (mem.start - start_offset) as u64 > anmf_payload_size as u64
    {
        status = ParseStatus::Error;
    }
    if status != ParseStatus::Error && is_animation && frame.frame_num > 0 {
        added_frame = dmux.add_frame(frame);
        if added_frame {
            dmux.num_frames += 1;
        } else {
            status = ParseStatus::Error;
        }
    }
    let _ = added_frame;
    status
}

// C: StoreChunk
fn store_chunk(dmux: &mut Demuxer, start_offset: usize, size: u32) -> bool {
    dmux.chunks.push(Chunk {
        data: ChunkData {
            offset: start_offset,
            size: size as usize,
        },
    });
    true
}

// -----------------------------------------------------------------------------
// Primary chunk parsing

// C: ReadHeader
fn read_header(mem: &mut MemBuffer) -> ParseStatus {
    let min_size = RIFF_HEADER_SIZE + CHUNK_HEADER_SIZE;
    if mem.data_size() < min_size {
        return ParseStatus::NeedMoreData;
    }
    if !tag_eq(mem.buf, mem.start, b"RIFF")
        || !tag_eq(mem.buf, mem.start + CHUNK_HEADER_SIZE, b"WEBP")
    {
        return ParseStatus::Error;
    }
    let riff_size = le32(mem.buf, mem.start + TAG_SIZE);
    if (riff_size as usize) < CHUNK_HEADER_SIZE {
        return ParseStatus::Error;
    }
    if riff_size > MAX_CHUNK_PAYLOAD {
        return ParseStatus::Error;
    }
    mem.riff_end = riff_size as usize + CHUNK_HEADER_SIZE;
    if mem.buf_size > mem.riff_end {
        mem.buf_size = mem.riff_end;
        mem.end = mem.riff_end;
        mem.buf = &mem.buf[..mem.riff_end];
    }
    mem.skip(RIFF_HEADER_SIZE);
    ParseStatus::Ok
}

// C: ParseSingleImage
fn parse_single_image(dmux: &mut Demuxer) -> ParseStatus {
    let min_size = CHUNK_HEADER_SIZE;
    if !dmux.frames.is_empty() {
        return ParseStatus::Error;
    }
    if dmux.mem.size_is_invalid(min_size) {
        return ParseStatus::Error;
    }
    if dmux.mem.data_size() < min_size {
        return ParseStatus::NeedMoreData;
    }

    let mut frame = Frame::default();
    // For the single image case we allow parsing of a partial frame, so no minimum size.
    let mut status = store_frame(1, 0, &mut dmux.mem, &mut frame);
    if status != ParseStatus::Error && frame.frame_num > 0 {
        let has_alpha = dmux.feature_flags & ALPHA_FLAG != 0;
        // Clear any alpha when the alpha flag is missing.
        if !has_alpha && frame.img_components[1].size > 0 {
            frame.img_components[1].offset = 0;
            frame.img_components[1].size = 0;
            frame.has_alpha = 0;
        }
        // Use the frame width/height as the canvas values for non-vp8x files.
        if !dmux.is_ext_format && frame.width > 0 && frame.height > 0 {
            dmux.state = DemuxState::ParsedHeader;
            dmux.canvas_width = frame.width;
            dmux.canvas_height = frame.height;
            dmux.feature_flags |= if frame.has_alpha != 0 { ALPHA_FLAG } else { 0 };
        }
        if !dmux.add_frame(frame) {
            status = ParseStatus::Error; // last frame was left incomplete
        } else {
            dmux.num_frames = 1;
        }
    }
    status
}

// C: ParseVP8XChunks
fn parse_vp8x_chunks(dmux: &mut Demuxer) -> ParseStatus {
    let is_animation = dmux.feature_flags & ANIMATION_FLAG != 0;
    let mut anim_chunks = 0;
    let mut status = ParseStatus::Ok;

    loop {
        let mut store_chunk_flag = true;
        let chunk_start_offset = dmux.mem.start;
        let fourcc = dmux.mem.read_le32();
        let chunk_size = dmux.mem.read_le32();

        if chunk_size > MAX_CHUNK_PAYLOAD {
            return ParseStatus::Error;
        }
        let chunk_size_padded = chunk_size + (chunk_size & 1);
        if dmux.mem.size_is_invalid(chunk_size_padded as usize) {
            return ParseStatus::Error;
        }

        // `skip_path` = fall into the shared Skip/default handling.
        let mut skip_path = false;
        match fourcc {
            f if f == mk_fourcc(b'V', b'P', b'8', b'X') => return ParseStatus::Error,
            f if f == mk_fourcc(b'A', b'L', b'P', b'H')
                || f == mk_fourcc(b'V', b'P', b'8', b' ')
                || f == mk_fourcc(b'V', b'P', b'8', b'L') =>
            {
                // all frames should be in an ANMF
                if anim_chunks > 0 || is_animation {
                    return ParseStatus::Error;
                }
                dmux.mem.rewind(CHUNK_HEADER_SIZE);
                status = parse_single_image(dmux);
            }
            f if f == mk_fourcc(b'A', b'N', b'I', b'M') => {
                if (chunk_size_padded as usize) < ANIM_CHUNK_SIZE {
                    return ParseStatus::Error;
                }
                if dmux.mem.data_size() < chunk_size_padded as usize {
                    status = ParseStatus::NeedMoreData;
                } else if anim_chunks == 0 {
                    anim_chunks += 1;
                    dmux.bgcolor = dmux.mem.read_le32();
                    dmux.loop_count = dmux.mem.read_le16s();
                    dmux.mem.skip(chunk_size_padded as usize - ANIM_CHUNK_SIZE);
                } else {
                    store_chunk_flag = false;
                    skip_path = true;
                }
            }
            f if f == mk_fourcc(b'A', b'N', b'M', b'F') => {
                if anim_chunks == 0 {
                    return ParseStatus::Error; // 'ANIM' precedes frames.
                }
                status = parse_animation_frame(dmux, chunk_size_padded);
            }
            f if f == mk_fourcc(b'I', b'C', b'C', b'P') => {
                store_chunk_flag = dmux.feature_flags & ICCP_FLAG != 0;
                skip_path = true;
            }
            f if f == mk_fourcc(b'E', b'X', b'I', b'F') => {
                store_chunk_flag = dmux.feature_flags & EXIF_FLAG != 0;
                skip_path = true;
            }
            f if f == mk_fourcc(b'X', b'M', b'P', b' ') => {
                store_chunk_flag = dmux.feature_flags & XMP_FLAG != 0;
                skip_path = true;
            }
            _ => skip_path = true,
        }
        if skip_path {
            if chunk_size_padded as usize <= dmux.mem.data_size() {
                if store_chunk_flag
                    && !store_chunk(
                        dmux,
                        chunk_start_offset,
                        CHUNK_HEADER_SIZE as u32 + chunk_size,
                    )
                {
                    return ParseStatus::Error;
                }
                dmux.mem.skip(chunk_size_padded as usize);
            } else {
                status = ParseStatus::NeedMoreData;
            }
        }

        if dmux.mem.start == dmux.mem.riff_end {
            break;
        } else if dmux.mem.data_size() < CHUNK_HEADER_SIZE {
            status = ParseStatus::NeedMoreData;
        }
        if status != ParseStatus::Ok {
            break;
        }
    }
    status
}

// C: ParseVP8X
fn parse_vp8x(dmux: &mut Demuxer) -> ParseStatus {
    if dmux.mem.data_size() < CHUNK_HEADER_SIZE {
        return ParseStatus::NeedMoreData;
    }
    dmux.is_ext_format = true;
    dmux.mem.skip(TAG_SIZE); // VP8X
    let mut vp8x_size = dmux.mem.read_le32();
    if vp8x_size > MAX_CHUNK_PAYLOAD {
        return ParseStatus::Error;
    }
    if (vp8x_size as usize) < VP8X_CHUNK_SIZE {
        return ParseStatus::Error;
    }
    vp8x_size += vp8x_size & 1;
    if dmux.mem.size_is_invalid(vp8x_size as usize) {
        return ParseStatus::Error;
    }
    if dmux.mem.data_size() < vp8x_size as usize {
        return ParseStatus::NeedMoreData;
    }

    dmux.feature_flags = dmux.mem.read_byte() as u32;
    dmux.mem.skip(3); // Reserved.
    dmux.canvas_width = 1 + dmux.mem.read_le24s();
    dmux.canvas_height = 1 + dmux.mem.read_le24s();
    if dmux.canvas_width as u64 * dmux.canvas_height as u64 >= MAX_IMAGE_AREA {
        return ParseStatus::Error; // image final dimension is too large
    }
    dmux.mem.skip(vp8x_size as usize - VP8X_CHUNK_SIZE); // skip any trailing data.
    dmux.state = DemuxState::ParsedHeader;

    if dmux.mem.size_is_invalid(CHUNK_HEADER_SIZE) {
        return ParseStatus::Error;
    }
    if dmux.mem.data_size() < CHUNK_HEADER_SIZE {
        return ParseStatus::NeedMoreData;
    }
    parse_vp8x_chunks(dmux)
}

// -----------------------------------------------------------------------------
// Format validation

// C: IsValidSimpleFormat
fn is_valid_simple_format(dmux: &Demuxer) -> bool {
    let frame = dmux.frames.first();
    if dmux.state == DemuxState::ParsingHeader {
        return true;
    }
    if dmux.canvas_width <= 0 || dmux.canvas_height <= 0 {
        return false;
    }
    if dmux.state == DemuxState::Done && frame.is_none() {
        return false;
    }
    // DEVIATION: C dereferences a NULL frame here (unreachable: a non-PARSING_HEADER state implies
    // a stored frame); report invalid instead of crashing.
    let Some(frame) = frame else { return false };
    frame.width > 0 && frame.height > 0
}

// C: CheckFrameBounds
fn check_frame_bounds(frame: &Frame, exact: bool, canvas_width: i32, canvas_height: i32) -> bool {
    if exact {
        if frame.x_offset != 0 || frame.y_offset != 0 {
            return false;
        }
        if frame.width != canvas_width || frame.height != canvas_height {
            return false;
        }
    } else {
        if frame.x_offset < 0 || frame.y_offset < 0 {
            return false;
        }
        if frame.width.wrapping_add(frame.x_offset) > canvas_width {
            return false;
        }
        if frame.height.wrapping_add(frame.y_offset) > canvas_height {
            return false;
        }
    }
    true
}

// C: IsValidExtendedFormat
fn is_valid_extended_format(dmux: &Demuxer) -> bool {
    let is_animation = dmux.feature_flags & ANIMATION_FLAG != 0;

    if dmux.state == DemuxState::ParsingHeader {
        return true;
    }
    if dmux.canvas_width <= 0 || dmux.canvas_height <= 0 {
        return false;
    }
    if dmux.loop_count < 0 {
        return false;
    }
    if dmux.state == DemuxState::Done && dmux.frames.is_empty() {
        return false;
    }
    if dmux.feature_flags & !ALL_VALID_FLAGS != 0 {
        return false; // invalid bitstream
    }

    // C iterates frame sets; the inner loop visits every frame once, so a flat pass is equivalent.
    for (i, f) in dmux.frames.iter().enumerate() {
        let image = &f.img_components[0];
        let alpha = &f.img_components[1];

        if !is_animation && f.frame_num > 1 {
            return false;
        }

        if f.complete {
            if alpha.size == 0 && image.size == 0 {
                return false;
            }
            // Ensure alpha precedes image bitstream.
            if alpha.size > 0 && alpha.offset > image.offset {
                return false;
            }
            if f.width <= 0 || f.height <= 0 {
                return false;
            }
        } else {
            // There shouldn't be a partial frame in a complete file.
            if dmux.state == DemuxState::Done {
                return false;
            }
            if alpha.size > 0 && image.size > 0 && alpha.offset > image.offset {
                return false;
            }
            // There shouldn't be any frames after an incomplete one.
            if i + 1 < dmux.frames.len() {
                return false;
            }
        }

        if f.width > 0
            && f.height > 0
            && !check_frame_bounds(f, !is_animation, dmux.canvas_width, dmux.canvas_height)
        {
            return false;
        }
    }
    true
}

// -----------------------------------------------------------------------------
// WebPDemuxer object

// C: InitDemux
fn init_demux<'a>(mem: &MemBuffer<'a>) -> Demuxer<'a> {
    Demuxer {
        mem: mem.clone(),
        state: DemuxState::ParsingHeader,
        is_ext_format: false,
        feature_flags: 0,
        canvas_width: -1,
        canvas_height: -1,
        loop_count: 1,
        bgcolor: 0xFFFF_FFFF, // White background by default.
        num_frames: 0,
        frames: Vec::new(),
        chunks: Vec::new(),
    }
}

// C: CreateRawImageDemuxer
fn create_raw_image_demuxer<'a>(mem: &MemBuffer<'a>) -> Result<Demuxer<'a>, ParseStatus> {
    let features = match get_features(&mem.buf[..mem.buf_size]) {
        Ok(f) => f,
        Err(VP8StatusCode::NotEnoughData) => return Err(ParseStatus::NeedMoreData),
        Err(_) => return Err(ParseStatus::Error),
    };
    let mut dmux = init_demux(mem);
    let mut frame = Frame::default();
    set_frame_info(0, mem.buf_size, 1, true, &features, &mut frame);
    let (w, h, a) = (frame.width, frame.height, frame.has_alpha);
    if !dmux.add_frame(frame) {
        return Err(ParseStatus::Error);
    }
    dmux.state = DemuxState::Done;
    dmux.canvas_width = w;
    dmux.canvas_height = h;
    dmux.feature_flags |= if a != 0 { ALPHA_FLAG } else { 0 };
    dmux.num_frames = 1;
    debug_assert!(is_valid_simple_format(&dmux));
    Ok(dmux)
}

/// `WEBP_ABI_IS_INCOMPATIBLE`.
fn abi_is_incompatible(a: i32, b: i32) -> bool {
    (a >> 8) != (b >> 8)
}

// C: WebPDemuxInternal
pub fn webp_demux_internal<'a>(
    data: &'a [u8],
    allow_partial: bool,
    state: Option<&mut DemuxState>,
    version: i32,
) -> Option<Demuxer<'a>> {
    let mut state = state;
    if let Some(s) = state.as_deref_mut() {
        *s = DemuxState::ParseError;
    }
    if abi_is_incompatible(version, WEBP_DEMUX_ABI_VERSION) {
        return None;
    }
    if data.is_empty() {
        return None;
    }

    let mut mem = MemBuffer::init(data);
    let mut status = read_header(&mut mem);
    if status != ParseStatus::Ok {
        // If parsing of the webp file header fails attempt to handle a raw VP8/VP8L frame.
        // Note 'allow_partial' is ignored in this case.
        if status == ParseStatus::Error {
            match create_raw_image_demuxer(&mem) {
                Ok(dmux) => {
                    if let Some(s) = state.as_deref_mut() {
                        *s = DemuxState::Done;
                    }
                    return Some(dmux);
                }
                Err(s) => status = s,
            }
        }
        if let Some(s) = state.as_deref_mut() {
            *s = if status == ParseStatus::NeedMoreData {
                DemuxState::ParsingHeader
            } else {
                DemuxState::ParseError
            };
        }
        return None;
    }

    let partial = mem.buf_size < mem.riff_end;
    if !allow_partial && partial {
        return None;
    }

    let mut dmux = init_demux(&mem);

    status = ParseStatus::Error;
    // kMasterChunks
    let id = dmux
        .mem
        .buf
        .get(dmux.mem.start..dmux.mem.start + TAG_SIZE)
        .unwrap_or(&[]);
    let master: Option<(bool, bool)> = if id == b"VP8 " || id == b"VP8L" {
        Some((false, false))
    } else if id == b"VP8X" {
        Some((true, false))
    } else {
        None
    };
    if let Some((is_vp8x, _)) = master {
        status = if is_vp8x {
            parse_vp8x(&mut dmux)
        } else {
            parse_single_image(&mut dmux)
        };
        if status == ParseStatus::Ok {
            dmux.state = DemuxState::Done;
        }
        if status == ParseStatus::NeedMoreData && !partial {
            status = ParseStatus::Error;
        }
        if status != ParseStatus::Error {
            let valid = if is_vp8x {
                is_valid_extended_format(&dmux)
            } else {
                is_valid_simple_format(&dmux)
            };
            if !valid {
                status = ParseStatus::Error;
            }
        }
        if status == ParseStatus::Error {
            dmux.state = DemuxState::ParseError;
        }
    }
    if let Some(s) = state {
        *s = dmux.state;
    }

    if status == ParseStatus::Error {
        return None;
    }
    Some(dmux)
}

/// `WebPDemux`: parse a complete file.
pub fn webp_demux(data: &[u8]) -> Option<Demuxer<'_>> {
    webp_demux_internal(data, false, None, WEBP_DEMUX_ABI_VERSION)
}

/// `WebPDemuxPartial`: parse a possibly incomplete file.
pub fn webp_demux_partial<'a>(
    data: &'a [u8],
    state: Option<&mut DemuxState>,
) -> Option<Demuxer<'a>> {
    webp_demux_internal(data, true, state, WEBP_DEMUX_ABI_VERSION)
}

// `WebPDemuxDelete` is `Drop`.

// C: WebPDemuxGetI
pub fn webp_demux_get_i(dmux: &Demuxer, feature: FormatFeature) -> u32 {
    match feature {
        FormatFeature::FormatFlags => dmux.feature_flags,
        FormatFeature::CanvasWidth => dmux.canvas_width as u32,
        FormatFeature::CanvasHeight => dmux.canvas_height as u32,
        FormatFeature::LoopCount => dmux.loop_count as u32,
        FormatFeature::BackgroundColor => dmux.bgcolor,
        FormatFeature::FrameCount => dmux.num_frames as u32,
    }
}

// -----------------------------------------------------------------------------
// Frame iteration

impl<'a> Demuxer<'a> {
    // C: GetFrame
    fn get_frame(&self, frame_num: i32) -> Option<&Frame> {
        self.frames.iter().find(|f| f.frame_num == frame_num)
    }

    /// The input buffer this demuxer was built over (truncated to the RIFF size).
    pub fn data(&self) -> &'a [u8] {
        self.mem.buf
    }
}

// C: GetFramePayload -> (start_offset, size)
fn get_frame_payload(frame: &Frame) -> (usize, usize) {
    let image = &frame.img_components[0];
    let alpha = &frame.img_components[1];
    let mut start_offset = image.offset;
    let mut data_size = image.size;
    // if alpha exists it precedes image, update the size allowing for intervening chunks.
    if alpha.size > 0 {
        let inter_size = if image.offset > 0 {
            image
                .offset
                .wrapping_sub(alpha.offset.wrapping_add(alpha.size))
        } else {
            0
        };
        start_offset = alpha.offset;
        data_size = data_size.wrapping_add(alpha.size).wrapping_add(inter_size);
    }
    (start_offset, data_size)
}

// C: SynthesizeFrame
fn synthesize_frame<'a>(dmux: &'a Demuxer<'a>, frame: &Frame, iter: &mut WebPIterator<'a>) -> bool {
    let (start, size) = get_frame_payload(frame);
    let Some(payload) = dmux.mem.buf.get(start..start.wrapping_add(size)) else {
        return false;
    };
    iter.frame_num = frame.frame_num;
    iter.num_frames = dmux.num_frames;
    iter.x_offset = frame.x_offset;
    iter.y_offset = frame.y_offset;
    iter.width = frame.width;
    iter.height = frame.height;
    iter.has_alpha = frame.has_alpha;
    iter.duration = frame.duration;
    iter.dispose_method = frame.dispose_method;
    iter.blend_method = frame.blend_method;
    iter.complete = frame.complete as i32;
    iter.fragment = payload;
    true
}

// C: SetFrame
fn set_frame<'a>(mut frame_num: i32, iter: &mut WebPIterator<'a>) -> bool {
    let Some(dmux) = iter.private_ else {
        return false;
    };
    if frame_num < 0 {
        return false;
    }
    if frame_num > dmux.num_frames {
        return false;
    }
    if frame_num == 0 {
        frame_num = dmux.num_frames;
    }
    let Some(frame) = dmux.get_frame(frame_num) else {
        return false;
    };
    synthesize_frame(dmux, frame, iter)
}

// C: WebPDemuxGetFrame
pub fn webp_demux_get_frame<'a>(
    dmux: &'a Demuxer<'a>,
    frame: i32,
    iter: &mut WebPIterator<'a>,
) -> bool {
    *iter = WebPIterator::default();
    iter.private_ = Some(dmux);
    set_frame(frame, iter)
}

// C: WebPDemuxNextFrame
pub fn webp_demux_next_frame(iter: &mut WebPIterator) -> bool {
    set_frame(iter.frame_num + 1, iter)
}

// C: WebPDemuxPrevFrame
pub fn webp_demux_prev_frame(iter: &mut WebPIterator) -> bool {
    if iter.frame_num <= 1 {
        return false;
    }
    set_frame(iter.frame_num - 1, iter)
}

// C: WebPDemuxReleaseIterator (no resources to release)
pub fn webp_demux_release_iterator(_iter: &mut WebPIterator) {}

// -----------------------------------------------------------------------------
// Chunk iteration

impl Demuxer<'_> {
    fn chunk_fourcc(&self, c: &Chunk) -> &[u8] {
        self.mem
            .buf
            .get(c.data.offset..c.data.offset + TAG_SIZE)
            .unwrap_or(&[])
    }

    // C: ChunkCount
    fn chunk_count(&self, fourcc: &[u8; 4]) -> i32 {
        self.chunks
            .iter()
            .filter(|c| self.chunk_fourcc(c) == fourcc)
            .count() as i32
    }

    // C: GetChunk
    fn get_chunk(&self, fourcc: &[u8; 4], chunk_num: i32) -> Option<&Chunk> {
        let mut count = 0;
        for c in &self.chunks {
            if self.chunk_fourcc(c) == fourcc {
                count += 1;
            }
            if count == chunk_num {
                return Some(c);
            }
        }
        None
    }
}

// C: SetChunk
fn set_chunk<'a>(fourcc: &[u8; 4], mut chunk_num: i32, iter: &mut WebPChunkIterator<'a>) -> bool {
    let Some(dmux) = iter.private_ else {
        return false;
    };
    if chunk_num < 0 {
        return false;
    }
    let count = dmux.chunk_count(fourcc);
    if count == 0 {
        return false;
    }
    if chunk_num == 0 {
        chunk_num = count;
    }
    if chunk_num <= count {
        let Some(chunk) = dmux.get_chunk(fourcc, chunk_num) else {
            return false;
        };
        let start = chunk.data.offset + CHUNK_HEADER_SIZE;
        let end = chunk.data.offset + chunk.data.size;
        iter.chunk = dmux.mem.buf.get(start..end).unwrap_or(&[]);
        iter.chunk_valid = true;
        iter.fourcc = *fourcc;
        iter.num_chunks = count;
        iter.chunk_num = chunk_num;
        return true;
    }
    false
}

// C: WebPDemuxGetChunk
pub fn webp_demux_get_chunk<'a>(
    dmux: &'a Demuxer<'a>,
    fourcc: &[u8; 4],
    chunk_num: i32,
    iter: &mut WebPChunkIterator<'a>,
) -> bool {
    *iter = WebPChunkIterator::default();
    iter.private_ = Some(dmux);
    set_chunk(fourcc, chunk_num, iter)
}

// C: WebPDemuxNextChunk
pub fn webp_demux_next_chunk(iter: &mut WebPChunkIterator) -> bool {
    if iter.chunk_valid {
        let fourcc = iter.fourcc;
        return set_chunk(&fourcc, iter.chunk_num + 1, iter);
    }
    false
}

// C: WebPDemuxPrevChunk
pub fn webp_demux_prev_chunk(iter: &mut WebPChunkIterator) -> bool {
    if iter.chunk_valid && iter.chunk_num > 1 {
        let fourcc = iter.fourcc;
        return set_chunk(&fourcc, iter.chunk_num - 1, iter);
    }
    false
}

// C: WebPDemuxReleaseChunkIterator (no resources to release)
pub fn webp_demux_release_chunk_iterator(_iter: &mut WebPChunkIterator) {}
