// C: src/mux/muxinternal.c, src/mux/muxi.h, src/webp/mux.h, src/webp/mux_types.h
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! Port of `src/mux/muxinternal.c` + `muxi.h`, and home of the shared mux types of `webp/mux.h` and
//! `webp/mux_types.h` (`WebPData`, `WebPMux`, `WebPMuxImage`, `WebPChunk`, `WebPMuxFrameInfo`, ...); they
//! are re-exported from `crate::mux`.
//!
//! DEVIATION (ownership): C chunk/image lists are singly linked lists of malloc'ed nodes; here a list is a
//! `Vec` (`Vec<WebPChunk>`, `Vec<WebPMuxImage>`) and the single-slot `header/alpha/img` members are
//! `Option<WebPChunk>` (the C code only ever stores at most one node there: `ChunkSetHead` refuses to
//! overwrite). `copy_data` is honoured observably (a copied zero-size chunk has NULL bytes, a non-copied one
//! does not) but the payload is always copied into an owned `Vec<u8>`, since safe Rust cannot borrow the
//! caller's memory past the call.

use crate::types::*;
use crate::utils::misc::{get_le32, put_le32};

// ---------------------------------------------------------------------------------------------------------
// mux_types.h

/// `WebPFeatureFlags`.
pub const ANIMATION_FLAG: u32 = 0x0000_0002;
pub const XMP_FLAG: u32 = 0x0000_0004;
pub const EXIF_FLAG: u32 = 0x0000_0008;
pub const ALPHA_FLAG: u32 = 0x0000_0010;
pub const ICCP_FLAG: u32 = 0x0000_0020;
pub const ALL_VALID_FLAGS: u32 = 0x0000_003e;

/// `WebPMuxAnimDispose`. C enums accept any int, and `WebPMuxPushFrame` has an error path for an out of range
/// dispose method, so this is a transparent wrapper rather than a closed Rust enum.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct WebPMuxAnimDispose(pub i32);
impl WebPMuxAnimDispose {
    pub const NONE: Self = Self(0);
    pub const BACKGROUND: Self = Self(1);
}

/// `WebPMuxAnimBlend` (see [`WebPMuxAnimDispose`] for why this is a wrapper).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct WebPMuxAnimBlend(pub i32);
impl WebPMuxAnimBlend {
    pub const BLEND: Self = Self(0);
    pub const NO_BLEND: Self = Self(1);
}

/// `WebPData`: `bytes == None` is the C NULL pointer; `size` is the vector length.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WebPData {
    pub bytes: Option<Vec<u8>>,
}

impl WebPData {
    /// A non-NULL buffer (possibly empty).
    pub fn new(bytes: Vec<u8>) -> Self {
        WebPData { bytes: Some(bytes) }
    }
    /// `WebPDataInit`.
    pub fn init(&mut self) {
        self.bytes = None;
    }
    /// `WebPDataClear`.
    pub fn clear(&mut self) {
        self.bytes = None;
    }
    pub fn size(&self) -> usize {
        self.bytes.as_ref().map_or(0, |b| b.len())
    }
    /// `MuxDataBytes`: the bytes, empty when NULL.
    pub fn as_slice(&self) -> &[u8] {
        self.bytes.as_deref().unwrap_or(&[])
    }
}

/// C: mux_types.h `WebPDataCopy`. A source with NULL bytes or zero size gives a NULL destination.
pub fn webp_data_copy(src: &WebPData, dst: &mut WebPData) -> bool {
    dst.init();
    if src.size() != 0 {
        let mut v = Vec::new();
        if v.try_reserve_exact(src.size()).is_err() {
            return false;
        }
        v.extend_from_slice(src.as_slice());
        dst.bytes = Some(v);
    }
    true
}

// ---------------------------------------------------------------------------------------------------------
// mux.h

pub const WEBP_MUX_ABI_VERSION: i32 = 0x0109;

