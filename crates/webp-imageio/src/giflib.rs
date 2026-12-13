// Port of giflib 5.2.2 (dgif_lib.c, gifalloc.c, gif_err.c): the GIF reader that libwebp's examples link against.
// giflib: Copyright (c) 1997 Eric S. Raymond, MIT license (see LICENSE.giflib); libwebp glue: Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! A faithful port of the decoding half of giflib 5.2.2, which `gif2webp`, `anim_util` and `anim_diff` use.
//! It reproduces giflib's accept/reject behaviour: the error codes, the LZW decompressor (including its handling of
//! defective code streams), `DGifSlurp`, short reads, bad code sizes and the extension-block bookkeeping.
//!
//! DEVIATION: input comes from a byte buffer owned by the [`GifFileType`] (C: a `FILE*` or a user read callback);
//! both give the same short-read semantics (a read returns at most the bytes left). Extension and code blocks are
//! returned as owned "Pascal strings" (`[len, bytes...]`, C: a pointer into `Private->Buf`).

// ---- gif_lib.h constants.
pub const GIF_ERROR: i32 = 0;
pub const GIF_OK: i32 = 1;

pub const GIF_STAMP: &[u8; 6] = b"GIFVER";
pub const GIF_STAMP_LEN: usize = 6;
pub const GIF_VERSION_POS: usize = 3;
pub const GIF87_STAMP: &[u8; 6] = b"GIF87a";
pub const GIF89_STAMP: &[u8; 6] = b"GIF89a";

pub const CONTINUE_EXT_FUNC_CODE: i32 = 0x00;
pub const COMMENT_EXT_FUNC_CODE: i32 = 0xfe;
pub const GRAPHICS_EXT_FUNC_CODE: i32 = 0xf9;
pub const PLAINTEXT_EXT_FUNC_CODE: i32 = 0x01;
pub const APPLICATION_EXT_FUNC_CODE: i32 = 0xff;

pub const DISPOSAL_UNSPECIFIED: i32 = 0;
pub const DISPOSE_DO_NOT: i32 = 1;
pub const DISPOSE_BACKGROUND: i32 = 2;
pub const DISPOSE_PREVIOUS: i32 = 3;
pub const NO_TRANSPARENT_COLOR: i32 = -1;

pub const D_GIF_SUCCEEDED: i32 = 0;
pub const D_GIF_ERR_OPEN_FAILED: i32 = 101;
pub const D_GIF_ERR_READ_FAILED: i32 = 102;
pub const D_GIF_ERR_NOT_GIF_FILE: i32 = 103;
pub const D_GIF_ERR_NO_SCRN_DSCR: i32 = 104;
pub const D_GIF_ERR_NO_IMAG_DSCR: i32 = 105;
pub const D_GIF_ERR_NO_COLOR_MAP: i32 = 106;
pub const D_GIF_ERR_WRONG_RECORD: i32 = 107;
pub const D_GIF_ERR_DATA_TOO_BIG: i32 = 108;
pub const D_GIF_ERR_NOT_ENOUGH_MEM: i32 = 109;
pub const D_GIF_ERR_CLOSE_FAILED: i32 = 110;
pub const D_GIF_ERR_NOT_READABLE: i32 = 111;
pub const D_GIF_ERR_IMAGE_DEFECT: i32 = 112;
pub const D_GIF_ERR_EOF_TOO_SOON: i32 = 113;

// gif_lib_private.h
const DESCRIPTOR_INTRODUCER: u8 = 0x2c;
const EXTENSION_INTRODUCER: u8 = 0x21;
const TERMINATOR_INTRODUCER: u8 = 0x3b;
const LZ_MAX_CODE: i32 = 4095;
const LZ_BITS: i32 = 12;
const NO_SUCH_CODE: i32 = 4098;

/// C: `GifRecordType`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GifRecordType {
    Undefined,
    ScreenDesc,
    ImageDesc,
    Extension,
    Terminate,
}

/// C: `GifColorType`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GifColorType {
    pub red: u8,
    pub green: u8,
    pub blue: u8,
}

/// C: `ColorMapObject`. `color_count` is always a power of two (`1 << bits_per_pixel`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ColorMapObject {
    pub color_count: i32,
    pub bits_per_pixel: i32,
    pub sort_flag: bool,
    pub colors: Vec<GifColorType>,
}

/// C: `GifImageDesc`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GifImageDesc {
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
    pub interlace: bool,
    pub color_map: Option<ColorMapObject>,
}

/// C: `ExtensionBlock` (`ByteCount` is `bytes.len()`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExtensionBlock {
    pub function: i32,
    pub bytes: Vec<u8>,
}

/// C: `SavedImage`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SavedImage {
    pub image_desc: GifImageDesc,
    pub raster_bits: Vec<u8>,
    pub extension_blocks: Vec<ExtensionBlock>,
}

/// C: `GraphicsControlBlock`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GraphicsControlBlock {
    pub disposal_mode: i32,
    pub user_input_flag: bool,
    pub delay_time: i32,
    pub transparent_color: i32,
}

