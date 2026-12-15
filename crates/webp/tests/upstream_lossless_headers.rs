//! Rust port of the tests of upstream's tests/test_lossless.cc that use internal decoder symbols
//! (`WebPParseHeaders`, `VP8InitIo`, `VP8LNew`/`VP8LDecodeHeader`/`VP8LDecodeImage`) and so cannot link against the
//! public C API: TEST(WebPLossless, TestBadHeaders) and TEST(WebPLossless, TestGoodImageInfo). The other tests of
//! that file are run unmodified through the C ABI (cargo xtask run-upstream-tests).
//!
//! TEST(WebPLossless, TestAPIError) checks NULL-pointer arguments of the C decoder object API; the Rust API takes
//! references, so there is no NULL to pass and the case is not ported.

use webp::dec::webp::{webp_get_info, webp_parse_headers, WebPHeaderStructure};
use webp::types::{VP8StatusCode, VP8L_MAGIC_BYTE};

fn test_bad_header(header: &[u8]) {
    assert!(webp_get_info(header).is_none());
    let mut h = WebPHeaderStructure {
        data: header,
        have_all_data: false,
        offset: 0,
        alpha_data: None,
        compressed_size: 0,
        riff_size: 0,
        is_lossless: false,
    };
    assert_ne!(webp_parse_headers(&mut h), VP8StatusCode::Ok);
}

#[test]
fn test_bad_headers() {
    const HEADER_BYTES: usize = 32;
    // invalid chunk size
    let mut bad1 = [0u8; HEADER_BYTES];
    bad1[..20].copy_from_slice(&[b'R', b'I', b'F', b'F', 18, 0, 0, 0, b'W', b'E', b'B', b'P', b'V', b'P', b'8', b'L', 40, 0, 0, 0]);
    // Invalid Lossless sig
    let mut bad2 = [0u8; HEADER_BYTES];
    bad2[..21].copy_from_slice(&[b'R', b'I', b'F', b'F', 18, 0, 0, 0, b'W', b'E', b'B', b'P', b'V', b'P', b'8', b'L', 8, 0, 0, 0, 0x65]);
    // Can't read ImageSize.
    let bad3: [u8; HEADER_BYTES - 8] = [
        b'R', b'I', b'F', b'F', 18, 0, 0, 0, b'W', b'E', b'B', b'P', b'V', b'P', b'8', b'L', 8, 0, 0, 0, VP8L_MAGIC_BYTE, 0x77,
        0xc0, 0x09,
    ];
    // Bad version
    let bad4: [u8; HEADER_BYTES - 7] = [
        b'R', b'I', b'F', b'F', 18, 0, 0, 0, b'W', b'E', b'B', b'P', b'V', b'P', b'8', b'L', 8, 0, 0, 0, VP8L_MAGIC_BYTE, 0x77,
        0xc0, 0x09, 0x80,
    ];
    // (C declares kBadHeader1/2 as 32-byte arrays, zero padded; same here.)
    test_bad_header(&bad1);
    test_bad_header(&bad2);
    test_bad_header(&bad3);
    test_bad_header(&bad4);
}

#[test]
fn test_good_image_info() {
    let good: [u8; 32] = [
        b'R', b'I', b'F', b'F', b'0', b'Q', 0, 0, b'W', b'E', b'B', b'P', b'V', b'P', b'8', b'L', b'$', b'Q', 0, 0,
        VP8L_MAGIC_BYTE, 0xef, 0x80, 0x15, 0x10, 0x41, 0, 0, 0, 0, 0, 0,
    ];
    assert!(webp_get_info(&good).is_some());
}
