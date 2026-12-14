// Port of imageio/wicdec.c and wicdec.h (libwebp): Windows Imaging Component (WIC) decode. Windows only.
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! Reads any image WIC can decode (BMP, GIF, ICO, JPEG, PNG, TIFF, ... and, on recent Windows, WebP) into a
//! `WebPPicture`. Mirrors the control flow of `ReadPictureWithWICImpl`: the `IFS` chain, the importer search with
//! `CanConvert`, the container allow-list that decides whether alpha is kept, and ICC profile extraction.
//!
//! Status: compile-checked for the Windows targets only (see README); it has not been run, because the development
//! host cannot execute Windows binaries.
#![allow(unsafe_code)]

use crate::wic_win32::*;
use crate::{ifs, vcall};
use crate::imageio_util::{img_io_util_check_size_arguments_overflow, img_io_util_read_file};
use crate::metadata::{metadata_free, Metadata};
use std::ffi::c_void;
use webp::enc::picture::{webp_picture_free, WebPPicture};
use webp::enc::picture_csp::{
    webp_picture_import_bgr, webp_picture_import_bgra, webp_picture_import_rgb, webp_picture_import_rgba,
};

// C: WICFormatImporter
struct WicFormatImporter {
    pixel_format: &'static GUID,
    bytes_per_pixel: i64,
    import: fn(&mut WebPPicture, &[u8], i32) -> bool,
}

static ALPHA_FORMAT_IMPORTERS: [WicFormatImporter; 2] = [
    WicFormatImporter { pixel_format: &GUID_WICPixelFormat32bppBGRA, bytes_per_pixel: 4, import: webp_picture_import_bgra },
    WicFormatImporter { pixel_format: &GUID_WICPixelFormat32bppRGBA, bytes_per_pixel: 4, import: webp_picture_import_rgba },
];
static NON_ALPHA_FORMAT_IMPORTERS: [WicFormatImporter; 2] = [
    WicFormatImporter { pixel_format: &GUID_WICPixelFormat24bppBGR, bytes_per_pixel: 3, import: webp_picture_import_bgr },
    WicFormatImporter { pixel_format: &GUID_WICPixelFormat24bppRGB, bytes_per_pixel: 3, import: webp_picture_import_rgb },
];

// C: CreateMemoryStream
unsafe fn create_memory_stream(data: &[u8], stream: &mut ComPtr<IStream>) -> HRESULT {
    let mut hr = S_OK;
    if data.is_empty() {
        return E_FAIL;
    }
    // SAFETY: Win32 allocation/locking calls with checked results; the copy stays inside the allocation.
    unsafe {
        let image = GlobalAlloc(GMEM_MOVEABLE, data.len());
        if image.is_null() {
            return E_OUTOFMEMORY;
        }
        let image_mem = GlobalLock(image);
        if image_mem.is_null() {
            GlobalFree(image);
            return E_FAIL;
        }
        std::ptr::copy_nonoverlapping(data.as_ptr(), image_mem as *mut u8, data.len());
        GlobalUnlock(image);
        ifs!(hr, CreateStreamOnHGlobal(image, 1, stream.out()));
        if failed(hr) {
            GlobalFree(image);
        }
    }
    hr
}

// C: OpenInputStream
unsafe fn open_input_stream(filename: &str, stream: &mut ComPtr<IStream>) -> HRESULT {
    let mut hr = S_OK;
    if filename == "-" {
        match img_io_util_read_file(Some(filename)) {
            // SAFETY: forwarded.
            Some(data) => hr = unsafe { create_memory_stream(&data, stream) },
            None => hr = E_FAIL,
        }
    } else {
        let wide = to_wide(filename);
        // SAFETY: `wide` is NUL-terminated and outlives the call.
        ifs!(hr, unsafe { SHCreateStreamOnFileW(wide.as_ptr(), STGM_READ, stream.out()) });
    }
    if failed(hr) {
        eprintln!("Error opening input file {filename} ({:08x})", hr as u32);
    }
    hr
}

