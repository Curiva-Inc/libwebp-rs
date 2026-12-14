//! Time-boxed smoke run: every harness runs for `WEBP_FUZZ_SMOKE_SECS` seconds (default 20) on mutated seeds,
//! differentially against the original C. It is a regression net, not a fuzzing campaign: it asserts that the
//! run found no mismatch, no port panic and no violated invariant, and that it actually executed inputs.
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Duration;
use webp_fuzz::driver::{self, Config};
use webp_fuzz::harness;

extern "C" {
    fn dup(fd: i32) -> i32;
    fn dup2(a: i32, b: i32) -> i32;
    fn open(path: *const std::os::raw::c_char, flags: i32, ...) -> i32;
    fn close(fd: i32) -> i32;
}

#[test]
fn smoke_every_harness() {
    let secs: f64 = std::env::var("WEBP_FUZZ_SMOKE_SECS").ok().and_then(|s| s.parse().ok()).unwrap_or(20.0);
    let names: Vec<String> = harness::all().iter().map(|h| h.name.to_string()).collect();
    let out_dir = std::env::temp_dir().join(format!("webp-fuzz-smoke-{}", std::process::id()));
    let next = AtomicUsize::new(0);
    let results = Mutex::new(Vec::new());
    // The C readers and the port's image readers print diagnostics for malformed input; keep the test log quiet (the C webpinfo also prints to stdout).
    // SAFETY: duplicating and redirecting file descriptors 1 and 2 for the duration of the run, then restoring them.
    let (saved1, saved2) = unsafe { (dup(1), dup(2)) };
    unsafe {
        let n = open(c"/dev/null".as_ptr(), 1);
        if n >= 0 {
            dup2(n, 1);
            dup2(n, 2);
            close(n);
        }
    }
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::SeqCst);
                let Some(name) = names.get(i) else { break };
                let mut cfg = Config::new(name);
                cfg.seed = 0x5eed + i as u64;
                cfg.time_limit = Some(Duration::from_secs_f64(secs));
                cfg.out_dir = out_dir.clone();
                let st = driver::run(&cfg).expect("harness exists");
                results.lock().unwrap().push(st);
            });
        }
    });
    // SAFETY: restoring the descriptors saved above.
    unsafe {
        dup2(saved1, 1);
        dup2(saved2, 2);
        close(saved1);
        close(saved2);
    }
    let mut failures = Vec::new();
    let mut results = results.into_inner().unwrap();
    results.sort_by(|a, b| a.harness.cmp(&b.harness));
    for st in &results {
        println!(
            "{:<14} {:>9} iterations, {} mismatches, {} port panics, {} invariant failures, {} C-undefined",
            st.harness, st.iterations, st.mismatches, st.port_panics, st.self_checks, st.c_undefined
        );
        assert!(st.iterations > 0, "{} executed nothing", st.harness);
        for r in st.reports.iter().filter(|r| r.kind != webp_fuzz::obs::Kind::CUndefined) {
            failures.push(format!("{}: {} ({} bytes, saved to {:?})", r.signature, r.message, r.input.len(), r.saved_to));
        }
    }
    assert!(failures.is_empty(), "smoke run found problems:\n{}", failures.join("\n"));
}
