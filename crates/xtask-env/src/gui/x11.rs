//! A small X11 test driver on the pure-Rust `x11rb` protocol client: starts Xvfb, finds windows by title, sends
//! keys with the XTEST extension, resizes windows and captures their pixels with GetImage. Test infrastructure
//! only.

use super::img::Img;
use crate::common::{wait_timeout, Res};
use std::collections::HashSet;
use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{
    AtomEnum, ClientMessageEvent, ConfigureWindowAux, ConnectionExt, EventMask, ImageFormat, MapState, Window, KEY_PRESS_EVENT, KEY_RELEASE_EVENT,
    MOTION_NOTIFY_EVENT,
};
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;

/// A running Xvfb on a free display.
pub struct Xvfb {
    child: Child,
    pub display_name: String,
}

impl Xvfb {
    /// Starts `Xvfb` with one screen of `size` ("WxHxD"); the display number comes back through `-displayfd`.
    pub fn start(size: &str) -> Res<Xvfb> {
        // `-displayfd 1`: Xvfb writes the display number and a newline to its stdout, which is a pipe here.
        let mut child = Command::new("Xvfb")
            .args(["-displayfd", "1", "-screen", "0", size, "-nolisten", "tcp"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("cannot run Xvfb: {e}"))?;
        let mut so = child.stdout.take().unwrap();
        let mut buf = Vec::new();
        let mut byte = [0u8; 1];
        while !buf.ends_with(b"\n") {
            match so.read(&mut byte) {
                Ok(1) => buf.push(byte[0]),
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err("Xvfb died".into());
                }
            }
        }
        Ok(Xvfb { child, display_name: format!(":{}", String::from_utf8_lossy(&buf).trim()) })
    }

    /// SIGTERM (so Xvfb removes its socket and lock files), then wait up to 10 s.
    pub fn stop(&mut self) {
        let _ = Command::new("kill").args(["-TERM", &self.child.id().to_string()]).status();
        if wait_timeout(&mut self.child, Duration::from_secs(10)).is_none() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

impl Drop for Xvfb {
    fn drop(&mut self) {
        if matches!(self.child.try_wait(), Ok(None)) {
            self.stop();
        }
    }
}

/// X keysym of a key name: a single ASCII character, `Escape` or `Shift_L`.
pub fn keysym_of(name: &str) -> Option<u32> {
    match name {
        "Escape" => Some(0xff1b),
        "Shift_L" => Some(0xffe1),
        s if s.len() == 1 && s.is_ascii() => Some(s.as_bytes()[0] as u32),
        _ => None,
    }
}

/// The keycode for `keysym` in a keyboard mapping: lowest column first, then lowest keycode (what python-xlib did).
pub fn keycode_for(keysym: u32, min_keycode: u8, per_keycode: usize, keysyms: &[u32]) -> Option<u8> {
    if per_keycode == 0 {
        return None;
    }
    let n = keysyms.len() / per_keycode;
    for col in 0..per_keycode {
        for i in 0..n {
            if keysyms[i * per_keycode + col] == keysym {
                return Some(min_keycode + i as u8);
            }
        }
    }
    None
}

/// Converts GetImage ZPixmap data (32 bits per pixel, B G R X) to RGB.
pub fn bgrx_to_rgb(w: usize, h: usize, data: &[u8]) -> Img {
    let mut out = Vec::with_capacity(w * h * 3);
    for p in data[..w * h * 4].as_chunks::<4>().0 {
        out.extend_from_slice(&[p[2], p[1], p[0]]);
    }
    Img::new(w, h, out)
}

/// The visible part of a window of geometry (x, y, w, h) on a screen: (x0, y0, w, h), clipped at the top-left.
pub fn clip_to_screen(x: i32, y: i32, w: i32, h: i32) -> (i32, i32, i32, i32) {
    let (x0, y0) = (x.max(0), y.max(0));
    (x0, y0, w - (x0 - x), h - (y0 - y))
}

pub struct XClient {
    conn: RustConnection,
    pub display_name: String,
    root: Window,
    pub screen_size: (u16, u16),
    keymap: (u8, usize, Vec<u32>),
}

fn e<T: std::fmt::Display>(what: &str) -> impl FnOnce(T) -> String + '_ {
    move |x| format!("{what}: {x}")
}

impl XClient {
    pub fn connect(display_name: &str) -> Res<XClient> {
        let (conn, screen_num) = RustConnection::connect(Some(display_name)).map_err(e("X connect"))?;
        let setup = conn.setup();
        let screen = &setup.roots[screen_num];
        if setup.image_byte_order != x11rb::protocol::xproto::ImageOrder::LSB_FIRST {
            return Err("X server image byte order is not LSB first".into());
        }
        let fmt = setup.pixmap_formats.iter().find(|f| f.depth == screen.root_depth).ok_or("no pixmap format for the root depth")?;
        if fmt.bits_per_pixel != 32 {
            return Err(format!("unsupported pixmap format: {} bits per pixel", fmt.bits_per_pixel));
        }
        let (root, screen_size) = (screen.root, (screen.width_in_pixels, screen.height_in_pixels));
        let (min, max) = (setup.min_keycode, setup.max_keycode);
        let km = conn.get_keyboard_mapping(min, max - min + 1).map_err(e("keymap"))?.reply().map_err(e("keymap"))?;
        let keymap = (min, km.keysyms_per_keycode as usize, km.keysyms);
        Ok(XClient { conn, display_name: display_name.to_string(), root, screen_size, keymap })
    }