// -----------------------------------------------------------------------------
// Metadata processing

// C: ExtractICCP. Stores the first non-zero sized colour profile from `frame` to `iccp`.
unsafe fn extract_iccp(
    factory: &ComPtr<IWICImagingFactory>,
    frame: &ComPtr<IWICBitmapFrameDecode>,
    iccp: &mut Vec<u8>,
) -> HRESULT {
    let mut hr = S_OK;
    let mut count: u32 = 0;
    // SAFETY: COM calls on live interface pointers with valid out-parameters.
    unsafe {
        ifs!(hr, vcall!(frame, get_color_contexts, 0, std::ptr::null_mut(), &mut count));
        if failed(hr) || count == 0 {
            // Treat unsupported operation as a non-fatal error. See crbug.com/webp/506.
            return if hr == WINCODEC_ERR_UNSUPPORTEDOPERATION { S_OK } else { hr };
        }
        let mut color_contexts: Vec<ComPtr<IWICColorContext>> = (0..count).map(|_| ComPtr::null()).collect();
        let mut i = 0;
        while succeeded(hr) && i < count as usize {
            ifs!(hr, vcall!(factory, create_color_context, color_contexts[i].out()));
            i += 1;
        }
        if succeeded(hr) {
            let mut num_color_contexts: u32 = 0;
            let mut raw: Vec<*mut IWICColorContext> = color_contexts.iter().map(|c| c.get()).collect();
            ifs!(hr, vcall!(frame, get_color_contexts, count, raw.as_mut_ptr(), &mut num_color_contexts));
            debug_assert!(failed(hr) || num_color_contexts <= count);
            let mut i = 0;
            while succeeded(hr) && i < num_color_contexts as usize {
                let cc = &color_contexts[i];
                let mut ty: u32 = 0;
                ifs!(hr, vcall!(cc, get_type, &mut ty));
                if succeeded(hr) && ty == WICColorContextProfile {
                    let mut size: u32 = 0;
                    ifs!(hr, vcall!(cc, get_profile_bytes, 0, std::ptr::null_mut(), &mut size));
                    if succeeded(hr) && size > 0 {
                        let mut bytes = vec![0u8; size as usize];
                        let want = size;
                        ifs!(hr, vcall!(cc, get_profile_bytes, want, bytes.as_mut_ptr(), &mut size));
                        if succeeded(hr) && size != want {
                            eprintln!("Warning! ICC profile size ({size}) != expected ({want})");
                            bytes.truncate(size as usize);
                        }
                        *iccp = bytes;
                        break;
                    }
                }
                i += 1;
            }
        }
    }
    hr
}

// C: ExtractMetadata (the TODO for XMP/EXIF is upstream's too)
unsafe fn extract_metadata(
    factory: &ComPtr<IWICImagingFactory>,
    frame: &ComPtr<IWICBitmapFrameDecode>,
    metadata: &mut Metadata,
) -> HRESULT {
    // SAFETY: forwarded.
    let hr = unsafe { extract_iccp(factory, frame, &mut metadata.iccp.bytes) };
    if failed(hr) {
        metadata_free(metadata);
    }
    hr
}

// -----------------------------------------------------------------------------

// C: HasPalette
fn has_palette(pixel_format: &GUID) -> bool {
    *pixel_format == GUID_WICPixelFormat1bppIndexed
        || *pixel_format == GUID_WICPixelFormat2bppIndexed
        || *pixel_format == GUID_WICPixelFormat4bppIndexed
        || *pixel_format == GUID_WICPixelFormat8bppIndexed
}