/// `WebPMuxError` (numeric values are the C ABI).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum WebPMuxError {
    Ok = 1,
    NotFound = 0,
    InvalidArgument = -1,
    BadData = -2,
    MemoryError = -3,
    NotEnoughData = -4,
}

/// `WebPChunkId`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum WebPChunkId {
    Vp8x = 0,
    Iccp = 1,
    Anim = 2,
    Anmf = 3,
    Deprecated = 4,
    Alpha = 5,
    Image = 6,
    Exif = 7,
    Xmp = 8,
    Unknown = 9,
    Nil = 10,
}

impl WebPChunkId {
    pub fn from_i32(v: i32) -> Option<Self> {
        use WebPChunkId::*;
        Some(match v {
            0 => Vp8x,
            1 => Iccp,
            2 => Anim,
            3 => Anmf,
            4 => Deprecated,
            5 => Alpha,
            6 => Image,
            7 => Exif,
            8 => Xmp,
            9 => Unknown,
            10 => Nil,
            _ => return None,
        })
    }
}

/// `WebPMuxFrameInfo` (the `pad` member is not represented).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebPMuxFrameInfo {
    pub bitstream: WebPData,
    pub x_offset: i32,
    pub y_offset: i32,
    pub duration: i32,
    pub id: WebPChunkId,
    pub dispose_method: WebPMuxAnimDispose,
    pub blend_method: WebPMuxAnimBlend,
}

impl Default for WebPMuxFrameInfo {
    /// The all-zero C struct (`memset(frame, 0, ...)`).
    fn default() -> Self {
        WebPMuxFrameInfo {
            bitstream: WebPData::default(),
            x_offset: 0,
            y_offset: 0,
            duration: 0,
            id: WebPChunkId::Vp8x,
            dispose_method: WebPMuxAnimDispose::NONE,
            blend_method: WebPMuxAnimBlend::BLEND,
        }
    }
}

/// `WebPMuxAnimParams`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WebPMuxAnimParams {
    pub bgcolor: u32,
    pub loop_count: i32,
}

// ---------------------------------------------------------------------------------------------------------
// muxi.h

pub const MUX_MAJ_VERSION: i32 = 1;
pub const MUX_MIN_VERSION: i32 = 6;
pub const MUX_REV_VERSION: i32 = 0;

/// Maximum serialized RIFF extent accepted by the mux reader.
pub const MAX_RIFF_SIZE: usize = MAX_CHUNK_PAYLOAD as usize + CHUNK_HEADER_SIZE;

/// C: muxi.h `MuxAddRiffSize`: saturating add that preserves an out-of-range result.
pub fn mux_add_riff_size(size: usize, added_size: usize) -> usize {
    if size > MAX_RIFF_SIZE || added_size > MAX_RIFF_SIZE - size {
        return MAX_RIFF_SIZE + 1;
    }
    size + added_size
}

/// `WebPChunk`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WebPChunk {
    pub tag: u32,
    /// True if `data` memory is owned internally (kept for fidelity; ownership is always `Vec`).
    pub owner: bool,
    pub data: WebPData,
}

/// `WebPMuxImage`; the C `next` link is the position in `WebPMux::images`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WebPMuxImage {
    pub header: Option<WebPChunk>,
    pub alpha: Option<WebPChunk>,
    pub img: Option<WebPChunk>,
    pub unknown: Vec<WebPChunk>,
    pub width: i32,
    pub height: i32,
    pub has_alpha: bool,
    pub is_partial: bool,
}

/// `WebPMux`.
#[derive(Clone, Debug, Default)]
pub struct WebPMux {
    pub images: Vec<WebPMuxImage>,
    pub iccp: Vec<WebPChunk>,
    pub exif: Vec<WebPChunk>,
    pub xmp: Vec<WebPChunk>,
    pub anim: Vec<WebPChunk>,
    pub vp8x: Vec<WebPChunk>,
    pub unknown: Vec<WebPChunk>,
    pub canvas_width: i32,
    pub canvas_height: i32,
}