// C: GifFilePrivateType (the decoder state).
struct Private {
    bits_per_pixel: i32,
    clear_code: i32,
    eof_code: i32,
    running_code: i32,
    running_bits: i32,
    max_code1: i32,
    last_code: i32,
    stack_ptr: i32,
    crnt_shift_state: i32,
    crnt_shift_dword: u64,
    pixel_count: u64,
    buf: [u8; 256],
    stack: Vec<u8>,
    suffix: Vec<u8>,
    prefix: Vec<i32>,
    gif89: bool,
}

impl Private {
    fn new() -> Self {
        Private {
            bits_per_pixel: 0,
            clear_code: 0,
            eof_code: 0,
            running_code: 0,
            running_bits: 0,
            max_code1: 0,
            last_code: 0,
            stack_ptr: 0,
            crnt_shift_state: 0,
            crnt_shift_dword: 0,
            pixel_count: 0,
            buf: [0; 256],
            // C: Stack has LZ_MAX_CODE entries; one extra slot keeps every index in range.
            stack: vec![0; LZ_MAX_CODE as usize + 1],
            suffix: vec![0; LZ_MAX_CODE as usize + 1],
            prefix: vec![0; LZ_MAX_CODE as usize + 1],
            gif89: false,
        }
    }
}

/// C: `GifFileType` (a GIF open for reading).
pub struct GifFileType {
    pub swidth: i32,
    pub sheight: i32,
    pub scolor_resolution: i32,
    pub sbackground_color: i32,
    pub aspect_byte: u8,
    pub scolor_map: Option<ColorMapObject>,
    pub image_count: i32,
    pub image: GifImageDesc,
    pub saved_images: Vec<SavedImage>,
    pub extension_blocks: Vec<ExtensionBlock>,
    pub error: i32,
    data: Vec<u8>,
    pos: usize,
    private: Private,
}

// C: gif_err.c:GifErrorString. `None` is the C NULL.
pub fn gif_error_string(error_code: i32) -> Option<&'static str> {
    Some(match error_code {
        1 | 101 => "Failed to open given file",
        2 => "Failed to write to given file",
        3 => "Screen descriptor has already been set",
        4 => "Image descriptor is still active",
        5 | D_GIF_ERR_NO_COLOR_MAP => "Neither global nor local color map",
        6 | D_GIF_ERR_DATA_TOO_BIG => "Number of pixels bigger than width * height",
        7 | D_GIF_ERR_NOT_ENOUGH_MEM => "Failed to allocate required memory",
        8 => "Write failed (disk full?)",
        9 | D_GIF_ERR_CLOSE_FAILED => "Failed to close given file",
        10 => "Given file was not opened for write",
        D_GIF_ERR_READ_FAILED => "Failed to read from given file",
        D_GIF_ERR_NOT_GIF_FILE => "Data is not in GIF format",
        D_GIF_ERR_NO_SCRN_DSCR => "No screen descriptor detected",
        D_GIF_ERR_NO_IMAG_DSCR => "No Image Descriptor detected",
        D_GIF_ERR_WRONG_RECORD => "Wrong record type detected",
        D_GIF_ERR_NOT_READABLE => "Given file was not opened for read",
        D_GIF_ERR_IMAGE_DEFECT => "Image is defective, decoding aborted",
        D_GIF_ERR_EOF_TOO_SOON => "Image EOF detected before image complete",
        _ => return None,
    })
}

// C: gifalloc.c:GifBitSize
fn gif_bit_size(n: i32) -> i32 {
    let mut i = 1;
    while i <= 8 {
        if (1 << i) >= n {
            break;
        }
        i += 1;
    }
    i
}

// C: gifalloc.c:GifMakeMapObject (`color_map` supplies the initial colours when given).
fn gif_make_map_object(
    color_count: i32,
    color_map: Option<&[GifColorType]>,
) -> Option<ColorMapObject> {
    if color_count != (1 << gif_bit_size(color_count)) {
        return None;
    }
    let mut colors = vec![GifColorType::default(); color_count as usize];
    if let Some(m) = color_map {
        colors.copy_from_slice(&m[..color_count as usize]);
    }
    Some(ColorMapObject {
        color_count,
        bits_per_pixel: gif_bit_size(color_count),
        sort_flag: false,
        colors,
    })
}

// C: dgif_lib.c:DGifDecompressLine's code masks.
const CODE_MASKS: [u32; 13] = [
    0x0000, 0x0001, 0x0003, 0x0007, 0x000f, 0x001f, 0x003f, 0x007f, 0x00ff, 0x01ff, 0x03ff, 0x07ff,
    0x0fff,
];

// C: dgif_lib.c:DGifOpenFileName. The whole file is read up front; a directory opens but fails to read.
pub fn dgif_open_file_name(file_name: &str, error: &mut i32) -> Option<GifFileType> {
    let Ok(mut f) = std::fs::File::open(file_name) else {
        *error = D_GIF_ERR_OPEN_FAILED;
        return None;
    };
    let mut data = Vec::new();
    if std::io::Read::read_to_end(&mut f, &mut data).is_err() {
        // fread() failing (e.g. EISDIR) reads zero bytes: the stamp read comes up short.
        data.clear();
    }
    dgif_open_file_handle(data, error)
}

