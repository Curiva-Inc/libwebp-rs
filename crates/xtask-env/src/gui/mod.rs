//! The viewer window-layer tests, run under Xvfb:
//!   * the Rust vwebp window (feature `gui`) is driven with real X key events / resizes / WM_DELETE_WINDOW and its
//!     pixels are captured with GetImage; they are compared with
//!       - the ORIGINAL examples/vwebp.c drawing through a software GL model (guitest/soft_vwebp.c), and
//!       - the ORIGINAL examples/vwebp.c on real freeglut + the host's Mesa software OpenGL (needs fetch-glut-sw);
//!   * the Rust vwebp_sdl window is compared with the ORIGINAL extras/vwebp_sdl.c + webp_to_sdl.c on real SDL2
//!     (dummy video driver, software renderer), including stdout / stderr / exit codes.
//!
//! Needs: Xvfb, gcc, cmake, git, curl, network for the first run; WEBP_TEST_DATA = a checkout of
//! libwebp-test-data. Everything fetched goes to the git-ignored third_party/.
//!
//! [`run`] prepares everything and runs the harness in one process; the X11 side is in [`x11`].

pub mod img;
pub mod inputs;
pub mod x11;

use crate::common::*;
use img::{diff_stats, read_bmp, read_ppm, Diff, Img};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use x11::{Xvfb, XClient};

/// Paths and settings of one harness run.
pub struct Ctx {
    pub oracle: PathBuf,
    pub td: PathBuf,
    pub target: PathBuf,
    pub tools: PathBuf,
    pub vwebp: PathBuf,
    pub tmp: PathBuf,
    pub keep: bool,
}

fn secs(s: f64) -> Duration {
    Duration::from_secs_f64(s.max(0.0))
}

/// Python-style `repr` of a short byte string.
pub fn py_bytes_repr(b: &[u8]) -> String {
    let mut s = String::from("b'");
    for &c in b {
        match c {
            b'\n' => s.push_str("\\n"),
            b'\r' => s.push_str("\\r"),
            b'\t' => s.push_str("\\t"),
            b'\\' => s.push_str("\\\\"),
            b'\'' => s.push_str("\\'"),
            0x20..=0x7e => s.push(c as char),
            _ => s.push_str(&format!("\\x{c:02x}")),
        }
    }
    s.push('\'');
    s
}

fn py_list<T: std::fmt::Display>(v: &[T]) -> String {
    format!("[{}]", v.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(", "))
}

/// A process exit as Python reports it: the code, or minus the signal number.
fn rc_of(st: std::process::ExitStatus) -> i32 {
    use std::os::unix::process::ExitStatusExt;
    st.code().unwrap_or_else(|| -st.signal().unwrap_or(0))
}

fn rc_text(rc: Option<i32>) -> String {
    rc.map_or("None".to_string(), |r| r.to_string())
}

/// A command with the display variables removed, like the old shell wrapper (`unset DISPLAY WAYLAND_DISPLAY`).
fn cmd(exe: &Path) -> Command {
    let mut c = Command::new(exe);
    c.env_remove("DISPLAY").env_remove("WAYLAND_DISPLAY");
    c
}

// ----------------------------------------------------------------------------------------------------------------
// Viewer processes

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Rust,
    Glut,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::Rust => "rust",
            Kind::Glut => "glut",
        }
    }
}

/// A running viewer: the Rust vwebp or the original C vwebp on real freeglut + Mesa software OpenGL.
struct Viewer {
    kind: Kind,
    proc: Child,
    win: u32,
}

impl Viewer {
    fn start(ctx: &Ctx, xc: &XClient, args: &[String], tag: &str, kind: Kind) -> Res<Viewer> {
        let log_path = ctx.tmp.join(format!("{}-{tag}.log", kind.name()));
        let log = fs::File::create(&log_path).map_err(|e| e.to_string())?;
        let exe = if kind == Kind::Rust { ctx.vwebp.clone() } else { ctx.oracle.join("vwebp_glut") };
        let mut c = cmd(&exe);
        c.args(args).env("DISPLAY", &xc.display_name);
        if kind == Kind::Glut {
            c.env("LIBGL_ALWAYS_SOFTWARE", "1");
        }
        let mut proc = c
            .stdin(Stdio::null())
            .stdout(Stdio::from(log.try_clone().map_err(|e| e.to_string())?))
            .stderr(Stdio::from(log))
            .spawn()
            .map_err(|e| format!("cannot run {}: {e}", exe.display()))?;
        let Some(win) = xc.find_window(" - WebP viewer", Duration::from_secs(10)) else {
            let rc = proc.try_wait().ok().flatten().map(rc_of);
            let _ = proc.kill();
            let _ = proc.wait();
            return Err(format!("no window; rc={} log={}", rc_text(rc), fs::read_to_string(&log_path).unwrap_or_default()));
        };
        let v = Viewer { kind, proc, win };
        // Wait for the first real frame: a window that has not been drawn yet is flat.
        let end = Instant::now() + Duration::from_secs(15);
        while Instant::now() < end && !v.shot_once(xc)?.has_at_least_colors(8) {
            std::thread::sleep(Duration::from_millis(100));
        }
        Ok(v)
    }

    fn shot_once(&self, xc: &XClient) -> Res<Img> {
        if self.kind == Kind::Glut {
            // GLX windows cannot be read with GetImage: read the screen where the window is.
            xc.capture_root_rect(self.win)
        } else {
            xc.capture(self.win)
        }
    }

    /// A capture of a settled window: two consecutive captures 80 ms apart must agree.
    fn shot(&self, xc: &XClient) -> Res<Img> {
        let mut prev = self.shot_once(xc)?;
        for _ in 0..30 {
            std::thread::sleep(Duration::from_millis(80));
            let cur = self.shot_once(xc)?;
            if cur == prev {
                return Ok(cur);
            }
            prev = cur;
        }
        Ok(prev)
    }

