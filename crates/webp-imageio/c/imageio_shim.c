// Flat C shim over the ORIGINAL libwebp imageio/ readers+writers and examples/example_util (test-only).
#define _GNU_SOURCE
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "../imageio/image_dec.h"
#include "../imageio/image_enc.h"
#include "../imageio/pnmdec.h"
#include "../imageio/imageio_util.h"
#include "../examples/example_util.h"
#include "webp/decode.h"
#include "webp/encode.h"

typedef struct {
  WebPPicture pic;
  Metadata meta;
  int ok;
} ShimImage;

ShimImage* shim_read(const uint8_t* data, size_t n, int keep_alpha, int use_argb, int want_meta) {
  ShimImage* s = (ShimImage*)calloc(1, sizeof(*s));
  MetadataInit(&s->meta);
  s->ok = WebPReadImage(data, n, &s->pic, keep_alpha, use_argb, want_meta ? &s->meta : NULL);
  return s;
}
int shim_ok(const ShimImage* s) { return s->ok; }
int shim_width(const ShimImage* s) { return s->pic.width; }
int shim_height(const ShimImage* s) { return s->pic.height; }
int shim_use_argb(const ShimImage* s) { return s->pic.use_argb; }
int shim_colorspace(const ShimImage* s) { return s->pic.colorspace; }
// Copies tightly packed rows.
void shim_get_argb(const ShimImage* s, uint32_t* out) {
  int y;
  for (y = 0; y < s->pic.height; ++y)
    memcpy(out + (size_t)y * s->pic.width, s->pic.argb + (size_t)y * s->pic.argb_stride,
           s->pic.width * sizeof(uint32_t));
}
void shim_get_yuva(const ShimImage* s, uint8_t* y, uint8_t* u, uint8_t* v, uint8_t* a) {
  int j;
  const int uvw = (s->pic.width + 1) / 2, uvh = (s->pic.height + 1) / 2;
  for (j = 0; j < s->pic.height; ++j) {
    memcpy(y + (size_t)j * s->pic.width, s->pic.y + (size_t)j * s->pic.y_stride, s->pic.width);
    if (a != NULL && s->pic.a != NULL)
      memcpy(a + (size_t)j * s->pic.width, s->pic.a + (size_t)j * s->pic.a_stride, s->pic.width);
  }
  for (j = 0; j < uvh; ++j) {
    memcpy(u + (size_t)j * uvw, s->pic.u + (size_t)j * s->pic.uv_stride, uvw);
    memcpy(v + (size_t)j * uvw, s->pic.v + (size_t)j * s->pic.uv_stride, uvw);
  }
}
int shim_has_a(const ShimImage* s) { return s->pic.a != NULL; }
size_t shim_meta(const ShimImage* s, int kind, const uint8_t** out) {
  const MetadataPayload* p = (kind == 0) ? &s->meta.exif : (kind == 1) ? &s->meta.iccp : &s->meta.xmp;
  *out = p->bytes;
  return p->size;
}
void shim_free(ShimImage* s) {
  MetadataFree(&s->meta);
  WebPPictureFree(&s->pic);
  free(s);
}

int shim_guess_type(const uint8_t* data, size_t n) { return (int)WebPGuessImageType(data, n); }
int shim_pnm_dims(const uint8_t* data, size_t n, int* w, int* h) { return ReadPnmDimensions(data, n, w, h); }

// Writes `buffer` with the original writer `fmt` into a heap buffer. Returns the C writer's return value;
// *out/*out_size receive the bytes (caller frees with shim_free_bytes).
int shim_write(int fmt, int colorspace, int width, int height, uint8_t* rgba, int stride, uint8_t* y,
               int y_stride, uint8_t* u, uint8_t* v, int uv_stride, uint8_t* a, int a_stride,
               uint8_t** out, size_t* out_size) {
  WebPDecBuffer b;
  FILE* f;
  int ok;
  char* mem = NULL;
  size_t mem_size = 0;
  memset(&b, 0, sizeof(b));
  b.colorspace = (WEBP_CSP_MODE)colorspace;
  b.width = width;
  b.height = height;
  if (colorspace >= MODE_YUV) {
    b.u.YUVA.y = y; b.u.YUVA.u = u; b.u.YUVA.v = v; b.u.YUVA.a = a;
    b.u.YUVA.y_stride = y_stride; b.u.YUVA.u_stride = uv_stride; b.u.YUVA.v_stride = uv_stride;
    b.u.YUVA.a_stride = a_stride;
  } else {
    b.u.RGBA.rgba = rgba; b.u.RGBA.stride = stride;
  }
  f = open_memstream(&mem, &mem_size);
  switch ((WebPOutputFileFormat)fmt) {
    case PNG: ok = WebPWritePNG(f, &b); break;
    case PAM: ok = WebPWritePAM(f, &b); break;
    case PPM: ok = WebPWritePPM(f, &b); break;
    case PGM: ok = WebPWritePGM(f, &b); break;
    case BMP: ok = WebPWriteBMP(f, &b); break;
    case TIFF: ok = WebPWriteTIFF(f, &b); break;
    case RAW_YUV: ok = WebPWriteYUV(f, &b); break;
    case ALPHA_PLANE_ONLY: ok = WebPWriteAlphaPlane(f, &b); break;
    case RGBA_4444: ok = WebPWrite16bAsPGM(f, &b); break;
    default: ok = 0; break;
  }
  fclose(f);
  *out = (uint8_t*)mem;
  *out_size = mem_size;
  return ok;
}
void shim_free_bytes(uint8_t* p) { free(p); }

uint32_t shim_get_uint(const char* v, int base, int* error) { return ExUtilGetUInt(v, base, error); }
int shim_get_int(const char* v, int base, int* error) { return ExUtilGetInt(v, base, error); }
float shim_get_float(const char* v, int* error) { return ExUtilGetFloat(v, error); }
int shim_get_ints(const char* v, int base, int max_output, int output[]) {
  return ExUtilGetInts(v, base, max_output, output);
}
int shim_check_size(uint64_t stride, size_t height) {
  return ImgIoUtilCheckSizeArgumentsOverflow(stride, height);
}
