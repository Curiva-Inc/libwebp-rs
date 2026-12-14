// Mirrors the incremental-decoding API of src/webp/decode.h (WebPIDecoder) over `webp::dec::idec`; BSD-3-Clause
// (libwebp). External output memory is copied in once and synchronised back to the caller after every
// WebPIAppend/WebPIUpdate; internally allocated output lives in one `malloc` block mirrored the same way.
use crate::abi::*;
use crate::decode::{buffer_in, features_out, options_in, status_to_c};
use std::os::raw::c_int;
use std::ptr;
use webp::dec::buffer as rb;
use webp::dec::idec as ri;

pub struct IDecHandle {
    pub(crate) idec: ri::WebPIDecoder,
    /// The caller's buffer struct that receives the output (WebPINewDecoder(buf) / WebPIDecode(config)), or NULL.
    out: *mut WebPDecBuffer,
    /// The C view of the output when `out` is NULL.
    cbuf: WebPDecBuffer,
    /// Plane bases in C memory (the caller's external planes, or `own_block`'s planes).
    base: [*mut u8; 4],
    own_block: *mut u8,
    external: bool,
}

fn zero_buf() -> WebPDecBuffer {
    // SAFETY: all-zero is a valid `WebPDecBuffer` (NULL pointers, zero sizes).
    unsafe { std::mem::zeroed() }
}

impl IDecHandle {
    fn new(
        idec: ri::WebPIDecoder,
        out: *mut WebPDecBuffer,
        base: [*mut u8; 4],
        external: bool,
    ) -> Box<Self> {
        Box::new(IDecHandle {
            idec,
            out,
            cbuf: zero_buf(),
            base,
            own_block: ptr::null_mut(),
            external,
        })
    }

    fn target(&mut self) -> *mut WebPDecBuffer {
        if self.out.is_null() {
            &mut self.cbuf
        } else {
            self.out
        }
    }

    /// C re-reads the caller's output struct while decoding: when the plane pointers of an external buffer were
    /// replaced since the last call, continue decoding into the replacement (copied in now).
    ///
    /// # Safety
    /// `self.out` (if non-NULL) must be a valid output struct whose (new) planes are valid for their declared sizes.
    unsafe fn rebind(&mut self) {
        if self.out.is_null() || !self.external {
            return;
        }
        // SAFETY: `out` is the caller's valid struct (see above).
        let c = unsafe { ptr::read(self.out) };
        // Cheap check first: only when a plane pointer changed is the buffer copied in again.
        // SAFETY: reading the union member that matches the colorspace.
        let cur = unsafe {
            if rb::webp_is_rgb_mode(c.colorspace) {
                [c.u.rgba.rgba, ptr::null_mut(), ptr::null_mut(), ptr::null_mut()]
            } else {
                [c.u.yuva.y, c.u.yuva.u, c.u.yuva.v, c.u.yuva.a]
            }
        };
        if cur == self.base {
            return;
        }
        let (rout, bases) = buffer_in(&c, None);
        let base = if rb::webp_is_rgb_mode(rout.colorspace) {
            [bases.rgba, ptr::null_mut(), ptr::null_mut(), ptr::null_mut()]
        } else {
            bases.planes
        };
        if base != self.base && self.idec.replace_user_output(rout) {
            self.base = base;
        }
    }