    fn alive(&mut self) -> bool {
        matches!(self.proc.try_wait(), Ok(None))
    }

    /// Waits up to 5 s for the exit; kills on timeout (then the code is `None`).
    fn wait_exit(&mut self) -> Option<i32> {
        match wait_timeout(&mut self.proc, Duration::from_secs(5)) {
            Some(st) => Some(rc_of(st)),
            None => {
                let _ = self.proc.kill();
                let _ = self.proc.wait();
                None
            }
        }
    }

    /// Quits through the keyboard like a user; returns the exit code.
    fn finish(&mut self, xc: &XClient, key: &str) -> Res<Option<i32>> {
        if self.alive() {
            xc.key(self.win, key, secs(0.08), false)?;
            return Ok(self.wait_exit());
        }
        Ok(self.proc.try_wait().ok().flatten().map(rc_of))
    }
}

// ----------------------------------------------------------------------------------------------------------------
// The harness

#[derive(Clone, PartialEq, Eq, Debug)]
enum Ev {
    Key(char),
    Resize(u32, u32),
}

enum Scn {
    Still { name: String, path: PathBuf, flags: Vec<String>, events: Vec<Ev>, use_glut: bool },
    Anim { name: String, path: PathBuf, flags: Vec<String>, seconds: f64, finite: bool },
    Keys { name: String, path: PathBuf },
    SmallScreen { name: String, path: PathBuf, size: String },
    Sdl { name: String, files: Vec<PathBuf>, extra: Vec<String> },
    AnimD { name: String, path: PathBuf },
}

impl Scn {
    fn name(&self) -> &str {
        match self {
            Scn::Still { name, .. } | Scn::Anim { name, .. } | Scn::Keys { name, .. } | Scn::SmallScreen { name, .. } | Scn::Sdl { name, .. } | Scn::AnimD { name, .. } => name,
        }
    }
}

struct Harness {
    ctx: Ctx,
    have_glut: bool,
    /// (scenario, what, ok, detail)
    results: Vec<(String, String, bool, String)>,
    failures: usize,
}

fn dedup(frames: Vec<Img>, times: Vec<i64>) -> (Vec<Img>, Vec<i64>) {
    let (mut of, mut ot): (Vec<Img>, Vec<i64>) = (Vec::new(), Vec::new());
    for (f, t) in frames.into_iter().zip(times) {
        if of.last() == Some(&f) {
            continue;
        }
        of.push(f);
        ot.push(t);
    }
    (of, ot)
}

