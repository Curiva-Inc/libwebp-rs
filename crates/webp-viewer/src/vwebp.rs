// Port of examples/vwebp.c.
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! `vwebp`: the WebP viewer. The headless core (option parsing, file/demux/decode state machine, animation timing
//! and loop semantics, key bindings, the display callback's compositing sequence) lives here; the window is a
//! [`Gl`] implementation and an event loop supplied by the caller (see `gui` and [`run_scripted`]).
//!
//! DEVIATION: the C draws with OpenGL/GLUT. Here the same GL operations go through [`crate::gl::Gl`]; the window
//! layer rasterises them in software. Colour-profile application is the `#else` branch of the C (`WEBP_HAVE_QCMS`
//! undefined): a no-op that succeeds.

use crate::gl::Gl;
use webp::dec::buffer::{webp_free_dec_buffer, WebPDecoderConfig, MODE_RGBA};
use webp::dec::vp8::webp_get_decoder_version;
use webp::dec::webp::{webp_decode, webp_get_info, webp_init_decoder_config};
use webp::demux::demux::{
    webp_demux, webp_demux_get_frame, webp_demux_get_i, webp_get_demux_version, Demuxer,
    FormatFeature, MuxAnimBlend, MuxAnimDispose, WebPIterator, ICCP_FLAG,
};
use webp::types::VP8StatusCode;
use webp_tools::util::{get_int, read_file};
use webp_tools::{err, out, Ctx};

/// What the C asks of GLUT (`glutPostRedisplay`, `glutTimerFunc`, quitting).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    PostRedisplay,
    /// `glutTimerFunc(ms, decode_callback, what)`.
    Timer {
        ms: u32,
        what: i32,
    },
    /// `exit(0)` (or leaving the main loop).
    Quit,
}

/// The fields of `WebPIterator` the viewer keeps between callbacks (C: `kParams.curr_frame` / `prev_frame`).
#[derive(Clone, Copy, Debug, Default)]
pub struct FrameInfo {
    pub frame_num: i32,
    pub num_frames: i32,
    pub x_offset: i32,
    pub y_offset: i32,
    pub width: i32,
    pub height: i32,
    pub duration: i32,
    pub dispose_method: MuxAnimDispose,
    pub blend_method: MuxAnimBlend,
}

impl FrameInfo {
    fn from_iter(it: &WebPIterator) -> Self {
        FrameInfo {
            frame_num: it.frame_num,
            num_frames: it.num_frames,
            x_offset: it.x_offset,
            y_offset: it.y_offset,
            width: it.width,
            height: it.height,
            duration: it.duration,
            dispose_method: it.dispose_method,
            blend_method: it.blend_method,
        }
    }
}

/// Parsed command line (the part of `kParams` filled by `main`'s option loop).
pub struct Options {
    pub file_name: Option<String>,
    /// Index in `args` of the file name (C: `file_name_argv_index`, minus one because `args` has no argv[0]).
    pub file_name_arg_index: usize,
    pub config: WebPDecoderConfig,
    pub use_color_profile: bool,
    pub draw_anim_background_color: bool,
    pub print_info: bool,
}

/// C: vwebp.c:Help
pub fn help(ctx: &mut Ctx) {
    out!(
        ctx,
        "Usage: vwebp in_file [options]\n\n\
         Decodes the WebP image file and visualize it using OpenGL\n\
         Options are:\n\
         \x20 -version ..... print version number and exit\n\
         \x20 -noicc ....... don't use the icc profile if present\n\
         \x20 -nofancy ..... don't use the fancy YUV420 upscaler\n\
         \x20 -nofilter .... disable in-loop filtering\n\
         \x20 -dither <int>  dithering strength (0..100), default=50\n\
         \x20 -noalphadither disable alpha plane dithering\n\
         \x20 -usebgcolor .. display background color\n\
         \x20 -mt .......... use multi-threading\n\
         \x20 -info ........ print info\n\
         \x20 -h ........... this help message\n\
         \n\
         Keyboard shortcuts:\n\
         \x20 'c' ................ toggle use of color profile\n\
         \x20 'b' ................ toggle background color display\n\
         \x20 'i' ................ overlay file information\n\
         \x20 'd' ................ disable blending & disposal (debug)\n\
         \x20 'q' / 'Q' / ESC .... quit\n"
    );
}