    /// Copies the decoder's current output into C memory and refreshes the C struct.
    ///
    /// # Safety
    /// `self.out` (if any) and the external planes in `self.base` must still be valid for writes.
    unsafe fn sync(&mut self) {
        let Some(r) = self.idec.decoded_area().0.cloned() else {
            return;
        };
        let rgb = (0..rb::MODE_YUV).contains(&r.colorspace);
        let planes: Vec<&Vec<u8>> = if rgb {
            vec![&r.rgba.rgba]
        } else {
            vec![&r.yuva.y, &r.yuva.u, &r.yuva.v, &r.yuva.a]
        };
        let offs: Vec<usize> = if rgb {
            vec![r.rgba.offset]
        } else {
            vec![r.yuva.y_off, r.yuva.u_off, r.yuva.v_off, r.yuva.a_off]
        };
        if !self.external && self.own_block.is_null() && planes.iter().any(|p| !p.is_empty()) {
            let total: usize = planes.iter().map(|p| p.len()).sum();
            let block = c_malloc(total);
            if block.is_null() {
                return;
            }
            let mut at = 0usize;
            for (i, p) in planes.iter().enumerate() {
                self.base[i] = if p.is_empty() {
                    ptr::null_mut()
                } else {
                    block.wrapping_add(at)
                };
                at += p.len();
            }
            self.own_block = block;
        }
        for (i, p) in planes.iter().enumerate() {
            if !self.base[i].is_null() && !p.is_empty() {
                // SAFETY: the base plane holds `p.len()` bytes (external: declared size, copied in with that
                // length; internal: carved out of the block sized from the same lengths).
                unsafe { ptr::copy_nonoverlapping(p.as_ptr(), self.base[i], p.len()) };
            }
        }
        let base = self.base;
        let at = |i: usize| {
            if base[i].is_null() {
                ptr::null_mut()
            } else {
                base[i].wrapping_add(offs[i])
            }
        };
        let own = self.own_block;
        let t = self.target();
        // SAFETY: `t` is the handle's own struct or the caller's valid, writable struct.
        unsafe {
            (*t).colorspace = r.colorspace;
            (*t).width = r.width;
            (*t).height = r.height;
            (*t).is_external_memory = r.is_external_memory;
            if rgb {
                (*t).u.rgba = WebPRGBABuffer {
                    rgba: at(0),
                    stride: r.rgba.stride,
                    size: r.rgba.size,
                };
            } else {
                let y = &r.yuva;
                (*t).u.yuva = WebPYUVABuffer {
                    y: at(0),
                    u: at(1),
                    v: at(2),
                    a: at(3),
                    y_stride: y.y_stride,
                    u_stride: y.u_stride,
                    v_stride: y.v_stride,
                    a_stride: y.a_stride,
                    y_size: y.y_size,
                    u_size: y.u_size,
                    v_size: y.v_size,
                    a_size: y.a_size,
                };
            }
            if !self.external {
                (*t).private_memory = own;
            }
        }
    }
}

unsafe fn wrap(
    idec: Option<ri::WebPIDecoder>,
    out: *mut WebPDecBuffer,
    base: [*mut u8; 4],
    external: bool,
) -> *mut IDecHandle {
    match idec {
        Some(i) => Box::into_raw(IDecHandle::new(i, out, base, external)),
        None => ptr::null_mut(),
    }
}

