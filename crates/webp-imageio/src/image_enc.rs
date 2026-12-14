// Port of imageio/image_enc.c and image_enc.h (libwebp).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! Output writers for decoded buffers: PNG, PAM, PPM, PGM (16-bit and YUV), BMP, TIFF, raw YUV and the
//! alpha plane, plus the `WebPSaveImage` format dispatch.
//!
//! PNG is written with `rs-libpng` (port of libpng 1.6.59's writer over the `rs-zlib` deflate port).
//!
//! DEVIATION: the C `WebPDecBuffer` holds `RGBA` and `YUVA` in a union; here they are separate fields, so an
//! RGBA writer given a YUV buffer (or the reverse) fails cleanly instead of reading aliased memory.
use std::io::Write;
use webp::dec::buffer::{
    plane_row_start, webp_is_alpha_mode, webp_is_premultiplied_mode, WebPDecBuffer,
};

/// C: `WebPOutputFileFormat`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WebPOutputFileFormat {
    Png = 0,
    Pam,
    Ppm,
    Pgm,
    Bmp,
    Tiff,
    RawYuv,
    /// experimenting only
    AlphaPlaneOnly,
    Rgb,
    Rgba,
    Bgr,
    Bgra,
    Argb,
    Rgba4444,
    Rgb565,
    /// `rgbA`
    PremulRgba,
    /// `bgrA`
    PremulBgra,
    /// `Argb`
    PremulArgb,
    /// `rgbA_4444`
    PremulRgba4444,
    Yuv,
    Yuva,
}

// Bytes [start, start+len) of an RGBA-buffer row, or None when the buffer is too small (C would read OOB).
fn rgba_row(buffer: &WebPDecBuffer, y: usize, len: usize) -> Option<&[u8]> {
    let start = plane_row_start(buffer.rgba.offset, buffer.rgba.stride, y as i32);
    buffer.rgba.rgba.get(start..start.checked_add(len)?)
}

fn plane_row(plane: &[u8], off: usize, stride: i32, y: usize, len: usize) -> Option<&[u8]> {
    let start = plane_row_start(off, stride, y as i32);
    plane.get(start..start.checked_add(len)?)
}

// C: image_enc.c:WebPWritePNG (libpng path), over the rs-libpng port of the libpng writer.
pub fn webp_write_png(out: &mut dyn Write, buffer: &WebPDecBuffer) -> bool {
    use rs_libpng::write::{
        PngWrite, WriteInfo, PNG_COLOR_TYPE_RGB, PNG_COLOR_TYPE_RGBA, PNG_COMPRESSION_TYPE_DEFAULT,
        PNG_FILTER_TYPE_DEFAULT, PNG_INTERLACE_NONE,
    };
    let width = buffer.width as u32;
    let height = buffer.height as u32;
    let has_alpha = webp_is_alpha_mode(buffer.colorspace);
    let bpp = if has_alpha { 4 } else { 3 };
    let mut png = PngWrite::new(out);
    let mut info = WriteInfo::new();
    let mut run = || -> Result<(), rs_libpng::write::PngWriteError> {
        png.set_ihdr(
            &mut info,
            width,
            height,
            8,
            if has_alpha { PNG_COLOR_TYPE_RGBA } else { PNG_COLOR_TYPE_RGB },
            PNG_INTERLACE_NONE,
            PNG_COMPRESSION_TYPE_DEFAULT,
            PNG_FILTER_TYPE_DEFAULT,
        )?;
        png.write_info(&info)?;
        for y in 0..height as usize {
            // (the C reads the rows through a raw pointer; a too-small buffer is a clean failure here)
            let Some(r) = rgba_row(buffer, y, width as usize * bpp) else {
                return Err(rs_libpng::write::PngWriteError("row buffer too short".into()));
            };
            png.write_row(r)?;
        }
        png.write_end()
    };
    run().is_ok()
}