/// `CHUNK_INDEX`: index within [`K_CHUNKS`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub enum ChunkIndex {
    Vp8x = 0,
    Iccp,
    Anim,
    Anmf,
    Alpha,
    Vp8,
    Vp8l,
    Exif,
    Xmp,
    Unknown,
    Nil,
}

pub const IDX_LAST_CHUNK: usize = 11;
pub const NIL_TAG: u32 = 0;
const UNDEFINED_CHUNK_SIZE: u32 = u32::MAX;

#[derive(Clone, Copy, Debug)]
pub struct ChunkInfo {
    pub tag: u32,
    pub id: WebPChunkId,
    pub size: u32,
}

const fn ci(t: &[u8; 4], id: WebPChunkId, size: u32) -> ChunkInfo {
    ChunkInfo { tag: mk_fourcc(t[0], t[1], t[2], t[3]), id, size }
}

/// C: muxinternal.c `kChunks`.
pub const K_CHUNKS: [ChunkInfo; IDX_LAST_CHUNK] = [
    ci(b"VP8X", WebPChunkId::Vp8x, VP8X_CHUNK_SIZE as u32),
    ci(b"ICCP", WebPChunkId::Iccp, UNDEFINED_CHUNK_SIZE),
    ci(b"ANIM", WebPChunkId::Anim, ANIM_CHUNK_SIZE as u32),
    ci(b"ANMF", WebPChunkId::Anmf, ANMF_CHUNK_SIZE as u32),
    ci(b"ALPH", WebPChunkId::Alpha, UNDEFINED_CHUNK_SIZE),
    ci(b"VP8 ", WebPChunkId::Image, UNDEFINED_CHUNK_SIZE),
    ci(b"VP8L", WebPChunkId::Image, UNDEFINED_CHUNK_SIZE),
    ci(b"EXIF", WebPChunkId::Exif, UNDEFINED_CHUNK_SIZE),
    ci(b"XMP ", WebPChunkId::Xmp, UNDEFINED_CHUNK_SIZE),
    ChunkInfo { tag: NIL_TAG, id: WebPChunkId::Unknown, size: UNDEFINED_CHUNK_SIZE },
    ChunkInfo { tag: NIL_TAG, id: WebPChunkId::Nil, size: UNDEFINED_CHUNK_SIZE },
];

/// Shorthand for `kChunks[idx].tag`.
pub fn k_tag(idx: ChunkIndex) -> u32 {
    K_CHUNKS[idx as usize].tag
}

/// C: muxinternal.c `WebPGetMuxVersion`.
pub fn webp_get_mux_version() -> i32 {
    (MUX_MAJ_VERSION << 16) | (MUX_MIN_VERSION << 8) | MUX_REV_VERSION
}

// ---------------------------------------------------------------------------------------------------------
// Chunk object management

/// C: `ChunkInit`.
pub fn chunk_init() -> WebPChunk {
    WebPChunk { tag: NIL_TAG, owner: false, data: WebPData::default() }
}

/// C: `ChunkRelease` (the `next` result is the caller's list bookkeeping in Rust).
pub fn chunk_release(chunk: &mut WebPChunk) {
    *chunk = chunk_init();
}

/// C: `ChunkGetIndexFromTag`.
pub fn chunk_get_index_from_tag(tag: u32) -> ChunkIndex {
    const ALL: [ChunkIndex; 9] = [
        ChunkIndex::Vp8x,
        ChunkIndex::Iccp,
        ChunkIndex::Anim,
        ChunkIndex::Anmf,
        ChunkIndex::Alpha,
        ChunkIndex::Vp8,
        ChunkIndex::Vp8l,
        ChunkIndex::Exif,
        ChunkIndex::Xmp,
    ];
    for i in ALL {
        if tag == K_CHUNKS[i as usize].tag {
            return i;
        }
    }
    ChunkIndex::Unknown
}

