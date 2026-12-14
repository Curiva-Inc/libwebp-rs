//! Campaign driver: runs one harness on mutated seeds, classifies what happens, deduplicates, minimises and
//! saves reproducers.
use crate::harness::{self, Harness};
use crate::mutate::{Mutator, Rng};
use crate::obs::{self, Finding, Kind};
use crate::seeds;
use std::collections::HashMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::atomic::{AtomicPtr, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// What to run.
#[derive(Clone)]
pub struct Config {
    pub harness: String,
    pub iterations: Option<u64>,
    pub seed: u64,
    pub time_limit: Option<Duration>,
    pub out_dir: PathBuf,
    pub extra_corpus: Vec<Vec<u8>>,
    pub minimize: bool,
    /// Longest input the mutator may produce.
    pub max_len: usize,
    pub verbose: bool,
}

impl Config {
    pub fn new(harness: &str) -> Self {
        Config {
            harness: harness.to_string(),
            iterations: None,
            seed: 1,
            time_limit: None,
            out_dir: PathBuf::from("fuzz-findings"),
            extra_corpus: Vec::new(),
            minimize: true,
            max_len: 1 << 18,
            verbose: false,
        }
    }
}

/// A distinct problem, with its smallest known reproducer.
#[derive(Clone, Debug)]
pub struct Report {
    pub kind: Kind,
    pub signature: String,
    pub message: String,
    pub count: u64,
    pub input: Vec<u8>,
    pub saved_to: Option<PathBuf>,
}

#[derive(Default, Debug)]
pub struct Stats {
    pub harness: String,
    pub iterations: u64,
    pub mismatches: u64,
    pub port_panics: u64,
    pub self_checks: u64,
    pub c_undefined: u64,
    pub elapsed: Duration,
    pub slowest: Duration,
    pub seeds: usize,
    pub reports: Vec<Report>,
}

/// Outcome of one execution.
pub enum Outcome {
    Ok,
    Bad(Kind, String),
}

/// Runs `fuzz_one` on `data`, turning panics into an [`Outcome`].
pub fn exec(h: &Harness, data: &[u8]) -> Outcome {
    obs::install_panic_hook();
    CUR_PTR.store(data.as_ptr() as *mut u8, Ordering::SeqCst);
    CUR_LEN.store(data.len(), Ordering::SeqCst);
    let r = catch_unwind(AssertUnwindSafe(|| (h.fuzz_one)(data)));
    CUR_LEN.store(0, Ordering::SeqCst);
    match r {
        Ok(()) => Outcome::Ok,
        Err(e) => {
            if let Some(f) = e.downcast_ref::<Finding>() {
                Outcome::Bad(f.kind, f.msg.clone())
            } else {
                Outcome::Bad(Kind::PortPanic, format!("panic outside a port call: {}", obs::last_panic()))
            }
        }
    }
}

/// Groups equal problems: kind plus the message up to the first number-heavy part.
pub fn signature(h: &str, kind: Kind, msg: &str) -> String {
    let head: String = msg.split("; C ").next().unwrap_or(msg).chars().take(110).collect();
    let head: String = head.chars().map(|c| if c.is_ascii_digit() { '#' } else { c }).collect();
    format!("{h}:{}:{head}", kind.name())
}

/// Shrinks `data` while the same signature still reproduces (chunk removal, then byte simplification).
pub fn minimize(h: &Harness, data: &[u8], sig: &str, budget: Duration) -> Vec<u8> {
    let start = Instant::now();
    let same = |d: &[u8]| matches!(exec(h, d), Outcome::Bad(k, m) if signature(h.name, k, &m) == sig);
    let mut cur = data.to_vec();
    let mut chunk = cur.len().next_power_of_two() / 2;
    while chunk >= 1 && start.elapsed() < budget {
        let mut i = 0;
        while i < cur.len() && start.elapsed() < budget {
            let end = (i + chunk).min(cur.len());
            let mut cand = cur.clone();
            cand.drain(i..end);
            if same(&cand) {
                cur = cand;
            } else {
                i += chunk;
            }
        }
        chunk /= 2;
    }
    for i in 0..cur.len() {
        if start.elapsed() >= budget {
            break;
        }
        if cur[i] != 0 {
            let old = cur[i];
            cur[i] = 0;
            if !same(&cur) {
                cur[i] = old;
            }
        }
    }
    cur
}

fn save(dir: &PathBuf, name: &str, data: &[u8]) -> Option<PathBuf> {
    std::fs::create_dir_all(dir).ok()?;
    let p = dir.join(name);
    std::fs::write(&p, data).ok()?;
    Some(p)
}

pub fn run(cfg: &Config) -> Result<Stats, String> {
    let h = harness::by_name(&cfg.harness).ok_or_else(|| format!("unknown harness {}", cfg.harness))?;
    obs::install_panic_hook();
    // The port runs the same code level as the C library it is compared with.
    harness::set_simd(cfg!(feature = "simd"));
    let mut seeds_v = seeds::seeds_for(&cfg.harness, &cfg.extra_corpus);
    let mut st = Stats { harness: h.name.to_string(), seeds: seeds_v.len(), ..Default::default() };
    let mut m = Mutator::new(cfg.seed);
    let mut pick = Rng(cfg.seed ^ 0xa5a5_a5a5);
    let mut recent: Vec<Vec<u8>> = Vec::new();
    let mut seen: HashMap<String, usize> = HashMap::new();
    let start = Instant::now();
    install_crash_handler(&cfg.out_dir, &cfg.harness, cfg.seed);
    // 1. every seed unmodified
    let mut queue: Vec<Vec<u8>> = seeds_v.clone();
    let mut i: u64 = 0;
    loop {
        if let Some(n) = cfg.iterations {
            if st.iterations >= n {
                break;
            }
        }
        if let Some(t) = cfg.time_limit {
            if start.elapsed() >= t {
                break;
            }
        }
        let input: Vec<u8> = if let Some(s) = queue.pop() {
            s
        } else {
            let base = if !recent.is_empty() && pick.chance(4) { recent[pick.below(recent.len())].clone() } else { seeds_v[pick.below(seeds_v.len())].clone() };
            let other = &seeds_v[pick.below(seeds_v.len())];
            if h.slow && pick.chance(2) {
                // structured encoder inputs: small edits keep the parameter block valid
                m.mutate(&base, other, 4096)
            } else {
                m.mutate(&base, other, cfg.max_len)
            }
        };
        let t0 = Instant::now();
        let out = exec(&h, &input);
        let dt = t0.elapsed();
        st.iterations += 1;
        i += 1;
        if dt > st.slowest {
            st.slowest = dt;
        }
        if dt > Duration::from_secs(5) {
            save(&cfg.out_dir, &format!("slow-{}-{}-{:016x}.bin", h.name, dt.as_secs(), obs::fnv(&input)), &input);
        }
        match out {
            Outcome::Ok => {
                if input.len() < 1 << 16 {
                    if recent.len() < 64 {
                        recent.push(input);
                    } else {
                        let k = pick.below(64);
                        recent[k] = input;
                    }
                }
            }
            Outcome::Bad(kind, msg) => {
                match kind {
                    Kind::Mismatch => st.mismatches += 1,
                    Kind::PortPanic => st.port_panics += 1,
                    Kind::SelfCheck => st.self_checks += 1,
                    Kind::CUndefined => st.c_undefined += 1,
                }
                let sig = signature(h.name, kind, &msg);
                if let Some(&ix) = seen.get(&sig) {
                    st.reports[ix].count += 1;
                    continue;
                }
                if cfg.verbose {
                    eprintln!("[{}] new finding after {} iterations: {} ({} bytes)", h.name, st.iterations, sig, input.len());
                }
                let small = if cfg.minimize { minimize(&h, &input, &sig, Duration::from_secs(30)) } else { input.clone() };
                let name = format!("{}-{}-{:016x}.bin", h.name, kind.name(), obs::fnv(&small));
                let saved = save(&cfg.out_dir, &name, &small);
                // refresh the message from the minimised input
                let message = match exec(&h, &small) {
                    Outcome::Bad(_, m) => m,
                    Outcome::Ok => msg,
                };
                seen.insert(sig.clone(), st.reports.len());
                st.reports.push(Report { kind, signature: sig, message, count: 1, input: small, saved_to: saved });
            }
        }
        if i.is_multiple_of(20_000) {
            seeds_v.shrink_to_fit();
        }
    }
    st.elapsed = start.elapsed();
    Ok(st)
}

// ---------------------------------------------------------------------------------------------------------
// Crash handling (std only): on a fatal signal, write the input being run to the output directory.

static CUR_PTR: AtomicPtr<u8> = AtomicPtr::new(std::ptr::null_mut());
static CUR_LEN: AtomicUsize = AtomicUsize::new(0);
static CRASH_PATH: std::sync::OnceLock<std::ffi::CString> = std::sync::OnceLock::new();

extern "C" {
    fn signal(sig: i32, handler: usize) -> usize;
    fn open(path: *const std::os::raw::c_char, flags: i32, ...) -> i32;
    fn write(fd: i32, buf: *const std::os::raw::c_void, n: usize) -> isize;
    fn close(fd: i32) -> i32;
    fn _exit(code: i32) -> !;
}

extern "C" fn on_fatal(sig: i32) {
    if let Some(p) = CRASH_PATH.get() {
        let len = CUR_LEN.load(Ordering::SeqCst);
        let ptr = CUR_PTR.load(Ordering::SeqCst);
        // SAFETY: async-signal-safe calls only; `ptr`/`len` describe the input of the execution that faulted,
        // which is still alive on the faulting thread's stack frame of `run`.
        unsafe {
            let fd = open(p.as_ptr(), 0x241, 0o644u32);
            if fd >= 0 {
                if len > 0 && !ptr.is_null() {
                    write(fd, ptr as *const std::os::raw::c_void, len);
                }
                close(fd);
            }
            _exit(128 + sig);
        }
    }
    // SAFETY: terminating the process from a signal handler.
    unsafe { _exit(128 + sig) }
}

fn install_crash_handler(dir: &PathBuf, harness: &str, seed: u64) {
    let _ = std::fs::create_dir_all(dir);
    let p = dir.join(format!("crash-{harness}-seed{seed}-pid{}.bin", std::process::id()));
    if let Ok(c) = std::ffi::CString::new(p.to_string_lossy().as_bytes().to_vec()) {
        let _ = CRASH_PATH.set(c);
    }
    // SIGSEGV 11, SIGBUS 7, SIGFPE 8, SIGILL 4, SIGABRT 6 (Linux numbering)
    for s in [11, 7, 8, 4, 6] {
        // SAFETY: installing an async-signal-safe handler.
        unsafe {
            signal(s, on_fatal as *const () as usize);
        }
    }
}
