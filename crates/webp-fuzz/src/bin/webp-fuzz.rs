//! `webp-fuzz`: differential fuzzing driver.
//!
//! ```text
//! webp-fuzz --target <harness[,harness...]|all> [--iterations N] [--seed S] [--time-limit SECS]
//!           [--out-dir DIR] [--no-differential] [--no-minimize] [--reproduce FILE [--minimize-reproducer]] [--list]
//! ```
use std::path::PathBuf;
use std::time::Duration;
use webp_fuzz::driver::{self, Config, Outcome};
use webp_fuzz::{harness, obs};

extern "C" {
    fn dup(fd: i32) -> i32;
    fn dup2(a: i32, b: i32) -> i32;
    fn open(path: *const std::os::raw::c_char, flags: i32, ...) -> i32;
}

fn usage() -> ! {
    eprintln!(
        "usage: webp-fuzz --target <harness[,harness...]|all> [--iterations N] [--seed S] [--time-limit SECS] [--out-dir DIR]\n\
         \x20                [--no-differential] [--no-minimize] [--reproduce FILE [--minimize-reproducer]] [--list] [--verbose]"
    );
    std::process::exit(2)
}

fn main() {
    let mut a = std::env::args().skip(1);
    let mut target = String::from("all");
    let mut cfg = Config::new("");
    let mut reproduce: Option<PathBuf> = None;
    let mut verbose = false;
    let mut minimize_out = false;
    while let Some(arg) = a.next() {
        let mut val = || a.next().unwrap_or_else(|| usage());
        match arg.as_str() {
            "--target" => target = val(),
            "--iterations" => cfg.iterations = Some(val().parse().unwrap_or_else(|_| usage())),
            "--seed" => cfg.seed = val().parse().unwrap_or_else(|_| usage()),
            "--time-limit" => cfg.time_limit = Some(Duration::from_secs_f64(val().parse().unwrap_or_else(|_| usage()))),
            "--out-dir" => cfg.out_dir = PathBuf::from(val()),
            "--no-differential" => obs::set_differential(false),
            "--no-minimize" => cfg.minimize = false,
            "--reproduce" => reproduce = Some(PathBuf::from(val())),
            "--minimize-reproducer" => minimize_out = true,
            "--verbose" => verbose = true,
            "--list" => {
                for h in harness::all() {
                    println!("{}", h.name);
                }
                return;
            }
            _ => usage(),
        }
    }
    cfg.verbose = verbose;
    harness::set_simd(cfg!(feature = "simd"));
    // Both implementations print diagnostics to stderr on bad input; keep a private copy for our reports.
    let report_fd = unsafe { dup(2) };
    if std::env::var_os("WEBP_FUZZ_VERBOSE").is_none() {
        // SAFETY: opening /dev/null and redirecting stdout and stderr to it.
        unsafe {
            let n = open(c"/dev/null".as_ptr(), 1);
            if n >= 0 {
                dup2(n, 2);
                dup2(n, 1);
            }
        }
    }
    let say = |s: String| {
        use std::io::Write;
        use std::os::fd::FromRawFd;
        // SAFETY: `report_fd` is a valid duplicate of the original stderr, owned for the process lifetime.
        let mut f = std::mem::ManuallyDrop::new(unsafe { std::fs::File::from_raw_fd(report_fd) });
        let _ = writeln!(f, "{s}");
    };
    if let Some(p) = reproduce {
        let data = std::fs::read(&p).unwrap_or_else(|e| {
            say(format!("cannot read {}: {e}", p.display()));
            std::process::exit(2)
        });
        let Some(h) = harness::by_name(&target) else { usage() };
        // Dirty the heap first: reproducers of reads of uninitialised memory only show up on recycled memory.
        for sz in [64usize, 512, 4096, 65536, 1 << 20, 4 << 20] {
            let v = vec![0xabu8; sz];
            std::hint::black_box(&v);
        }
        match driver::exec(&h, &data) {
            Outcome::Ok => say(format!("{}: no finding on {} bytes", h.name, data.len())),
            Outcome::Bad(k, m) => {
                say(format!("{}: {} on {} bytes: {m}", h.name, k.name(), data.len()));
                if minimize_out {
                    let sig = driver::signature(h.name, k, &m);
                    let small = driver::minimize(&h, &data, &sig, Duration::from_secs(120));
                    let mut out = p.clone().into_os_string();
                    out.push(".min");
                    let _ = std::fs::write(&out, &small);
                    say(format!("minimised to {} bytes: {}", small.len(), PathBuf::from(out).display()));
                }
                std::process::exit(1);
            }
        }
        return;
    }
    let names: Vec<String> = if target == "all" { harness::all().iter().map(|h| h.name.to_string()).collect() } else { target.split(',').map(|s| s.to_string()).collect() };
    let per = cfg.time_limit.map(|t| t / names.len() as u32);
    let mut bad = false;
    for n in names {
        let mut c = cfg.clone();
        c.harness = n.clone();
        c.time_limit = per;
        match driver::run(&c) {
            Err(e) => {
                say(e);
                std::process::exit(2);
            }
            Ok(s) => {
                say(format!(
                    "RESULT harness={} seeds={} iterations={} seconds={:.1} slowest_ms={} mismatches={} port_panics={} self_checks={} c_undefined={} distinct={}",
                    s.harness,
                    s.seeds,
                    s.iterations,
                    s.elapsed.as_secs_f64(),
                    s.slowest.as_millis(),
                    s.mismatches,
                    s.port_panics,
                    s.self_checks,
                    s.c_undefined,
                    s.reports.len()
                ));
                for r in &s.reports {
                    if r.kind != webp_fuzz::obs::Kind::CUndefined {
                        bad = true;
                    }
                    say(format!(
                        "FINDING {} x{} bytes={} file={} :: {}",
                        r.signature,
                        r.count,
                        r.input.len(),
                        r.saved_to.as_ref().map(|p| p.display().to_string()).unwrap_or_default(),
                        r.message.chars().take(600).collect::<String>()
                    ));
                }
            }
        }
    }
    if bad {
        std::process::exit(1);
    }
}