/// C: `ChunkGetIdFromTag`.
pub fn chunk_get_id_from_tag(tag: u32) -> WebPChunkId {
    let mut i = 0;
    while K_CHUNKS[i].tag != NIL_TAG {
        if tag == K_CHUNKS[i].tag {
            return K_CHUNKS[i].id;
        }
        i += 1;
    }
    WebPChunkId::Unknown
}

/// C: `ChunkGetTagFromFourCC`.
pub fn chunk_get_tag_from_fourcc(fourcc: &[u8; 4]) -> u32 {
    mk_fourcc(fourcc[0], fourcc[1], fourcc[2], fourcc[3])
}

/// C: `ChunkGetIndexFromFourCC`.
pub fn chunk_get_index_from_fourcc(fourcc: &[u8; 4]) -> ChunkIndex {
    chunk_get_index_from_tag(chunk_get_tag_from_fourcc(fourcc))
}

/// C: `ChunkSearchList`: the `nth` (1-based; 0 = last) chunk with `tag`.
pub fn chunk_search_list(list: &[WebPChunk], nth: u32, tag: u32) -> Option<&WebPChunk> {
    let mut matches = list.iter().filter(|c| c.tag == tag);
    if nth == 0 {
        matches.next_back()
    } else {
        matches.nth(nth as usize - 1)
    }
}

/// C: `ChunkAssignData`.
pub fn chunk_assign_data(
    chunk: &mut WebPChunk,
    data: Option<&WebPData>,
    mut copy_data: bool,
    tag: u32,
) -> WebPMuxError {
    // For internally allocated chunks, always copy data & make it owner of data.
    if tag == k_tag(ChunkIndex::Vp8x) || tag == k_tag(ChunkIndex::Anim) {
        copy_data = true;
    }
    chunk_release(chunk);
    if let Some(data) = data {
        if copy_data {
            if !webp_data_copy(data, &mut chunk.data) {
                return WebPMuxError::MemoryError;
            }
            chunk.owner = true;
        } else {
            // DEVIATION: still an owned copy (see module docs); NULL-ness of `bytes` is preserved.
            chunk.data = data.clone();
        }
    }
    chunk.tag = tag;
    WebPMuxError::Ok
}

/// C: `ChunkSetHead`: moves `chunk` into the empty slot `*slot`. DEVIATION: the payload is moved out of
/// `chunk` (C leaves a non-owning alias behind); `chunk` keeps its tag and has an empty payload afterwards.
pub fn chunk_set_head(chunk: &mut WebPChunk, slot: &mut Option<WebPChunk>) -> WebPMuxError {
    if slot.is_some() {
        return WebPMuxError::NotFound;
    }
    let moved = WebPChunk { tag: chunk.tag, owner: chunk.owner, data: std::mem::take(&mut chunk.data) };
    chunk.owner = false;
    *slot = Some(moved);
    WebPMuxError::Ok
}

/// C: `ChunkAppend` (moves the payload like [`chunk_set_head`]).
pub fn chunk_append(chunk: &mut WebPChunk, list: &mut Vec<WebPChunk>) -> WebPMuxError {
    let moved = WebPChunk { tag: chunk.tag, owner: chunk.owner, data: std::mem::take(&mut chunk.data) };
    chunk.owner = false;
    list.push(moved);
    WebPMuxError::Ok
}

/// C: `SizeWithPadding`.
pub fn size_with_padding(chunk_size: usize) -> usize {
    debug_assert!(chunk_size <= MAX_CHUNK_PAYLOAD as usize);
    CHUNK_HEADER_SIZE + ((chunk_size + 1) & 0xFFFF_FFFEusize)
}

/// C: `ChunkDiskSize`.
pub fn chunk_disk_size(chunk: &WebPChunk) -> usize {
    size_with_padding(chunk.data.size())
}

