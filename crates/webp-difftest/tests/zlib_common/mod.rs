// Shared helpers of the zlib differential tests: input generators (random, repetitive, text-like, image-like,
// empty, 1-byte, large) and a stream mutator.
#![allow(dead_code)]
use webp_difftest::{image, Alpha, Rng, KINDS};

pub const WORDS: [&str; 24] = [
    "the", "quick", "brown", "fox", "jumps", "over", "lazy", "dog", "compression", "window", "literal", "match",
    "huffman", "block", "stream", "flush", "dictionary", "level", "strategy", "adler", "checksum", "deflate",
    "inflate", "zlib",
];

/// Deterministic input of one of 8 kinds (`kind % 8`) and length `len`.
pub fn gen_input(kind: u32, len: usize, rng: &mut Rng) -> Vec<u8> {
    match kind % 8 {
        // incompressible
        0 => (0..len).map(|_| rng.byte()).collect(),
        // one repeated byte / short period
        1 => {
            let p = 1 + rng.range(5) as usize;
            let pat: Vec<u8> = (0..p).map(|_| rng.byte()).collect();
            (0..len).map(|i| pat[i % p]).collect()
        }
        // text-like
        2 => {
            let mut v = Vec::with_capacity(len + 16);
            while v.len() < len {
                v.extend_from_slice(WORDS[rng.range(WORDS.len() as u32) as usize].as_bytes());
                v.push(if rng.range(12) == 0 { b'\n' } else { b' ' });
            }
            v.truncate(len);
            v
        }
        // image-like (RGBA rows of a synthetic picture)
        3 => {
            let side = ((len / 4) as f64).sqrt() as usize + 1;
            let k = KINDS[rng.range(KINDS.len() as u32) as usize];
            let mut v = image(k, Alpha::Opaque, side, side, rng.next());
            v.resize(len, 0);
            v
        }
        // random bytes from a small alphabet (skewed literal distribution)
        4 => (0..len).map(|_| b"aaaabbc\n"[rng.range(8) as usize]).collect(),
        // long runs of random length and value
        5 => {
            let mut v = Vec::with_capacity(len + 300);
            while v.len() < len {
                let b = rng.byte();
                let n = 1 + rng.range(300) as usize;
                v.extend(std::iter::repeat(b).take(n));
            }
            v.truncate(len);
            v
        }
        // copies of earlier data at random distances (long matches across the window)
        6 => {
            let mut v: Vec<u8> = (0..len.min(64)).map(|_| rng.byte()).collect();
            while v.len() < len {
                let d = 1 + rng.range(v.len() as u32 + 40000) as usize % v.len().max(1);
                let n = 3 + rng.range(280) as usize;
                for _ in 0..n {
                    let b = v[v.len() - d.min(v.len())];
                    v.push(b);
                }
                if rng.range(3) == 0 {
                    v.push(rng.byte());
                }
            }
            v.truncate(len);
            v
        }
        // PNG-filter-like rows: small deltas with a leading filter byte
        _ => {
            let row = 1 + rng.range(200) as usize;
            let mut v = Vec::with_capacity(len);
            let mut x = 0u8;
            while v.len() < len {
                if v.len() % (row + 1) == 0 {
                    v.push(rng.range(5) as u8);
                } else {
                    x = x.wrapping_add((rng.range(5) as u8).wrapping_sub(2));
                    v.push(x);
                }
            }
            v
        }
    }
}

/// Lengths worth testing: 0, 1, tiny, around block/window boundaries, and large.
pub const LENGTHS: [usize; 16] = [
    0, 1, 2, 3, 5, 17, 100, 258, 259, 1000, 4096, 16383, 16384, 32768, 70000, 300000,
];

/// Mutates a copy of `data`: flips bits, overwrites a range, truncates, or inserts garbage.
pub fn mutate(data: &[u8], rng: &mut Rng) -> Vec<u8> {
    let mut v = data.to_vec();
    if v.is_empty() {
        return vec![rng.byte()];
    }
    match rng.range(6) {
        0 => {
            let n = 1 + rng.range(3);
            for _ in 0..n {
                let i = rng.range(v.len() as u32) as usize;
                v[i] ^= 1 << rng.range(8);
            }
        }
        1 => {
            let i = rng.range(v.len() as u32) as usize;
            v[i] = rng.byte();
        }
        2 => {
            let n = rng.range(v.len() as u32) as usize;
            v.truncate(n);
        }
        3 => {
            let i = rng.range(v.len() as u32) as usize;
            let n = (1 + rng.range(8) as usize).min(v.len() - i);
            for b in &mut v[i..i + n] {
                *b = rng.byte();
            }
        }
        4 => {
            let i = rng.range(v.len() as u32) as usize;
            v.insert(i, rng.byte());
        }
        _ => {
            let i = rng.range(v.len() as u32) as usize;
            v.remove(i);
        }
    }
    v
}

/// Directory of the libwebp test-data checkout: `$WEBP_TEST_DATA`, else `<repo>/third_party/libwebp-test-data`.
pub fn test_data_dir() -> std::path::PathBuf {
    match std::env::var_os("WEBP_TEST_DATA") {
        Some(p) => std::path::PathBuf::from(p),
        None => std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../third_party/libwebp-test-data"),
    }
}

/// Files with the given extension in the test-data directory, sorted. Panics when the directory is missing (the
/// tests that need the corpus must not pass silently without it).
pub fn test_data_files(ext: &str) -> Vec<std::path::PathBuf> {
    let dir = test_data_dir();
    let rd = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("test data directory {} unreadable ({e}); set WEBP_TEST_DATA", dir.display()));
    let mut v: Vec<_> = rd
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some(ext))
        .collect();
    v.sort();
    v
}