/// C: dgif_lib.c:DGifOpenFileHandle, with the file contents (`data`) in place of the descriptor.
/// Unlike [`dgif_open`], a failing screen descriptor does not set `*error`.
pub fn dgif_open_file_handle(data: Vec<u8>, error: &mut i32) -> Option<GifFileType> {
    open_common(data, error, false)
}

/// C: dgif_lib.c:DGifOpen (user input function: here, a memory buffer).
pub fn dgif_open(data: Vec<u8>, error: &mut i32) -> Option<GifFileType> {
    open_common(data, error, true)
}

fn open_common(data: Vec<u8>, error: &mut i32, from_callback: bool) -> Option<GifFileType> {
    let mut gif = GifFileType {
        swidth: 0,
        sheight: 0,
        scolor_resolution: 0,
        sbackground_color: 0,
        aspect_byte: 0,
        scolor_map: None,
        image_count: 0,
        image: GifImageDesc::default(),
        saved_images: Vec::new(),
        extension_blocks: Vec::new(),
        error: 0,
        data,
        pos: 0,
        private: Private::new(),
    };
    let mut buf = [0u8; GIF_STAMP_LEN];
    if gif.internal_read(&mut buf) != GIF_STAMP_LEN {
        *error = D_GIF_ERR_READ_FAILED;
        return None;
    }
    if buf[..GIF_VERSION_POS] != GIF_STAMP[..GIF_VERSION_POS] {
        *error = D_GIF_ERR_NOT_GIF_FILE;
        return None;
    }
    if gif.dgif_get_screen_desc() == GIF_ERROR {
        if from_callback {
            *error = D_GIF_ERR_NO_SCRN_DSCR;
        }
        return None;
    }
    gif.error = 0;
    gif.private.gif89 = buf[GIF_VERSION_POS + 1] == b'9';
    Some(gif)
}

impl GifFileType {
    // C: InternalRead. Returns the number of bytes read (short at the end of the data).
    fn internal_read(&mut self, dst: &mut [u8]) -> usize {
        let n = dst.len().min(self.data.len() - self.pos);
        dst[..n].copy_from_slice(&self.data[self.pos..self.pos + n]);
        self.pos += n;
        n
    }

    // C: DGifGetWord
    fn dgif_get_word(&mut self, word: &mut i32) -> i32 {
        let mut c = [0u8; 2];
        if self.internal_read(&mut c) != 2 {
            self.error = D_GIF_ERR_READ_FAILED;
            return GIF_ERROR;
        }
        *word = c[0] as i32 | ((c[1] as i32) << 8);
        GIF_OK
    }

    /// C: DGifGetScreenDesc.
    pub fn dgif_get_screen_desc(&mut self) -> i32 {
        let (mut w, mut h) = (0, 0);
        if self.dgif_get_word(&mut w) == GIF_ERROR {
            return GIF_ERROR;
        }
        self.swidth = w;
        if self.dgif_get_word(&mut h) == GIF_ERROR {
            return GIF_ERROR;
        }
        self.sheight = h;
        let mut buf = [0u8; 3];
        if self.internal_read(&mut buf) != 3 {
            self.error = D_GIF_ERR_READ_FAILED;
            self.scolor_map = None;
            return GIF_ERROR;
        }
        self.scolor_resolution = (((buf[0] & 0x70) as i32 + 1) >> 4) + 1;
        let sort_flag = (buf[0] & 0x08) != 0;
        let bits_per_pixel = (buf[0] & 0x07) as i32 + 1;
        self.sbackground_color = buf[1] as i32;
        self.aspect_byte = buf[2];
        if buf[0] & 0x80 != 0 {
            let Some(mut cm) = gif_make_map_object(1 << bits_per_pixel, None) else {
                self.error = D_GIF_ERR_NOT_ENOUGH_MEM;
                return GIF_ERROR;
            };
            cm.sort_flag = sort_flag;
            for i in 0..cm.color_count as usize {
                let mut b = [0u8; 3];
                if self.internal_read(&mut b) != 3 {
                    self.scolor_map = None;
                    self.error = D_GIF_ERR_READ_FAILED;
                    return GIF_ERROR;
                }
                cm.colors[i] = GifColorType {
                    red: b[0],
                    green: b[1],
                    blue: b[2],
                };
            }
            self.scolor_map = Some(cm);
        } else {
            self.scolor_map = None;
        }
        GIF_OK
    }