/// C: `ChunkListDiskSize`.
pub fn chunk_list_disk_size(list: &[WebPChunk]) -> usize {
    let mut size = 0;
    for c in list {
        size = mux_add_riff_size(size, chunk_disk_size(c));
    }
    size
}

/// C: `ChunkEmit` (appends to `dst`).
fn chunk_emit(chunk: &WebPChunk, dst: &mut Vec<u8>) {
    let chunk_size = chunk.data.size();
    let mut hdr = [0u8; CHUNK_HEADER_SIZE];
    put_le32(&mut hdr[0..4], chunk.tag);
    put_le32(&mut hdr[TAG_SIZE..], chunk_size as u32);
    dst.extend_from_slice(&hdr);
    dst.extend_from_slice(chunk.data.as_slice());
    if chunk_size & 1 != 0 {
        dst.push(0);
    }
}

/// C: `ChunkListEmit`.
pub fn chunk_list_emit(list: &[WebPChunk], dst: &mut Vec<u8>) {
    for c in list {
        chunk_emit(c, dst);
    }
}

// ---------------------------------------------------------------------------------------------------------
// MuxImage object management

/// C: `MuxImageInit`.
pub fn mux_image_init() -> WebPMuxImage {
    WebPMuxImage::default()
}

fn wpi_slot(wpi: &WebPMuxImage, id: WebPChunkId) -> Option<&Option<WebPChunk>> {
    match id {
        WebPChunkId::Anmf => Some(&wpi.header),
        WebPChunkId::Alpha => Some(&wpi.alpha),
        WebPChunkId::Image => Some(&wpi.img),
        _ => None,
    }
}

/// C: `MuxImageCount`. `id == Nil` counts every image. (C dereferences NULL for ids that are not image
/// related; no caller does that, here they count zero.)
pub fn mux_image_count(list: &[WebPMuxImage], id: WebPChunkId) -> i32 {
    let mut count = 0;
    for current in list {
        if id == WebPChunkId::Nil {
            count += 1;
        } else if let Some(Some(c)) = wpi_slot(current, id) {
            if chunk_get_id_from_tag(c.tag) == id {
                count += 1;
            }
        }
    }
    count
}

/// C: `SearchImageToGetOrDelete`: index of the `nth` image (0 = last).
fn search_image(list: &[WebPMuxImage], mut nth: u32) -> Option<usize> {
    if nth == 0 {
        nth = mux_image_count(list, WebPChunkId::Nil) as u32;
        if nth == 0 {
            return None;
        }
    }
    let idx = nth as usize - 1;
    (idx < list.len()).then_some(idx)
}

/// C: `MuxImagePush`: appends the image, leaving `*wpi` reset (ownership moves into the list).
pub fn mux_image_push(wpi: &mut WebPMuxImage, list: &mut Vec<WebPMuxImage>) -> WebPMuxError {
    list.push(std::mem::take(wpi));
    WebPMuxError::Ok
}

/// C: `MuxImageDeleteNth`.
pub fn mux_image_delete_nth(list: &mut Vec<WebPMuxImage>, nth: u32) -> WebPMuxError {
    match search_image(list, nth) {
        None => WebPMuxError::NotFound,
        Some(i) => {
            list.remove(i);
            WebPMuxError::Ok
        }
    }
}

/// C: `MuxImageGetNth`.
pub fn mux_image_get_nth(list: &[WebPMuxImage], nth: u32) -> Result<&WebPMuxImage, WebPMuxError> {
    match search_image(list, nth) {
        None => Err(WebPMuxError::NotFound),
        Some(i) => Ok(&list[i]),
    }
}

/// C: `MuxImageDiskSize`.
pub fn mux_image_disk_size(wpi: &WebPMuxImage) -> usize {
    let mut size = 0;
    if let Some(c) = &wpi.header {
        size = mux_add_riff_size(size, chunk_disk_size(c));
    }
    if let Some(c) = &wpi.alpha {
        size = mux_add_riff_size(size, chunk_disk_size(c));
    }
    if let Some(c) = &wpi.img {
        size = mux_add_riff_size(size, chunk_disk_size(c));
    }
    if !wpi.unknown.is_empty() {
        size = mux_add_riff_size(size, chunk_list_disk_size(&wpi.unknown));
    }
    size
}