/// The option loop of C `main`. `Err(code)` is the exit code of an early return (help, version, usage errors).
pub fn parse_args(ctx: &mut Ctx, args: &[String]) -> Result<Options, i32> {
    let mut config = WebPDecoderConfig::default();
    if !webp_init_decoder_config(&mut config) {
        err!(ctx, "Library version mismatch!\n");
        return Err(1);
    }
    config.options.dithering_strength = 50;
    config.options.alpha_dithering_strength = 100;
    let mut o = Options {
        file_name: None,
        file_name_arg_index: 0,
        config,
        use_color_profile: true,
        // Background color hidden by default to see transparent areas.
        draw_anim_background_color: false,
        print_info: false,
    };
    let argc = args.len() + 1;
    let mut c = 1;
    while c < argc {
        let a = args[c - 1].as_str();
        let mut parse_error = false;
        if a == "-h" || a == "-help" {
            help(ctx);
            return Err(0);
        } else if a == "-noicc" {
            o.use_color_profile = false;
        } else if a == "-nofancy" {
            o.config.options.no_fancy_upsampling = 1;
        } else if a == "-nofilter" {
            o.config.options.bypass_filtering = 1;
        } else if a == "-noalphadither" {
            o.config.options.alpha_dithering_strength = 0;
        } else if a == "-usebgcolor" {
            o.draw_anim_background_color = true;
        } else if a == "-dither" && c + 1 < argc {
            c += 1;
            o.config.options.dithering_strength = get_int(ctx, &args[c - 1], 0, &mut parse_error);
        } else if a == "-info" {
            o.print_info = true;
        } else if a == "-version" {
            let dec = webp_get_decoder_version();
            let dmux = webp_get_demux_version();
            out!(
                ctx,
                "WebP Decoder version: {}.{}.{}\nWebP Demux version: {}.{}.{}\n",
                (dec >> 16) & 0xff,
                (dec >> 8) & 0xff,
                dec & 0xff,
                (dmux >> 16) & 0xff,
                (dmux >> 8) & 0xff,
                dmux & 0xff
            );
            return Err(0);
        } else if a == "-mt" {
            o.config.options.use_threads = 1;
        } else if a == "--" {
            if c < argc - 1 {
                c += 1;
                o.file_name = Some(args[c - 1].clone());
                o.file_name_arg_index = c - 1;
            }
            break;
        } else if a.starts_with('-') {
            out!(ctx, "Unknown option '{}'\n", a);
            help(ctx);
            return Err(1);
        } else {
            o.file_name = Some(a.to_string());
            o.file_name_arg_index = c - 1;
        }

        if parse_error {
            help(ctx);
            return Err(1);
        }
        c += 1;
    }
    Ok(o)
}

/// The viewer state (C: the `kParams` struct) bound to the demuxed file.
pub struct Viewer<'a> {
    pub has_animation: bool,
    pub has_color_profile: bool,
    pub done: bool,
    pub decoding_error: bool,
    pub print_info: bool,
    pub only_deltas: bool,
    pub use_color_profile: bool,
    pub draw_anim_background_color: bool,
    pub canvas_width: i32,
    pub canvas_height: i32,
    pub loop_count: i32,
    pub bg_color: u32,
    pub file_name: String,
    pub config: WebPDecoderConfig,
    /// C: `kParams.pic != NULL` (`pic` is always `&config.output`).
    pub has_pic: bool,
    dmux: Demuxer<'a>,
    pub curr_frame: FrameInfo,
    pub prev_frame: FrameInfo,
    /// ICCP chunk payload, when the file has one and ICC handling reads it (never, without qcms: see module doc).
    pub iccp: Option<Vec<u8>>,
    pub viewport_width: i32,
    pub viewport_height: i32,
    /// Requests for the event loop, in order; drained by the loop.
    pub effects: Vec<Effect>,
}

impl<'a> Viewer<'a> {
    // C: ClearPreviousPic
    fn clear_previous_pic(&mut self) {
        if self.has_pic {
            webp_free_dec_buffer(&mut self.config.output);
        }
        self.has_pic = false;
    }

    // C: ClearPreviousFrame. Sets the previous frame to the dimensions of the canvas and has it dispose to
    // background to cause the canvas to be cleared.
    fn clear_previous_frame(&mut self) {
        let p = &mut self.prev_frame;
        p.width = self.canvas_width;
        p.height = self.canvas_height;
        p.x_offset = 0;
        p.y_offset = 0;
        p.dispose_method = MuxAnimDispose::Background;
    }