fn strs(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

fn path_arg(p: &Path) -> String {
    p.to_string_lossy().to_string()
}

impl Harness {
    fn record(&mut self, scn: &str, what: &str, ok: bool, detail: &str) {
        self.results.push((scn.to_string(), what.to_string(), ok, detail.to_string()));
        if !ok {
            self.failures += 1;
        }
        println!("{}{scn}: {what} {detail}", if ok { "PASS " } else { "FAIL " });
        let _ = std::io::stdout().flush();
    }

    fn check_frames(&mut self, scn: &str, what: &str, got: &Img, want: &Img) -> Diff {
        let st = diff_stats(got, want);
        let detail = if st.is_exact() { String::new() } else { st.to_string() };
        self.record(scn, what, st.is_exact(), &detail);
        st
    }

    /// Frames of the ORIGINAL vwebp.c on the software GL model (and their virtual times in ms).
    fn c_frames(&self, args: &[String], keys: &str, steps: u32, screen: &str, tag: &str) -> Res<(Vec<Img>, Vec<i64>)> {
        let out = self.ctx.tmp.join(format!("c-{tag}"));
        if out.exists() {
            for e in fs::read_dir(&out).map_err(|e| e.to_string())?.flatten() {
                let _ = fs::remove_file(e.path());
            }
        }
        fs::create_dir_all(&out).map_err(|e| e.to_string())?;
        let mut c = cmd(&self.ctx.oracle.join("soft_vwebp"));
        c.arg("--out").arg(&out).args(["--steps", &steps.to_string(), "--screen", screen]);
        if !keys.is_empty() {
            c.args(["--keys", keys]);
        }
        c.arg("--").args(args);
        let r = run_capture(&mut c, Duration::from_secs(600)).map_err(|e| format!("soft_vwebp: {e}"))?;
        if !r.status.is_some_and(|s| s.success()) {
            return Err(format!("soft_vwebp failed ({:?}): {}", r.status, String::from_utf8_lossy(&r.stderr)));
        }
        let mut names: Vec<PathBuf> = fs::read_dir(&out).map_err(|e| e.to_string())?.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "ppm")).collect();
        names.sort();
        let frames = names.iter().map(|n| read_ppm(n)).collect::<Res<Vec<_>>>()?;
        let times = fs::read_to_string(out.join("times.txt"))
            .map_err(|e| e.to_string())?
            .lines()
            .map(|l| l.split_whitespace().nth(1).and_then(|t| t.parse::<i64>().ok()).ok_or_else(|| format!("bad times.txt line {l:?}")))
            .collect::<Res<Vec<_>>>()?;
        Ok((frames, times))
    }

    fn c_frames_default(&self, args: &[String], keys: &str, tag: &str) -> Res<(Vec<Img>, Vec<i64>)> {
        self.c_frames(args, keys, 100, "1920x1080", tag)
    }

    // ---- still-image scenarios -------------------------------------------------------------------------------

    /// Opens the viewer, applies the events like a user and returns [initial frame, frame after each event], plus the
    /// exit code of a final 'q'.
    fn drive_still(&self, xc: &XClient, kind: Kind, name: &str, path: &Path, flags: &[String], events: &[Ev]) -> Res<(Vec<Img>, Option<i32>)> {
        let mut args = vec![path_arg(path)];
        args.extend(flags.iter().cloned());
        let mut r = Viewer::start(&self.ctx, xc, &args, name, kind)?;
        let settle = if kind == Kind::Rust { 0.5 } else { 1.0 };
        std::thread::sleep(secs(settle));
        let mut frames = vec![r.shot(xc)?];
        for e in events {
            match e {
                Ev::Key(k) => xc.key(r.win, &k.to_string(), secs(0.08), false)?,
                Ev::Resize(w, h) => xc.resize(r.win, *w, *h)?,
            }
            std::thread::sleep(secs(if *e == Ev::Key('c') { 0.3 } else { settle - 0.05 }));
            frames.push(r.shot(xc)?);
        }
        let rc = r.finish(xc, "q")?;
        Ok((frames, rc))
    }

    /// events: every event produces one redisplay in the C (except 'c').
    fn still_scenario(&mut self, xc: &XClient, name: &str, path: &Path, flags: &[String], events: &[Ev], use_glut: bool) -> Res<()> {
        let c_keys: Vec<String> = events
            .iter()
            .enumerate()
            .map(|(i, e)| match e {
                Ev::Key(k) => format!("{}:{}", i + 1, *k as u32),
                Ev::Resize(w, h) => format!("{}:r{w}x{h}", i + 1),
            })
            .collect();
        let mut cargs = vec![path_arg(path)];
        cargs.extend(flags.iter().cloned());
        let (want, _) = self.c_frames_default(&cargs, &c_keys.join(","), name)?;
        if want.is_empty() {
            self.record(name, "C produced frames", false, "");
            return Ok(());
        }
        // Index of the C present each event leads to ('c' without an ICC profile redraws nothing).
        let mut idx = 0usize;
        let mut order = vec![0usize];
        for e in events {
            if *e != Ev::Key('c') {
                idx += 1;
            }
            order.push(idx);
        }
        // Sanity: the overlay (-info / key 'i') really changes the C's picture, so matching it means something.
        let mut shown_info = flags.iter().any(|f| f == "-info");
        for (k, e) in events.iter().enumerate() {
            if *e == Ev::Key('i') {
                shown_info = !shown_info;
                if shown_info && order[k + 1] < want.len() {
                    let differs = want[order[k]] != want[order[k + 1]];
                    self.record(name, "C overlay frame differs from the one before it", differs, "");
                }
            }
        }
        let mut note = String::new();
        if !flags.is_empty() {
            let (plain, _) = self.c_frames_default(&[path_arg(path)], "", &format!("{name}-plain"))?;
            note = format!("(flags change the C's pixels vs default: {})", if plain[0] != want[0] { "yes" } else { "no" });
        }
        let (got, rc) = self.drive_still(xc, Kind::Rust, name, path, flags, events)?;
        let mut labels = vec!["initial frame".to_string()];
        for e in events {
            labels.push(match e {
                Ev::Key(k) => format!("after key '{k}'"),
                Ev::Resize(w, h) => format!("after resize to {w}x{h}"),
            });
        }
        for (k, (g, lab)) in got.iter().zip(&labels).enumerate() {
            if order[k] >= want.len() {
                self.record(name, lab, false, "C produced fewer frames");
                continue;
            }
            let what = format!("{lab} vs C vwebp.c on the software-GL model {}", if k == 0 { note.as_str() } else { "" });
            self.check_frames(name, &what, g, &want[order[k]]);
        }
        self.record(name, "q quits with exit code 0", rc == Some(0), &format!("rc={}", rc_text(rc)));
        if self.have_glut && use_glut {
            let (gl_got, _) = self.drive_still(xc, Kind::Glut, name, path, flags, events)?;
            for (k, lab) in labels.iter().enumerate() {
                // freeglut puts the window at (-1,-1): its captures lack the first row and column.
                if order[k] < want.len() {
                    let model = want[order[k]].crop_1_1();
                    let st = diff_stats(&gl_got[k], &model);
                    if !st.is_exact() && self.ctx.keep {
                        let _ = fs::write(self.ctx.tmp.join(format!("keep-{name}-{k}-glut.ppm")), gl_got[k].to_ppm());
                        let _ = fs::write(self.ctx.tmp.join(format!("keep-{name}-{k}-model.ppm")), model.to_ppm());
                    }
                    self.record(name, &format!("[real GL] {lab}: C vwebp.c on Mesa/freeglut vs the software-GL model"), st.is_exact(), &st.to_string());
                }
                let st = diff_stats(&got[k].crop_1_1(), &gl_got[k]);
                self.record(name, &format!("[real GL] {lab}: Rust window vs C vwebp.c on Mesa/freeglut"), st.is_exact(), &st.to_string());
            }
        }
        Ok(())
    }

    // ---- animation scenarios -----------------------------------------------------------------------------------

    /// Captures `win` as fast as possible for `seconds`, keeping every distinct consecutive frame with its time (ms).
    fn watch(&self, xc: &XClient, r: &Viewer, seconds: f64) -> Res<(Vec<Img>, Vec<i64>)> {
        let (mut seen, mut st): (Vec<Img>, Vec<i64>) = (Vec::new(), Vec::new());
        let t0 = Instant::now();
        while t0.elapsed().as_secs_f64() < seconds {
            let img = r.shot_once(xc)?;
            if seen.last() != Some(&img) {
                seen.push(img);
                st.push(t0.elapsed().as_millis() as i64);
            }
        }
        Ok((seen, st))
    }

    fn anim_scenario(&mut self, xc: &XClient, name: &str, path: &Path, flags: &[String], seconds: f64, finite: bool) -> Res<()> {
        let tol_ms = 90;
        let mut cargs = vec![path_arg(path)];
        cargs.extend(flags.iter().cloned());
        let (want_all, wt_all) = self.c_frames(&cargs, "", 100, "1920x1080", name)?;
        let n_presents = want_all.len();
        let (want, wt) = dedup(want_all, wt_all);
        let mut r = Viewer::start(&self.ctx, xc, &cargs, name, Kind::Rust)?;
        let (seen, st) = self.watch(xc, &r, seconds)?;
        let n = seen.len().min(want.len());
        let bad: Vec<usize> = (0..n).filter(|&i| !diff_stats(&seen[i], &want[i]).is_exact()).collect();
        self.record(
            name,
            &format!("{n} observed distinct frames equal the C sequence (of {} distinct in C, {n_presents} presents)", want.len()),
            n >= 4 && bad.is_empty(),
            &format!("mismatching indexes {}", py_list(&bad[..bad.len().min(8)])),
        );
        if finite {
            let alive = r.alive();
            self.record(name, "animation stops after the loop count (all C frames seen, nothing after)", seen.len() == want.len() && alive, &format!("seen={} want={}", seen.len(), want.len()));
        }
        // timing: intervals between changes vs the C virtual clock
        if n >= 4 {
            let worst = (0..n - 1).map(|i| ((st[i + 1] - st[i]) - (wt[i + 1] - wt[i])).abs()).max().unwrap_or(0);
            self.record(name, &format!("frame intervals within {tol_ms} ms of the C timers"), worst <= tol_ms, &format!("worst deviation {worst} ms"));
        }
        let rc = r.finish(xc, "q")?;
        self.record(name, "q quits with exit code 0", rc == Some(0), &format!("rc={}", rc_text(rc)));
        Ok(())
    }

    // ---- keyboard and window-manager behaviour -----------------------------------------------------------------

    /// Key handling as GLUT delivers it: characters, lowercase only (C HandleKey), taps shorter than a frame count.
    fn keys_scenario(&mut self, xc: &XClient, name: &str, path: &Path) -> Res<()> {
        let p = path_arg(path);
        let (want, _) = self.c_frames_default(std::slice::from_ref(&p), "1:105,2:105", name)?; // i, i
        let mut r = Viewer::start(&self.ctx, xc, std::slice::from_ref(&p), name, Kind::Rust)?;
        std::thread::sleep(secs(0.5));
        let s = r.shot(xc)?;
        self.check_frames(name, "initial frame", &s, &want[0]);
        self.record(name, "C overlay frame differs from the plain one", want[0] != want[1], "");
        for (n, hold_ms) in [80u64, 10, 0, 0].into_iter().enumerate() {
            xc.key(r.win, "i", Duration::from_millis(hold_ms), false)?;
            std::thread::sleep(secs(0.3));
            let expected = if n % 2 == 0 { &want[1] } else { &want[0] }; // on, off, on, off
            let s = r.shot(xc)?;
            self.check_frames(name, &format!("'i' tapped for {hold_ms} ms toggles the overlay (tap {})", n + 1), &s, expected);
        }
        xc.key(r.win, "i", secs(0.03), true)?; // 'I' (capital) is not bound in the C
        std::thread::sleep(secs(0.3));
        let s = r.shot(xc)?;
        self.check_frames(name, "Shift+i ('I') does nothing, as in the C", &s, &want[0]);
        for k in ["d", "b", "c"] {
            xc.key(r.win, k, secs(0.03), true)?;
        }
        std::thread::sleep(secs(0.3));
        let s = r.shot(xc)?;
        self.check_frames(name, "Shift+d/b/c do nothing, as in the C", &s, &want[0]);
        xc.key(r.win, "q", secs(0.03), true)?; // 'Q' quits
        let rc = r.wait_exit();
        self.record(name, "'Q' (Shift+q) quits with exit code 0", rc == Some(0), &format!("rc={}", rc_text(rc)));
        let mut r = Viewer::start(&self.ctx, xc, std::slice::from_ref(&p), &format!("{name}-esc"), Kind::Rust)?;
        std::thread::sleep(secs(0.4));
        xc.key(r.win, "Escape", secs(0.03), false)?;
        let rc = r.wait_exit();
        self.record(name, "Escape quits with exit code 0", rc == Some(0), &format!("rc={}", rc_text(rc)));
        let mut r = Viewer::start(&self.ctx, xc, &[p], &format!("{name}-close"), Kind::Rust)?;
        std::thread::sleep(secs(0.4));
        xc.delete_window(r.win)?;
        let rc = r.wait_exit();
        self.record(name, "closing the window (WM_DELETE_WINDOW) exits with code 0", rc == Some(0), &format!("rc={}", rc_text(rc)));
        Ok(())
    }

    /// A screen smaller than 1920x1080: the window size cap is the real screen size (glutGet(GLUT_SCREEN_*)).
    fn small_screen_scenario(&mut self, name: &str, path: &Path, size: &str) -> Res<()> {
        let mut x2 = Xvfb::start(size)?;
        let r = (|| -> Res<()> {
            let xc = XClient::connect(&x2.display_name)?;
            let mut it = size.split('x');
            let (w, h) = (it.next().unwrap_or(""), it.next().unwrap_or(""));
            let p = path_arg(path);
            let (want, _) = self.c_frames(std::slice::from_ref(&p), "", 100, &format!("{w}x{h}"), name)?;
            let mut r = Viewer::start(&self.ctx, &xc, &[p], name, Kind::Rust)?;
            std::thread::sleep(secs(0.5));
            let s = r.shot(&xc)?;
            self.check_frames(name, &format!("on a {w}x{h} screen: window size and pixels vs C (screen {w}x{h})"), &s, &want[0]);
            r.finish(&xc, "q")?;
            Ok(())
        })();
        x2.stop();
        r
    }

    // ---- vwebp_sdl: original extras/vwebp_sdl.c + webp_to_sdl.c on real SDL2 (dummy driver) vs the port ---------

    fn sdl_scenario(&mut self, xc: &XClient, name: &str, files: &[PathBuf], extra: &[String]) -> Res<()> {
        let cdir = self.ctx.tmp.join(format!("sdlc-{name}"));
        if cdir.exists() {
            for e in fs::read_dir(&cdir).map_err(|e| e.to_string())?.flatten() {
                let _ = fs::remove_file(e.path());
            }
        }
        fs::create_dir_all(&cdir).map_err(|e| e.to_string())?;
        let mut args: Vec<String> = extra.to_vec();
        args.extend(files.iter().map(|f| path_arg(f)));
        let c_exe = self.ctx.oracle.join("vwebp_sdl_c");
        let cp = run_capture(
            cmd(&c_exe)
                .args(&args)
                .current_dir(&cdir)
                .env("SDL_VIDEODRIVER", "dummy")
                .env("SDL_RENDER_DRIVER", "software")
                .env("SDL_VIDEO_DUMMY_SAVE_FRAMES", "1"),
            Duration::from_secs(60),
        )
        .map_err(|e| format!("vwebp_sdl_c: {e}"))?;
        let Some(c_status) = cp.status else { return Err("vwebp_sdl_c timed out".into()) };
        let mut bmp_paths: Vec<PathBuf> = fs::read_dir(&cdir).map_err(|e| e.to_string())?.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "bmp")).collect();
        bmp_paths.sort();
        let bmps = bmp_paths.iter().map(|b| read_bmp(b)).collect::<Res<Vec<_>>>()?;
        let mut known: HashSet<u32> = xc.viewable_windows().into_iter().collect();
        let mut rp = Piped::spawn(cmd(&self.ctx.target.join("release/vwebp_sdl")).args(&args).env("DISPLAY", &xc.display_name))?;
        for (i, want) in bmps.iter().enumerate() {
            let Some(win) = xc.wait_new_window(&known, Duration::from_secs(10)) else {
                self.record(name, &format!("window {} appears", i + 1), false, "");
                break;
            };
            known.insert(win);
            std::thread::sleep(secs(0.4));
            let got = xc.capture(win)?;
            self.check_frames(name, &format!("image {}: pixels in the window vs the C's SDL window surface", i + 1), &got, want);
            xc.key(win, "q", secs(0.04), false)?;
            if xc.wait_gone(win, Duration::from_secs(5)) {
                known.remove(&win); // X reuses resource ids of destroyed windows
            } else {
                self.record(name, &format!("window {} closes after q", i + 1), false, "");
            }
        }
        let (port_status, out, err) = rp.communicate(Duration::from_secs(10));
        if port_status.is_none() {
            self.record(name, "port exits after the last q", false, "");
        }
        let (prc, crc) = (port_status.map(rc_of), rc_of(c_status));
        self.record(name, &format!("{} C frames, exit code", bmps.len()), prc == Some(crc), &format!("port={} C={crc}", rc_text(prc)));
        // argv[0] appears in the usage message: normalise the binary names.
        let norm = |b: &[u8], n: &str| String::from_utf8_lossy(b).replace(n, "vwebp_sdl");
        let c_name = path_arg(&c_exe);
        self.record(name, "stdout equal", norm(&out, "vwebp_sdl") == norm(&cp.stdout, &c_name), &py_bytes_repr(&out[..out.len().min(80)]));
        self.record(
            name,
            "stderr equal",
            norm(&err, "vwebp_sdl") == norm(&cp.stderr, &c_name),
            &format!("port={} C={}", py_bytes_repr(&err[..err.len().min(100)]), py_bytes_repr(&cp.stderr[..cp.stderr.len().min(100)])),
        );
        Ok(())
    }

    /// Key 'd' (disable blending and disposal, debug) during an animation: every later frame is the background plus
    /// the current frame only, so it does not depend on history; compare with the C run that pressed 'd' at step 1.
    fn anim_d_scenario(&mut self, xc: &XClient, name: &str, path: &Path) -> Res<()> {
        let p = path_arg(path);
        let (normal, nt) = self.c_frames_default(std::slice::from_ref(&p), "", &format!("{name}-n"))?;
        let (dmode, _) = self.c_frames_default(std::slice::from_ref(&p), "1:100", &format!("{name}-d"))?;
        let (normal, _) = dedup(normal, nt.clone());
        let dtimes: Vec<i64> = (0..dmode.len().saturating_sub(2) as i64).collect();
        let (dset, _) = dedup(dmode.into_iter().skip(2).collect(), dtimes);
        let differs = dset.iter().any(|a| !normal.iter().any(|b| a == b));
        self.record(name, "C 'd' mode differs from normal mode", differs, "");
        let mut r = Viewer::start(&self.ctx, xc, &[p], name, Kind::Rust)?;
        std::thread::sleep(secs(0.35));
        xc.key(r.win, "d", secs(0.03), false)?;
        std::thread::sleep(secs(0.15));
        let (seen, _) = self.watch(xc, &r, 3.0)?;
        let bad: Vec<usize> = seen.iter().enumerate().filter(|(_, a)| !dset.iter().any(|b| *a == b)).map(|(i, _)| i).collect();
        self.record(
            name,
            &format!("{} frames shown after 'd' all appear in the C's 'd'-mode sequence", seen.len()),
            seen.len() >= 4 && bad.is_empty(),
            &format!("bad {}", py_list(&bad[..bad.len().min(8)])),
        );
        let rc = r.finish(xc, "q")?;
        self.record(name, "q quits with exit code 0", rc == Some(0), &format!("rc={}", rc_text(rc)));
        Ok(())
    }

    fn run_scenario(&mut self, xc: &XClient, s: &Scn) -> Res<()> {
        match s {
            Scn::Still { name, path, flags, events, use_glut } => self.still_scenario(xc, name, path, flags, events, *use_glut),
            Scn::Anim { name, path, flags, seconds, finite } => self.anim_scenario(xc, name, path, flags, *seconds, *finite),
            Scn::Keys { name, path } => self.keys_scenario(xc, name, path),
            Scn::SmallScreen { name, path, size } => self.small_screen_scenario(name, path, size),
            Scn::Sdl { name, files, extra } => self.sdl_scenario(xc, name, files, extra),
            Scn::AnimD { name, path } => self.anim_d_scenario(xc, name, path),
        }
    }
}

