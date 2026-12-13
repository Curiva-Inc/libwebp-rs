// Differential tests of the vwebp port against the ORIGINAL examples/vwebp.c, compiled against a recording GL/GLUT
// stub (c/GL/glut.h, c/vwebp_harness.c). Both sides run the same scripted event loop (virtual clock, key script)
// and must print the same stdout (startup messages + the GL call log), the same stderr and return the same code.
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
use std::ffi::CString;
use std::path::{Path, PathBuf};
use webp_difftest::corpus;
use webp_oracle as _;
use webp_tools::Ctx;
use webp_viewer::gl::RecordingGl;
use webp_viewer::vwebp::{main_with, run_scripted};

extern "C" {
    fn shim_vwebp_run(
        argc: i32,
        argv: *const *const std::os::raw::c_char,
        keys: *const std::os::raw::c_char,
        screen_w: i32,
        screen_h: i32,
        out: *mut *mut u8,
        out_len: *mut usize,
        err: *mut *mut u8,
        err_len: *mut usize,
    ) -> i32;
    fn free(p: *mut std::ffi::c_void);
}

struct Res {
    code: i32,
    stdout: String,
    stderr: String,
}

// The C harness keeps its state in globals (as vwebp.c does): one run at a time.
static C_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn c_run(args: &[&str], keys: &str, screen: (i32, i32)) -> Res {
    let _guard = C_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut all: Vec<CString> = vec![CString::new("vwebp").unwrap()];
    all.extend(args.iter().map(|a| CString::new(*a).unwrap()));
    let ptrs: Vec<*const std::os::raw::c_char> = all.iter().map(|c| c.as_ptr()).collect();
    let k = CString::new(keys).unwrap();
    let (mut out, mut err) = (std::ptr::null_mut(), std::ptr::null_mut());
    let (mut ol, mut el) = (0usize, 0usize);
    let code = unsafe {
        shim_vwebp_run(
            ptrs.len() as i32,
            ptrs.as_ptr(),
            k.as_ptr(),
            screen.0,
            screen.1,
            &mut out,
            &mut ol,
            &mut err,
            &mut el,
        )
    };
    let s = |p: *mut u8, n: usize| unsafe {
        let v = if p.is_null() {
            Vec::new()
        } else {
            std::slice::from_raw_parts(p, n).to_vec()
        };
        if !p.is_null() {
            free(p as *mut _);
        }
        String::from_utf8_lossy(&v).into_owned()
    };
    Res {
        code,
        stdout: s(out, ol),
        stderr: s(err, el),
    }
}

fn parse_keys(keys: &str) -> Vec<(usize, u8)> {
    keys.split(',')
        .filter(|s| !s.is_empty())
        .map(|s| {
            let (a, b) = s.split_once(':').unwrap();
            (a.parse().unwrap(), b.parse().unwrap())
        })
        .collect()
}

fn rust_run(args: &[&str], keys: &str, screen: (i32, i32)) -> Res {
    let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
    let mut ctx = Ctx::new(b"");
    let mut gl = RecordingGl::new(screen.0, screen.1);
    let keys = parse_keys(keys);
    let code = main_with(&mut ctx, &args, &mut |ctx, v, name| {
        run_scripted(ctx, v, name, &mut gl, &keys)
    });
    let mut stdout = String::from_utf8_lossy(&ctx.stdout).into_owned();
    stdout.push_str(&gl.log);
    Res {
        code,
        stdout,
        stderr: String::from_utf8_lossy(&ctx.stderr).into_owned(),
    }
}