    // WebPDemuxGetFrame(dmux, n, it) reduced to the scalar fields.
    fn fetch(&self, n: i32) -> Option<FrameInfo> {
        let mut it = WebPIterator::default();
        webp_demux_get_frame(&self.dmux, n, &mut it).then(|| FrameInfo::from_iter(&it))
    }

    // C: ApplyColorProfile, `#else` branch (WEBP_HAVE_QCMS undefined).
    fn apply_color_profile(&self) -> bool {
        true
    }

    /// C: Decode. Fills the RGBA output buffer with the current frame.
    pub fn decode(&mut self, ctx: &mut Ctx) -> bool {
        self.clear_previous_pic();
        self.config.output.colorspace = MODE_RGBA;
        let mut it = WebPIterator::default();
        let status = if webp_demux_get_frame(&self.dmux, self.curr_frame.frame_num, &mut it) {
            webp_decode(it.fragment, &mut self.config)
        } else {
            VP8StatusCode::InvalidParam
        };
        let mut ok = status == VP8StatusCode::Ok;
        if !ok {
            err!(
                ctx,
                "Decoding of frame #{} failed!\n",
                self.curr_frame.frame_num
            );
        } else {
            self.has_pic = true;
            if self.use_color_profile {
                ok = self.apply_color_profile();
                if !ok {
                    err!(
                        ctx,
                        "Applying color profile to frame #{} failed!\n",
                        self.curr_frame.frame_num
                    );
                }
            }
        }
        ok
    }

    /// C: decode_callback (the GLUT timer). `what` is the opaque value passed to `Effect::Timer`.
    pub fn decode_callback(&mut self, ctx: &mut Ctx, what: i32) {
        if what == 0 && !self.done {
            // The C checks `kParams.dmux != NULL`, always true while the viewer exists.
            if let Some(next) = self.fetch(self.curr_frame.frame_num + 1) {
                self.curr_frame = next;
            } else if let Some(first) = self.fetch(1) {
                self.curr_frame = first;
                self.loop_count -= 1;
                self.done = self.loop_count == 0;
                if self.done {
                    return;
                }
                self.clear_previous_frame();
            } else {
                self.decoding_error = true;
                self.done = true;
                return;
            }
            let mut duration = self.curr_frame.duration;
            // Behavior copied from Chrome (see the C comment).
            if duration <= 10 {
                duration = 100;
            }
            if !self.decode(ctx) {
                self.decoding_error = true;
                self.done = true;
            } else {
                self.effects.push(Effect::PostRedisplay);
                self.effects.push(Effect::Timer {
                    ms: duration as u32,
                    what,
                });
            }
        }
    }

    /// C: HandleKey.
    pub fn handle_key(&mut self, ctx: &mut Ctx, key: u8) {
        // Note: rescaling the window or toggling some features during an animation generates visual artifacts.
        if key == b'q' || key == b'Q' || key == 27 {
            self.effects.push(Effect::Quit);
        } else if key == b'c' {
            if self.has_color_profile && !self.decoding_error {
                self.use_color_profile = !self.use_color_profile;
                if self.has_animation {
                    // Restart the completed animation to pickup the color profile change.
                    if self.done && self.loop_count == 0 {
                        self.loop_count =
                            webp_demux_get_i(&self.dmux, FormatFeature::LoopCount) as i32 + 1;
                        self.done = false;
                        // Start the decode loop immediately.
                        self.effects.push(Effect::Timer { ms: 0, what: 0 });
                    }
                } else {
                    self.decode(ctx);
                    self.effects.push(Effect::PostRedisplay);
                }
            }
        } else if key == b'b' {
            self.draw_anim_background_color = !self.draw_anim_background_color;
            if !self.has_animation {
                self.clear_previous_frame();
            }
            self.effects.push(Effect::PostRedisplay);
        } else if key == b'i' {
            self.print_info = !self.print_info;
            if !self.has_animation {
                self.clear_previous_frame();
            }
            self.effects.push(Effect::PostRedisplay);
        } else if key == b'd' {
            self.only_deltas = !self.only_deltas;
            self.effects.push(Effect::PostRedisplay);
        }
    }