/// A child with piped stdout / stderr drained by threads.
struct Piped {
    child: Child,
    out: Option<std::thread::JoinHandle<Vec<u8>>>,
    err: Option<std::thread::JoinHandle<Vec<u8>>>,
}

impl Piped {
    fn spawn(c: &mut Command) -> Res<Piped> {
        use std::io::Read;
        let mut child = c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| format!("spawn: {e}"))?;
        let mut so = child.stdout.take().unwrap();
        let mut se = child.stderr.take().unwrap();
        let out = std::thread::spawn(move || {
            let mut v = Vec::new();
            let _ = so.read_to_end(&mut v);
            v
        });
        let err = std::thread::spawn(move || {
            let mut v = Vec::new();
            let _ = se.read_to_end(&mut v);
            v
        });
        Ok(Piped { child, out: Some(out), err: Some(err) })
    }

    /// Waits up to `timeout`; kills the child on timeout (status `None`).
    fn communicate(&mut self, timeout: Duration) -> (Option<std::process::ExitStatus>, Vec<u8>, Vec<u8>) {
        let st = wait_timeout(&mut self.child, timeout);
        if st.is_none() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
        let out = self.out.take().and_then(|h| h.join().ok()).unwrap_or_default();
        let err = self.err.take().and_then(|h| h.join().ok()).unwrap_or_default();
        (st, out, err)
    }
}

