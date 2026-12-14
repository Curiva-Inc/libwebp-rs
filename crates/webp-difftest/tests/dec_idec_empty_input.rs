//! An incremental decoder fed zero bytes must answer SUSPENDED and stay usable, like the C does in a build with
//! NDEBUG (upstream's CMake Release default and makefile.unix both define it): `WebPIAppend`/`WebPIUpdate` with
//! `data_size == 0` on a fresh decoder return `VP8_STATUS_SUSPENDED` (5). The oracle is compiled without NDEBUG, so
//! the same call aborts there on `assert(mem->buf != NULL)` in AppendToMemBuffer; the differential tests therefore
//! never feed an empty chunk, and this test pins the port to the NDEBUG behaviour, which was checked by compiling
//! the pinned C sources with -DNDEBUG and calling WebPIAppend/WebPIUpdate with 0 bytes (both returned 5).
use webp::dec::idec::webp_i_new_decoder;
use webp::types::VP8StatusCode;

#[test]
fn empty_append_and_update_suspend() {
    let mut a = webp_i_new_decoder(None).expect("decoder");
    assert_eq!(a.append(&[]), VP8StatusCode::Suspended);
    assert_eq!(a.append(&[]), VP8StatusCode::Suspended);
    let mut u = webp_i_new_decoder(None).expect("decoder");
    assert_eq!(u.update(&[]), VP8StatusCode::Suspended);
}
