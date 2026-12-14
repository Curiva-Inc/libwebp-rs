//! Observations: the flat sequence of 64-bit words (statuses, dimensions, FNV-1a hashes of buffers) that both
//! the port-side and the C-side operations emit, and the comparison/finding machinery built on them.
use std::cell::RefCell;
use std::panic::{catch_unwind, panic_any, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};

/// FNV-1a over a byte slice (the same function as `fnv()` in c/fz_ref.c).
pub fn fnv(d: &[u8]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for &b in d {
        h ^= b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// Observation under construction on the port side. Labels are for diagnostics only; the C side has none.
#[derive(Default, Debug, Clone)]
pub struct Obs {
    pub v: Vec<u64>,
    pub labels: Vec<&'static str>,
}

impl Obs {
    pub fn new() -> Obs {
        Obs::default()
    }
    pub fn p(&mut self, label: &'static str, x: impl Into<i64>) {
        self.v.push(x.into() as u64);
        self.labels.push(label);
    }
    pub fn b(&mut self, label: &'static str, flag: bool) {
        self.p(label, flag as i64);
    }
    /// Length and hash of a byte string (C: `PB`).
    pub fn bytes(&mut self, label: &'static str, d: &[u8]) {
        self.p(label, d.len() as i64);
        self.p(label, fnv(d) as i64);
    }
    /// Hash of `rows` rows of `rb` bytes, `stride` apart, row 0 starting at `off` (C: `PRows`). Rows that do
    /// not fit in `buf` make the observation fail loudly (a port bug in itself).
    pub fn rows(&mut self, label: &'static str, buf: &[u8], off: usize, stride: i32, rb: usize, rows: i32) {
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        for y in 0..rows.max(0) {
            let s = (off as i64 + y as i64 * stride as i64) as usize;
            for &b in &buf[s..s + rb] {
                h ^= b as u64;
                h = h.wrapping_mul(0x0100_0000_01b3);
            }
        }
        self.p(label, rb as i64);
        self.p(label, rows as i64);
        self.p(label, h as i64);
    }
}

// ---------------------------------------------------------------------------------------------------------
// Findings

/// What a harness reports when something is wrong (it is the payload of the panic the harness raises).
#[derive(Debug, Clone)]
pub struct Finding {
    pub kind: Kind,
    pub harness: &'static str,
    pub msg: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Port and C disagree.
    Mismatch,
    /// The port panicked (arithmetic overflow, index out of bounds, assertion, ...).
    PortPanic,
    /// A property upstream's harness asserts on the library itself does not hold for the port.
    SelfCheck,
    /// The original C library gave different answers for the same input on two runs (it reads uninitialised
    /// memory); the port is deterministic. Not a port bug: recorded in docs/c-undefined-behaviour.md.
    CUndefined,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Mismatch => "mismatch",
            Kind::PortPanic => "port-panic",
            Kind::SelfCheck => "selfcheck",
            Kind::CUndefined => "c-undefined",
        }
    }
}

pub fn find(kind: Kind, harness: &'static str, msg: String) -> ! {
    panic_any(Finding { kind, harness, msg })
}

thread_local! {
    static LAST_PANIC: RefCell<String> = const { RefCell::new(String::new()) };
}

/// Message and location of the last (non-finding) panic of the current thread.
pub fn last_panic() -> String {
    LAST_PANIC.with(|p| p.borrow().clone())
}

static HOOK: std::sync::Once = std::sync::Once::new();

/// Installs a panic hook that records the message and location of the last panic of each thread instead of
/// printing it (idempotent). `WEBP_FUZZ_VERBOSE=1` also prints it.
pub fn install_panic_hook() {
    HOOK.call_once(|| {
        std::panic::set_hook(Box::new(|info| {
            if info.payload().downcast_ref::<Finding>().is_some() {
                return;
            }
            let loc = info.location().map(|l| format!("{}:{}", l.file(), l.line())).unwrap_or_default();
            let msg = if let Some(s) = info.payload().downcast_ref::<&str>() {
                s.to_string()
            } else if let Some(s) = info.payload().downcast_ref::<String>() {
                s.clone()
            } else {
                "<non-string panic>".into()
            };
            let full = format!("{msg} at {loc}");
            if std::env::var_os("WEBP_FUZZ_VERBOSE").is_some() {
                eprintln!("panic: {full}");
            }
            LAST_PANIC.with(|p| *p.borrow_mut() = full);
        }));
    });
}

static DIFFERENTIAL: AtomicBool = AtomicBool::new(true);

/// Turns the C side on or off (off: the harnesses run the port only and check upstream's own invariants).
pub fn set_differential(on: bool) {
    DIFFERENTIAL.store(on, Ordering::Relaxed);
}
pub fn differential() -> bool {
    DIFFERENTIAL.load(Ordering::Relaxed)
}