// C: HasAlpha
unsafe fn has_alpha(
    factory: &ComPtr<IWICImagingFactory>,
    decoder: &ComPtr<IWICBitmapDecoder>,
    frame: &ComPtr<IWICBitmapFrameDecode>,
    pixel_format: &GUID,
) -> bool {
    if has_palette(pixel_format) {
        let mut frame_palette: ComPtr<IWICPalette> = ComPtr::null();
        let mut global_palette: ComPtr<IWICPalette> = ComPtr::null();
        let mut frame_palette_has_alpha = 0i32;
        let mut global_palette_has_alpha = 0i32;
        // A palette may exist at the frame or container level, check IWICPalette::HasAlpha() for both if present.
        // SAFETY: COM calls on live interface pointers with valid out-parameters.
        unsafe {
            if succeeded(vcall!(factory, create_palette, frame_palette.out()))
                && succeeded(vcall!(frame, copy_palette, frame_palette.get()))
            {
                vcall!(frame_palette, has_alpha, &mut frame_palette_has_alpha);
            }
            if succeeded(vcall!(factory, create_palette, global_palette.out()))
                && succeeded(vcall!(decoder, copy_palette, global_palette.get()))
            {
                vcall!(global_palette, has_alpha, &mut global_palette_has_alpha);
            }
        }
        frame_palette_has_alpha != 0 || global_palette_has_alpha != 0
    } else {
        *pixel_format == GUID_WICPixelFormat32bppRGBA
            || *pixel_format == GUID_WICPixelFormat32bppBGRA
            || *pixel_format == GUID_WICPixelFormat64bppRGBA
            || *pixel_format == GUID_WICPixelFormat64bppBGRA
    }
}

