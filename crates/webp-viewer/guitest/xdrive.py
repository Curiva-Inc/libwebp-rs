"""Tiny X11 test driver (python-xlib, pure Python): starts Xvfb, finds a window by title, sends keys with the XTEST
extension, resizes windows and captures their pixels with XGetImage. Test infrastructure only."""
import os
import subprocess
import sys
import time

import numpy as np
from Xlib import X, XK, display
from Xlib.ext import xtest


class Xvfb:
    def __init__(self, workdir, size="1920x1080x24"):
        r, w = os.pipe()
        self.proc = subprocess.Popen(
            ["Xvfb", "-displayfd", str(w), "-screen", "0", size, "-nolisten", "tcp"],
            pass_fds=(w,), stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        os.close(w)
        buf = b""
        while not buf.endswith(b"\n"):
            chunk = os.read(r, 16)
            if not chunk:
                raise RuntimeError("Xvfb died")
            buf += chunk
        os.close(r)
        self.display_name = ":" + buf.decode().strip()

    def stop(self):
        self.proc.terminate()
        self.proc.wait(timeout=10)


class XClient:
    def __init__(self, display_name):
        self.display_name = display_name
        self.d = display.Display(display_name)
        self.root = self.d.screen().root
        self.screen_size = (self.d.screen().width_in_pixels, self.d.screen().height_in_pixels)

    def find_window(self, title_part, timeout=10.0):
        end = time.time() + timeout
        while time.time() < end:
            for c in self.root.query_tree().children:
                try:
                    name = c.get_wm_name()
                    if name and title_part in name and c.get_attributes().map_state == X.IsViewable:
                        return c
                except Exception:
                    pass
            time.sleep(0.02)
        return None

    def viewable_windows(self):
        out = []
        for c in self.root.query_tree().children:
            try:
                if c.get_attributes().map_state == X.IsViewable:
                    out.append(c)
            except Exception:
                pass
        return out

    def wait_new_window(self, known_ids, timeout=10.0):  # ids of windows that are already open
        end = time.time() + timeout
        while time.time() < end:
            for c in self.viewable_windows():
                if c.id not in known_ids:
                    return c
            time.sleep(0.02)
        return None

    def wait_gone(self, win, timeout=5.0):
        """True once `win` is destroyed. X reuses the ids of destroyed windows, so a window with the same id but
        another title (the next file's window) counts as gone too."""
        name = win.get_wm_name()
        end = time.time() + timeout
        while time.time() < end:
            cur = [w for w in self.viewable_windows() if w.id == win.id]
            if not cur or cur[0].get_wm_name() != name:
                return True
            time.sleep(0.02)
        return False

    def delete_window(self, win):
        """What a window manager does for the close button: WM_DELETE_WINDOW."""
        from Xlib.protocol import event
        wm_protocols = self.d.intern_atom("WM_PROTOCOLS")
        wm_delete = self.d.intern_atom("WM_DELETE_WINDOW")
        ev = event.ClientMessage(window=win, client_type=wm_protocols, data=(32, [wm_delete, X.CurrentTime, 0, 0, 0]))
        win.send_event(ev, event_mask=0)
        self.d.sync()

    def capture(self, win):
        g = win.get_geometry()
        img = win.get_image(0, 0, g.width, g.height, X.ZPixmap, 0xFFFFFFFF)
        a = np.frombuffer(img.data, dtype=np.uint8).reshape(g.height, g.width, 4)
        return a[:, :, 2::-1].copy()  # BGRX -> RGB

    def capture_root_rect(self, win):
        """The part of the window that is on the screen, read from the root window (GLX windows cannot be read with
        GetImage). freeglut places a window at (-1,-1) when no window manager does, so the first row and column are
        off-screen: the result is the window minus those, i.e. frame[1:, 1:]."""
        g = win.get_geometry()
        x0, y0 = max(g.x, 0), max(g.y, 0)
        w, h = g.width - (x0 - g.x), g.height - (y0 - g.y)
        img = self.root.get_image(x0, y0, w, h, X.ZPixmap, 0xFFFFFFFF)
        a = np.frombuffer(img.data, dtype=np.uint8).reshape(h, w, 4)
        return a[:, :, 2::-1].copy()

    def move_pointer_into(self, win):
        g = win.get_geometry()
        xtest.fake_input(self.d, X.MotionNotify, 0, X.CurrentTime, self.root, g.x + g.width // 2, g.y + g.height // 2)
        self.d.sync()

    def key(self, win, keysym_name, hold=0.08, shift=False):
        self.move_pointer_into(win)
        ks = XK.string_to_keysym(keysym_name)
        code = self.d.keysym_to_keycode(ks)
        assert code, keysym_name
        sc = self.d.keysym_to_keycode(XK.string_to_keysym("Shift_L"))
        if shift:
            xtest.fake_input(self.d, X.KeyPress, sc)
        xtest.fake_input(self.d, X.KeyPress, code)
        self.d.sync()
        time.sleep(hold)
        xtest.fake_input(self.d, X.KeyRelease, code)
        if shift:
            xtest.fake_input(self.d, X.KeyRelease, sc)
        self.d.sync()

    def resize(self, win, w, h):
        win.configure(width=w, height=h)
        self.d.sync()

    def close(self):
        self.d.close()


def read_ppm(path):
    with open(path, "rb") as f:
        assert f.readline().strip() == b"P6"
        w, h = map(int, f.readline().split())
        assert f.readline().strip() == b"255"
        return np.frombuffer(f.read(), dtype=np.uint8).reshape(h, w, 3)


def read_bmp(path):
    """Uncompressed 24/32-bit BMP as written by SDL_SaveBMP; returns RGB (top row first)."""
    b = open(path, "rb").read()
    off = int.from_bytes(b[10:14], "little")
    w = int.from_bytes(b[18:22], "little", signed=True)
    h = int.from_bytes(b[22:26], "little", signed=True)
    bpp = int.from_bytes(b[28:30], "little")
    comp = int.from_bytes(b[30:34], "little")
    assert comp in (0, 3), comp
    bytespp = bpp // 8
    stride = (w * bytespp + 3) & ~3
    a = np.frombuffer(b, dtype=np.uint8, offset=off, count=stride * abs(h)).reshape(abs(h), stride)[:, : w * bytespp]
    a = a.reshape(abs(h), w, bytespp)
    rgb = a[:, :, 2::-1].copy()
    return rgb[::-1] if h > 0 else rgb


def diff_stats(a, b):
    """('exact',) or ('size', ...) or ('diff', n_pixels, max_abs_channel_diff)."""
    if a.shape != b.shape:
        return ("size", a.shape, b.shape)
    d = np.abs(a.astype(int) - b.astype(int))
    n = int((d.max(axis=2) > 0).sum())
    return ("exact",) if n == 0 else ("diff", n, int(d.max()))