fn s(x: &str) -> String {
    x.to_string()
}

/// The scenario list, in the order of the Python harness.
fn scenarios(ctx: &Ctx, inputs: &HashMap<&'static str, PathBuf>) -> Res<Vec<Scn>> {
    let td = &ctx.td;
    let inp = |k: &str| inputs[k].clone();
    let mut t: Vec<Scn> = Vec::new();
    let still = |name: String, path: PathBuf, flags: Vec<String>, events: Vec<Ev>, use_glut: bool| Scn::Still { name, path, flags, events, use_glut };
    // stills: lossy / lossless / lossy+alpha / lossless+alpha, with the keys upstream documents
    let keys: Vec<Ev> = "iibdcbd".chars().map(Ev::Key).collect();
    for (tag, path) in [
        ("lossy_syn", inp("lossy_syn")),
        ("lossless_syn", inp("lossless_syn")),
        ("lossy_alpha_syn", inp("lossy_alpha_syn")),
        ("lossless_alpha_syn", inp("lossless_alpha_syn")),
        ("td_vp80_001", td.join("vp80-00-comprehensive-001.webp")),
        ("td_lossless1", td.join("lossless1.webp")),
        ("td_lossy_alpha1", td.join("lossy_alpha1.webp")),
        ("td_alpha_filter_1_m1", td.join("alpha_filter_1_method_1.webp")),
    ] {
        t.push(still(format!("still-{tag}"), path, vec![], keys.clone(), true));
    }
    // decoder flags that change pixels
    let flag_sets: Vec<Vec<String>> = vec![
        strs(&["-nofancy"]),
        strs(&["-nofilter"]),
        strs(&["-dither", "0"]),
        strs(&["-dither", "100"]),
        strs(&["-noalphadither"]),
        strs(&["-mt"]),
        strs(&["-noicc"]),
        strs(&["-nofancy", "-nofilter", "-dither", "0", "-noalphadither", "-mt"]),
    ];
    for flags in &flag_sets {
        for (tag, path) in [
            ("td_vp80_005", td.join("vp80-00-comprehensive-005.webp")),
            ("td_lossy_alpha2", td.join("lossy_alpha2.webp")),
            ("td_sharp1428", td.join("vp80-05-sharpness-1428.webp")),
            ("syn_lowq", inp("lossy_lowq")),
            ("syn_hiq", inp("lossy_hiq")),
            ("syn_alpha_lowq", inp("lossy_alpha_lowq")),
        ] {
            t.push(still(format!("flags{}-{tag}", flags.concat()), path, flags.clone(), vec![], true));
        }
    }
    // resize (nearest-neighbour GL pixel zoom) and a file larger than the screen
    // Real GL: opaque images only after a resize. vwebp.c redraws without clearing when a second display callback
    // arrives (the window system sends an expose after a resize), which double-blends translucent images; that
    // is the C's own behaviour (TODO webp:365 in vwebp.c) and not deterministic, so translucent resize cases are
    // compared with the software model only.
    let rs = |v: &[(u32, u32)]| -> Vec<Ev> { v.iter().map(|&(w, h)| Ev::Resize(w, h)).collect() };
    t.push(still(s("resize-lossy"), inp("lossy_syn"), vec![], vec![Ev::Resize(412, 280), Ev::Key('i'), Ev::Resize(236, 152), Ev::Resize(304, 208)], true));
    t.push(still(s("resize-alpha-model"), inp("lossy_alpha_syn"), vec![], vec![Ev::Resize(412, 280), Ev::Key('i'), Ev::Resize(236, 152), Ev::Resize(304, 208)], false));
    // Scaling by factors that put a window pixel centre exactly on an image-pixel boundary (zoom 1.5 and 0.5; a
    // canvas dimension c scaled to w has such ties when v2(c) >= 1 + v2(w), v2 = exponent of 2): which side wins
    // is implementation detail of a real GL (Mesa decided it differently on some rows/columns), so these are
    // compared with the software model only. The other resize tests use sizes without ties and compare with
    // real GL exactly.
    t.push(still(s("resize-ties"), inp("lossy_alpha_syn"), vec![], rs(&[(450, 300), (150, 100)]), false));
    t.push(still(s("resize-td"), td.join("vp80-00-comprehensive-001.webp"), strs(&["-info"]), vec![Ev::Resize(192, 160), Ev::Key('i'), Ev::Resize(320, 272), Ev::Resize(176, 144)], true));
    t.push(still(s("resize-td-alpha-model"), td.join("lossless1.webp"), strs(&["-info"]), vec![Ev::Resize(712, 412), Ev::Key('i'), Ev::Resize(1000, 300)], false));
    // Larger than the 1920x1080 screen: the window is shrunk to fit and the image drawn scaled down. bryce
    // (11158x2156) and the 2048x2048 file have boundary ties when scaled (model-only); the synthetic 2100x1300 does not.
    t.push(still(s("screen-fit-syn"), inp("big_syn"), vec![], vec![Ev::Key('i')], true));
    t.push(still(s("screen-fit-bryce"), td.join("bryce.webp"), vec![], vec![Ev::Key('i')], false));
    t.push(still(s("screen-fit-2048-alpha"), td.join("lossless_big_random_alpha.webp"), vec![], vec![Ev::Key('i')], false));
    t.push(still(s("info-flag"), td.join("vp80-00-comprehensive-001.webp"), strs(&["-info"]), vec![Ev::Key('i'), Ev::Key('i')], true));
    // animations
    let anim = |name: &str, key: &str, flags: &[&str], seconds: f64, finite: bool| Scn::Anim { name: s(name), path: inp(key), flags: strs(flags), seconds, finite };
    t.push(anim("anim-full", "anim_full", &[], 4.0, false));
    t.push(anim("anim-full-bg", "anim_full", &["-usebgcolor"], 3.0, false));
    t.push(anim("anim-rects-finite", "anim_rects", &[], 5.5, true));
    t.push(anim("anim-rects-usebgcolor", "anim_rects", &["-usebgcolor"], 5.5, true));
    t.push(Scn::Keys { name: s("keys"), path: inp("lossy_syn") });
    t.push(Scn::SmallScreen { name: s("small-screen"), path: td.join("bryce.webp"), size: s("1280x720x24") });
    t.push(Scn::SmallScreen { name: s("small-screen-2"), path: inp("lossless_alpha_syn"), size: s("200x150x24") });
    // vwebp_sdl
    let trunc = ctx.tmp.join("inputs/truncated.webp");
    let full = fs::read(td.join("vp80-00-comprehensive-001.webp")).map_err(|e| e.to_string())?;
    fs::write(&trunc, &full[..300.min(full.len())]).map_err(|e| e.to_string())?;
    let junk = ctx.tmp.join("inputs/notwebp.txt");
    fs::write(&junk, "hello\n").map_err(|e| e.to_string())?;
    let empty = ctx.tmp.join("inputs/empty.webp");
    fs::write(&empty, b"").map_err(|e| e.to_string())?;
    let sdl: Vec<(&str, Vec<PathBuf>)> = vec![
        ("sdl-lossy", vec![td.join("vp80-00-comprehensive-001.webp")]),
        ("sdl-lossless", vec![inp("lossless_syn")]),
        ("sdl-lossy-alpha", vec![td.join("lossy_alpha1.webp")]),
        ("sdl-lossless-alpha-noise", vec![inp("lossless_alpha_syn")]),
        ("sdl-lossless-alpha-td", vec![td.join("lossless1.webp")]),
        ("sdl-tiny", vec![td.join("small_1x13.webp"), td.join("small_31x13.webp")]),
        ("sdl-multi", vec![inp("lossy_syn"), inp("lossy_alpha_syn"), td.join("vp80-05-sharpness-1428.webp")]),
        ("sdl-animated-input", vec![inp("anim_full")]),
        ("sdl-good-then-bad", vec![inp("lossy_syn"), trunc.clone()]),
        ("sdl-truncated", vec![trunc]),
        ("sdl-notwebp", vec![junk]),
        ("sdl-empty", vec![empty]),
        ("sdl-missing", vec![ctx.tmp.join("inputs/does-not-exist.webp")]),
        ("sdl-noargs", vec![]),
    ];
    for (name, files) in sdl {
        t.push(Scn::Sdl { name: s(name), files, extra: vec![] });
    }
    t.push(Scn::Sdl { name: s("sdl-help"), files: vec![], extra: strs(&["-h"]) });
    t.push(Scn::Anim { name: s("anim-info"), path: inp("anim_rects"), flags: strs(&["-info"]), seconds: 5.5, finite: true });
    t.push(Scn::AnimD { name: s("anim-d-key"), path: inp("anim_rects") });
    t.push(Scn::AnimD { name: s("anim-d-key-full"), path: inp("anim_full") });
    Ok(t)
}

