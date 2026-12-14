// Port of the HAVE_WINCODEC_H part of imageio/image_enc.c (libwebp): PNG output through WIC. Windows only.
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! `WriteUsingWIC` / `WebPWritePNG(out_file_name, use_stdout, buffer)`: on Windows the original writes PNG through
//! the Windows Imaging Component instead of libpng. Compile-checked only (see README); not run.
#![allow(unsafe_code)]

use crate::wic_win32::*;
use crate::{ifs, vcall};
use std::ffi::c_void;
use webp::dec::buffer::{webp_is_alpha_mode, WebPDecBuffer};

// C: CreateOutputStream
unsafe fn create_output_stream(out_file_name: &str, write_to_mem: bool, stream: &mut ComPtr<IStream>) -> HRESULT {
    let mut hr = S_OK;
    if write_to_mem {
        // Output to a memory buffer. This is freed when 'stream' is released.
        // SAFETY: a NULL HGLOBAL asks COM to allocate; `stream` receives an owned reference.
        ifs!(hr, unsafe { CreateStreamOnHGlobal(std::ptr::null_mut(), 1, stream.out()) });
    } else {
        let wide = to_wide(out_file_name);
        // SAFETY: `wide` is NUL-terminated and outlives the call.
        ifs!(hr, unsafe { SHCreateStreamOnFileW(wide.as_ptr(), STGM_WRITE | STGM_CREATE, stream.out()) });
    }
    if failed(hr) {
        eprintln!("Error opening output file {out_file_name} ({:08x})", hr as u32);
    }
    hr
}

// C: WriteUsingWIC
#[allow(clippy::too_many_arguments)]
fn write_using_wic(
    out_file_name: &str,
    use_stdout: bool,
    container_guid: &GUID,
    rgb: &[u8],
    stride: i32,
    width: u32,
    height: u32,
    has_alpha: bool,
) -> HRESULT {
    let mut hr = S_OK;
    let mut factory: ComPtr<IWICImagingFactory> = ComPtr::null();
    let mut frame: ComPtr<IWICBitmapFrameEncode> = ComPtr::null();
    let mut encoder: ComPtr<IWICBitmapEncoder> = ComPtr::null();
    let mut stream: ComPtr<IStream> = ComPtr::null();
    let mut pixel_format = if has_alpha { GUID_WICPixelFormat32bppBGRA } else { GUID_WICPixelFormat24bppBGR };

    if stride < 0 || (stride as usize).saturating_mul(height as usize) > rgb.len() {
        return E_INVALIDARG;
    }
    let buffer_size = (height as i32).wrapping_mul(stride) as u32;

    // SAFETY: COM / Win32 calls on pointers created here (owned by `ComPtr`s) with valid out-parameters; the pixel
    // buffer is at least `stride * height` bytes (checked above) and outlives the calls.
    unsafe {
        create_factory(
            &mut hr,
            &mut factory,
            "Couldn't access Windows Imaging Component (are you running Windows XP SP3 or newer?). \
             PNG support not available. Use -ppm or -pgm for available PPM and PGM formats.\n",
        );
        ifs!(hr, create_output_stream(out_file_name, use_stdout, &mut stream));
        ifs!(hr, vcall!(factory, create_encoder, container_guid, std::ptr::null(), encoder.out()));
        ifs!(hr, vcall!(encoder, initialize, stream.get(), WICBitmapEncoderNoCache));
        ifs!(hr, vcall!(encoder, create_new_frame, frame.out(), std::ptr::null_mut()));
        ifs!(hr, vcall!(frame, initialize, std::ptr::null_mut()));
        ifs!(hr, vcall!(frame, set_size, width, height));
        ifs!(hr, vcall!(frame, set_pixel_format, &mut pixel_format));
        ifs!(hr, vcall!(frame, write_pixels, height, stride as u32, buffer_size, rgb.as_ptr()));
        ifs!(hr, vcall!(frame, commit));
        ifs!(hr, vcall!(encoder, commit));

        if succeeded(hr) && use_stdout {
            let mut image: *mut c_void = std::ptr::null_mut();
            ifs!(hr, GetHGlobalFromStream(stream.get(), &mut image));
            if succeeded(hr) {
                let std_output = GetStdHandle(STD_OUTPUT_HANDLE);
                let mut mode: u32 = 0;
                let update_mode = GetConsoleMode(std_output, &mut mode) != 0;
                let image_mem = GlobalLock(image);
                let mut bytes_written: u32 = 0;
                let size = GlobalSize(image);

                // Clear output processing if necessary, then output the image.
                if update_mode {
                    SetConsoleMode(std_output, 0);
                }
                if WriteFile(std_output, image_mem, size as u32, &mut bytes_written, std::ptr::null_mut()) == 0
                    || bytes_written as usize != size
                {
                    hr = E_FAIL;
                }
                if update_mode {
                    SetConsoleMode(std_output, mode);
                }
                GlobalUnlock(image);
            }
        }
    }
    hr
}

/// C: `WebPWritePNG(out_file_name, use_stdout, buffer)` of the WIC build. The file (or stdout when `use_stdout`)
/// is written by WIC; `buffer` must be an RGBA-family buffer in BGR(A) order (what `dwebp` requests on Windows).
pub fn webp_write_png_wic(out_file_name: &str, use_stdout: bool, buffer: &WebPDecBuffer) -> bool {
    let width = buffer.width as u32;
    let height = buffer.height as u32;
    let has_alpha = webp_is_alpha_mode(buffer.colorspace);
    let r = &buffer.rgba;
    if r.offset > r.rgba.len() {
        return false;
    }
    succeeded(write_using_wic(
        out_file_name,
        use_stdout,
        &GUID_ContainerFormatPng,
        &r.rgba[r.offset..],
        r.stride,
        width,
        height,
        has_alpha,
    ))
}