    /// C: DGifGetGifVersion.
    pub fn dgif_get_gif_version(&self) -> &'static str {
        if self.private.gif89 {
            "GIF89a"
        } else {
            "GIF87a"
        }
    }

    /// C: DGifGetRecordType.
    pub fn dgif_get_record_type(&mut self, ty: &mut GifRecordType) -> i32 {
        let mut b = [0u8; 1];
        if self.internal_read(&mut b) != 1 {
            self.error = D_GIF_ERR_READ_FAILED;
            return GIF_ERROR;
        }
        match b[0] {
            DESCRIPTOR_INTRODUCER => *ty = GifRecordType::ImageDesc,
            EXTENSION_INTRODUCER => *ty = GifRecordType::Extension,
            TERMINATOR_INTRODUCER => *ty = GifRecordType::Terminate,
            _ => {
                *ty = GifRecordType::Undefined;
                self.error = D_GIF_ERR_WRONG_RECORD;
                return GIF_ERROR;
            }
        }
        GIF_OK
    }

    /// C: DGifGetImageHeader.
    pub fn dgif_get_image_header(&mut self) -> i32 {
        let (mut l, mut t, mut w, mut h) = (0, 0, 0, 0);
        if self.dgif_get_word(&mut l) == GIF_ERROR {
            return GIF_ERROR;
        }
        self.image.left = l;
        if self.dgif_get_word(&mut t) == GIF_ERROR {
            return GIF_ERROR;
        }
        self.image.top = t;
        if self.dgif_get_word(&mut w) == GIF_ERROR {
            return GIF_ERROR;
        }
        self.image.width = w;
        if self.dgif_get_word(&mut h) == GIF_ERROR {
            return GIF_ERROR;
        }
        self.image.height = h;
        let mut buf = [0u8; 3];
        if self.internal_read(&mut buf[..1]) != 1 {
            self.error = D_GIF_ERR_READ_FAILED;
            self.image.color_map = None;
            return GIF_ERROR;
        }
        let bits_per_pixel = (buf[0] & 0x07) as i32 + 1;
        self.image.interlace = buf[0] & 0x40 != 0;
        self.image.color_map = None;
        if buf[0] & 0x80 != 0 {
            let Some(mut cm) = gif_make_map_object(1 << bits_per_pixel, None) else {
                self.error = D_GIF_ERR_NOT_ENOUGH_MEM;
                return GIF_ERROR;
            };
            for i in 0..cm.color_count as usize {
                if self.internal_read(&mut buf) != 3 {
                    self.error = D_GIF_ERR_READ_FAILED;
                    return GIF_ERROR;
                }
                cm.colors[i] = GifColorType {
                    red: buf[0],
                    green: buf[1],
                    blue: buf[2],
                };
            }
            self.image.color_map = Some(cm);
        }
        self.private.pixel_count =
            (self.image.width as i64).wrapping_mul(self.image.height as i64) as u64;
        self.dgif_setup_decompress()
    }

    /// C: DGifGetImageDesc.
    pub fn dgif_get_image_desc(&mut self) -> i32 {
        if self.dgif_get_image_header() == GIF_ERROR {
            return GIF_ERROR;
        }
        self.saved_images.push(SavedImage {
            image_desc: self.image.clone(),
            raster_bits: Vec::new(),
            extension_blocks: Vec::new(),
        });
        self.image_count += 1;
        GIF_OK
    }

    // C: the `if (!DGifGetLine ...)` pixel-count bookkeeping shared by DGifGetLine / DGifGetPixel.
    fn flush_after_last_pixel(&mut self) -> i32 {
        loop {
            let mut dummy = None;
            if self.dgif_get_code_next(&mut dummy) == GIF_ERROR {
                return GIF_ERROR;
            }
            if dummy.is_none() {
                return GIF_OK;
            }
        }
    }

    /// C: DGifGetLine. `line` must hold at least `line_len` (or, for 0, `image.width`) bytes.
    pub fn dgif_get_line(&mut self, line: &mut [u8], line_len: i32) -> i32 {
        let line_len = if line_len == 0 {
            self.image.width
        } else {
            line_len
        };
        self.private.pixel_count = self
            .private
            .pixel_count
            .wrapping_sub(line_len as i64 as u64);
        if self.private.pixel_count > 0xffff_0000u64 {
            self.error = D_GIF_ERR_DATA_TOO_BIG;
            return GIF_ERROR;
        }
        if self.dgif_decompress_line(line, line_len) == GIF_OK {
            if self.private.pixel_count == 0 {
                return self.flush_after_last_pixel();
            }
            GIF_OK
        } else {
            GIF_ERROR
        }
    }

    /// C: DGifGetPixel.
    pub fn dgif_get_pixel(&mut self, pixel: u8) -> i32 {
        self.private.pixel_count = self.private.pixel_count.wrapping_sub(1);
        if self.private.pixel_count > 0xffff_0000u64 {
            self.error = D_GIF_ERR_DATA_TOO_BIG;
            return GIF_ERROR;
        }
        let mut p = [pixel];
        if self.dgif_decompress_line(&mut p, 1) == GIF_OK {
            if self.private.pixel_count == 0 {
                return self.flush_after_last_pixel();
            }
            GIF_OK
        } else {
            GIF_ERROR
        }
    }

    /// C: DGifGetExtension. `extension` receives `[len, bytes...]` or `None` (the terminating block).
    pub fn dgif_get_extension(
        &mut self,
        ext_code: &mut i32,
        extension: &mut Option<Vec<u8>>,
    ) -> i32 {
        let mut b = [0u8; 1];
        if self.internal_read(&mut b) != 1 {
            self.error = D_GIF_ERR_READ_FAILED;
            return GIF_ERROR;
        }
        *ext_code = b[0] as i32;
        self.dgif_get_extension_next(extension)
    }

    /// C: DGifGetExtensionNext.
    pub fn dgif_get_extension_next(&mut self, extension: &mut Option<Vec<u8>>) -> i32 {
        let mut b = [0u8; 1];
        if self.internal_read(&mut b) != 1 {
            self.error = D_GIF_ERR_READ_FAILED;
            return GIF_ERROR;
        }
        let len = b[0] as usize;
        if len > 0 {
            self.private.buf[0] = b[0];
            let mut tmp = [0u8; 255];
            let n = self.internal_read(&mut tmp[..len]);
            self.private.buf[1..1 + n].copy_from_slice(&tmp[..n]);
            if n != len {
                self.error = D_GIF_ERR_READ_FAILED;
                return GIF_ERROR;
            }
            *extension = Some(self.private.buf[..=len].to_vec());
        } else {
            *extension = None;
        }
        GIF_OK
    }

    /// C: DGifGetCode.
    pub fn dgif_get_code(&mut self, code_size: &mut i32, code_block: &mut Option<Vec<u8>>) -> i32 {
        *code_size = self.private.bits_per_pixel;
        self.dgif_get_code_next(code_block)
    }

    /// C: DGifGetCodeNext.
    pub fn dgif_get_code_next(&mut self, code_block: &mut Option<Vec<u8>>) -> i32 {
        let mut b = [0u8; 1];
        if self.internal_read(&mut b) != 1 {
            self.error = D_GIF_ERR_READ_FAILED;
            return GIF_ERROR;
        }
        let len = b[0] as usize;
        if len > 0 {
            self.private.buf[0] = b[0];
            let mut tmp = [0u8; 255];
            let n = self.internal_read(&mut tmp[..len]);
            self.private.buf[1..1 + n].copy_from_slice(&tmp[..n]);
            if n != len {
                self.error = D_GIF_ERR_READ_FAILED;
                return GIF_ERROR;
            }
            *code_block = Some(self.private.buf[..=len].to_vec());
        } else {
            *code_block = None;
            self.private.buf[0] = 0;
            self.private.pixel_count = 0;
        }
        GIF_OK
    }

    // C: DGifSetupDecompress
    fn dgif_setup_decompress(&mut self) -> i32 {
        let mut b = [0u8; 1];
        if self.internal_read(&mut b) < 1 {
            self.error = D_GIF_ERR_READ_FAILED;
            return GIF_ERROR;
        }
        let bits_per_pixel = b[0] as i32;
        if bits_per_pixel > 8 {
            self.error = D_GIF_ERR_READ_FAILED;
            return GIF_ERROR;
        }
        let p = &mut self.private;
        p.buf[0] = 0;
        p.bits_per_pixel = bits_per_pixel;
        p.clear_code = 1 << bits_per_pixel;
        p.eof_code = p.clear_code + 1;
        p.running_code = p.eof_code + 1;
        p.running_bits = bits_per_pixel + 1;
        p.max_code1 = 1 << p.running_bits;
        p.stack_ptr = 0;
        p.last_code = NO_SUCH_CODE;
        p.crnt_shift_state = 0;
        p.crnt_shift_dword = 0;
        for v in p.prefix.iter_mut() {
            *v = NO_SUCH_CODE;
        }
        GIF_OK
    }

    // C: DGifDecompressLine
    fn dgif_decompress_line(&mut self, line: &mut [u8], line_len: i32) -> i32 {
        let mut i: i32 = 0;
        let mut stack_ptr = self.private.stack_ptr;
        let eof_code = self.private.eof_code;
        let clear_code = self.private.clear_code;
        let mut last_code = self.private.last_code;

        if stack_ptr > LZ_MAX_CODE {
            return GIF_ERROR;
        }
        if stack_ptr != 0 {
            while stack_ptr != 0 && i < line_len {
                stack_ptr -= 1;
                line[i as usize] = self.private.stack[stack_ptr as usize];
                i += 1;
            }
        }
        while i < line_len {
            let mut crnt_code = 0;
            if self.dgif_decompress_input(&mut crnt_code) == GIF_ERROR {
                return GIF_ERROR;
            }
            if crnt_code == eof_code {
                self.error = D_GIF_ERR_EOF_TOO_SOON;
                return GIF_ERROR;
            } else if crnt_code == clear_code {
                for v in self.private.prefix.iter_mut() {
                    *v = NO_SUCH_CODE;
                }
                self.private.running_code = self.private.eof_code + 1;
                self.private.running_bits = self.private.bits_per_pixel + 1;
                self.private.max_code1 = 1 << self.private.running_bits;
                self.private.last_code = NO_SUCH_CODE;
                last_code = NO_SUCH_CODE;
            } else {
                if crnt_code < clear_code {
                    line[i as usize] = crnt_code as u8;
                    i += 1;
                } else {
                    let mut crnt_prefix;
                    if self.private.prefix[crnt_code as usize] == NO_SUCH_CODE {
                        crnt_prefix = last_code;
                        let rc2 = (self.private.running_code - 2) as usize;
                        let from = if crnt_code == self.private.running_code - 2 {
                            last_code
                        } else {
                            crnt_code
                        };
                        let v = dgif_get_prefix_char(&self.private.prefix, from, clear_code) as u8;
                        self.private.suffix[rc2] = v;
                        self.private.stack[stack_ptr as usize] = v;
                        stack_ptr += 1;
                    } else {
                        crnt_prefix = crnt_code;
                    }
                    while stack_ptr < LZ_MAX_CODE
                        && crnt_prefix > clear_code
                        && crnt_prefix <= LZ_MAX_CODE
                    {
                        self.private.stack[stack_ptr as usize] =
                            self.private.suffix[crnt_prefix as usize];
                        stack_ptr += 1;
                        crnt_prefix = self.private.prefix[crnt_prefix as usize];
                    }
                    if stack_ptr >= LZ_MAX_CODE || crnt_prefix > LZ_MAX_CODE {
                        self.error = D_GIF_ERR_IMAGE_DEFECT;
                        return GIF_ERROR;
                    }
                    self.private.stack[stack_ptr as usize] = crnt_prefix as u8;
                    stack_ptr += 1;
                    while stack_ptr != 0 && i < line_len {
                        stack_ptr -= 1;
                        line[i as usize] = self.private.stack[stack_ptr as usize];
                        i += 1;
                    }
                }
                let rc2 = self.private.running_code - 2;
                if last_code != NO_SUCH_CODE
                    && rc2 < LZ_MAX_CODE + 1
                    && self.private.prefix[rc2 as usize] == NO_SUCH_CODE
                {
                    self.private.prefix[rc2 as usize] = last_code;
                    let from = if crnt_code == rc2 {
                        last_code
                    } else {
                        crnt_code
                    };
                    let v = dgif_get_prefix_char(&self.private.prefix, from, clear_code);
                    self.private.suffix[rc2 as usize] = v as u8;
                }
                last_code = crnt_code;
            }
        }
        self.private.last_code = last_code;
        self.private.stack_ptr = stack_ptr;
        GIF_OK
    }

    /// C: DGifGetLZCodes.
    pub fn dgif_get_lz_codes(&mut self, code: &mut i32) -> i32 {
        if self.dgif_decompress_input(code) == GIF_ERROR {
            return GIF_ERROR;
        }
        if *code == self.private.eof_code {
            loop {
                let mut block = None;
                if self.dgif_get_code_next(&mut block) == GIF_ERROR {
                    return GIF_ERROR;
                }
                if block.is_none() {
                    break;
                }
            }
            *code = -1;
        } else if *code == self.private.clear_code {
            self.private.running_code = self.private.eof_code + 1;
            self.private.running_bits = self.private.bits_per_pixel + 1;
            self.private.max_code1 = 1 << self.private.running_bits;
        }
        GIF_OK
    }

    // C: DGifDecompressInput
    fn dgif_decompress_input(&mut self, code: &mut i32) -> i32 {
        if self.private.running_bits > LZ_BITS {
            self.error = D_GIF_ERR_IMAGE_DEFECT;
            return GIF_ERROR;
        }
        while self.private.crnt_shift_state < self.private.running_bits {
            let mut next_byte = 0u8;
            if self.dgif_buffered_input(&mut next_byte) == GIF_ERROR {
                return GIF_ERROR;
            }
            self.private.crnt_shift_dword |= (next_byte as u64) << self.private.crnt_shift_state;
            self.private.crnt_shift_state += 8;
        }
        let p = &mut self.private;
        *code = (p.crnt_shift_dword & CODE_MASKS[p.running_bits as usize] as u64) as i32;
        p.crnt_shift_dword >>= p.running_bits;
        p.crnt_shift_state -= p.running_bits;
        if p.running_code < LZ_MAX_CODE + 2 {
            p.running_code += 1;
            if p.running_code > p.max_code1 && p.running_bits < LZ_BITS {
                p.max_code1 <<= 1;
                p.running_bits += 1;
            }
        }
        GIF_OK
    }

    // C: DGifBufferedInput (the shared `Private->Buf` holds [remaining, next index, data...]).
    fn dgif_buffered_input(&mut self, next_byte: &mut u8) -> i32 {
        if self.private.buf[0] == 0 {
            let mut b = [0u8; 1];
            if self.internal_read(&mut b) != 1 {
                self.error = D_GIF_ERR_READ_FAILED;
                return GIF_ERROR;
            }
            self.private.buf[0] = b[0];
            if b[0] == 0 {
                self.error = D_GIF_ERR_IMAGE_DEFECT;
                return GIF_ERROR;
            }
            let len = b[0] as usize;
            let mut tmp = [0u8; 255];
            let n = self.internal_read(&mut tmp[..len]);
            self.private.buf[1..1 + n].copy_from_slice(&tmp[..n]);
            if n != len {
                self.error = D_GIF_ERR_READ_FAILED;
                return GIF_ERROR;
            }
            *next_byte = self.private.buf[1];
            self.private.buf[1] = 2;
            self.private.buf[0] -= 1;
        } else {
            let idx = self.private.buf[1] as usize;
            *next_byte = self.private.buf[idx];
            self.private.buf[1] = self.private.buf[1].wrapping_add(1);
            self.private.buf[0] -= 1;
        }
        GIF_OK
    }

    // C: DGifDecreaseImageCounter
    fn dgif_decrease_image_counter(&mut self) {
        self.image_count -= 1;
        self.saved_images.pop();
    }

    /// C: DGifSlurp.
    pub fn dgif_slurp(&mut self) -> i32 {
        self.extension_blocks.clear();
        loop {
            let mut record_type = GifRecordType::Undefined;
            if self.dgif_get_record_type(&mut record_type) == GIF_ERROR {
                return GIF_ERROR;
            }
            match record_type {
                GifRecordType::ImageDesc => {
                    if self.dgif_get_image_desc() == GIF_ERROR {
                        return GIF_ERROR;
                    }
                    let idx = self.image_count as usize - 1;
                    let (width, height, interlace) = {
                        let d = &self.saved_images[idx].image_desc;
                        (d.width, d.height, d.interlace)
                    };
                    if width <= 0 || height <= 0 || width > (i32::MAX / height) {
                        self.dgif_decrease_image_counter();
                        return GIF_ERROR;
                    }
                    let image_size = width as usize * height as usize;
                    let mut raster = vec![0u8; image_size];
                    if interlace {
                        const OFFSET: [i32; 4] = [0, 4, 2, 1];
                        const JUMPS: [i32; 4] = [8, 8, 4, 2];
                        for i in 0..4 {
                            let mut j = OFFSET[i];
                            while j < height {
                                let start = (j * width) as usize;
                                if self.dgif_get_line(
                                    &mut raster[start..start + width as usize],
                                    width,
                                ) == GIF_ERROR
                                {
                                    self.dgif_decrease_image_counter();
                                    return GIF_ERROR;
                                }
                                j += JUMPS[i];
                            }
                        }
                    } else if self.dgif_get_line(&mut raster, image_size as i32) == GIF_ERROR {
                        self.dgif_decrease_image_counter();
                        return GIF_ERROR;
                    }
                    let sp = &mut self.saved_images[idx];
                    sp.raster_bits = raster;
                    if !self.extension_blocks.is_empty() {
                        sp.extension_blocks = std::mem::take(&mut self.extension_blocks);
                    }
                }
                GifRecordType::Extension => {
                    let mut ext_function = 0;
                    let mut ext_data = None;
                    if self.dgif_get_extension(&mut ext_function, &mut ext_data) == GIF_ERROR {
                        return GIF_ERROR;
                    }
                    if let Some(d) = &ext_data {
                        self.extension_blocks.push(ExtensionBlock {
                            function: ext_function,
                            bytes: d[1..].to_vec(),
                        });
                    }
                    loop {
                        if self.dgif_get_extension_next(&mut ext_data) == GIF_ERROR {
                            return GIF_ERROR;
                        }
                        let Some(d) = &ext_data else {
                            break;
                        };
                        self.extension_blocks.push(ExtensionBlock {
                            function: CONTINUE_EXT_FUNC_CODE,
                            bytes: d[1..].to_vec(),
                        });
                    }
                }
                GifRecordType::Terminate => {}
                _ => {}
            }
            if record_type == GifRecordType::Terminate {
                break;
            }
        }
        if self.image_count == 0 {
            self.error = D_GIF_ERR_NO_IMAG_DSCR;
            return GIF_ERROR;
        }
        GIF_OK
    }

    /// C: DGifSavedExtensionToGCB.
    pub fn dgif_saved_extension_to_gcb(
        &self,
        image_index: i32,
        gcb: &mut GraphicsControlBlock,
    ) -> i32 {
        if image_index < 0 || image_index > self.image_count - 1 {
            return GIF_ERROR;
        }
        gcb.disposal_mode = DISPOSAL_UNSPECIFIED;
        gcb.user_input_flag = false;
        gcb.delay_time = 0;
        gcb.transparent_color = NO_TRANSPARENT_COLOR;
        for ep in &self.saved_images[image_index as usize].extension_blocks {
            if ep.function == GRAPHICS_EXT_FUNC_CODE {
                return dgif_extension_to_gcb(ep.bytes.len(), &ep.bytes, gcb);
            }
        }
        GIF_ERROR
    }
}