/// JSON text of the results (the Python harness wrote the same array of 4-element arrays).
pub fn results_json(results: &[(String, String, bool, String)]) -> String {
    fn esc(s: &str) -> String {
        let mut o = String::from("\"");
        for c in s.chars() {
            match c {
                '"' => o.push_str("\\\""),
                '\\' => o.push_str("\\\\"),
                '\n' => o.push_str("\\n"),
                '\r' => o.push_str("\\r"),
                '\t' => o.push_str("\\t"),
                c if (c as u32) < 0x20 || (c as u32) > 0x7e => {
                    let mut b = [0u16; 2];
                    for u in c.encode_utf16(&mut b) {
                        o.push_str(&format!("\\u{u:04x}"));
                    }
                }
                c => o.push(c),
            }
        }
        o.push('"');
        o
    }
    let items: Vec<String> = results.iter().map(|(a, b, ok, d)| format!("[{}, {}, {ok}, {}]", esc(a), esc(b), esc(d))).collect();
    format!("[{}]", items.join(", "))
}

/// The harness proper: `only` selects scenarios by name substring. Returns 1 if any
/// check failed.
pub fn run_harness(ctx: Ctx, only: &[String]) -> Res<i32> {
    fs::create_dir_all(&ctx.tmp).map_err(|e| e.to_string())?;
    let have_glut = ctx.oracle.join("vwebp_glut").exists();
    let mut h = Harness { ctx, have_glut, results: Vec::new(), failures: 0 };
    let inputs = inputs::make_inputs(&h.ctx)?;
    let mut xv = Xvfb::start("1920x1080x24")?;
    let r = (|| -> Res<()> {
        let xc = XClient::connect(&xv.display_name)?;
        let list = scenarios(&h.ctx, &inputs)?;
        for scn in &list {
            let name = scn.name().to_string();
            if !only.is_empty() && !only.iter().any(|o| name.contains(o.as_str())) {
                continue;
            }
            if let Err(e) = h.run_scenario(&xc, scn) {
                // keep going, report
                eprintln!("scenario {name} failed: {e}");
                h.record(&name, "scenario ran", false, &format!("{e:?}"));
            }
        }
        Ok(())
    })();
    xv.stop();
    r?;
    let ok = h.results.iter().filter(|r| r.2).count();
    println!("\n{ok} checks passed, {} failed", h.failures);
    fs::write(h.ctx.tmp.join("results.json"), results_json(&h.results)).map_err(|e| e.to_string())?;
    Ok(if h.failures > 0 { 1 } else { 0 })
}