// C: ReadPictureWithWICImpl
fn read_picture_with_wic_impl(
    filename: Option<&str>,
    data: Option<&[u8]>,
    pic: &mut WebPPicture,
    keep_alpha: bool,
    metadata: Option<&mut Metadata>,
) -> bool {
    // From Windows Kits\10\Include\10.0.19041.0\um\wincodec.h
    let k_alpha_containers: [&GUID; 4] =
        [&GUID_ContainerFormatBmp, &GUID_ContainerFormatPng, &GUID_ContainerFormatTiff, &GUID_ContainerFormatWebp];

    let mut hr = S_OK;
    let mut frame: ComPtr<IWICBitmapFrameDecode> = ComPtr::null();
    let mut converter: ComPtr<IWICFormatConverter> = ComPtr::null();
    let mut factory: ComPtr<IWICImagingFactory> = ComPtr::null();
    let mut decoder: ComPtr<IWICBitmapDecoder> = ComPtr::null();
    let mut stream: ComPtr<IStream> = ComPtr::null();
    let mut frame_count: u32 = 0;
    let (mut width, mut height) = (0u32, 0u32);
    let mut rgb: Vec<u8> = Vec::new();
    let mut src_pixel_format = GUID_NULL;
    let mut src_container_format = GUID_NULL;
    let mut importer_idx = 0usize;
    let mut want_alpha = false;

    if filename.is_none() && data.is_none() {
        return false;
    }

    // SAFETY: every call below is a COM / Win32 call on pointers created in this function (owned by `ComPtr`s that
    // release them on every exit path) with valid out-parameters; buffers are sized as the callee is told.
    unsafe {
        create_factory(
            &mut hr,
            &mut factory,
            "Couldn't access Windows Imaging Component (are you running Windows XP SP3 or newer?). \
             Most formats not available. Use -s for the available YUV input.\n",
        );
        // Prepare for image decoding.
        if succeeded(hr) {
            hr = match filename {
                Some(f) => open_input_stream(f, &mut stream),
                None => create_memory_stream(data.unwrap_or(&[]), &mut stream),
            };
        }
        ifs!(hr, vcall!(factory, create_decoder_from_stream, stream.get(), std::ptr::null(), WICDecodeMetadataCacheOnDemand, decoder.out()));
        ifs!(hr, vcall!(decoder, get_frame_count, &mut frame_count));
        if succeeded(hr) {
            if frame_count == 0 {
                eprintln!("No frame found in input file.");
                hr = E_FAIL;
            } else if frame_count > 1 {
                // WIC will be tried before native WebP decoding so avoid duplicating the error message.
                hr = E_FAIL;
            }
        }
        ifs!(hr, vcall!(decoder, get_frame, 0, frame.out()));
        ifs!(hr, vcall!(frame, get_pixel_format, &mut src_pixel_format));
        ifs!(hr, vcall!(decoder, get_container_format, &mut src_container_format));

        if succeeded(hr) && keep_alpha {
            for guid in k_alpha_containers {
                if src_container_format == *guid {
                    want_alpha = has_alpha(&factory, &decoder, &frame, &src_pixel_format);
                    break;
                }
            }
        }

        // Prepare for pixel format conversion (if necessary).
        ifs!(hr, vcall!(factory, create_format_converter, converter.out()));

        let importers: &[WicFormatImporter] =
            if want_alpha { &ALPHA_FORMAT_IMPORTERS } else { &NON_ALPHA_FORMAT_IMPORTERS };
        while hr == S_OK && importer_idx < importers.len() {
            let mut can_convert = 0i32;
            let cchr = vcall!(converter, can_convert, &src_pixel_format, importers[importer_idx].pixel_format, &mut can_convert);
            if succeeded(cchr) && can_convert != 0 {
                break;
            }
            importer_idx += 1;
        }
        if importer_idx >= importers.len() {
            hr = E_FAIL;
        }
        let importer = &importers[importer_idx.min(importers.len() - 1)];

        ifs!(hr, vcall!(
            converter,
            initialize,
            frame.get() as *mut c_void,
            importer.pixel_format,
            WICBitmapDitherTypeNone,
            std::ptr::null_mut(),
            0.0,
            WICBitmapPaletteTypeCustom
        ));

        // Decode.
        ifs!(hr, vcall!(converter, get_size, &mut width, &mut height));
        let stride: i64 = importer.bytes_per_pixel * width as i64;
        if stride != stride as i32 as i64 || !img_io_util_check_size_arguments_overflow(stride as u64, height as usize) {
            hr = E_FAIL;
        }

        if succeeded(hr) {
            let size = stride as usize * height as usize;
            let mut v: Vec<u8> = Vec::new();
            if v.try_reserve_exact(size).is_err() {
                hr = E_OUTOFMEMORY;
            } else {
                v.resize(size, 0);
                rgb = v;
            }
        }
        // `(UINT)stride * height` in C (32-bit arithmetic).
        ifs!(hr, vcall!(
            converter,
            copy_pixels,
            std::ptr::null(),
            stride as u32,
            (stride as u32).wrapping_mul(height),
            rgb.as_mut_ptr()
        ));

        // WebP conversion.
        if succeeded(hr) {
            pic.width = width as i32;
            pic.height = height as i32;
            pic.use_argb = 1; // For WIC, we always force to argb
            if !(importer.import)(pic, &rgb, stride as i32) {
                hr = E_FAIL;
            }
        }
        if succeeded(hr) {
            if let Some(md) = metadata {
                hr = extract_metadata(&factory, &frame, md);
                if failed(hr) {
                    eprintln!("Error extracting image metadata using WIC!");
                    webp_picture_free(pic);
                }
            }
        }
    }
    // Cleanup: the `ComPtr`s release in reverse declaration order, `rgb` is freed by its Drop.
    succeeded(hr)
}

/// C: `ReadPictureWithWIC`. Reads an image from `filename` ("-" = stdin), returning the decoded output in `pic`.
/// If `keep_alpha` is true and the image has an alpha channel, the output is RGBA, otherwise RGB.
/// `pic.use_argb` is always forced to true. Returns true on success.
pub fn read_picture_with_wic(
    filename: &str,
    pic: &mut WebPPicture,
    keep_alpha: bool,
    metadata: Option<&mut Metadata>,
) -> bool {
    read_picture_with_wic_impl(Some(filename), None, pic, keep_alpha, metadata)
}

/// C: `ReadWIC`. Same as [`read_picture_with_wic`], but reads from a memory buffer.
pub fn read_wic(data: &[u8], pic: &mut WebPPicture, keep_alpha: bool, metadata: Option<&mut Metadata>) -> bool {
    read_picture_with_wic_impl(None, Some(data), pic, keep_alpha, metadata)
}