fn tmp() -> PathBuf {
    let d = Path::new(env!("CARGO_TARGET_TMPDIR")).join("vwebp-diff");
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Runs both and asserts equality. Returns the Rust stdout for further checks.
fn check(args: &[&str], keys: &str, screen: (i32, i32)) -> Res {
    let c = c_run(args, keys, screen);
    let r = rust_run(args, keys, screen);
    assert_eq!(r.code, c.code, "exit code for {args:?} keys={keys}");
    assert_eq!(r.stderr, c.stderr, "stderr for {args:?} keys={keys}");
    if r.stdout != c.stdout {
        let (a, b): (Vec<&str>, Vec<&str>) =
            (r.stdout.lines().collect(), c.stdout.lines().collect());
        let i = a
            .iter()
            .zip(&b)
            .position(|(x, y)| x != y)
            .unwrap_or(a.len().min(b.len()));
        panic!(
            "stdout differs for {args:?} keys={keys} at line {i}:\n rust: {:?}\n c:    {:?}\n(rust {} lines, c {} lines)",
            a.get(i),
            b.get(i),
            a.len(),
            b.len()
        );
    }
    r
}

fn mux(args: &[String]) {
    let o = webp_tools::run("webpmux", args, b"");
    assert_eq!(
        o.code,
        0,
        "webpmux {args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
}

const SCREEN: (i32, i32) = (1920, 1080);

#[test]
fn usage_and_option_parsing_match_c() {
    let t = tmp();
    let garbage = t.join("garbage.webp");
    std::fs::write(&garbage, b"this is not a webp file at all").unwrap();
    let riff = t.join("truncated.webp");
    let files = corpus(997);
    std::fs::write(&riff, &files[0].1[..files[0].1.len() / 2]).unwrap();
    let ok = t.join("ok.webp");
    std::fs::write(&ok, &files[1].1).unwrap();
    let (g, r, ok) = (
        garbage.to_str().unwrap(),
        riff.to_str().unwrap(),
        ok.to_str().unwrap(),
    );
    let cases: Vec<Vec<&str>> = vec![
        vec![],
        vec!["-h"],
        vec!["-help"],
        vec!["-version"],
        vec!["-bogus"],
        vec!["-dither"],
        vec!["-dither", "x"],
        vec!["-dither", "75", ok],
        vec![
            "-dither",
            "0x10",
            "-nofancy",
            "-nofilter",
            "-noalphadither",
            "-mt",
            "-usebgcolor",
            "-noicc",
            ok,
        ],
        vec!["-info", ok],
        vec!["--", ok],
        vec!["--"],
        vec![ok, "--", ok],
        vec!["/nonexistent/file.webp"],
        vec![g],
        vec![r],
        vec!["-h", ok],
        vec!["-version", "-h"],
        vec!["-noicc"],
        vec!["-info"],
        vec!["-x", ok],
        vec!["-", ok],
    ];
    let n = cases.len();
    for a in &cases {
        check(a, "", SCREEN);
    }
    println!("vwebp usage/options/errors: {n} differential cases matched");
}

#[test]
fn stills_match_c() {
    let t = tmp();
    let files = corpus(131);
    let mut n = 0;
    let mut with_alpha = 0;
    let keysets = [
        "",
        "0:98",
        "0:105,1:98",
        "0:100,1:105,2:98",
        "0:99",
        "1:113,0:98",
        "0:27",
    ];
    for (i, (name, data)) in files.iter().enumerate().step_by(3) {
        let p = t.join(format!("still{i}.webp"));
        std::fs::write(&p, data).unwrap();
        let p = p.to_str().unwrap();
        with_alpha += name.contains("Smooth") as usize;
        for (ki, keys) in keysets.iter().enumerate() {
            let screen = if (i + ki) % 5 == 0 { (40, 30) } else { SCREEN };
            let mut args = vec![p];
            if (i + ki) % 4 == 1 {
                args.push("-usebgcolor");
            }
            if (i + ki) % 7 == 2 {
                args.extend(["-info", "-nofancy", "-dither", "20"]);
            }
            check(&args, keys, screen);
            n += 1;
        }
    }
    println!("vwebp stills ({with_alpha} smooth-alpha files): {n} differential cases matched");
    assert!(n > 100);
}

fn make_anim(t: &Path, name: &str, frames: &[(&Vec<u8>, &str)], extra: &[&str]) -> PathBuf {
    let mut args: Vec<String> = Vec::new();
    for (i, (data, spec)) in frames.iter().enumerate() {
        let f = t.join(format!("{name}-f{i}.webp"));
        std::fs::write(&f, data).unwrap();
        args.push("-frame".into());
        args.push(f.to_str().unwrap().into());
        args.push((*spec).into());
    }
    args.extend(extra.iter().map(|s| s.to_string()));
    let out = t.join(format!("{name}.webp"));
    args.push("-o".into());
    args.push(out.to_str().unwrap().into());
    mux(&args);
    out
}

#[test]
fn animations_match_c() {
    let t = tmp();
    let files = corpus(101);
    let small: Vec<&(String, Vec<u8>)> = files
        .iter()
        .filter(|(n, _)| n.contains("/Gradient/") || n.contains("/Flat/") || n.contains("/Blocks/"))
        .collect();
    assert!(small.len() >= 6, "{}", small.len());
    let specs: [&[&str]; 6] = [
        &["+0", "+5", "+10", "+11", "+100", "+250"],
        &["+100+0+0+0+b", "+100+2+2+1+b", "+40+4+0+0-b"],
        &["+30+0+0+1-b", "+30+6+6+1+b", "+30+0+4+0-b", "+30+2+2+1+b"],
        &["+0+0+0+0+b", "+0+0+0+1-b"],
        &["+20+0+0+1+b", "+20+0+0+1+b"],
        &["+500+0+0+0+b", "+5+2+2+0-b"],
    ];
    let extras: [&[&str]; 6] = [
        &["-loop", "0"],
        &["-loop", "2", "-bgcolor", "255,255,0,0"],
        &["-loop", "1", "-bgcolor", "128,10,200,30"],
        &["-loop", "3"],
        &["-bgcolor", "0,0,0,0"],
        &["-loop", "2", "-bgcolor", "255,255,255,255"],
    ];
    let keysets = [
        "",
        "0:98",
        "2:105,4:98",
        "1:100,3:100",
        "5:113",
        "0:99",
        "3:98,5:105,7:100,9:98",
    ];
    let mut n = 0;
    for (si, spec) in specs.iter().enumerate() {
        for rot in 0..3 {
            let frames: Vec<(&Vec<u8>, &str)> = spec
                .iter()
                .enumerate()
                .map(|(i, s)| (&small[(si * 2 + rot * 3 + i) % small.len()].1, *s))
                .collect();
            let p = make_anim(
                &t,
                &format!("anim{si}_{rot}"),
                &frames,
                extras[(si + rot) % extras.len()],
            );
            let p = p.to_str().unwrap();
            for (ki, keys) in keysets.iter().enumerate() {
                let mut args = vec![p];
                if (si + rot + ki) % 3 == 0 {
                    args.push("-usebgcolor");
                }
                if ki % 4 == 3 {
                    args.push("-info");
                }
                let screen = if (si + ki) % 4 == 0 { (50, 40) } else { SCREEN };
                let r = check(&args, keys, screen);
                assert!(
                    r.stdout.contains("fire"),
                    "animation never advanced: {args:?}"
                );
                n += 1;
            }
        }
    }
    println!("vwebp animations: {n} differential cases matched");
}

#[test]
fn icc_flagged_file_matches_c() {
    let t = tmp();
    let files = corpus(131);
    let still = t.join("icc-src.webp");
    std::fs::write(&still, &files[5].1).unwrap();
    let icc = t.join("profile.icc");
    std::fs::write(&icc, vec![7u8; 200]).unwrap();
    let out = t.join("icc.webp");
    mux(&[
        "-set".into(),
        "icc".into(),
        icc.to_str().unwrap().into(),
        still.to_str().unwrap().into(),
        "-o".into(),
        out.to_str().unwrap().into(),
    ]);
    let p = out.to_str().unwrap();
    let mut n = 0;
    for keys in ["", "0:99", "0:99,1:99,2:105", "0:98,1:99"] {
        for extra in [None, Some("-noicc")] {
            let mut args = vec![p];
            args.extend(extra);
            let r = check(&args, keys, SCREEN);
            assert!(r.stderr.contains("qcms is unavailable"));
            n += 1;
        }
    }
    // animated + ICC
    let a = make_anim(
        &t,
        "anim-icc",
        &[(&files[5].1, "+50+0+0+0+b"), (&files[8].1, "+50+0+0+0+b")],
        &["-loop", "1"],
    );
    let a2 = t.join("anim-icc2.webp");
    mux(&[
        "-set".into(),
        "icc".into(),
        icc.to_str().unwrap().into(),
        a.to_str().unwrap().into(),
        "-o".into(),
        a2.to_str().unwrap().into(),
    ]);
    for keys in ["", "9:99", "3:99,12:99"] {
        check(&[a2.to_str().unwrap()], keys, SCREEN);
        n += 1;
    }
    println!("vwebp icc-flagged files: {n} differential cases matched");
}

#[test]
fn log_is_substantive() {
    let t = tmp();
    let f = t.join("anim0_0.webp");
    if !f.exists() {
        return;
    }
    let r = rust_run(
        &[f.to_str().unwrap(), "-info", "-usebgcolor"],
        "2:98",
        SCREEN,
    );
    let lines: Vec<&str> = r.stdout.lines().collect();
    assert!(lines.iter().any(|l| l.starts_with("drawpixels")));
    assert!(lines.iter().any(|l| l.starts_with("scissor ")));
    assert!(lines.iter().any(|l| l.starts_with("text ")));
}
