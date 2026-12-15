//! Shared helpers for the MIPS tests: case generation and the qemu-user oracle (the ORIGINAL C libwebp MIPS code,
//! cross-compiled by `cargo xtask-env build-mips-oracle` and run under `cargo xtask-env run-mips-oracle`).
//!
//! A [`Case`] is `(name, params, buf)`. `name` is `"<variant>/<what>"` (variant = mips32 | dsp | msa) and picks the C
//! handler in `crates/webp-difftest/mips/g_*.c`; `params` are the integer arguments; `buf` holds all input and output
//! data of the call, laid out the same way by the C handler and by the Rust closure. The oracle returns the FNV-1a/64
//! hash of `buf` after the C call; the Rust side hashes the buffer its closure returns.
#![allow(dead_code)]

use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Mutex;

pub struct Rng(pub u64);

impl Rng {
    pub fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 16) as u32
    }
    pub fn below(&mut self, n: u32) -> u32 {
        self.next() % n
    }
    /// Uniform in `lo..=hi`.
    pub fn range(&mut self, lo: i32, hi: i32) -> i32 {
        lo + self.below((hi - lo + 1) as u32) as i32
    }
    /// A byte biased toward saturation extremes.
    pub fn byte(&mut self) -> u8 {
        match self.below(8) {
            0 => 0,
            1 => 255,
            2 => 1,
            3 => 254,
            4 => 128,
            _ => self.next() as u8,
        }
    }
    pub fn bytes(&mut self, n: usize) -> Vec<u8> {
        (0..n).map(|_| self.byte()).collect()
    }
    /// A 32-bit value biased toward extremes (all-ones, all-zeros, single bytes saturated).
    pub fn word(&mut self) -> u32 {
        match self.below(6) {
            0 => 0,
            1 => 0xffff_ffff,
            2 => 0xff00_0000,
            3 => 0x00ff_00ff,
            _ => self.next() ^ (self.next() << 16),
        }
    }
    pub fn words(&mut self, n: usize) -> Vec<u32> {
        (0..n).map(|_| self.word()).collect()
    }
    /// An int16 biased toward 0, +-1 and the int16 range ends.
    pub fn i16v(&mut self) -> i16 {
        match self.below(8) {
            0 => 0,
            1 => i16::MAX,
            2 => i16::MIN,
            3 => 1,
            4 => -1,
            _ => self.next() as u16 as i16,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Case {
    pub name: String,
    pub params: Vec<i32>,
    pub buf: Vec<u8>,
}

impl Case {
    pub fn new(name: &str, params: &[i32], buf: Vec<u8>) -> Case {
        Case { name: name.to_string(), params: params.to_vec(), buf }
    }
}

pub fn fnv1a(buf: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in buf {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

pub fn u32s_to_bytes(w: &[u32]) -> Vec<u8> {
    w.iter().flat_map(|v| v.to_le_bytes()).collect()
}
pub fn bytes_to_u32s(b: &[u8]) -> Vec<u32> {
    b.as_chunks::<4>().0.iter().map(|c| u32::from_le_bytes(*c)).collect()
}
pub fn i16s_to_bytes(w: &[i16]) -> Vec<u8> {
    w.iter().flat_map(|v| v.to_le_bytes()).collect()
}
pub fn bytes_to_i16s(b: &[u8]) -> Vec<i16> {
    b.as_chunks::<2>().0.iter().map(|c| i16::from_le_bytes(*c)).collect()
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn serialize(cases: &[Case], dump: bool) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&0x5341_434du32.to_le_bytes());
    out.extend_from_slice(&(dump as u32).to_le_bytes());
    let pad = |v: &mut Vec<u8>| {
        while !v.len().is_multiple_of(4) {
            v.push(0);
        }
    };
    for c in cases {
        out.extend_from_slice(&(c.name.len() as u32).to_le_bytes());
        out.extend_from_slice(c.name.as_bytes());
        pad(&mut out);
        out.extend_from_slice(&(c.params.len() as u32).to_le_bytes());
        for p in &c.params {
            out.extend_from_slice(&p.to_le_bytes());
        }
        out.extend_from_slice(&(c.buf.len() as u32).to_le_bytes());
        out.extend_from_slice(&c.buf);
        pad(&mut out);
    }
    out
}

static BUILD_LOCK: Mutex<()> = Mutex::new(());

/// Builds (if needed) the oracle runner of `variant` ("mips32" | "dsp" | "msa"), fetching Zig and qemu on first use.
pub fn build_oracle(variant: &str) {
    let _g = BUILD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let root = repo_root();
    // Same build as `cargo xtask-env build-mips-oracle <variant>`.
    if let Err(e) = xtask_env::mips::build_oracle(&root, variant) {
        panic!("building the MIPS oracle ({variant}) failed:\n{e}");
    }
}

/// Runs the cases through the original C under qemu; one output line per case (hash, or hex dump if `dump`).
pub fn run_oracle_lines(variant: &str, cases: &[Case], dump: bool) -> Vec<String> {
    // The runner keeps its whole input in a fixed arena: send the cases in chunks of at most ~16 MiB.
    let mut out = Vec::with_capacity(cases.len());
    let mut start = 0;
    while start < cases.len() {
        let mut end = start;
        let mut size = 0usize;
        while end < cases.len() && (end == start || size + cases[end].buf.len() + 64 <= (16 << 20)) {
            size += cases[end].buf.len() + 64;
            end += 1;
        }
        out.extend(run_oracle_chunk(variant, &cases[start..end], dump));
        start = end;
    }
    out
}

fn run_oracle_chunk(variant: &str, cases: &[Case], dump: bool) -> Vec<String> {
    build_oracle(variant);
    let root = repo_root();
    // Same command as `cargo xtask-env run-mips-oracle <variant>`: the runner under qemu-user.
    let mut child = xtask_env::mips::oracle_command(&root, variant)
        .expect("unknown MIPS oracle variant")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("cannot run the MIPS oracle runner under qemu");
    let data = serialize(cases, dump);
    let mut stdin = child.stdin.take().unwrap();
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(&data);
    });
    let mut text = String::new();
    child.stdout.take().unwrap().read_to_string(&mut text).unwrap();
    writer.join().unwrap();
    let st = child.wait().unwrap();
    assert!(st.success(), "oracle runner ({variant}) exited with {st}");
    let lines: Vec<String> = text.lines().map(|l| l.to_string()).collect();
    assert_eq!(lines.len(), cases.len(), "oracle ({variant}) answered {} of {} cases", lines.len(), cases.len());
    lines
}

fn variant_of(name: &str) -> &str {
    name.split('/').next().unwrap()
}

/// Compares `rust` (which must return the case buffer after applying the Rust port) with the original C on every
/// case. All cases must be for one variant (prefix of `Case::name`). Panics with details on the first mismatches;
/// returns the number of matched cases.
pub fn compare_with_c(cases: &[Case], rust: impl Fn(&Case) -> Vec<u8>) -> usize {
    assert!(!cases.is_empty());
    let variant = variant_of(&cases[0].name).to_string();
    assert!(cases.iter().all(|c| variant_of(&c.name) == variant), "mixed variants in one call");
    let lines = run_oracle_lines(&variant, cases, false);
    let mut bad = Vec::new();
    for (i, (c, l)) in cases.iter().zip(&lines).enumerate() {
        if l == "MISSING" {
            panic!("the C oracle has no handler for {}", c.name);
        }
        let r = rust(c);
        if format!("{:016x}", fnv1a(&r)) != *l {
            bad.push(i);
        }
    }
    if !bad.is_empty() {
        let mut msg = format!("{} of {} cases differ from the C ({variant}); first mismatches:\n", bad.len(), cases.len());
        for &i in bad.iter().take(3) {
            let c = &cases[i];
            let dump = run_oracle_lines(&variant, std::slice::from_ref(c), true).remove(0);
            let r = rust(c);
            let hex: String = r.iter().map(|b| format!("{b:02x}")).collect();
            let inp: String = c.buf.iter().take(256).map(|b| format!("{b:02x}")).collect();
            msg += &format!(
                "case #{i} {} params={:?}\n  input(first 256B)={inp}\n  C   ={dump}\n  Rust={hex}\n",
                c.name, c.params
            );
        }
        panic!("{msg}");
    }
    cases.len()
}