/// C: DGifExtensionToGCB.
pub fn dgif_extension_to_gcb(len: usize, ext: &[u8], gcb: &mut GraphicsControlBlock) -> i32 {
    if len != 4 {
        return GIF_ERROR;
    }
    gcb.disposal_mode = ((ext[0] >> 2) & 0x07) as i32;
    gcb.user_input_flag = (ext[0] & 0x02) != 0;
    gcb.delay_time = ext[1] as i32 | ((ext[2] as i32) << 8);
    gcb.transparent_color = if ext[0] & 0x01 != 0 {
        ext[3] as i32
    } else {
        NO_TRANSPARENT_COLOR
    };
    GIF_OK
}

// C: DGifGetPrefixChar
fn dgif_get_prefix_char(prefix: &[i32], code: i32, clear_code: i32) -> i32 {
    let mut code = code;
    let mut i = 0;
    while code > clear_code && {
        let c = i <= LZ_MAX_CODE;
        i += 1;
        c
    } {
        if code > LZ_MAX_CODE {
            return NO_SUCH_CODE;
        }
        code = prefix[code as usize];
    }
    code
}

#[cfg(test)]
mod tests {
    use super::*;

    // The 10x10 example GIF from the GIF89a specification walk-through: global colour table of 4 entries
    // (white, red, blue, black), one graphics control block and a 2-bit LZW stream.
    const SPEC_GIF: &[u8] = &[
        0x47, 0x49, 0x46, 0x38, 0x39, 0x61, 0x0a, 0x00, 0x0a, 0x00, 0x91, 0x00, 0x00, 0xff, 0xff,
        0xff, 0xff, 0x00, 0x00, 0x00, 0x00, 0xff, 0x00, 0x00, 0x00, 0x21, 0xf9, 0x04, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x2c, 0x00, 0x00, 0x00, 0x00, 0x0a, 0x00, 0x0a, 0x00, 0x00, 0x02, 0x16,
        0x8c, 0x2d, 0x99, 0x87, 0x2a, 0x1c, 0xdc, 0x33, 0xa0, 0x02, 0x75, 0xec, 0x95, 0xfa, 0xa8,
        0xde, 0x60, 0x8c, 0x04, 0x91, 0x4c, 0x01, 0x00, 0x3b,
    ];

