// Hand-written COM / Win32 declarations for the Windows Imaging Component (WIC) readers and writers.
// Copyright Google Inc. (the interfaces' use mirrors imageio/wicdec.c and imageio/image_enc.c); BSD-3-Clause.
//! Minimal FFI for WIC: no third-party crate, only the calls the original `wicdec.c` / `image_enc.c` make.
//!
//! Every vtable below lists *all* methods up to the last one used, in the SDK's order (unused ones are opaque
//! pointers). `cargo xtask check-wic-bindings` compiles C `_Static_assert`s of every slot against the mingw-w64
//! `wincodec.h` and compares every GUID with the header, so a wrong slot number or GUID is a build-time finding.
#![allow(unsafe_code)]
#![allow(non_snake_case, non_camel_case_types, non_upper_case_globals, dead_code)]

use std::ffi::c_void;

pub type HRESULT = i32;
pub type P = *const c_void;

pub const S_OK: HRESULT = 0;
pub const E_FAIL: HRESULT = 0x8000_4005u32 as i32;
pub const E_OUTOFMEMORY: HRESULT = 0x8007_000Eu32 as i32;
pub const E_INVALIDARG: HRESULT = 0x8007_0057u32 as i32;
pub const REGDB_E_CLASSNOTREG: HRESULT = 0x8004_0154u32 as i32;
pub const WINCODEC_ERR_UNSUPPORTEDOPERATION: HRESULT = 0x8898_2f81u32 as i32;

pub fn succeeded(hr: HRESULT) -> bool {
    hr >= 0
}
pub fn failed(hr: HRESULT) -> bool {
    hr < 0
}

pub const GMEM_MOVEABLE: u32 = 0x0002;
pub const CLSCTX_INPROC_SERVER: u32 = 1;
pub const STGM_READ: u32 = 0;
pub const STGM_WRITE: u32 = 1;
pub const STGM_CREATE: u32 = 0x1000;
pub const STD_OUTPUT_HANDLE: u32 = -11i32 as u32;
pub const WICDecodeMetadataCacheOnDemand: u32 = 0;
pub const WICBitmapEncoderNoCache: u32 = 2;
pub const WICBitmapDitherTypeNone: u32 = 0;
pub const WICBitmapPaletteTypeCustom: u32 = 0;
pub const WICColorContextProfile: u32 = 1;

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct GUID {
    pub data1: u32,
    pub data2: u16,
    pub data3: u16,
    pub data4: [u8; 8],
}

const fn guid(d1: u32, d2: u16, d3: u16, d4: [u8; 8]) -> GUID {
    GUID { data1: d1, data2: d2, data3: d3, data4: d4 }
}