// C: image_enc.c:WritePPMPAM
fn write_ppm_pam(fout: &mut dyn Write, buffer: &WebPDecBuffer, alpha: bool) -> bool {
    let width = buffer.width as u32;
    let height = buffer.height as u32;
    let bytes_per_px = if alpha { 4 } else { 3 };
    if buffer.rgba.rgba.is_empty() {
        return false;
    }
    let header = if alpha {
        format!(
            "P7\nWIDTH {width}\nHEIGHT {height}\nDEPTH 4\nMAXVAL 255\nTUPLTYPE RGB_ALPHA\nENDHDR\n"
        )
    } else {
        format!("P6\n{width} {height}\n255\n")
    };
    let _ = fout.write_all(header.as_bytes());
    for y in 0..height as usize {
        let Some(row) = rgba_row(buffer, y, width as usize * bytes_per_px) else {
            return false;
        };
        if fout.write_all(row).is_err() && width > 0 {
            return false;
        }
    }
    true
}

// C: image_enc.c:WebPWritePPM
pub fn webp_write_ppm(fout: &mut dyn Write, buffer: &WebPDecBuffer) -> bool {
    write_ppm_pam(fout, buffer, false)
}

// C: image_enc.c:WebPWritePAM
pub fn webp_write_pam(fout: &mut dyn Write, buffer: &WebPDecBuffer) -> bool {
    write_ppm_pam(fout, buffer, true)
}

// C: image_enc.c:WebPWrite16bAsPGM
pub fn webp_write_16b_as_pgm(fout: &mut dyn Write, buffer: &WebPDecBuffer) -> bool {
    let width = buffer.width as u32;
    let height = buffer.height as u32;
    let bytes_per_px = 2u32;
    if buffer.rgba.rgba.is_empty() {
        return false;
    }
    let _ = write!(
        fout,
        "P5\n{} {}\n255\n",
        width.wrapping_mul(bytes_per_px),
        height
    );
    for y in 0..height as usize {
        let Some(row) = rgba_row(buffer, y, (width * bytes_per_px) as usize) else {
            return false;
        };
        if fout.write_all(row).is_err() && width > 0 {
            return false;
        }
    }
    true
}

fn put_le16(dst: &mut [u8], value: u32) {
    dst[0] = value as u8;
    dst[1] = (value >> 8) as u8;
}

fn put_le32(dst: &mut [u8], value: u32) {
    put_le16(&mut dst[0..], value & 0xffff);
    put_le16(&mut dst[2..], (value >> 16) & 0xffff);
}

const BMP_HEADER_SIZE: usize = 54;
const BMP_HEADER_ALPHA_EXTRA_SIZE: usize = 16; // for alpha info

// C: image_enc.c:WebPWriteBMP
pub fn webp_write_bmp(fout: &mut dyn Write, buffer: &WebPDecBuffer) -> bool {
    let has_alpha = webp_is_alpha_mode(buffer.colorspace);
    let header_size = BMP_HEADER_SIZE
        + if has_alpha {
            BMP_HEADER_ALPHA_EXTRA_SIZE
        } else {
            0
        };
    let width = buffer.width as u32;
    let height = buffer.height as u32;
    let bytes_per_px: u32 = if has_alpha { 4 } else { 3 };
    let line_size = bytes_per_px.wrapping_mul(width);
    let bmp_stride = line_size.wrapping_add(3) & !3; // pad to 4
    let image_size = bmp_stride.wrapping_mul(height);
    let total_size = image_size.wrapping_add(header_size as u32);
    let mut bmp_header = [0u8; BMP_HEADER_SIZE + BMP_HEADER_ALPHA_EXTRA_SIZE];

    if buffer.rgba.rgba.is_empty() {
        return false;
    }

    // bitmap file header
    put_le16(&mut bmp_header[0..], 0x4d42); // signature 'BM'
    put_le32(&mut bmp_header[2..], total_size); // size including header
    put_le32(&mut bmp_header[6..], 0); // reserved
    put_le32(&mut bmp_header[10..], header_size as u32); // offset to pixel array
                                                         // bitmap info header
    put_le32(&mut bmp_header[14..], (header_size - 14) as u32); // DIB header size
    put_le32(&mut bmp_header[18..], width); // dimensions
    put_le32(&mut bmp_header[22..], height); // no vertical flip
    put_le16(&mut bmp_header[26..], 1); // number of planes
    put_le16(&mut bmp_header[28..], bytes_per_px * 8); // bits per pixel
    put_le32(&mut bmp_header[30..], if has_alpha { 3 } else { 0 }); // BI_BITFIELDS or BI_RGB
    put_le32(&mut bmp_header[34..], image_size);
    put_le32(&mut bmp_header[38..], 2400); // x pixels/meter
    put_le32(&mut bmp_header[42..], 2400); // y pixels/meter
    put_le32(&mut bmp_header[46..], 0); // number of palette colors
    put_le32(&mut bmp_header[50..], 0); // important color count
    if has_alpha {
        // BITMAPV3INFOHEADER complement
        put_le32(&mut bmp_header[54..], 0x00ff0000); // red mask
        put_le32(&mut bmp_header[58..], 0x0000ff00); // green mask
        put_le32(&mut bmp_header[62..], 0x000000ff); // blue mask
        put_le32(&mut bmp_header[66..], 0xff000000); // alpha mask
    }

    // write header
    if fout.write_all(&bmp_header[..header_size]).is_err() {
        return false;
    }

    // write pixel array, bottom to top
    for y in 0..height as usize {
        let Some(src) = rgba_row(buffer, height as usize - 1 - y, line_size as usize) else {
            return false;
        };
        if line_size > 0 && fout.write_all(src).is_err() {
            return false;
        }
        // write padding zeroes
        if bmp_stride != line_size {
            let zeroes = [0u8; 3];
            if fout
                .write_all(&zeroes[..(bmp_stride - line_size) as usize])
                .is_err()
            {
                return false;
            }
        }
    }
    true
}