    const SPEC_PIXELS: [&str; 10] = [
        "1111122222",
        "1111122222",
        "1111122222",
        "1110000222",
        "1110000222",
        "2220000111",
        "2220000111",
        "2222211111",
        "2222211111",
        "2222211111",
    ];

    #[test]
    fn decodes_the_spec_example() {
        let mut err = 0;
        let mut gif = dgif_open(SPEC_GIF.to_vec(), &mut err).expect("open");
        assert_eq!((gif.swidth, gif.sheight), (10, 10));
        assert_eq!(gif.scolor_resolution, 2);
        assert_eq!(gif.dgif_get_gif_version(), "GIF89a");
        let cm = gif.scolor_map.clone().unwrap();
        assert_eq!(cm.color_count, 4);
        assert_eq!(
            cm.colors[1],
            GifColorType {
                red: 255,
                green: 0,
                blue: 0
            }
        );
        assert_eq!(gif.dgif_slurp(), GIF_OK);
        assert_eq!(gif.image_count, 1);
        let img = &gif.saved_images[0];
        let got: Vec<String> = img
            .raster_bits
            .chunks(10)
            .map(|r| r.iter().map(|&p| (b'0' + p) as char).collect())
            .collect();
        assert_eq!(got, SPEC_PIXELS);
        let mut gcb = GraphicsControlBlock::default();
        assert_eq!(gif.dgif_saved_extension_to_gcb(0, &mut gcb), GIF_OK);
        assert_eq!(gcb.transparent_color, NO_TRANSPARENT_COLOR);
        assert_eq!(gcb.delay_time, 0);
    }