// GUIDs (checked against wincodec.h by cargo xtask check-wic-bindings; names are the header's).
pub const CLSID_WICImagingFactory: GUID = guid(0xcacaf262, 0x9370, 0x4615, [0xa1, 0x3b, 0x9f, 0x55, 0x39, 0xda, 0x4c, 0x0a]);
pub const IID_IWICImagingFactory: GUID = guid(0xec5ec8a9, 0xc395, 0x4314, [0x9c, 0x77, 0x54, 0xd7, 0xa9, 0x35, 0xff, 0x70]);
pub const GUID_WICPixelFormat1bppIndexed: GUID = guid(0x6fddc324, 0x4e03, 0x4bfe, [0xb1, 0x85, 0x3d, 0x77, 0x76, 0x8d, 0xc9, 0x01]);
pub const GUID_WICPixelFormat2bppIndexed: GUID = guid(0x6fddc324, 0x4e03, 0x4bfe, [0xb1, 0x85, 0x3d, 0x77, 0x76, 0x8d, 0xc9, 0x02]);
pub const GUID_WICPixelFormat4bppIndexed: GUID = guid(0x6fddc324, 0x4e03, 0x4bfe, [0xb1, 0x85, 0x3d, 0x77, 0x76, 0x8d, 0xc9, 0x03]);
pub const GUID_WICPixelFormat8bppIndexed: GUID = guid(0x6fddc324, 0x4e03, 0x4bfe, [0xb1, 0x85, 0x3d, 0x77, 0x76, 0x8d, 0xc9, 0x04]);
pub const GUID_WICPixelFormat24bppBGR: GUID = guid(0x6fddc324, 0x4e03, 0x4bfe, [0xb1, 0x85, 0x3d, 0x77, 0x76, 0x8d, 0xc9, 0x0c]);
pub const GUID_WICPixelFormat24bppRGB: GUID = guid(0x6fddc324, 0x4e03, 0x4bfe, [0xb1, 0x85, 0x3d, 0x77, 0x76, 0x8d, 0xc9, 0x0d]);
pub const GUID_WICPixelFormat32bppBGRA: GUID = guid(0x6fddc324, 0x4e03, 0x4bfe, [0xb1, 0x85, 0x3d, 0x77, 0x76, 0x8d, 0xc9, 0x0f]);
pub const GUID_WICPixelFormat32bppRGBA: GUID = guid(0xf5c7ad2d, 0x6a8d, 0x43dd, [0xa7, 0xa8, 0xa2, 0x99, 0x35, 0x26, 0x1a, 0xe9]);
pub const GUID_WICPixelFormat64bppRGBA: GUID = guid(0x6fddc324, 0x4e03, 0x4bfe, [0xb1, 0x85, 0x3d, 0x77, 0x76, 0x8d, 0xc9, 0x16]);
pub const GUID_WICPixelFormat64bppBGRA: GUID = guid(0x1562ff7c, 0xd352, 0x46f9, [0x97, 0x9e, 0x42, 0x97, 0x6b, 0x79, 0x22, 0x46]);
pub const GUID_ContainerFormatBmp: GUID = guid(0x0af1d87e, 0xfcfe, 0x4188, [0xbd, 0xeb, 0xa7, 0x90, 0x64, 0x71, 0xcb, 0xe3]);
pub const GUID_ContainerFormatPng: GUID = guid(0x1b7cfaf4, 0x713f, 0x473c, [0xbb, 0xcd, 0x61, 0x37, 0x42, 0x5f, 0xae, 0xaf]);
pub const GUID_ContainerFormatTiff: GUID = guid(0x163bcc30, 0xe2e9, 0x4f0b, [0x96, 0x1d, 0xa3, 0xe9, 0xfd, 0xb7, 0x88, 0xa3]);
pub const GUID_ContainerFormatWebp: GUID = guid(0xe094b0e2, 0x67f2, 0x45b3, [0xb0, 0xea, 0x11, 0x53, 0x37, 0xca, 0x7c, 0xf3]);
pub const GUID_NULL: GUID = guid(0, 0, 0, [0; 8]);

// ---- interfaces ----

#[repr(C)]
pub struct IUnknownVtbl {
    pub query_interface: P,
    pub add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    pub release: unsafe extern "system" fn(*mut c_void) -> u32,
}
#[repr(C)]
pub struct IUnknown {
    pub vtbl: *const IUnknownVtbl,
}

/// IStream is only ever passed around and released, never called.
#[repr(C)]
pub struct IStream {
    pub vtbl: *const IUnknownVtbl,
}

type Hr = HRESULT;
type This = *mut c_void;

macro_rules! interface {
    ($name:ident, $vtbl:ident { $($field:ident : $ty:ty),* $(,)? }) => {
        #[repr(C)]
        pub struct $vtbl {
            pub unk: IUnknownVtbl,
            $(pub $field: $ty,)*
        }
        #[repr(C)]
        pub struct $name {
            pub vtbl: *const $vtbl,
        }
    };
}

interface!(IWICImagingFactory, IWICImagingFactoryVtbl {
    create_decoder_from_filename: P,
    create_decoder_from_stream: unsafe extern "system" fn(This, *mut IStream, *const GUID, u32, *mut *mut IWICBitmapDecoder) -> Hr,
    create_decoder_from_file_handle: P,
    create_component_info: P,
    create_decoder: P,
    create_encoder: unsafe extern "system" fn(This, *const GUID, *const GUID, *mut *mut IWICBitmapEncoder) -> Hr,
    create_palette: unsafe extern "system" fn(This, *mut *mut IWICPalette) -> Hr,
    create_format_converter: unsafe extern "system" fn(This, *mut *mut IWICFormatConverter) -> Hr,
    create_bitmap_scaler: P,
    create_bitmap_clipper: P,
    create_bitmap_flip_rotator: P,
    create_stream: P,
    create_color_context: unsafe extern "system" fn(This, *mut *mut IWICColorContext) -> Hr,
});