const NUM_IFD_ENTRIES: u8 = 15;
const EXTRA_DATA_OFFSET: u8 = 10 + 12 * NUM_IFD_ENTRIES + 4;
const TIFF_HEADER_SIZE: usize = EXTRA_DATA_OFFSET as usize + 16;

// C: image_enc.c:WebPWriteTIFF
pub fn webp_write_tiff(fout: &mut dyn Write, buffer: &WebPDecBuffer) -> bool {
    const EO: u8 = EXTRA_DATA_OFFSET;
    const TH: u8 = TIFF_HEADER_SIZE as u8;
    #[rustfmt::skip]
    let mut tiff_header: [u8; TIFF_HEADER_SIZE] = [
        0x49, 0x49, 0x2a, 0x00, // little endian signature
        8, 0, 0, 0,             // offset to the unique IFD that follows
        // IFD (offset = 8). Entries must be written in increasing tag order.
        0, 0,                   // Number of entries in the IFD (12 bytes each). (patched below)
        0x00, 0x01, 3, 0, 1, 0, 0, 0, 0, 0, 0, 0,   //  10: Width  (TBD)
        0x01, 0x01, 3, 0, 1, 0, 0, 0, 0, 0, 0, 0,   //  22: Height (TBD)
        0x02, 0x01, 3, 0, 0, 0, 0, 0, EO, 0, 0, 0,  //  34: BitsPerSample: 8888
        0x03, 0x01, 3, 0, 1, 0, 0, 0, 1, 0, 0, 0,   //  46: Compression: none
        0x06, 0x01, 3, 0, 1, 0, 0, 0, 2, 0, 0, 0,   //  58: Photometric: RGB
        0x11, 0x01, 4, 0, 1, 0, 0, 0, TH, 0, 0, 0,  //  70: Strips offset: data follows header
        0x12, 0x01, 3, 0, 1, 0, 0, 0, 1, 0, 0, 0,   //  82: Orientation: topleft
        0x15, 0x01, 3, 0, 1, 0, 0, 0, 0, 0, 0, 0,   //  94: SamplesPerPixels
        0x16, 0x01, 3, 0, 1, 0, 0, 0, 0, 0, 0, 0,   // 106: Rows per strip (TBD)
        0x17, 0x01, 4, 0, 1, 0, 0, 0, 0, 0, 0, 0,   // 118: StripByteCount (TBD)
        0x1a, 0x01, 5, 0, 1, 0, 0, 0, EO + 8, 0, 0, 0, // 130: X-resolution
        0x1b, 0x01, 5, 0, 1, 0, 0, 0, EO + 8, 0, 0, 0, // 142: Y-resolution
        0x1c, 0x01, 3, 0, 1, 0, 0, 0, 1, 0, 0, 0,   // 154: PlanarConfiguration
        0x28, 0x01, 3, 0, 1, 0, 0, 0, 2, 0, 0, 0,   // 166: ResolutionUnit (inch)
        0x52, 0x01, 3, 0, 1, 0, 0, 0, 0, 0, 0, 0,   // 178: ExtraSamples: rgbA/RGBA
        0, 0, 0, 0,                                 // 190: IFD terminator
        // EXTRA_DATA_OFFSET:
        8, 0, 8, 0, 8, 0, 8, 0, // BitsPerSample
        72, 0, 0, 0, 1, 0, 0, 0, // 72 pixels/inch, for X/Y-resolution
    ];

    let has_alpha = webp_is_alpha_mode(buffer.colorspace);
    let width = buffer.width as u32;
    let height = buffer.height as u32;
    if buffer.rgba.rgba.is_empty() {
        return false;
    }

    // Update bytes_per_px, num_ifd_entries and assoc_alpha.
    let bytes_per_px: u8 = if has_alpha { 4 } else { 3 };
    tiff_header[38] = bytes_per_px;
    tiff_header[102] = bytes_per_px;
    tiff_header[8] = if has_alpha {
        NUM_IFD_ENTRIES
    } else {
        NUM_IFD_ENTRIES - 1
    };
    tiff_header[186] = if webp_is_premultiplied_mode(buffer.colorspace) {
        1
    } else {
        2
    };

    // Fill placeholders in IFD:
    put_le32(&mut tiff_header[10 + 8..], width);
    put_le32(&mut tiff_header[22 + 8..], height);
    put_le32(&mut tiff_header[106 + 8..], height);
    put_le32(
        &mut tiff_header[118 + 8..],
        width.wrapping_mul(bytes_per_px as u32).wrapping_mul(height),
    );
    if !has_alpha {
        put_le32(&mut tiff_header[178..], 0); // IFD terminator
    }

    // write header
    if fout.write_all(&tiff_header).is_err() {
        return false;
    }
    // write pixel values
    for y in 0..height as usize {
        let Some(row) = rgba_row(buffer, y, bytes_per_px as usize * width as usize) else {
            return false;
        };
        if fout.write_all(row).is_err() {
            return false;
        }
    }
    true
}