/// Runs `port` (panics are findings of kind `PortPanic`) and, in differential mode, `c`, and compares the two
/// observations word by word.
pub fn diff<C, R>(harness: &'static str, op: &'static str, cfn: C, port: R)
where
    C: Fn() -> Vec<u64>,
    R: FnOnce() -> Obs,
{
    install_panic_hook();
    let cobs = if differential() { Some(cfn()) } else { None };
    let res = catch_unwind(AssertUnwindSafe(port));
    let r = match res {
        Ok(r) => r,
        Err(e) => {
            if e.downcast_ref::<Finding>().is_some() {
                std::panic::resume_unwind(e);
            }
            let m = LAST_PANIC.with(|p| p.borrow().clone());
            let c_summary = cobs
                .as_ref()
                .map(|c| format!("C observation: {:?}", &c[..c.len().min(24)]))
                .unwrap_or_default();
            find(Kind::PortPanic, harness, format!("op {op}: {m}; {c_summary}"));
        }
    };
    if let Some(c) = cobs {
        if c != r.v {
            // Is the C side itself repeatable? Run it again with the heap dirtied differently each time.
            for fill in [0x5au8, 0xa5, 0x00] {
                for sz in [64usize, 512, 4096, 65536, 1 << 20, 4 << 20] {
                    let v = vec![fill; sz];
                    std::hint::black_box(&v);
                }
                let again = cfn();
                if again != c {
                    let pos = c.iter().zip(again.iter()).position(|(a, b)| a != b).unwrap_or(0);
                    find(
                        Kind::CUndefined,
                        harness,
                        format!("op {op}: the C library returned different results for the same input (first difference at word {pos}); C run 1 {:?} C run 2 {:?}", &c[pos.saturating_sub(1)..c.len().min(pos + 3)], &again[pos.saturating_sub(1)..again.len().min(pos + 3)]),
                    );
                }
            }
            let pos = c.iter().zip(r.v.iter()).position(|(a, b)| a != b).unwrap_or(c.len().min(r.v.len()));
            let label = r.labels.get(pos).copied().unwrap_or("<end>");
            let lo = pos.saturating_sub(3);
            find(
                Kind::Mismatch,
                harness,
                format!(
                    "op {op}: first difference at word {pos} ({label}); C len {} port len {}; C {:?} port {:?}; \
                     labels {:?}",
                    c.len(),
                    r.v.len(),
                    &c[lo..c.len().min(pos + 4)],
                    &r.v[lo..r.v.len().min(pos + 4)],
                    &r.labels[lo..r.labels.len().min(pos + 4)]
                ),
            );
        }
    }
}

/// A harness-level property check on the port (upstream asserts these on the library).
pub fn check(harness: &'static str, what: &str, ok: bool) {
    if !ok {
        find(Kind::SelfCheck, harness, what.to_string());
    }
}

// ---------------------------------------------------------------------------------------------------------
// Parameters derived from input bytes

/// SplitMix64 seeded from a hash of the whole input: harness parameters (options, colourspaces, ...) are a
/// deterministic function of the bytes, so every mutated input also draws fresh parameters.
pub struct Params(u64);

impl Params {
    pub fn from_data(data: &[u8], salt: u64) -> Params {
        Params(fnv(data) ^ salt.wrapping_mul(0x9E37_79B9_7F4A_7C15))
    }
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    /// Uniform-ish value in `lo..=hi`.
    pub fn range(&mut self, lo: i32, hi: i32) -> i32 {
        lo + (self.next() % ((hi as i64 - lo as i64 + 1) as u64)) as i32
    }
    pub fn bool(&mut self) -> bool {
        self.next() & 1 == 1
    }
    pub fn i32(&mut self) -> i32 {
        self.next() as i32
    }
    pub fn u8(&mut self) -> u8 {
        self.next() as u8
    }
}

/// Reads parameters from the front of a structured input (the encoder harnesses): out-of-data reads give 0.
pub struct Reader<'a> {
    pub data: &'a [u8],
    pub pos: usize,
}

impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Reader { data, pos: 0 }
    }
    pub fn u8(&mut self) -> u8 {
        let v = self.data.get(self.pos).copied().unwrap_or(0);
        self.pos += 1;
        v
    }
    pub fn u32(&mut self) -> u32 {
        let mut v = 0u32;
        for i in 0..4 {
            v |= (self.u8() as u32) << (8 * i);
        }
        v
    }
    pub fn i32(&mut self) -> i32 {
        self.u32() as i32
    }
    pub fn range(&mut self, lo: i32, hi: i32) -> i32 {
        lo + (self.u8() as u32 % (hi - lo + 1) as u32) as i32
    }
    pub fn bool(&mut self) -> bool {
        self.u8() & 1 == 1
    }
    /// Remaining bytes (pixel source).
    pub fn rest(&self) -> &'a [u8] {
        &self.data[self.pos.min(self.data.len())..]
    }
}

/// Pixel source: byte `i` of the rest of the input, cycled; zero when there is no data left at all.
pub struct Cycle<'a>(pub &'a [u8], pub usize);
impl Cycle<'_> {
    pub fn next(&mut self) -> u8 {
        if self.0.is_empty() {
            return 0;
        }
        let v = self.0[self.1 % self.0.len()];
        self.1 += 1;
        v
    }
}

/// The limit of decoded pixels upstream's harnesses use (no sanitizer build).
pub const FUZZ_PX_LIMIT: u64 = 1024 * 1024;
/// Demuxed or decoded animation frames.
pub const FUZZ_FRAME_LIMIT: i32 = 3;

/// Upstream `FuzzHash`: sum of up to 128 spread-out bytes.
pub fn fuzz_hash(data: &[u8]) -> u8 {
    let mut v = 0u8;
    let mut incr = data.len() / 128;
    if incr == 0 {
        incr = 1;
    }
    let mut i = 0;
    while i < data.len() {
        v = v.wrapping_add(data[i]);
        i += incr;
    }
    v
}