    fn sync(&self) -> Res<()> {
        self.conn.get_input_focus().map_err(e("sync"))?.reply().map_err(e("sync"))?;
        Ok(())
    }

    pub fn window_name(&self, win: Window) -> Option<String> {
        let r = self.conn.get_property(false, win, AtomEnum::WM_NAME, AtomEnum::ANY, 0, 1024).ok()?.reply().ok()?;
        if r.value.is_empty() {
            None
        } else {
            Some(String::from_utf8_lossy(&r.value).to_string())
        }
    }

    fn is_viewable(&self, win: Window) -> bool {
        self.conn.get_window_attributes(win).ok().and_then(|c| c.reply().ok()).is_some_and(|a| a.map_state == MapState::VIEWABLE)
    }

    pub fn viewable_windows(&self) -> Vec<Window> {
        let Some(tree) = self.conn.query_tree(self.root).ok().and_then(|c| c.reply().ok()) else { return Vec::new() };
        tree.children.into_iter().filter(|&c| self.is_viewable(c)).collect()
    }

    /// A viewable top-level window whose title contains `title_part`.
    pub fn find_window(&self, title_part: &str, timeout: Duration) -> Option<Window> {
        let end = Instant::now() + timeout;
        while Instant::now() < end {
            for c in self.viewable_windows() {
                if self.window_name(c).is_some_and(|n| n.contains(title_part)) {
                    return Some(c);
                }
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        None
    }

    /// A viewable top-level window that is not among `known`.
    pub fn wait_new_window(&self, known: &HashSet<Window>, timeout: Duration) -> Option<Window> {
        let end = Instant::now() + timeout;
        while Instant::now() < end {
            if let Some(w) = self.viewable_windows().into_iter().find(|w| !known.contains(w)) {
                return Some(w);
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        None
    }

    /// True once `win` is destroyed. X reuses the ids of destroyed windows, so a window with the same id but another
    /// title (the next file's window) counts as gone too.
    pub fn wait_gone(&self, win: Window, timeout: Duration) -> bool {
        let name = self.window_name(win);
        let end = Instant::now() + timeout;
        while Instant::now() < end {
            let cur = self.viewable_windows().into_iter().find(|&w| w == win);
            match cur {
                None => return true,
                Some(w) if self.window_name(w) != name => return true,
                _ => {}
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        false
    }

    /// What a window manager does for the close button: WM_DELETE_WINDOW.
    pub fn delete_window(&self, win: Window) -> Res<()> {
        let wm_protocols = self.conn.intern_atom(false, b"WM_PROTOCOLS").map_err(e("atom"))?.reply().map_err(e("atom"))?.atom;
        let wm_delete = self.conn.intern_atom(false, b"WM_DELETE_WINDOW").map_err(e("atom"))?.reply().map_err(e("atom"))?.atom;
        let ev = ClientMessageEvent::new(32, win, wm_protocols, [wm_delete, 0, 0, 0, 0]);
        self.conn.send_event(false, win, EventMask::NO_EVENT, ev).map_err(e("send_event"))?;
        self.sync()
    }

    fn geometry(&self, win: Window) -> Res<(i32, i32, i32, i32)> {
        let g = self.conn.get_geometry(win).map_err(e("geometry"))?.reply().map_err(e("geometry"))?;
        Ok((g.x as i32, g.y as i32, g.width as i32, g.height as i32))
    }

    fn get_image(&self, drawable: Window, x: i32, y: i32, w: i32, h: i32) -> Res<Img> {
        let r = self
            .conn
            .get_image(ImageFormat::Z_PIXMAP, drawable, x as i16, y as i16, w as u16, h as u16, 0xFFFF_FFFF)
            .map_err(e("GetImage"))?
            .reply()
            .map_err(e("GetImage"))?;
        if r.data.len() < (w * h * 4) as usize {
            return Err(format!("GetImage returned {} bytes for {w}x{h}", r.data.len()));
        }
        Ok(bgrx_to_rgb(w as usize, h as usize, &r.data))
    }

    /// The pixels of a window.
    pub fn capture(&self, win: Window) -> Res<Img> {
        let (_, _, w, h) = self.geometry(win)?;
        self.get_image(win, 0, 0, w, h)
    }

    /// The part of the window that is on the screen, read from the root window (GLX windows cannot be read with
    /// GetImage). freeglut places a window at (-1,-1) when no window manager does, so the first row and column are
    /// off-screen: the result is the window minus those, i.e. frame[1:, 1:].
    pub fn capture_root_rect(&self, win: Window) -> Res<Img> {
        let (gx, gy, gw, gh) = self.geometry(win)?;
        let (x0, y0, w, h) = clip_to_screen(gx, gy, gw, gh);
        self.get_image(self.root, x0, y0, w, h)
    }

    pub fn move_pointer_into(&self, win: Window) -> Res<()> {
        let (x, y, w, h) = self.geometry(win)?;
        self.conn
            .xtest_fake_input(MOTION_NOTIFY_EVENT, 0, 0, self.root, (x + w / 2) as i16, (y + h / 2) as i16, 0)
            .map_err(e("fake_input"))?;
        self.sync()
    }

    fn keycode(&self, name: &str) -> Res<u8> {
        let ks = keysym_of(name).ok_or_else(|| format!("unknown key {name}"))?;
        keycode_for(ks, self.keymap.0, self.keymap.1, &self.keymap.2).ok_or_else(|| format!("no keycode for {name}"))
    }

    /// Presses and releases a key over the window (the pointer is moved into it first), holding it for `hold`.
    pub fn key(&self, win: Window, keysym_name: &str, hold: Duration, shift: bool) -> Res<()> {
        self.move_pointer_into(win)?;
        let code = self.keycode(keysym_name)?;
        let sc = self.keycode("Shift_L")?;
        let fake = |t: u8, d: u8| self.conn.xtest_fake_input(t, d, 0, self.root, 0, 0, 0).map(|_| ()).map_err(e("fake_input"));
        if shift {
            fake(KEY_PRESS_EVENT, sc)?;
        }
        fake(KEY_PRESS_EVENT, code)?;
        self.sync()?;
        std::thread::sleep(hold);
        fake(KEY_RELEASE_EVENT, code)?;
        if shift {
            fake(KEY_RELEASE_EVENT, sc)?;
        }
        self.sync()
    }

    pub fn resize(&self, win: Window, w: u32, h: u32) -> Res<()> {
        self.conn.configure_window(win, &ConfigureWindowAux::new().width(w).height(h)).map_err(e("configure"))?;
        self.sync()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keysyms() {
        assert_eq!(keysym_of("i"), Some(0x69));
        assert_eq!(keysym_of("Q"), Some(0x51));
        assert_eq!(keysym_of("Escape"), Some(0xff1b));
        assert_eq!(keysym_of("Shift_L"), Some(0xffe1));
        assert_eq!(keysym_of("F13"), None);
    }

    #[test]
    fn keycode_lookup_prefers_low_columns_then_low_keycodes() {
        // 2 columns per keycode, keycodes 8..=11: (a,A) (b,a) (c,C) (a,x)
        let (a, b, c, up_a, x) = (0x61, 0x62, 0x63, 0x41, 0x78);
        let map = [a, up_a, b, a, c, 0x43, a, x];
        assert_eq!(keycode_for(a, 8, 2, &map), Some(8), "column 0 of the lowest keycode");
        assert_eq!(keycode_for(up_a, 8, 2, &map), Some(8));
        assert_eq!(keycode_for(x, 8, 2, &map), Some(11));
        assert_eq!(keycode_for(0x7a, 8, 2, &map), None);
        // column 0 beats a lower keycode's column 1
        let map2 = [0x30, a, a, 0x31];
        assert_eq!(keycode_for(a, 8, 2, &map2), Some(9));
    }

    #[test]
    fn pixel_conversion_and_clipping() {
        let im = bgrx_to_rgb(2, 1, &[1, 2, 3, 0, 4, 5, 6, 0]);
        assert_eq!(im.data, [3, 2, 1, 6, 5, 4]);
        assert_eq!(clip_to_screen(-1, -1, 300, 200), (0, 0, 299, 199));
        assert_eq!(clip_to_screen(10, 20, 300, 200), (10, 20, 300, 200));
    }
}