// C: image_enc.c:WebPWriteAlphaPlane
pub fn webp_write_alpha_plane(fout: &mut dyn Write, buffer: &WebPDecBuffer) -> bool {
    let width = buffer.width as u32;
    let height = buffer.height as u32;
    let yuv = &buffer.yuva;
    if yuv.a.is_empty() {
        return false;
    }
    let _ = write!(fout, "P5\n{width} {height}\n255\n");
    for y in 0..height as usize {
        let Some(row) = plane_row(&yuv.a, yuv.a_off, yuv.a_stride, y, width as usize) else {
            return false;
        };
        if fout.write_all(row).is_err() {
            return false;
        }
    }
    true
}

// C: image_enc.c:WebPWritePGM
pub fn webp_write_pgm(fout: &mut dyn Write, buffer: &WebPDecBuffer) -> bool {
    let width = buffer.width;
    let height = buffer.height;
    let yuv = &buffer.yuva;
    let has_a = webp_is_alpha_mode(buffer.colorspace) && !yuv.a.is_empty();
    let uv_width = ((width + 1) / 2) as usize;
    let uv_height = ((height + 1) / 2) as usize;
    let a_height = if has_a { height as usize } else { 0 };
    let mut ok = true;

    if yuv.y.is_empty() || yuv.u.is_empty() || yuv.v.is_empty() {
        return false;
    }

    let _ = write!(
        fout,
        "P5\n{} {}\n255\n",
        (width + 1) & !1,
        height as usize + uv_height + a_height
    );
    for y in 0..height as usize {
        if !ok {
            break;
        }
        match plane_row(&yuv.y, yuv.y_off, yuv.y_stride, y, width as usize) {
            Some(r) => ok &= fout.write_all(r).is_ok(),
            None => return false,
        }
        if width & 1 != 0 {
            let _ = fout.write_all(&[0]); // padding byte
        }
    }
    for y in 0..uv_height {
        if !ok {
            break;
        }
        match (
            plane_row(&yuv.u, yuv.u_off, yuv.u_stride, y, uv_width),
            plane_row(&yuv.v, yuv.v_off, yuv.v_stride, y, uv_width),
        ) {
            (Some(u), Some(v)) => {
                ok &= fout.write_all(u).is_ok();
                ok &= fout.write_all(v).is_ok();
            }
            _ => return false,
        }
    }
    for y in 0..a_height {
        if !ok {
            break;
        }
        match plane_row(&yuv.a, yuv.a_off, yuv.a_stride, y, width as usize) {
            Some(r) => ok &= fout.write_all(r).is_ok(),
            None => return false,
        }
        if width & 1 != 0 {
            let _ = fout.write_all(&[0]); // padding byte
        }
    }
    ok
}

