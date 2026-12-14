#!/usr/bin/env python3
"""Drives the Rust vwebp window (gui feature) under Xvfb and compares the pixels it shows with what the ORIGINAL
examples/vwebp.c draws through a software GL model (third_party/viewer-oracle/soft_vwebp), frame by frame.

Environment: WEBP_TEST_DATA (libwebp-test-data checkout), TARGET (cargo target dir with release/vwebp), TMPDIR_GUI
(scratch). Run through scripts/test-viewer-gui.sh, which prepares everything.
"""
import json
import os
import subprocess
import sys
import time
from pathlib import Path

import numpy as np

sys.path.insert(0, os.path.dirname(__file__))
from xdrive import Xvfb, XClient, read_ppm, read_bmp, diff_stats  # noqa: E402

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent.parent
ORACLE = ROOT / "third_party/viewer-oracle"
TD = Path(os.environ["WEBP_TEST_DATA"])
TARGET = Path(os.environ["TARGET"])
TMP = Path(os.environ["TMPDIR_GUI"])
TMP.mkdir(parents=True, exist_ok=True)
VWEBP = TARGET / "release/vwebp"
TOOLS = TARGET / "release"

results = []  # (scenario, what, status)
failures = 0


def record(scn, what, ok, detail=""):
    global failures
    results.append((scn, what, ok, detail))
    if not ok:
        failures += 1
    print(("PASS " if ok else "FAIL ") + f"{scn}: {what} {detail}", flush=True)


def run(cmd, **kw):
    return subprocess.run(cmd, check=True, capture_output=True, **kw)


# ----------------------------------------------------------------------------------------------------------------
# synthetic inputs (made with the port's own cwebp/webpmux: they are inputs here, the decode is what is compared)

def write_pam(path, rgba):
    h, w, _ = rgba.shape
    with open(path, "wb") as f:
        f.write(f"P7\nWIDTH {w}\nHEIGHT {h}\nDEPTH 4\nMAXVAL 255\nTUPLTYPE RGB_ALPHA\nENDHDR\n".encode())
        f.write(rgba.astype(np.uint8).tobytes())


