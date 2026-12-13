// Port of imageio/metadata.c and metadata.h (libwebp).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! `Metadata` / `MetadataPayload`: ICC profile, EXIF and XMP byte payloads extracted by the image readers.
//!
//! DEVIATION: a C payload with `bytes == NULL` is an empty `Vec` here. C never stores an empty payload
//! (`MetadataCopy` refuses `metadata_len == 0`), so "unset" and "empty" coincide.

/// C: `MetadataPayload`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MetadataPayload {
    pub bytes: Vec<u8>,
}

impl MetadataPayload {
    /// C: `payload->size`.
    pub fn size(&self) -> usize {
        self.bytes.len()
    }
    /// C: `payload->bytes != NULL`.
    pub fn is_set(&self) -> bool {
        !self.bytes.is_empty()
    }
}

/// C: `Metadata`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Metadata {
    pub exif: MetadataPayload,
    pub iccp: MetadataPayload,
    pub xmp: MetadataPayload,
}

// C: imageio/metadata.c:MetadataInit
pub fn metadata_init(metadata: &mut Metadata) {
    *metadata = Metadata::default();
}

// C: imageio/metadata.c:MetadataPayloadDelete
pub fn metadata_payload_delete(payload: &mut MetadataPayload) {
    payload.bytes = Vec::new();
}

// C: imageio/metadata.c:MetadataFree
pub fn metadata_free(metadata: &mut Metadata) {
    metadata_payload_delete(&mut metadata.exif);
    metadata_payload_delete(&mut metadata.iccp);
    metadata_payload_delete(&mut metadata.xmp);
}

// C: imageio/metadata.c:MetadataCopy
pub fn metadata_copy(metadata: &[u8], payload: &mut MetadataPayload) -> bool {
    if metadata.is_empty() {
        return false;
    }
    payload.bytes = metadata.to_vec();
    true
}