interface!(IWICBitmapDecoder, IWICBitmapDecoderVtbl {
    query_capability: P,
    initialize: P,
    get_container_format: unsafe extern "system" fn(This, *mut GUID) -> Hr,
    get_decoder_info: P,
    copy_palette: unsafe extern "system" fn(This, *mut IWICPalette) -> Hr,
    get_metadata_query_reader: P,
    get_preview: P,
    get_color_contexts: P,
    get_thumbnail: P,
    get_frame_count: unsafe extern "system" fn(This, *mut u32) -> Hr,
    get_frame: unsafe extern "system" fn(This, u32, *mut *mut IWICBitmapFrameDecode) -> Hr,
});

interface!(IWICBitmapFrameDecode, IWICBitmapFrameDecodeVtbl {
    get_size: P,
    get_pixel_format: unsafe extern "system" fn(This, *mut GUID) -> Hr,
    get_resolution: P,
    copy_palette: unsafe extern "system" fn(This, *mut IWICPalette) -> Hr,
    copy_pixels: P,
    get_metadata_query_reader: P,
    get_color_contexts: unsafe extern "system" fn(This, u32, *mut *mut IWICColorContext, *mut u32) -> Hr,
});

interface!(IWICFormatConverter, IWICFormatConverterVtbl {
    get_size: unsafe extern "system" fn(This, *mut u32, *mut u32) -> Hr,
    get_pixel_format: P,
    get_resolution: P,
    copy_palette: P,
    copy_pixels: unsafe extern "system" fn(This, *const c_void, u32, u32, *mut u8) -> Hr,
    initialize: unsafe extern "system" fn(This, *mut c_void, *const GUID, u32, *mut IWICPalette, f64, u32) -> Hr,
    can_convert: unsafe extern "system" fn(This, *const GUID, *const GUID, *mut i32) -> Hr,
});

interface!(IWICPalette, IWICPaletteVtbl {
    initialize_predefined: P,
    initialize_custom: P,
    initialize_from_bitmap: P,
    initialize_from_palette: P,
    get_type: P,
    get_color_count: P,
    get_colors: P,
    is_black_white: P,
    is_grayscale: P,
    has_alpha: unsafe extern "system" fn(This, *mut i32) -> Hr,
});

interface!(IWICColorContext, IWICColorContextVtbl {
    initialize_from_filename: P,
    initialize_from_memory: P,
    initialize_from_exif_color_space: P,
    get_type: unsafe extern "system" fn(This, *mut u32) -> Hr,
    get_profile_bytes: unsafe extern "system" fn(This, u32, *mut u8, *mut u32) -> Hr,
});

interface!(IWICBitmapEncoder, IWICBitmapEncoderVtbl {
    initialize: unsafe extern "system" fn(This, *mut IStream, u32) -> Hr,
    get_container_format: P,
    get_encoder_info: P,
    set_color_contexts: P,
    set_palette: P,
    set_thumbnail: P,
    set_preview: P,
    create_new_frame: unsafe extern "system" fn(This, *mut *mut IWICBitmapFrameEncode, *mut *mut c_void) -> Hr,
    commit: unsafe extern "system" fn(This) -> Hr,
});

interface!(IWICBitmapFrameEncode, IWICBitmapFrameEncodeVtbl {
    initialize: unsafe extern "system" fn(This, *mut c_void) -> Hr,
    set_size: unsafe extern "system" fn(This, u32, u32) -> Hr,
    set_resolution: P,
    set_pixel_format: unsafe extern "system" fn(This, *mut GUID) -> Hr,
    set_color_contexts: P,
    set_palette: P,
    set_thumbnail: P,
    write_pixels: unsafe extern "system" fn(This, u32, u32, u32, *const u8) -> Hr,
    write_source: P,
    commit: unsafe extern "system" fn(This) -> Hr,
});

/// Owning COM interface pointer: `Release()` on drop (C: `if (p != NULL) IUnknown_Release(p)`).
pub struct ComPtr<T>(*mut T);

