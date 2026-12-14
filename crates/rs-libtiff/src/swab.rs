//! `tif_swab.c`: byte-order helpers and the post-decode fix-ups.
use crate::tiff::PostDecode;

pub fn swab_array_of_short(b: &mut [u8]) {
    for c in b.as_chunks_mut::<2>().0 {
        c.swap(0, 1);
    }
}
pub fn swab_array_of_triple(b: &mut [u8]) {
    for c in b.as_chunks_mut::<3>().0 {
        c.swap(0, 2);
    }
}
pub fn swab_array_of_long(b: &mut [u8]) {
    for c in b.as_chunks_mut::<4>().0 {
        c.reverse();
    }
}
pub fn swab_array_of_long8(b: &mut [u8]) {
    for c in b.as_chunks_mut::<8>().0 {
        c.reverse();
    }
}

/// `tif_postdecode`.
pub fn post_decode(p: PostDecode, b: &mut [u8]) {
    match p {
        PostDecode::None => {}
        PostDecode::Swab16 => swab_array_of_short(b),
        PostDecode::Swab24 => swab_array_of_triple(b),
        PostDecode::Swab32 => swab_array_of_long(b),
        PostDecode::Swab64 => swab_array_of_long8(b),
    }
}