/// C: `ChunkEmitSpecial`: the ANMF chunk encapsulates the other image chunks.
fn chunk_emit_special(header: &WebPChunk, total_size: usize, dst: &mut Vec<u8>) {
    let header_size = header.data.size();
    let offset_to_next = total_size - CHUNK_HEADER_SIZE;
    let mut hdr = [0u8; CHUNK_HEADER_SIZE];
    put_le32(&mut hdr[0..4], header.tag);
    put_le32(&mut hdr[TAG_SIZE..], offset_to_next as u32);
    dst.extend_from_slice(&hdr);
    dst.extend_from_slice(header.data.as_slice());
    if header_size & 1 != 0 {
        dst.push(0);
    }
}

/// C: `MuxImageEmit`. Order: ANMF, ALPH, VP8/VP8L, unknown.
pub fn mux_image_emit(wpi: &WebPMuxImage, dst: &mut Vec<u8>) {
    if let Some(h) = &wpi.header {
        chunk_emit_special(h, mux_image_disk_size(wpi), dst);
    }
    if let Some(a) = &wpi.alpha {
        chunk_emit(a, dst);
    }
    if let Some(i) = &wpi.img {
        chunk_emit(i, dst);
    }
    chunk_list_emit(&wpi.unknown, dst);
}

// ---------------------------------------------------------------------------------------------------------
// Helper methods for mux

/// C: `MuxHasAlpha`.
pub fn mux_has_alpha(images: &[WebPMuxImage]) -> bool {
    images.iter().any(|i| i.has_alpha)
}

/// C: `MuxEmitRiffHeader` (appends the 12-byte RIFF header for a file of total `size`).
pub fn mux_emit_riff_header(dst: &mut Vec<u8>, size: usize) {
    let mut h = [0u8; RIFF_HEADER_SIZE];
    put_le32(&mut h[0..4], mk_fourcc(b'R', b'I', b'F', b'F'));
    put_le32(&mut h[TAG_SIZE..], (size as u32).wrapping_sub(CHUNK_HEADER_SIZE as u32));
    put_le32(&mut h[TAG_SIZE + CHUNK_SIZE_BYTES..], mk_fourcc(b'W', b'E', b'B', b'P'));
    dst.extend_from_slice(&h);
}

/// C: `MuxGetChunkListFromId`.
pub fn mux_get_chunk_list_from_id(mux: &WebPMux, id: WebPChunkId) -> &Vec<WebPChunk> {
    match id {
        WebPChunkId::Vp8x => &mux.vp8x,
        WebPChunkId::Iccp => &mux.iccp,
        WebPChunkId::Anim => &mux.anim,
        WebPChunkId::Exif => &mux.exif,
        WebPChunkId::Xmp => &mux.xmp,
        _ => &mux.unknown,
    }
}

/// Mutable variant of [`mux_get_chunk_list_from_id`].
pub fn mux_get_chunk_list_from_id_mut(mux: &mut WebPMux, id: WebPChunkId) -> &mut Vec<WebPChunk> {
    match id {
        WebPChunkId::Vp8x => &mut mux.vp8x,
        WebPChunkId::Iccp => &mut mux.iccp,
        WebPChunkId::Anim => &mut mux.anim,
        WebPChunkId::Exif => &mut mux.exif,
        WebPChunkId::Xmp => &mut mux.xmp,
        _ => &mut mux.unknown,
    }
}

/// C: `IsWPI`.
pub fn is_wpi(id: WebPChunkId) -> bool {
    matches!(id, WebPChunkId::Anmf | WebPChunkId::Alpha | WebPChunkId::Image)
}

