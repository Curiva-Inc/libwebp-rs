// Port of the command-line programs in examples/ (see each module for its C source file).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! Rust ports of the libwebp command-line tools. Every tool is a function
//! `fn(&mut Ctx, &[String]) -> i32` over an in-memory [`Ctx`] (stdin bytes, captured stdout/stderr), so tests can
//! call [`run`] and compare against the original binaries. Files named on the command line are read and written on
//! the real file system.
#![forbid(unsafe_code)]

pub mod anim_diff;
pub mod anim_dump;
pub mod cwebp;
pub mod dwebp;
pub mod get_disto;
pub mod gif2webp;
pub mod img2webp;
pub mod util;
pub mod webp_quality;
pub mod webpinfo;
pub mod webpmux;

/// I/O environment of one tool invocation.
#[derive(Default)]
pub struct Ctx {
    pub stdin: Vec<u8>,
    pub stdin_used: bool,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    /// When set, [`Ctx::sync`] forwards the buffers to the real stdout/stderr as soon as they are written (the
    /// binaries run live, so output interleaves with what `webp-imageio` prints directly).
    pub live: bool,
}

impl Ctx {
    pub fn new(stdin: &[u8]) -> Self {
        Ctx {
            stdin: stdin.to_vec(),
            ..Default::default()
        }
    }

    /// Flushes the captured buffers to the process streams when running live.
    pub fn sync(&mut self) {
        if self.live {
            use std::io::Write;
            if !self.stdout.is_empty() {
                let mut o = std::io::stdout().lock();
                let _ = o.write_all(&self.stdout);
                let _ = o.flush();
                self.stdout.clear();
            }
            if !self.stderr.is_empty() {
                let mut e = std::io::stderr().lock();
                let _ = e.write_all(&self.stderr);
                let _ = e.flush();
                self.stderr.clear();
            }
        }
    }
}

/// Result of [`run`].
#[derive(Debug, Clone)]
pub struct Output {
    pub code: i32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// `printf` into the captured stdout.
#[macro_export]
macro_rules! out {
    ($c:expr, $($a:tt)*) => {{ use std::io::Write as _; let _ = write!($c.stdout, $($a)*); $c.sync(); }};
}
/// `fprintf(stderr, ...)` into the captured stderr.
#[macro_export]
macro_rules! err {
    ($c:expr, $($a:tt)*) => {{ use std::io::Write as _; let _ = write!($c.stderr, $($a)*); $c.sync(); }};
}

/// Runs the tool `name` (e.g. "cwebp") with `args` (without argv[0]) and the given stdin.
pub fn run(name: &str, args: &[String], stdin: &[u8]) -> Output {
    let mut ctx = Ctx::new(stdin);
    let code = match name {
        "anim_diff" => anim_diff::main(&mut ctx, args),
        "anim_dump" => anim_dump::main(&mut ctx, args),
        "gif2webp" => gif2webp::main(&mut ctx, args),
        "cwebp" => cwebp::main(&mut ctx, args),
        "dwebp" => dwebp::main(&mut ctx, args),
        "webpinfo" => webpinfo::main(&mut ctx, args),
        "webpmux" => webpmux::main(&mut ctx, args),
        "img2webp" => img2webp::main(&mut ctx, args),
        "get_disto" => get_disto::main(&mut ctx, args),
        "webp_quality" => webp_quality::main(&mut ctx, args),
        _ => {
            err!(ctx, "unknown tool {}\n", name);
            1
        }
    };
    Output {
        code,
        stdout: ctx.stdout,
        stderr: ctx.stderr,
    }
}

/// Entry point shared by the binaries.
pub fn bin_main(name: &str) -> ! {
    use std::io::Read;
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut ctx = Ctx {
        live: true,
        ..Default::default()
    };
    // stdin is only consumed when the command line names "-" (or a tool is argument-less and reads a file list).
    // anim_dump/anim_diff read "-" through `webp_imageio` (which reads the process stdin itself).
    if args.iter().any(|a| a == "-") && !matches!(name, "anim_dump" | "anim_diff") {
        let _ = std::io::stdin().read_to_end(&mut ctx.stdin);
    }
    let code = match name {
        "anim_diff" => anim_diff::main(&mut ctx, &args),
        "anim_dump" => anim_dump::main(&mut ctx, &args),
        "gif2webp" => gif2webp::main(&mut ctx, &args),
        "cwebp" => cwebp::main(&mut ctx, &args),
        "dwebp" => dwebp::main(&mut ctx, &args),
        "webpinfo" => webpinfo::main(&mut ctx, &args),
        "webpmux" => webpmux::main(&mut ctx, &args),
        "img2webp" => img2webp::main(&mut ctx, &args),
        "get_disto" => get_disto::main(&mut ctx, &args),
        "webp_quality" => webp_quality::main(&mut ctx, &args),
        _ => 1,
    };
    ctx.sync();
    std::process::exit(code);
}