    /// C: HandleReshape. (Note: reshape doesn't preserve aspect ratio.)
    pub fn handle_reshape(&mut self, gl: &mut dyn Gl, width: i32, height: i32) {
        gl.set_viewport(width, height);
        self.viewport_width = width;
        self.viewport_height = height;
        if !self.has_animation {
            self.clear_previous_frame();
        }
    }

    // C: GetColorf
    fn get_colorf(color: u32, shift: u32) -> f32 {
        ((color >> shift) & 0xff) as f32 / 255.0
    }

    // C: DrawCheckerBoard
    fn draw_checker_board(gl: &mut dyn Gl) {
        let square_size = 8; // must be a power of 2
        let viewport = gl.viewport(); // x, y, width, height
        let mut y = 0;
        while y < viewport[3] {
            let mut x = 0;
            while x < viewport[2] {
                let color = (128 + 64 * (((x + y) & square_size) == 0) as i32) as u8;
                gl.checker_rect(x, y, x + square_size, y + square_size, color);
                x += square_size;
            }
            y += square_size;
        }
    }

    // C: DrawBackground. Whole window cleared with clear color, checkerboard rendered on top of it.
    fn draw_background(&self, gl: &mut dyn Gl) {
        gl.clear();
        Self::draw_checker_board(gl);
        // ANIM background color rendered (blend) on top. Default is white for still images (without ANIM chunk).
        if self.draw_anim_background_color {
            let c = self.bg_color;
            gl.ndc_fill([
                Self::get_colorf(c, 16), // BGRA from spec
                Self::get_colorf(c, 8),
                Self::get_colorf(c, 0),
                Self::get_colorf(c, 24),
            ]);
        }
    }

    // C: DrawBackgroundScissored. Draw background in a scissored rectangle.
    fn draw_background_scissored(
        &self,
        gl: &mut dyn Gl,
        window_x: i32,
        window_y: i32,
        frame_w: i32,
        frame_h: i32,
    ) {
        // Only update the requested area, not the whole canvas.
        let scale = |v: i32, vp: i32, cv: i32| v.wrapping_mul(vp).checked_div(cv).unwrap_or(0);
        let window_x = scale(window_x, self.viewport_width, self.canvas_width);
        let window_y = scale(window_y, self.viewport_height, self.canvas_height);
        let frame_w = scale(frame_w, self.viewport_width, self.canvas_width);
        let frame_h = scale(frame_h, self.viewport_height, self.canvas_height);
        // glScissor() takes window coordinates (0,0 at bottom left).
        let window_y = self
            .viewport_height
            .wrapping_sub(window_y)
            .wrapping_sub(frame_h);
        gl.scissor_begin(window_x, window_y, frame_w, frame_h);
        self.draw_background(gl);
        gl.scissor_end();
    }

    /// C: HandleDisplay.
    pub fn handle_display(&mut self, gl: &mut dyn Gl) {
        if !self.has_pic {
            return;
        }
        let curr = self.curr_frame;
        let (cw, ch) = (self.canvas_width as f64, self.canvas_height as f64);
        gl.pixel_zoom(
            (1. / cw * self.viewport_width as f64) as f32,
            (-1. / ch * self.viewport_height as f64) as f32,
        );
        let xoff = (2. * curr.x_offset as f64 / cw) as f32;
        let yoff = (2. * curr.y_offset as f64 / ch) as f32;
        gl.raster_pos(-1.0f32 + xoff, 1.0f32 - yoff);
        let pic = &self.config.output;
        gl.set_row_length(pic.rgba.stride / 4);

        if self.only_deltas {
            self.draw_background(gl);
        } else {
            // The rectangle of the previous frame might be different than the current frame, so we may need to
            // DrawBackgroundScissored for both.
            let prev = self.prev_frame;
            if prev.dispose_method == MuxAnimDispose::Background {
                // Clear the previous frame rectangle.
                self.draw_background_scissored(
                    gl,
                    prev.x_offset,
                    prev.y_offset,
                    prev.width,
                    prev.height,
                );
            }
            if curr.blend_method == MuxAnimBlend::NoBlend {
                // We simulate no-blending behavior by first clearing the current frame rectangle and then
                // alpha-blending against it.
                self.draw_background_scissored(
                    gl,
                    curr.x_offset,
                    curr.y_offset,
                    curr.width,
                    curr.height,
                );
            }
        }

        self.prev_frame = curr;

        let pic = &self.config.output;
        gl.draw_pixels(pic.width, pic.height, &pic.rgba.rgba[pic.rgba.offset..]);
        if self.print_info {
            let magenta = [0.90f32, 0.0, 0.90, 1.0];
            gl.raster_pos(-0.95, 0.90);
            gl.text(magenta, &self.file_name);

            let tmp = c_snprintf32(&format!("Dimension:{} x {}", pic.width, pic.height));
            gl.raster_pos(-0.95, 0.80);
            gl.text(magenta, &tmp);
            if curr.x_offset != 0 || curr.y_offset != 0 {
                let tmp = c_snprintf32(&format!(" (offset:{},{})", curr.x_offset, curr.y_offset));
                gl.raster_pos(-0.95, 0.70);
                gl.text(magenta, &tmp);
            }
        }
        gl.present();
    }

