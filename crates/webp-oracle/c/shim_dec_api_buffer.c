// Flat shims over the original decoder's buffer / option validation (src/dec/buffer_dec.c, webp_dec.c).
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include "src/dec/webpi_dec.h"
#include "src/webp/decode.h"

static void load_options(WebPDecoderOptions* o, const int* v) {
  memset(o, 0, sizeof(*o));
  o->bypass_filtering = v[0]; o->no_fancy_upsampling = v[1]; o->use_cropping = v[2];
  o->crop_left = v[3]; o->crop_top = v[4]; o->crop_width = v[5]; o->crop_height = v[6];
  o->use_scaling = v[7]; o->scaled_width = v[8]; o->scaled_height = v[9]; o->use_threads = v[10];
  o->dithering_strength = v[11]; o->flip = v[12]; o->alpha_dithering_strength = v[13];
}

// v = [colorspace, in_w, in_h, <14 option ints>]
int shim_dec_validate_config(const int* v) {
  WebPDecoderConfig c;
  if (!WebPInitDecoderConfig(&c)) return -1;
  c.output.colorspace = (WEBP_CSP_MODE)v[0];
  c.input.width = v[1]; c.input.height = v[2];
  load_options(&c.options, v + 3);
  return WebPValidateDecoderConfig(&c);
}

int shim_dec_check_crop(int iw, int ih, int x, int y, int w, int h) {
  return WebPCheckCropDimensions(iw, ih, x, y, w, h);
}

// out: [ret, use_cropping, crop_left, crop_right, crop_top, crop_bottom, mb_w, mb_h, use_scaling, scaled_w,
//       scaled_h, bypass_filtering, fancy_upsampling]
int shim_dec_io_init_from_options(int width, int height, int use_opt, const int* opt, int src_colorspace, int* out) {
  VP8Io io;
  WebPDecoderOptions o;
  int ret;
  memset(&io, 0, sizeof(io));
  io.width = width; io.height = height;
  if (use_opt) load_options(&o, opt);
  ret = WebPIoInitFromOptions(use_opt ? &o : NULL, &io, (WEBP_CSP_MODE)src_colorspace);
  out[0] = ret; out[1] = io.use_cropping; out[2] = io.crop_left; out[3] = io.crop_right; out[4] = io.crop_top;
  out[5] = io.crop_bottom; out[6] = io.mb_w; out[7] = io.mb_h; out[8] = io.use_scaling;
  out[9] = io.scaled_width; out[10] = io.scaled_height; out[11] = io.bypass_filtering;
  out[12] = io.fancy_upsampling;
  return ret;
}

// ep = [rgba_stride, rgba_size, y_stride, y_size, u_stride, u_size, v_stride, v_size, a_stride, a_size,
//       null_mask (bit0 rgba, bit1 y, bit2 u, bit3 v, bit4 a)]  (used when ext != 0)
// out: [status, width, height, then
//   RGB modes: rgba_off, stride, size;   YUV modes: y_off,y_stride,y_size, u_off,u_stride,u_size,
//   v_off,v_stride,v_size, a_nonnull, a_off, a_stride, a_size]
// Offsets are relative to the start of the plane's own allocation; for internally allocated memory the
// planes are carved out of one block (y at 0, u at size, v at size+uv, a after), so offsets are relative to the
// block start and the caller normalises.
int shim_dec_alloc_buffer(int w, int h, int use_opt, const int* opt, int mode, int ext, const int* ep, int* out) {
  WebPDecoderOptions o;
  WebPDecBuffer b;
  uint8_t *rb = NULL, *yb = NULL, *ub = NULL, *vb = NULL, *ab = NULL;
  int st, rgb = (mode < MODE_YUV);
  if (use_opt) load_options(&o, opt);
  WebPInitDecBuffer(&b);
  b.colorspace = (WEBP_CSP_MODE)mode;
  b.is_external_memory = ext;
  if (ext) {
    int nm = ep[10];
    if (rgb) {
      if (!(nm & 1)) rb = (uint8_t*)calloc(ep[1] + 1, 1);
      b.u.RGBA.rgba = rb; b.u.RGBA.stride = ep[0]; b.u.RGBA.size = ep[1];
    } else {
      if (!(nm & 2)) yb = (uint8_t*)calloc(ep[3] + 1, 1);
      if (!(nm & 4)) ub = (uint8_t*)calloc(ep[5] + 1, 1);
      if (!(nm & 8)) vb = (uint8_t*)calloc(ep[7] + 1, 1);
      if (!(nm & 16)) ab = (uint8_t*)calloc(ep[9] + 1, 1);
      b.u.YUVA.y = yb; b.u.YUVA.y_stride = ep[2]; b.u.YUVA.y_size = ep[3];
      b.u.YUVA.u = ub; b.u.YUVA.u_stride = ep[4]; b.u.YUVA.u_size = ep[5];
      b.u.YUVA.v = vb; b.u.YUVA.v_stride = ep[6]; b.u.YUVA.v_size = ep[7];
      b.u.YUVA.a = ab; b.u.YUVA.a_stride = ep[8]; b.u.YUVA.a_size = ep[9];
    }
  }
  st = (int)WebPAllocateDecBuffer(w, h, use_opt ? &o : NULL, &b);
  out[0] = st; out[1] = b.width; out[2] = b.height;
  if (st == VP8_STATUS_OK) {
    if (rgb) {
      const uint8_t* base = ext ? rb : b.private_memory;
      out[3] = (int)(b.u.RGBA.rgba - base); out[4] = b.u.RGBA.stride; out[5] = (int)b.u.RGBA.size;
    } else {
      const uint8_t* by = ext ? yb : b.private_memory;
      const uint8_t* bu = ext ? ub : b.private_memory;
      const uint8_t* bv = ext ? vb : b.private_memory;
      const uint8_t* ba = ext ? ab : b.private_memory;
      out[3] = (int)(b.u.YUVA.y - by); out[4] = b.u.YUVA.y_stride; out[5] = (int)b.u.YUVA.y_size;
      out[6] = (int)(b.u.YUVA.u - bu); out[7] = b.u.YUVA.u_stride; out[8] = (int)b.u.YUVA.u_size;
      out[9] = (int)(b.u.YUVA.v - bv); out[10] = b.u.YUVA.v_stride; out[11] = (int)b.u.YUVA.v_size;
      out[12] = b.u.YUVA.a != NULL;
      out[13] = b.u.YUVA.a ? (int)(b.u.YUVA.a - ba) : 0; out[14] = b.u.YUVA.a_stride; out[15] = (int)b.u.YUVA.a_size;
    }
  }
  WebPFreeDecBuffer(&b);
  free(rb); free(yb); free(ub); free(vb); free(ab);
  return st;
}
