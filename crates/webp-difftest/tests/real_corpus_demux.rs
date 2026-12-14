//! Real-corpus differential tests of the demuxer and `WebPAnimDecoder`.
//!
//! The corpus has no animated file, so (a) every real still goes through the demuxer as is (and truncated and
//! corrupted), and (b) animations are assembled from the real files' own image chunks (frame sizes, offsets, dispose
//! and blend flags, durations and extra metadata chunks drawn from a seeded generator) and run through the demuxer
//! (frames, chunk iterators, `partial` mode) and through `WebPAnimDecoder` in the four colour modes with and
//! without `use_threads`, plus truncated and corrupted copies. C and Rust results are compared word for word
//! (demux state dump, canvas bytes, timestamps, frame counts).
mod demux_common;
mod real_anim_common;
mod real_common;
use real_anim_common::*;
use real_common::*;
use webp_difftest::real::{self, RealFile};
use webp_difftest::Rng;

fn run_demux_stills(files: &[RealFile], full: bool) {
    let st = Stats::default();
    par(files, |_, f| {
        st.record(demux_checked(&f.name, &f.data));
        let mut rng = Rng(name_seed(&f.name));
        let d = if f.data.len() > 200_000 { Vec::new() } else { damaged(&f.name, &f.data, full, &mut rng) };
        for (n, v) in d {
            st.record(demux_checked(&n, &v));
        }
    });
    st.finish("demux/real stills (+truncated+corrupted)");
}

#[test]
fn real_corpus_demux_stills() {
    run_demux_stills(&real::webp_files(), real::full());
}

// ---------------------------------------------------------------------------------------------------------
// animations assembled from real frames (builders in real_anim_common)

#[test]
fn real_corpus_demux_and_anim_decode() {
    if real::test_data_dir().is_none() {
        return;
    }
    run_animations(real::full(), false);
}

#[test]
#[ignore]
fn real_corpus_demux_and_anim_decode_full() {
    if real::test_data_dir().is_none() {
        return;
    }
    run_animations(true, false);
}

#[test]
#[ignore]
fn real_corpus_demux_stills_full() {
    run_demux_stills(&real::webp_files(), true);
}