    #[test]
    fn rejects_like_giflib() {
        let mut err = 0;
        assert!(dgif_open(Vec::new(), &mut err).is_none());
        assert_eq!(err, D_GIF_ERR_READ_FAILED);
        assert!(dgif_open(b"PNG89a\0\0\0\0\0\0\0".to_vec(), &mut err).is_none());
        assert_eq!(err, D_GIF_ERR_NOT_GIF_FILE);
        // Only the "GIF" prefix is checked, whatever the version bytes are.
        assert!(dgif_open(b"GIFxyz\x01\0\x01\0\0\0\0".to_vec(), &mut err).is_some());
        // Truncated screen descriptor: DGifOpen reports NO_SCRN_DSCR, DGifOpenFileHandle leaves *Error alone.
        err = 0;
        assert!(dgif_open(b"GIF89a\x01\0".to_vec(), &mut err).is_none());
        assert_eq!(err, D_GIF_ERR_NO_SCRN_DSCR);
        err = 0;
        assert!(dgif_open_file_handle(b"GIF89a\x01\0".to_vec(), &mut err).is_none());
        assert_eq!(err, 0);
        // Truncated pixel data.
        let mut gif = dgif_open(SPEC_GIF[..60].to_vec(), &mut err).unwrap();
        assert_eq!(gif.dgif_slurp(), GIF_ERROR);
        assert_eq!(gif.error, D_GIF_ERR_READ_FAILED);
        // A code size above 8 is "defective" (reported as a read failure).
        let mut bad = SPEC_GIF.to_vec();
        bad[43] = 9;
        let mut gif = dgif_open(bad, &mut err).unwrap();
        assert_eq!(gif.dgif_slurp(), GIF_ERROR);
        assert_eq!(gif.error, D_GIF_ERR_READ_FAILED);
        // No image at all.
        let mut gif = dgif_open(b"GIF89a\x01\0\x01\0\0\0\0;".to_vec(), &mut err).unwrap();
        assert_eq!(gif.dgif_slurp(), GIF_ERROR);
        assert_eq!(gif.error, D_GIF_ERR_NO_IMAG_DSCR);
        assert_eq!(
            gif_error_string(D_GIF_ERR_NO_IMAG_DSCR),
            Some("No Image Descriptor detected")
        );
        assert_eq!(gif_error_string(0), None);
    }
}