impl<T> ComPtr<T> {
    pub fn null() -> Self {
        ComPtr(std::ptr::null_mut())
    }
    pub fn get(&self) -> *mut T {
        self.0
    }
    pub fn is_null(&self) -> bool {
        self.0.is_null()
    }
    /// For `Create*(&mut ptr)` out-parameters.
    pub fn out(&mut self) -> *mut *mut T {
        &mut self.0
    }
}

impl<T> Drop for ComPtr<T> {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: every COM interface pointer starts with a vtable whose first three slots are IUnknown's, and
            // `self.0` is a live reference obtained from COM that this wrapper owns.
            unsafe {
                let u = self.0 as *mut IUnknown;
                ((*(*u).vtbl).release)(u as *mut c_void);
            }
        }
    }
}

/// `((*p).vtbl.method)(p, args...)`; must be used inside `unsafe` with a live non-null interface pointer.
#[macro_export]
macro_rules! vcall {
    ($p:expr, $method:ident $(, $arg:expr)* $(,)?) => {{
        let p = $p.get();
        ((*(*p).vtbl).$method)(p as *mut ::std::ffi::c_void $(, $arg)*)
    }};
}

/// C's `IFS(fn)`: run `expr` only while `hr` is still a success, print `<expr> failed %08lx` on failure.
#[macro_export]
macro_rules! ifs {
    ($hr:expr, $e:expr) => {
        if $crate::wic_win32::succeeded($hr) {
            $hr = $e;
            if $crate::wic_win32::failed($hr) {
                eprintln!("{} failed {:08x}", stringify!($e), $hr as u32);
            }
        }
    };
}

#[link(name = "ole32")]
extern "system" {
    pub fn CoInitialize(reserved: *mut c_void) -> HRESULT;
    pub fn CoCreateInstance(clsid: *const GUID, outer: *mut c_void, ctx: u32, iid: *const GUID, out: *mut *mut c_void) -> HRESULT;
    pub fn CreateStreamOnHGlobal(hglobal: *mut c_void, delete_on_release: i32, out: *mut *mut IStream) -> HRESULT;
    pub fn GetHGlobalFromStream(stream: *mut IStream, out: *mut *mut c_void) -> HRESULT;
}

#[link(name = "kernel32")]
extern "system" {
    pub fn GlobalAlloc(flags: u32, bytes: usize) -> *mut c_void;
    pub fn GlobalLock(h: *mut c_void) -> *mut c_void;
    pub fn GlobalUnlock(h: *mut c_void) -> i32;
    pub fn GlobalFree(h: *mut c_void) -> *mut c_void;
    pub fn GlobalSize(h: *mut c_void) -> usize;
    pub fn GetStdHandle(which: u32) -> *mut c_void;
    pub fn GetConsoleMode(h: *mut c_void, mode: *mut u32) -> i32;
    pub fn SetConsoleMode(h: *mut c_void, mode: u32) -> i32;
    pub fn WriteFile(h: *mut c_void, buf: *const c_void, len: u32, written: *mut u32, overlapped: *mut c_void) -> i32;
}

#[link(name = "shlwapi")]
extern "system" {
    pub fn SHCreateStreamOnFileW(path: *const u16, mode: u32, out: *mut *mut IStream) -> HRESULT;
}

/// NUL-terminated UTF-16 (C: the `TCHAR` file name of a UNICODE build).
pub fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// C: `CoInitialize` + `CoCreateInstance(CLSID_WICImagingFactory, ...)` including the "class not registered" hint.
///
/// # Safety
/// Calls COM; `factory` receives an owned reference on success.
pub unsafe fn create_factory(hr: &mut HRESULT, factory: &mut ComPtr<IWICImagingFactory>, class_missing_hint: &str) {
    ifs!(*hr, unsafe { CoInitialize(std::ptr::null_mut()) });
    ifs!(*hr, unsafe {
        CoCreateInstance(
            &CLSID_WICImagingFactory,
            std::ptr::null_mut(),
            CLSCTX_INPROC_SERVER,
            &IID_IWICImagingFactory,
            factory.out() as *mut *mut c_void,
        )
    });
    if *hr == REGDB_E_CLASSNOTREG {
        eprint!("{class_missing_hint}");
    }
}