// C: src/dec/idec_dec.c:WebPINewDecoder
#[no_mangle]
pub unsafe extern "C" fn WebPINewDecoder(output_buffer: *mut WebPDecBuffer) -> *mut IDecHandle {
    guard(ptr::null_mut(), || {
        if output_buffer.is_null() {
            // SAFETY: plain construction.
            return unsafe {
                wrap(
                    ri::webp_i_new_decoder(None),
                    ptr::null_mut(),
                    [ptr::null_mut(); 4],
                    false,
                )
            };
        }
        // SAFETY: `output_buffer` is a valid `WebPDecBuffer` (C contract).
        unsafe {
            let (rbuf, bases) = buffer_in(&*output_buffer, None);
            let ext = (*output_buffer).is_external_memory != 0;
            let base = if rb::webp_is_rgb_mode(rbuf.colorspace) {
                [
                    bases.rgba,
                    ptr::null_mut(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                ]
            } else {
                bases.planes
            };
            wrap(ri::webp_i_new_decoder(Some(rbuf)), output_buffer, base, ext)
        }
    })
}

// C: src/dec/idec_dec.c:WebPINewRGB
#[no_mangle]
pub unsafe extern "C" fn WebPINewRGB(
    csp: c_int,
    output_buffer: *mut u8,
    output_buffer_size: usize,
    output_stride: c_int,
) -> *mut IDecHandle {
    guard(ptr::null_mut(), || {
        // SAFETY: `output_buffer` is NULL or writable for `output_buffer_size` bytes (C contract).
        unsafe {
            let ext = !output_buffer.is_null();
            let v = ext.then(|| slice_in(output_buffer, output_buffer_size).to_vec());
            wrap(
                ri::webp_i_new_rgb(csp, v, output_buffer_size, output_stride),
                ptr::null_mut(),
                [
                    output_buffer,
                    ptr::null_mut(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                ],
                ext,
            )
        }
    })
}

unsafe fn plane(p: *mut u8, size: usize, stride: c_int) -> Option<ri::IDecPlane> {
    // SAFETY: a non-NULL plane is writable for `size` bytes (C contract).
    (!p.is_null()).then(|| (unsafe { slice_in(p, size) }.to_vec(), size, stride))
}

// C: src/dec/idec_dec.c:WebPINewYUVA
#[no_mangle]
pub unsafe extern "C" fn WebPINewYUVA(
    luma: *mut u8,
    luma_size: usize,
    luma_stride: c_int,
    u: *mut u8,
    u_size: usize,
    u_stride: c_int,
    v: *mut u8,
    v_size: usize,
    v_stride: c_int,
    a: *mut u8,
    a_size: usize,
    a_stride: c_int,
) -> *mut IDecHandle {
    guard(ptr::null_mut(), || {
        // SAFETY: planes valid for their sizes (C contract).
        unsafe {
            let ext = !luma.is_null();
            wrap(
                ri::webp_i_new_yuva(
                    plane(luma, luma_size, luma_stride),
                    plane(u, u_size, u_stride),
                    plane(v, v_size, v_stride),
                    plane(a, a_size, a_stride),
                ),
                ptr::null_mut(),
                [luma, u, v, a],
                ext,
            )
        }
    })
}

// C: src/dec/idec_dec.c:WebPINewYUV
#[no_mangle]
pub unsafe extern "C" fn WebPINewYUV(
    luma: *mut u8,
    luma_size: usize,
    luma_stride: c_int,
    u: *mut u8,
    u_size: usize,
    u_stride: c_int,
    v: *mut u8,
    v_size: usize,
    v_stride: c_int,
) -> *mut IDecHandle {
    // SAFETY: forwarded C contract.
    unsafe {
        WebPINewYUVA(
            luma,
            luma_size,
            luma_stride,
            u,
            u_size,
            u_stride,
            v,
            v_size,
            v_stride,
            ptr::null_mut(),
            0,
            0,
        )
    }
}

// C: src/dec/idec_dec.c:WebPIDecode
#[no_mangle]
pub unsafe extern "C" fn WebPIDecode(
    data: *const u8,
    data_size: usize,
    config: *mut WebPDecoderConfig,
) -> *mut IDecHandle {
    guard(ptr::null_mut(), || {
        // SAFETY: `data` readable for `data_size`; `config` NULL or a valid config (C contract).
        unsafe {
            let d = (!data.is_null() && data_size > 0).then(|| slice_in(data, data_size));
            if config.is_null() {
                return wrap(
                    ri::webp_i_decode(d, None),
                    ptr::null_mut(),
                    [ptr::null_mut(); 4],
                    false,
                );
            }
            let c = ptr::read(config);
            let (rout, bases) = buffer_in(&c.output, None);
            let ext = c.output.is_external_memory != 0;
            let base = if rb::webp_is_rgb_mode(rout.colorspace) {
                [
                    bases.rgba,
                    ptr::null_mut(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                ]
            } else {
                bases.planes
            };
            let rc = rb::WebPDecoderConfig {
                input: rb::WebPBitstreamFeatures::default(),
                output: rout,
                options: options_in(&c.options),
            };
            let idec = ri::webp_i_decode(d, Some(rc));
            if let Some(i) = &idec {
                if let Some(cfg) = i.config() {
                    features_out(&cfg.input, &mut (*config).input);
                }
            }
            wrap(idec, &mut (*config).output, base, ext)
        }
    })
}

// C: src/dec/idec_dec.c:WebPIDelete
#[no_mangle]
pub unsafe extern "C" fn WebPIDelete(idec: *mut IDecHandle) {
    if idec.is_null() {
        return;
    }
    // SAFETY: from `Box::into_raw` in this module, not used again. The block mirrored for internal output is
    // freed here only when the output struct is the decoder's own (otherwise the caller frees it with
    // WebPFreeDecBuffer, as upstream).
    unsafe {
        let h = Box::from_raw(idec);
        if h.out.is_null() {
            c_free(h.own_block);
        }
    }
}

unsafe fn feed(idec: *mut IDecHandle, data: *const u8, data_size: usize, append: bool) -> c_int {
    if idec.is_null() || data.is_null() {
        return status_to_c(webp::types::VP8StatusCode::InvalidParam);
    }
    guard(status_to_c(webp::types::VP8StatusCode::OutOfMemory), || {
        // SAFETY: valid handle; `data` readable for `data_size` bytes (C contract).
        unsafe {
            let d = slice_in(data, data_size);
            let h = &mut *idec;
            h.rebind();
            let st = if append {
                h.idec.append(d)
            } else {
                h.idec.update(d)
            };
            h.sync();
            status_to_c(st)
        }
    })
}

// C: src/dec/idec_dec.c:WebPIAppend
#[no_mangle]
pub unsafe extern "C" fn WebPIAppend(
    idec: *mut IDecHandle,
    data: *const u8,
    data_size: usize,
) -> c_int {
    // SAFETY: forwarded C contract.
    unsafe { feed(idec, data, data_size, true) }
}

// C: src/dec/idec_dec.c:WebPIUpdate
#[no_mangle]
pub unsafe extern "C" fn WebPIUpdate(
    idec: *mut IDecHandle,
    data: *const u8,
    data_size: usize,
) -> c_int {
    // SAFETY: forwarded C contract.
    unsafe { feed(idec, data, data_size, false) }
}

// C: src/dec/idec_dec.c:WebPIDecGetRGB
#[no_mangle]
pub unsafe extern "C" fn WebPIDecGetRGB(
    idec: *const IDecHandle,
    last_y: *mut c_int,
    width: *mut c_int,
    height: *mut c_int,
    stride: *mut c_int,
) -> *mut u8 {
    if idec.is_null() {
        return ptr::null_mut();
    }
    // SAFETY: valid handle; out-parameters are optional and writable when non-NULL (C contract).
    unsafe {
        let h = &*idec;
        let Some(v) = h.idec.dec_get_rgb() else {
            return ptr::null_mut();
        };
        if !last_y.is_null() {
            *last_y = v.last_y;
        }
        if !width.is_null() {
            *width = v.width;
        }
        if !height.is_null() {
            *height = v.height;
        }
        if !stride.is_null() {
            *stride = v.stride;
        }
        if h.base[0].is_null() {
            ptr::null_mut()
        } else {
            h.base[0].wrapping_add(v.offset)
        }
    }
}

// C: src/dec/idec_dec.c:WebPIDecGetYUVA
#[no_mangle]
pub unsafe extern "C" fn WebPIDecGetYUVA(
    idec: *const IDecHandle,
    last_y: *mut c_int,
    u: *mut *mut u8,
    v: *mut *mut u8,
    a: *mut *mut u8,
    width: *mut c_int,
    height: *mut c_int,
    stride: *mut c_int,
    uv_stride: *mut c_int,
    a_stride: *mut c_int,
) -> *mut u8 {
    if idec.is_null() {
        return ptr::null_mut();
    }
    // SAFETY: valid handle; out-parameters are optional and writable when non-NULL (C contract).
    unsafe {
        let h = &*idec;
        let Some(s) = h.idec.dec_get_yuva() else {
            return ptr::null_mut();
        };
        let at = |i: usize, off: usize| {
            if h.base[i].is_null() {
                ptr::null_mut()
            } else {
                h.base[i].wrapping_add(off)
            }
        };
        if !last_y.is_null() {
            *last_y = s.last_y;
        }
        if !u.is_null() {
            *u = at(1, s.u_off);
        }
        if !v.is_null() {
            *v = at(2, s.v_off);
        }
        if !a.is_null() {
            *a = at(3, s.a_off);
        }
        if !width.is_null() {
            *width = s.width;
        }
        if !height.is_null() {
            *height = s.height;
        }
        if !stride.is_null() {
            *stride = s.stride;
        }
        if !uv_stride.is_null() {
            *uv_stride = s.uv_stride;
        }
        if !a_stride.is_null() {
            *a_stride = s.a_stride;
        }
        at(0, s.y_off)
    }
}

// C: src/dec/idec_dec.c:WebPIDecodedArea
#[no_mangle]
pub unsafe extern "C" fn WebPIDecodedArea(
    idec: *const IDecHandle,
    left: *mut c_int,
    top: *mut c_int,
    width: *mut c_int,
    height: *mut c_int,
) -> *const WebPDecBuffer {
    // SAFETY: valid handle (or NULL); out-parameters optional and writable when non-NULL.
    unsafe {
        let (buf, _, _, w, h) = if idec.is_null() {
            (None, 0, 0, 0, 0)
        } else {
            (*idec).idec.decoded_area()
        };
        if !left.is_null() {
            *left = 0;
        }
        if !top.is_null() {
            *top = 0;
        }
        if !width.is_null() {
            *width = w;
        }
        if !height.is_null() {
            *height = h;
        }
        if buf.is_none() {
            return ptr::null();
        }
        let hdl = &*idec;
        if hdl.out.is_null() {
            &hdl.cbuf
        } else {
            hdl.out
        }
    }
}