    /// C: StartDisplay (minus the GLUT initialisation): picks the window size, creates it and draws the background.
    pub fn start_display(&self, gl: &mut dyn Gl, filename: &str) {
        let (mut width, mut height) = (self.canvas_width, self.canvas_height);
        let (screen_width, screen_height) = gl.screen_size();
        let viewername = " - WebP viewer";
        if width > screen_width || height > screen_height {
            if width > screen_width {
                height = (height.wrapping_mul(screen_width) + width - 1) / width;
                width = screen_width;
            }
            if height > screen_height {
                width = (width.wrapping_mul(screen_height) + height - 1) / height;
                height = screen_height;
            }
        }
        // char title[4096 + sizeof(viewername)]: snprintf truncates to the buffer size minus the NUL.
        let mut title = format!("{filename}{viewername}").into_bytes();
        title.truncate(4096 + viewername.len());
        gl.create_window(width, height, &String::from_utf8_lossy(&title));
        self.draw_background(gl);
    }

    /// The ICC profile bytes (none without qcms; see the module doc).
    pub fn iccp(&self) -> Option<&[u8]> {
        self.iccp.as_deref()
    }
}

// snprintf(tmp, 32, ...): at most 31 bytes.
fn c_snprintf32(s: &str) -> String {
    let b = s.as_bytes();
    String::from_utf8_lossy(&b[..b.len().min(31)]).into_owned()
}

/// What runs after the C's `glutInit`: the window/event loop. It receives the viewer and `argv[file_name_index]`.
pub type WindowFn<'f> = dyn FnMut(&mut Ctx, &mut Viewer<'_>, &str) -> i32 + 'f;

/// C: main (from the file-name check to `glutMainLoop`). `window` stands for GLUT.
pub fn main_with(ctx: &mut Ctx, args: &[String], window: &mut WindowFn<'_>) -> i32 {
    let opts = match parse_args(ctx, args) {
        Ok(o) => o,
        Err(code) => return code,
    };
    let Some(file_name) = opts.file_name.clone() else {
        out!(ctx, "missing input file!!\n");
        help(ctx);
        return 1;
    };

    let Some(data) = read_file(ctx, &file_name) else {
        return 1;
    };
    if webp_get_info(&data).is_none() {
        err!(ctx, "Input file doesn't appear to be WebP format.\n");
        return 1;
    }
    let Some(dmux) = webp_demux(&data) else {
        err!(ctx, "Could not create demuxing object!\n");
        return 1;
    };

    let canvas_width = webp_demux_get_i(&dmux, FormatFeature::CanvasWidth) as i32;
    let canvas_height = webp_demux_get_i(&dmux, FormatFeature::CanvasHeight) as i32;
    if opts.print_info {
        out!(ctx, "Canvas: {} x {}\n", canvas_width, canvas_height);
    }

    let mut v = Viewer {
        has_animation: false,
        has_color_profile: false,
        done: false,
        decoding_error: false,
        print_info: opts.print_info,
        only_deltas: false,
        use_color_profile: opts.use_color_profile,
        draw_anim_background_color: opts.draw_anim_background_color,
        canvas_width,
        canvas_height,
        loop_count: 0,
        bg_color: 0,
        file_name: file_name.clone(),
        config: opts.config,
        has_pic: false,
        dmux,
        curr_frame: FrameInfo::default(),
        prev_frame: FrameInfo::default(),
        iccp: None,
        viewport_width: 0,
        viewport_height: 0,
        effects: Vec::new(),
    };
    v.clear_previous_frame();

    v.has_color_profile = webp_demux_get_i(&v.dmux, FormatFeature::FormatFlags) & ICCP_FLAG != 0;
    if v.has_color_profile {
        // WEBP_HAVE_QCMS undefined in the C build we follow.
        err!(
            ctx,
            "Warning: color profile present, but qcms is unavailable!\n\
             Build libqcms from Mozilla or Chromium and define WEBP_HAVE_QCMS before building.\n"
        );
    }

    let Some(first) = v.fetch(1) else {
        return 1;
    };
    v.curr_frame = first;
    v.has_animation = first.num_frames > 1;
    v.loop_count = webp_demux_get_i(&v.dmux, FormatFeature::LoopCount) as i32;
    v.bg_color = webp_demux_get_i(&v.dmux, FormatFeature::BackgroundColor);
    out!(
        ctx,
        "VP8X: Found {} images in file (loop count = {})\n",
        first.num_frames,
        v.loop_count
    );

    // Decode first frame
    if !v.decode(ctx) {
        return 1;
    }

    // Position iterator to last frame. Next call to HandleDisplay will wrap over. We take this into account by
    // bumping up loop_count.
    let Some(last) = v.fetch(0) else {
        return 1;
    };
    v.curr_frame = last;
    if v.loop_count != 0 {
        v.loop_count += 1;
    }

    let shown = args[opts.file_name_arg_index].clone();
    window(ctx, &mut v, &shown)
}