// C: image_enc.c:WebPWriteYUV
pub fn webp_write_yuv(fout: &mut dyn Write, buffer: &WebPDecBuffer) -> bool {
    let width = buffer.width;
    let height = buffer.height;
    let yuv = &buffer.yuva;
    let has_a = webp_is_alpha_mode(buffer.colorspace) && !yuv.a.is_empty();
    let uv_width = ((width + 1) / 2) as usize;
    let uv_height = ((height + 1) / 2) as usize;
    let a_height = if has_a { height as usize } else { 0 };
    let mut ok = true;

    if yuv.y.is_empty() || yuv.u.is_empty() || yuv.v.is_empty() {
        return false;
    }

    let planes: [(&[u8], usize, i32, usize, usize); 4] = [
        (
            &yuv.y,
            yuv.y_off,
            yuv.y_stride,
            width as usize,
            height as usize,
        ),
        (&yuv.u, yuv.u_off, yuv.u_stride, uv_width, uv_height),
        (&yuv.v, yuv.v_off, yuv.v_stride, uv_width, uv_height),
        (&yuv.a, yuv.a_off, yuv.a_stride, width as usize, a_height),
    ];
    for (plane, off, stride, w, h) in planes {
        for y in 0..h {
            if !ok {
                break;
            }
            match plane_row(plane, off, stride, y, w) {
                Some(r) => ok &= fout.write_all(r).is_ok(),
                None => return false,
            }
        }
    }
    ok
}

// C: image_enc.c:WebPSaveImage
pub fn webp_save_image(
    buffer: &WebPDecBuffer,
    format: WebPOutputFileFormat,
    out_file_name: &str,
) -> bool {
    use WebPOutputFileFormat as F;
    let use_stdout = out_file_name == "-";
    // C (HAVE_WINCODEC_H): PNG-family formats are written by WIC straight to the named file / stdout, so the
    // output file is not opened here.
    #[cfg(windows)]
    if matches!(
        format,
        F::Png | F::Rgba | F::Bgra | F::Argb | F::PremulRgba | F::PremulBgra | F::PremulArgb
    ) {
        return crate::wicenc::webp_write_png_wic(out_file_name, use_stdout, buffer);
    }
    let mut fout: Box<dyn Write> = if use_stdout {
        Box::new(std::io::stdout())
    } else {
        match std::fs::File::create(out_file_name) {
            Ok(f) => Box::new(std::io::BufWriter::new(f)),
            Err(_) => {
                eprintln!("Error opening output file {out_file_name}");
                return false;
            }
        }
    };
    let ok = match format {
        F::Png | F::Rgba | F::Bgra | F::Argb | F::PremulRgba | F::PremulBgra | F::PremulArgb => {
            webp_write_png(&mut *fout, buffer)
        }
        F::Pam => webp_write_pam(&mut *fout, buffer),
        F::Ppm | F::Rgb | F::Bgr => webp_write_ppm(&mut *fout, buffer),
        F::Rgba4444 | F::Rgb565 | F::PremulRgba4444 => webp_write_16b_as_pgm(&mut *fout, buffer),
        F::Bmp => webp_write_bmp(&mut *fout, buffer),
        F::Tiff => webp_write_tiff(&mut *fout, buffer),
        F::RawYuv => webp_write_yuv(&mut *fout, buffer),
        F::Pgm | F::Yuv | F::Yuva => webp_write_pgm(&mut *fout, buffer),
        F::AlphaPlaneOnly => webp_write_alpha_plane(&mut *fout, buffer),
    };
    fout.flush().is_ok() && ok
}