fn is_not_compatible(feature: u32, num_items: i32) -> bool {
    (feature != 0) != (num_items > 0)
}

/// C: `ValidateChunk` (`feature == 0` is `NO_FLAG`, `max < 0` skips the maximum).
fn validate_chunk(
    mux: &WebPMux,
    idx: ChunkIndex,
    feature: u32,
    vp8x_flags: u32,
    max: i32,
    num: &mut i32,
) -> WebPMuxError {
    let err = super::muxread::webp_mux_num_chunks(mux, K_CHUNKS[idx as usize].id, num);
    if err != WebPMuxError::Ok {
        return err;
    }
    if max > -1 && *num > max {
        return WebPMuxError::InvalidArgument;
    }
    if feature != 0 && is_not_compatible(vp8x_flags & feature, *num) {
        return WebPMuxError::InvalidArgument;
    }
    WebPMuxError::Ok
}

/// C: `MuxValidate`.
pub fn mux_validate(mux: &WebPMux) -> WebPMuxError {
    use WebPMuxError::*;
    if mux.images.is_empty() {
        return InvalidArgument;
    }
    let mut flags = 0u32;
    let err = super::muxread::webp_mux_get_features(mux, &mut flags);
    if err != Ok {
        return err;
    }
    let (mut num_iccp, mut num_exif, mut num_xmp, mut num_anim) = (0, 0, 0, 0);
    let (mut num_frames, mut num_vp8x, mut num_images, mut num_alpha) = (0, 0, 0, 0);

    let err = validate_chunk(mux, ChunkIndex::Iccp, ICCP_FLAG, flags, 1, &mut num_iccp);
    if err != Ok {
        return err;
    }
    let err = validate_chunk(mux, ChunkIndex::Exif, EXIF_FLAG, flags, 1, &mut num_exif);
    if err != Ok {
        return err;
    }
    let err = validate_chunk(mux, ChunkIndex::Xmp, XMP_FLAG, flags, 1, &mut num_xmp);
    if err != Ok {
        return err;
    }
    let err = validate_chunk(mux, ChunkIndex::Vp8x, 0, flags, 1, &mut num_vp8x);
    if err != Ok {
        return err;
    }
    let err = validate_chunk(mux, ChunkIndex::Vp8, 0, flags, -1, &mut num_images);
    if err != Ok {
        return err;
    }
    if num_vp8x == 0 && num_images != 1 {
        return InvalidArgument;
    }
    let err = validate_chunk(mux, ChunkIndex::Anim, 0, flags, 1, &mut num_anim);
    if err != Ok {
        return err;
    }
    let err = validate_chunk(mux, ChunkIndex::Anmf, 0, flags, -1, &mut num_frames);
    if err != Ok {
        return err;
    }
    {
        let has_animation = flags & ANIMATION_FLAG != 0;
        if has_animation && (num_anim == 0 || num_frames == 0 || num_frames != num_images) {
            return InvalidArgument;
        }
        if !has_animation && (num_anim == 1 || num_frames > 0) {
            return InvalidArgument;
        }
        if !has_animation {
            if mux.images.len() != 1 {
                return InvalidArgument;
            }
            let image = &mux.images[0];
            if mux.canvas_width > 0 && (image.width != mux.canvas_width || image.height != mux.canvas_height)
            {
                return InvalidArgument;
            }
        }
    }
    if mux_has_alpha(&mux.images) {
        if num_vp8x > 0 {
            if flags & ALPHA_FLAG == 0 {
                return InvalidArgument;
            }
        } else {
            let err = super::muxread::webp_mux_num_chunks(mux, WebPChunkId::Alpha, &mut num_alpha);
            if err != Ok {
                return err;
            }
            if num_alpha > 0 {
                return InvalidArgument;
            }
        }
    }
    Ok
}

/// Read helper shared by the reader files: little-endian u32 at the start of `b`.
pub(crate) fn le32(b: &[u8]) -> u32 {
    get_le32(b)
}