def synth(w, h, seed, alpha_mode):
    rng = np.random.default_rng(seed)
    y, x = np.mgrid[0:h, 0:w]
    rgba = np.zeros((h, w, 4), np.uint8)
    rgba[..., 0] = (x * 255 // max(w - 1, 1)) ^ (seed * 37 & 255)
    rgba[..., 1] = (y * 255 // max(h - 1, 1))
    rgba[..., 2] = (128 + 100 * np.sin((x + y) / 7.0 + seed)).astype(np.uint8)
    rgba[..., 3] = 255
    if alpha_mode == "gray":  # flat chroma: the decoder's dithering only touches blocks without chroma coefficients
        rgba[..., 0] = rgba[..., 1] = rgba[..., 2] = (40 + (x + 2 * y) * 140 // (w + 2 * h)).astype(np.uint8)
    if alpha_mode == "circle":
        cx, cy = w / 2 + 0.2 * w * np.cos(seed * 1.3), h / 2 + 0.2 * h * np.sin(seed * 1.7)
        r = np.hypot(x - cx, y - cy)
        rgba[..., 3] = np.where(r < min(w, h) / 3.5, 255, 0)
    elif alpha_mode == "soft":
        rgba[..., 3] = (255 * (0.5 + 0.5 * np.cos(x / 9.0) * np.sin(y / 11.0))).astype(np.uint8)
    elif alpha_mode == "noise":
        rgba[..., 3] = rng.integers(0, 256, (h, w))
    return rgba


def make_inputs():
    d = TMP / "inputs"
    d.mkdir(exist_ok=True)
    out = {}

    def enc(name, w, h, seed, alpha_mode, *opts):
        p = d / f"{name}.webp"
        pam = d / f"{name}.pam"
        write_pam(pam, synth(w, h, seed, alpha_mode))
        run([str(TOOLS / "cwebp"), *opts, str(pam), "-o", str(p)])
        return p

    out["lossy_syn"] = enc("lossy_syn", 300, 200, 1, "none", "-q", "70")
    out["big_syn"] = enc("big_syn", 2100, 1300, 9, "none", "-q", "60")
    out["lossy_hiq"] = enc("lossy_hiq", 300, 200, 7, "gray", "-q", "99", "-sns", "0")
    out["lossy_lowq"] = enc("lossy_lowq", 300, 200, 5, "none", "-q", "3")
    out["lossy_alpha_lowq"] = enc("lossy_alpha_lowq", 300, 200, 6, "soft", "-q", "5", "-alpha_q", "4")
    out["lossless_syn"] = enc("lossless_syn", 300, 200, 2, "none", "-lossless")
    out["lossy_alpha_syn"] = enc("lossy_alpha_syn", 300, 200, 3, "soft", "-q", "70")
    out["lossless_alpha_syn"] = enc("lossless_alpha_syn", 300, 200, 4, "noise", "-lossless")
    # animation frames
    fr = {}
    for i in range(5):
        fr[i] = enc(f"fa{i}", 200, 150, 10 + i, "circle", "-lossless")
    for i, (w, h) in enumerate([(120, 90), (64, 64), (150, 100), (40, 80)]):
        fr[10 + i] = enc(f"fb{i}", w, h, 20 + i, "soft" if i % 2 else "circle", "-q", "75", "-alpha_q", "100")
    fr[20] = enc("fc0", 200, 150, 30, "none", "-q", "80")

    def mux(name, frames, loop=0, bg="255,255,255,255"):
        p = d / f"{name}.webp"
        args = [str(TOOLS / "webpmux")]
        for f in frames:
            args += ["-frame", str(fr[f[0]]), f[1]]
        args += ["-loop", str(loop), "-bgcolor", bg, "-o", str(p)]
        run(args)
        return p

    # full-size lossless+alpha frames, blend, no dispose; durations 100..400 ms; infinite loop
    out["anim_full"] = mux("anim_full", [(0, "+100+0+0+0+b"), (1, "+150+0+0+0+b"), (2, "+200+0+0+1+b"), (3, "+100+0+0+0+b")])
    # sub-rectangles at offsets, dispose-to-background, no-blend, mixed lossy/lossless, loop twice, own bgcolor
    out["anim_rects"] = mux(
        "anim_rects",
        [(20, "+150+0+0+0+b"), (10, "+120+20+10+1+b"), (11, "+120+60+40+1-b"), (12, "+200+10+30+0+b"), (13, "+100+100+50+1+b"), (2, "+150+0+0+1+b")],
        loop=2, bg="128,40,200,90")
    return out


# ----------------------------------------------------------------------------------------------------------------

def c_frames(args, keys="", steps=100, screen="1920x1080", tag="c"):
    out = TMP / f"c-{tag}"
    if out.exists():
        for f in out.iterdir():
            f.unlink()
    out.mkdir(parents=True, exist_ok=True)
    cmd = [str(ORACLE / "soft_vwebp"), "--out", str(out), "--steps", str(steps), "--screen", screen]
    if keys:
        cmd += ["--keys", keys]
    cmd += ["--", *map(str, args)]
    subprocess.run(cmd, check=True, capture_output=True)
    names = sorted(out.glob("*.ppm"))
    frames = [read_ppm(n) for n in names]
    times = [int(l.split()[1]) for l in (out / "times.txt").read_text().splitlines()]
    return frames, times


GLUT = ORACLE / "vwebp_glut"
HAVE_GLUT = GLUT.exists()


class Rust:
    """A running viewer: the Rust vwebp (`kind` 'rust') or the original C vwebp on real freeglut + Mesa software
    OpenGL ('glut')."""

    def __init__(self, xc, args, tag, kind="rust"):
        env = dict(os.environ, DISPLAY=xc.display_name)
        env.pop("WAYLAND_DISPLAY", None)
        if kind == "glut":
            env["LIBGL_ALWAYS_SOFTWARE"] = "1"
        self.kind = kind
        self.log = open(TMP / f"{kind}-{tag}.log", "wb")
        exe = VWEBP if kind == "rust" else GLUT
        self.proc = subprocess.Popen([str(exe), *map(str, args)], env=env, stdout=self.log, stderr=subprocess.STDOUT)
        self.xc = xc
        self.win = xc.find_window(" - WebP viewer", 10)
        if self.win is None:
            raise RuntimeError("no window; rc=%r log=%s" % (self.proc.poll(), (TMP / f"{kind}-{tag}.log").read_text()))
        # Wait for the first real frame: a window that has not been drawn yet is flat.
        end = time.time() + 15
        while time.time() < end and len(np.unique(self.shot_once().reshape(-1, 3), axis=0)) < 8:
            time.sleep(0.1)

    def shot_once(self):
        if self.kind == "glut":  # GLX windows cannot be read with GetImage: read the screen where the window is
            return self.xc.capture_root_rect(self.win)
        return self.xc.capture(self.win)

    def shot(self):
        """A capture of a settled window: two consecutive captures 80 ms apart must agree."""
        prev = self.shot_once()
        for _ in range(30):
            time.sleep(0.08)
            cur = self.shot_once()
            if cur.shape == prev.shape and np.array_equal(cur, prev):
                return cur
            prev = cur
        return prev

    def alive(self):
        return self.proc.poll() is None

    def finish(self, key="q"):
        """Quit through the keyboard like a user; returns the exit code."""
        if self.alive():
            self.xc.key(self.win, key)
            try:
                self.proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                self.proc.kill()
                self.proc.wait()
                return None
        return self.proc.returncode


def check_frames(scn, what, got, want):
    st = diff_stats(got, want)
    record(scn, what, st[0] == "exact", "" if st[0] == "exact" else str(st))
    return st


# ---- still-image scenarios -------------------------------------------------------------------------------------

KEYSYM = {"i": "i", "b": "b", "d": "d", "c": "c", "q": "q", "Q": "Q"}


def drive_still(xc, kind, name, path, flags, events):
    """Opens the viewer, applies the events like a user and returns [initial frame, frame after each event], plus the
    exit code of a final 'q'."""
    r = Rust(xc, [path, *flags], name, kind)
    settle = 0.5 if kind == "rust" else 1.0
    time.sleep(settle)
    frames = [r.shot()]
    for e in events:
        if e[0] == "key":
            xc.key(r.win, KEYSYM[e[1]])
        else:
            xc.resize(r.win, e[1], e[2])
        time.sleep(0.3 if e == ("key", "c") else settle - 0.05)
        frames.append(r.shot())
    return frames, r.finish()


def still_scenario(xc, name, path, flags=(), events=(), screen="1920x1080", use_glut=True):
    """events: list of ('key', k) / ('resize', w, h); every event produces one redisplay in the C (except 'c')."""
    c_keys = []
    step = 1
    for e in events:
        c_keys.append(f"{step}:{ord(e[1])}" if e[0] == "key" else f"{step}:r{e[1]}x{e[2]}")
        step += 1
    want, _ = c_frames([path, *flags], ",".join(c_keys), tag=name)
    if len(want) < 1:
        record(name, "C produced frames", False)
        return
    # Index of the C present each event leads to ('c' without an ICC profile redraws nothing).
    idx, order = 0, [0]
    for e in events:
        if e != ("key", "c"):
            idx += 1
        order.append(idx)
    # Sanity: the overlay (-info / key 'i') really changes the C's picture, so matching it means something.
    shown_info = "-info" in flags
    for k, e in enumerate(events):
        if e == ("key", "i"):
            shown_info = not shown_info
            if shown_info and order[k + 1] < len(want):
                record(name, "C overlay frame differs from the one before it", not np.array_equal(want[order[k]], want[order[k + 1]]))
    note = ""
    if flags:
        plain, _ = c_frames([path], "", tag=name + "-plain")
        note = "(flags change the C's pixels vs default: %s)" % ("yes" if not np.array_equal(plain[0], want[0]) else "no")
    got, rc = drive_still(xc, "rust", name, path, flags, events)
    labels = ["initial frame"] + [f"after key '{e[1]}'" if e[0] == "key" else f"after resize to {e[1]}x{e[2]}" for e in events]
    for k, (g, lab) in enumerate(zip(got, labels)):
        if order[k] >= len(want):
            record(name, lab, False, "C produced fewer frames")
            continue
        check_frames(name, lab + " vs C vwebp.c on the software-GL model " + (note if k == 0 else ""), g, want[order[k]])
    record(name, "q quits with exit code 0", rc == 0, f"rc={rc}")
    if HAVE_GLUT and use_glut:
        gl_got, _ = drive_still(xc, "glut", name, path, flags, events)
        for k, lab in enumerate(labels):
            # freeglut puts the window at (-1,-1): its captures lack the first row and column.
            if order[k] < len(want):
                st = diff_stats(gl_got[k], want[order[k]][1:, 1:])
                if st[0] != "exact" and os.environ.get("GUITEST_KEEP"):
                    np.save(TMP / f"keep-{name}-{k}-glut.npy", gl_got[k])
                    np.save(TMP / f"keep-{name}-{k}-model.npy", want[order[k]][1:, 1:])
                record(name, "[real GL] " + lab + ": C vwebp.c on Mesa/freeglut vs the software-GL model", st[0] == "exact", str(st))
            st = diff_stats(got[k][1:, 1:], gl_got[k])
            record(name, "[real GL] " + lab + ": Rust window vs C vwebp.c on Mesa/freeglut", st[0] == "exact", str(st))



# ---- animation scenarios ---------------------------------------------------------------------------------------

def dedup(frames, times):
    out_f, out_t = [], []
    for f, t in zip(frames, times):
        if out_f and np.array_equal(out_f[-1], f):
            continue
        out_f.append(f)
        out_t.append(t)
    return out_f, out_t


def anim_scenario(xc, name, path, flags=(), seconds=4.0, steps=100, finite=False, tol_ms=90):
    want_all, wt_all = c_frames([path, *flags], "", steps=steps, tag=name)
    want, wt = dedup(want_all, wt_all)
    r = Rust(xc, [path, *flags], name)
    seen, st = [], []
    t0 = time.time()
    last = None
    while time.time() - t0 < seconds:
        img = r.shot_once()
        if last is None or not np.array_equal(img, last):
            seen.append(img)
            st.append(int((time.time() - t0) * 1000))
            last = img
    n = min(len(seen), len(want))
    bad = [i for i in range(n) if diff_stats(seen[i], want[i])[0] != "exact"]
    record(name, f"{n} observed distinct frames equal the C sequence (of {len(want)} distinct in C, {len(want_all)} presents)",
           n >= 4 and not bad, f"mismatching indexes {bad[:8]}")
    if finite:
        record(name, "animation stops after the loop count (all C frames seen, nothing after)",
               len(seen) == len(want) and r.alive(), f"seen={len(seen)} want={len(want)}")
    # timing: intervals between changes vs the C virtual clock
    if n >= 4:
        dt_r = [st[i + 1] - st[i] for i in range(n - 1)]
        dt_c = [wt[i + 1] - wt[i] for i in range(n - 1)]
        worst = max(abs(a - b) for a, b in zip(dt_r, dt_c))
        record(name, f"frame intervals within {tol_ms} ms of the C timers", worst <= tol_ms, f"worst deviation {worst} ms")
    rc = r.finish()
    record(name, "q quits with exit code 0", rc == 0, f"rc={rc}")


# ---- keyboard and window-manager behaviour ---------------------------------------------------------------------

def keys_scenario(xc, name, path):
    """Key handling as GLUT delivers it: characters, lowercase only (C HandleKey), taps shorter than a frame count."""
    want, _ = c_frames([path], "1:105,2:105", tag=name)  # i, i
    r = Rust(xc, [path], name)
    time.sleep(0.5)
    check_frames(name, "initial frame", r.shot(), want[0])
    record(name, "C overlay frame differs from the plain one", not np.array_equal(want[0], want[1]))
    for n, hold in enumerate((0.08, 0.01, 0.0, 0.0)):
        xc.key(r.win, "i", hold=hold)
        time.sleep(0.3)
        expected = want[1] if n % 2 == 0 else want[0]  # on, off, on, off
        check_frames(name, f"'i' tapped for {int(hold * 1000)} ms toggles the overlay (tap {n + 1})", r.shot(), expected)
    xc.key(r.win, "i", hold=0.03, shift=True)  # 'I' (capital) is not bound in the C
    time.sleep(0.3)
    check_frames(name, "Shift+i ('I') does nothing, as in the C", r.shot(), want[0])
    for k in ("D", "B", "C"):
        xc.key(r.win, k.lower(), hold=0.03, shift=True)
    time.sleep(0.3)
    check_frames(name, "Shift+d/b/c do nothing, as in the C", r.shot(), want[0])
    xc.key(r.win, "q", hold=0.03, shift=True)  # 'Q' quits
    try:
        r.proc.wait(timeout=5)
    except subprocess.TimeoutExpired:
        r.proc.kill()
    record(name, "'Q' (Shift+q) quits with exit code 0", r.proc.returncode == 0, f"rc={r.proc.returncode}")
    r = Rust(xc, [path], name + "-esc")
    time.sleep(0.4)
    xc.key(r.win, "Escape", hold=0.03)
    try:
        r.proc.wait(timeout=5)
    except subprocess.TimeoutExpired:
        r.proc.kill()
    record(name, "Escape quits with exit code 0", r.proc.returncode == 0, f"rc={r.proc.returncode}")
    r = Rust(xc, [path], name + "-close")
    time.sleep(0.4)
    xc.delete_window(r.win)
    try:
        r.proc.wait(timeout=5)
    except subprocess.TimeoutExpired:
        r.proc.kill()
    record(name, "closing the window (WM_DELETE_WINDOW) exits with code 0", r.proc.returncode == 0, f"rc={r.proc.returncode}")


def small_screen_scenario(name, path, size="1280x720x24"):
    """A screen smaller than 1920x1080: the window size cap is the real screen size (glutGet(GLUT_SCREEN_*))."""
    X2 = Xvfb(TMP, size)
    try:
        xc = XClient(X2.display_name)
        w, h, _ = size.split("x")
        want, _ = c_frames([path], "", tag=name, screen=f"{w}x{h}")
        r = Rust(xc, [path], name)
        time.sleep(0.5)
        check_frames(name, f"on a {w}x{h} screen: window size and pixels vs C (screen {w}x{h})", r.shot(), want[0])
        r.finish()
        xc.close()
    finally:
        X2.stop()


# ---- vwebp_sdl: original extras/vwebp_sdl.c + webp_to_sdl.c on real SDL2 (dummy driver) vs the port --------------

SDL_ENV = {"SDL_VIDEODRIVER": "dummy", "SDL_RENDER_DRIVER": "software", "SDL_VIDEO_DUMMY_SAVE_FRAMES": "1"}


def sdl_scenario(xc, name, files, extra=()):
    cdir = TMP / f"sdlc-{name}"
    if cdir.exists():
        for f in cdir.iterdir():
            f.unlink()
    cdir.mkdir(parents=True, exist_ok=True)
    args = [*map(str, extra), *map(str, files)]
    cenv = dict(os.environ, **SDL_ENV)
    cenv.pop("DISPLAY", None)
    cp = subprocess.run([str(ORACLE / "vwebp_sdl_c"), *args], executable=str(ORACLE / "vwebp_sdl_c"), cwd=cdir, env=cenv,
                        capture_output=True, timeout=60)
    bmps = [read_bmp(b) for b in sorted(cdir.glob("*.bmp"))]
    env = dict(os.environ, DISPLAY=xc.display_name)
    env.pop("WAYLAND_DISPLAY", None)
    known = {w.id for w in xc.viewable_windows()}
    rp = subprocess.Popen([str(TARGET / "release/vwebp_sdl"), *args], env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    for i, want in enumerate(bmps):
        win = xc.wait_new_window(known, 10)
        if win is None:
            record(name, f"window {i + 1} appears", False)
            break
        known.add(win.id)
        time.sleep(0.4)
        check_frames(name, f"image {i + 1}: pixels in the window vs the C's SDL window surface", xc.capture(win), want)
        xc.key(win, "q", hold=0.04)
        if xc.wait_gone(win, 5):
            known.discard(win.id)  # X reuses resource ids of destroyed windows
        else:
            record(name, f"window {i + 1} closes after q", False)
    try:
        out, err = rp.communicate(timeout=10)
    except subprocess.TimeoutExpired:
        rp.kill()
        out, err = rp.communicate()
        record(name, "port exits after the last q", False)
    record(name, f"{len(bmps)} C frames, exit code", rp.returncode == cp.returncode, f"port={rp.returncode} C={cp.returncode}")
    # argv[0] appears in the usage message: normalise the binary names.
    norm = lambda b, n: b.decode(errors="replace").replace(n, "vwebp_sdl")
    record(name, "stdout equal", norm(out, "vwebp_sdl") == norm(cp.stdout, str(ORACLE / "vwebp_sdl_c")), repr(out[:80]))
    record(name, "stderr equal", norm(err, "vwebp_sdl") == norm(cp.stderr, str(ORACLE / "vwebp_sdl_c")),
           f"port={err[:100]!r} C={cp.stderr[:100]!r}")


def anim_d_scenario(xc, name, path, seconds=3.0):
    """Key 'd' (disable blending and disposal, debug) during an animation: every later frame is the background plus
    the current frame only, so it does not depend on history; compare with the C run that pressed 'd' at step 1."""
    normal, _ = c_frames([path], "", tag=name + "-n")
    dmode, _ = c_frames([path], "1:100", tag=name + "-d")
    normal, _ = dedup(normal, range(len(normal)))
    dset, _ = dedup(dmode[2:], range(len(dmode) - 2))
    record(name, "C 'd' mode differs from normal mode", any(not any(np.array_equal(a, b) for b in normal) for a in dset))
    r = Rust(xc, [path], name)
    time.sleep(0.35)
    xc.key(r.win, "d", hold=0.03)
    time.sleep(0.15)
    seen = []
    t0 = time.time()
    last = None
    while time.time() - t0 < seconds:
        img = r.shot_once()
        if last is None or not np.array_equal(img, last):
            seen.append(img)
            last = img
    bad = [i for i, a in enumerate(seen) if not any(np.array_equal(a, b) for b in dset)]
    record(name, f"{len(seen)} frames shown after 'd' all appear in the C's 'd'-mode sequence", len(seen) >= 4 and not bad, f"bad {bad[:8]}")
    rc = r.finish()
    record(name, "q quits with exit code 0", rc == 0, f"rc={rc}")


def main():
    only = sys.argv[1:]
    inputs = make_inputs()
    X = Xvfb(TMP)
    try:
        xc = XClient(X.display_name)
        sel = lambda n: not only or any(o in n for o in only)
        tests = []
        # stills: lossy / lossless / lossy+alpha / lossless+alpha, with the keys upstream documents
        keys = [("key", "i"), ("key", "i"), ("key", "b"), ("key", "d"), ("key", "c"), ("key", "b"), ("key", "d")]
        for tag, path in [("lossy_syn", inputs["lossy_syn"]), ("lossless_syn", inputs["lossless_syn"]),
                          ("lossy_alpha_syn", inputs["lossy_alpha_syn"]), ("lossless_alpha_syn", inputs["lossless_alpha_syn"]),
                          ("td_vp80_001", TD / "vp80-00-comprehensive-001.webp"), ("td_lossless1", TD / "lossless1.webp"),
                          ("td_lossy_alpha1", TD / "lossy_alpha1.webp"), ("td_alpha_filter_1_m1", TD / "alpha_filter_1_method_1.webp")]:
            tests.append((f"still-{tag}", lambda t=tag, p=path: still_scenario(xc, f"still-{t}", p, (), keys)))
        # decoder flags that change pixels
        for flags in [("-nofancy",), ("-nofilter",), ("-dither", "0"), ("-dither", "100"), ("-noalphadither",), ("-mt",), ("-noicc",),
                      ("-nofancy", "-nofilter", "-dither", "0", "-noalphadither", "-mt")]:
            for tag, path in [("td_vp80_005", TD / "vp80-00-comprehensive-005.webp"), ("td_lossy_alpha2", TD / "lossy_alpha2.webp"),
                              ("td_sharp1428", TD / "vp80-05-sharpness-1428.webp"), ("syn_lowq", inputs["lossy_lowq"]), ("syn_hiq", inputs["lossy_hiq"]),
                              ("syn_alpha_lowq", inputs["lossy_alpha_lowq"])]:
                nm = f"flags{''.join(flags)}-{tag}"
                tests.append((nm, lambda n=nm, p=path, f=flags: still_scenario(xc, n, p, f, [])))
        # resize (nearest-neighbour GL pixel zoom) and a file larger than the screen
        # Real GL: opaque images only after a resize. vwebp.c redraws without clearing when a second display callback
        # arrives (the window system sends an expose after a resize), which double-blends translucent images; that
        # is the C's own behaviour (TODO webp:365 in vwebp.c) and not deterministic, so translucent resize cases are
        # compared with the software model only.
        tests.append(("resize-lossy", lambda: still_scenario(xc, "resize-lossy", inputs["lossy_syn"], (), [("resize", 412, 280), ("key", "i"), ("resize", 236, 152), ("resize", 304, 208)])))
        tests.append(("resize-alpha-model", lambda: still_scenario(xc, "resize-alpha-model", inputs["lossy_alpha_syn"], (), [("resize", 412, 280), ("key", "i"), ("resize", 236, 152), ("resize", 304, 208)], use_glut=False)))
        # Scaling by factors that put a window pixel centre exactly on an image-pixel boundary (zoom 1.5 and 0.5; a
        # canvas dimension c scaled to w has such ties when v2(c) >= 1 + v2(w), v2 = exponent of 2): which side wins
        # is implementation detail of a real GL (Mesa decided it differently on some rows/columns), so these are
        # compared with the software model only. The other resize tests use sizes without ties and compare with
        # real GL exactly.
        tests.append(("resize-ties", lambda: still_scenario(xc, "resize-ties", inputs["lossy_alpha_syn"], (), [("resize", 450, 300), ("resize", 150, 100)], use_glut=False)))
        tests.append(("resize-td", lambda: still_scenario(xc, "resize-td", TD / "vp80-00-comprehensive-001.webp", ("-info",), [("resize", 192, 160), ("key", "i"), ("resize", 320, 272), ("resize", 176, 144)])))
        tests.append(("resize-td-alpha-model", lambda: still_scenario(xc, "resize-td-alpha-model", TD / "lossless1.webp", ("-info",), [("resize", 712, 412), ("key", "i"), ("resize", 1000, 300)], use_glut=False)))
        # Larger than the 1920x1080 screen: the window is shrunk to fit and the image drawn scaled down. bryce
        # (11158x2156) and the 2048x2048 file have boundary ties when scaled (model-only); the synthetic 2100x1300 does not.
        tests.append(("screen-fit-syn", lambda: still_scenario(xc, "screen-fit-syn", inputs["big_syn"], (), [("key", "i")])))
        tests.append(("screen-fit-bryce", lambda: still_scenario(xc, "screen-fit-bryce", TD / "bryce.webp", (), [("key", "i")], use_glut=False)))
        tests.append(("screen-fit-2048-alpha", lambda: still_scenario(xc, "screen-fit-2048-alpha", TD / "lossless_big_random_alpha.webp", (), [("key", "i")], use_glut=False)))
        tests.append(("info-flag", lambda: still_scenario(xc, "info-flag", TD / "vp80-00-comprehensive-001.webp", ("-info",), [("key", "i"), ("key", "i")])))
        # animations
        tests.append(("anim-full", lambda: anim_scenario(xc, "anim-full", inputs["anim_full"], seconds=4.0)))
        tests.append(("anim-full-bg", lambda: anim_scenario(xc, "anim-full-bg", inputs["anim_full"], ("-usebgcolor",), seconds=3.0)))
        tests.append(("anim-rects-finite", lambda: anim_scenario(xc, "anim-rects-finite", inputs["anim_rects"], seconds=5.5, finite=True)))
        tests.append(("anim-rects-usebgcolor", lambda: anim_scenario(xc, "anim-rects-usebgcolor", inputs["anim_rects"], ("-usebgcolor",), seconds=5.5, finite=True)))
        tests.append(("keys", lambda: keys_scenario(xc, "keys", inputs["lossy_syn"])))
        tests.append(("small-screen", lambda: small_screen_scenario("small-screen", TD / "bryce.webp")))
        tests.append(("small-screen-2", lambda: small_screen_scenario("small-screen-2", inputs["lossless_alpha_syn"], "200x150x24")))
        # vwebp_sdl
        trunc = TMP / "inputs/truncated.webp"
        trunc.write_bytes((TD / "vp80-00-comprehensive-001.webp").read_bytes()[:300])
        junk = TMP / "inputs/notwebp.txt"
        junk.write_text("hello\n")
        empty = TMP / "inputs/empty.webp"
        empty.write_bytes(b"")
        sdl_cases = {
            "sdl-lossy": [TD / "vp80-00-comprehensive-001.webp"],
            "sdl-lossless": [inputs["lossless_syn"]],
            "sdl-lossy-alpha": [TD / "lossy_alpha1.webp"],
            "sdl-lossless-alpha-noise": [inputs["lossless_alpha_syn"]],
            "sdl-lossless-alpha-td": [TD / "lossless1.webp"],
            "sdl-tiny": [TD / "small_1x13.webp", TD / "small_31x13.webp"],
            "sdl-multi": [inputs["lossy_syn"], inputs["lossy_alpha_syn"], TD / "vp80-05-sharpness-1428.webp"],
            "sdl-animated-input": [inputs["anim_full"]],
            "sdl-good-then-bad": [inputs["lossy_syn"], trunc],
            "sdl-truncated": [trunc],
            "sdl-notwebp": [junk],
            "sdl-empty": [empty],
            "sdl-missing": [TMP / "inputs/does-not-exist.webp"],
            "sdl-noargs": [],
        }
        for nm, files in sdl_cases.items():
            tests.append((nm, lambda n=nm, f=files: sdl_scenario(xc, n, f)))
        tests.append(("sdl-help", lambda: sdl_scenario(xc, "sdl-help", [], extra=["-h"])))
        tests.append(("anim-info", lambda: anim_scenario(xc, "anim-info", inputs["anim_rects"], ("-info",), seconds=5.5, finite=True)))
        tests.append(("anim-d-key", lambda: anim_d_scenario(xc, "anim-d-key", inputs["anim_rects"])))
        tests.append(("anim-d-key-full", lambda: anim_d_scenario(xc, "anim-d-key-full", inputs["anim_full"])))
        for nm, fn in tests:
            if sel(nm):
                try:
                    fn()
                except Exception as e:  # keep going, report
                    import traceback
                    traceback.print_exc()
                    record(nm, "scenario ran", False, repr(e))
        xc.close()
    finally:
        X.stop()
    ok = sum(1 for r in results if r[2])
    print(f"\n{ok} checks passed, {failures} failed")
    (TMP / "results.json").write_text(json.dumps(results))
    sys.exit(1 if failures else 0)


if __name__ == "__main__":
    main()