/// Window-less driver of [`Viewer`] used by the tests and as the reference for event-loop implementations: a virtual
/// clock, a timer queue and a key script. Mirrors the recording `glutMainLoop` of `tests/c/GL/glut.h` line by line.
///
/// `keys` are `(step, key)` pairs injected before the timer of loop step `step`. Returns the exit code.
pub fn run_scripted(
    ctx: &mut Ctx,
    v: &mut Viewer<'_>,
    filename: &str,
    gl: &mut crate::gl::RecordingGl,
    keys: &[(usize, u8)],
) -> i32 {
    // StartDisplay
    v.start_display(gl, filename);
    let mut timers: Vec<(u64, u64, i32)> = Vec::new(); // (due, seq, what)
    let (mut now, mut seq) = (0u64, 0u64);
    let mut redisplay = false;
    if v.has_animation {
        gl.line("timer 0 0");
        timers.push((0, seq, 0));
        seq += 1;
    }
    // glutMainLoop: the window is shown, which triggers a reshape and a first display.
    let [_, _, ww, wh] = gl.viewport();
    gl.line("mainloop");
    v.handle_reshape(gl, ww, wh);
    gl.line("display");
    v.handle_display(gl);

    macro_rules! drain {
        () => {
            for e in std::mem::take(&mut v.effects) {
                match e {
                    Effect::PostRedisplay => {
                        gl.line("post_redisplay");
                        redisplay = true;
                    }
                    Effect::Timer { ms, what } => {
                        gl.line(&format!("timer {ms} {what}"));
                        timers.push((now + ms as u64, seq, what));
                        seq += 1;
                    }
                    Effect::Quit => {
                        gl.line("quit");
                        return 0;
                    }
                }
            }
            if redisplay {
                redisplay = false;
                gl.line("display");
                v.handle_display(gl);
            }
        };
    }
    let last_key = keys.iter().map(|k| k.0).max();
    for step in 0..100usize {
        for &(at, key) in keys {
            if at == step {
                gl.line(&format!("key {key}"));
                v.handle_key(ctx, key);
                drain!();
            }
        }
        if timers.is_empty() {
            if last_key.is_none_or(|k| step >= k) {
                break;
            }
            continue;
        }
        let i = (0..timers.len())
            .min_by_key(|&i| (timers[i].0, timers[i].1))
            .unwrap_or(0);
        let (due, _, what) = timers.remove(i);
        now = due;
        gl.line(&format!("fire {now}"));
        v.decode_callback(ctx, what);
        drain!();
    }
    gl.line("loop end");
    0
}

/// `vwebp` without a window layer compiled in: everything up to `glutInit` runs, then this reports the missing
/// window support (the C reports `OpenGL support not enabled` when built without GL).
pub fn main_headless(ctx: &mut Ctx, args: &[String], program: &str) -> i32 {
    main_with(ctx, args, &mut |ctx, _v, _name| {
        err!(ctx, "OpenGL support not enabled in {}.\n", program);
        1
    })
}