/// `test-viewer-gui [scenario-substring...]`: prepares everything (fetch
/// steps, C oracles, release builds of the viewer and the tools), then runs the harness.
pub fn run(args: &[String]) -> Res<i32> {
    let root = repo_root();
    let td = std::env::var("WEBP_TEST_DATA").map_err(|_| "WEBP_TEST_DATA: set WEBP_TEST_DATA to a libwebp-test-data checkout".to_string())?;
    if !on_path("Xvfb") {
        eprintln!("Xvfb not found");
        return Ok(2);
    }
    if !root.join("oracle/libwebp").is_dir() {
        run_fetch_step(&root, "fetch-oracle")?;
    }
    run_fetch_step_silent(&root, "fetch-freeglut", false)?;
    run_fetch_step_silent(&root, "fetch-sdl", false)?;
    if run_fetch_step_silent(&root, "fetch-glut-sw", true).is_err() {
        eprintln!("WARNING: freeglut/Mesa oracle could not be built: the real-OpenGL comparisons are skipped");
    }
    run_fetch_step_silent(&root, "gen-font-9x15", false)?;
    crate::viewer_oracle::build(&root, true)?;
    let target = cargo_target_dir(&root);
    let status = Command::new("cargo")
        .env("PATH", path_with_cargo_bin())
        .env("CARGO_TARGET_DIR", &target)
        .current_dir(&root)
        .args(["build", "--release", "-j", "4", "-p", "webp-viewer", "--features", "gui", "--bins", "-p", "webp-tools"])
        .status()
        .map_err(|e| format!("cannot run cargo: {e}"))?;
    if !status.success() {
        return Ok(exit_code(status));
    }
    let tmp = std::env::var_os("TMPDIR_GUI").map(PathBuf::from).unwrap_or_else(|| root.join("target/gui-test"));
    let ctx = Ctx {
        oracle: root.join("third_party/viewer-oracle"),
        td: PathBuf::from(td),
        tools: target.join("release"),
        vwebp: target.join("release/vwebp"),
        target,
        tmp,
        keep: std::env::var_os("GUITEST_KEEP").is_some_and(|v| !v.is_empty()),
    };
    run_harness(ctx, args)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn python_style_reprs() {
        assert_eq!(py_bytes_repr(b"hi\n'x\\"), "b'hi\\n\\'x\\\\'");
        assert_eq!(py_bytes_repr(&[0, 0xff]), "b'\\x00\\xff'");
        assert_eq!(py_list(&[1, 2, 3]), "[1, 2, 3]");
        assert_eq!(py_list::<usize>(&[]), "[]");
    }

    #[test]
    fn dedup_drops_repeated_frames() {
        let a = Img::new(1, 1, vec![1, 2, 3]);
        let b = Img::new(1, 1, vec![4, 5, 6]);
        let (f, t) = dedup(vec![a.clone(), a.clone(), b.clone(), b.clone(), a.clone()], vec![0, 10, 20, 30, 40]);
        assert_eq!(f, vec![a.clone(), b, a]);
        assert_eq!(t, vec![0, 20, 40]);
    }

    #[test]
    fn json_escaping() {
        let r = vec![("a".to_string(), "q\"\\\n\u{e9}".to_string(), true, String::new())];
        assert_eq!(results_json(&r), "[[\"a\", \"q\\\"\\\\\\n\\u00e9\", true, \"\"]]");
    }

    #[test]
    fn scenario_names_are_unique_and_in_the_python_order() {
        let dir = std::env::temp_dir().join(format!("xtask-env-gui-test-{}", std::process::id()));
        fs::create_dir_all(dir.join("inputs")).unwrap();
        let td = dir.join("td");
        fs::create_dir_all(&td).unwrap();
        fs::write(td.join("vp80-00-comprehensive-001.webp"), vec![0u8; 400]).unwrap();
        let ctx = Ctx { oracle: dir.clone(), td, target: dir.clone(), tools: dir.clone(), vwebp: dir.clone(), tmp: dir.clone(), keep: false };
        let mut inputs: HashMap<&'static str, PathBuf> = HashMap::new();
        for k in ["lossy_syn", "big_syn", "lossy_hiq", "lossy_lowq", "lossy_alpha_lowq", "lossless_syn", "lossy_alpha_syn", "lossless_alpha_syn", "anim_full", "anim_rects"] {
            inputs.insert(k, dir.join(format!("{k}.webp")));
        }
        let list = scenarios(&ctx, &inputs).unwrap();
        let names: Vec<&str> = list.iter().map(|s| s.name()).collect();
        let uniq: HashSet<&&str> = names.iter().collect();
        assert_eq!(uniq.len(), names.len(), "duplicate scenario names");
        assert_eq!(names.len(), 8 + 8 * 6 + 5 + 3 + 1 + 4 + 1 + 2 + 14 + 1 + 3);
        assert_eq!(names[0], "still-lossy_syn");
        assert_eq!(names[8], "flags-nofancy-td_vp80_005");
        assert!(names.contains(&"flags-nofancy-nofilter-dither0-noalphadither-mt-syn_hiq"));
        assert_eq!(*names.last().unwrap(), "anim-d-key-full");
        fs::remove_dir_all(&dir).unwrap();
    }
}
