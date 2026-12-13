// Flat shim over the original incremental decoder (src/dec/idec_dec.c): per-chunk status / last_y / output hash,
// YUV(A) output, WebPIDecode with a config (options, external and "slow" memory).
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include "src/webp/decode.h"

static uint64_t fnv(uint64_t h, const uint8_t* p, size_t n) {
  size_t i;
  for (i = 0; i < n; ++i) { h ^= p[i]; h *= 0x100000001b3ULL; }
  return h;
}

static int idec_bpp(int mode) {
  switch (mode) {
    case MODE_RGB: case MODE_BGR: return 3;
    case MODE_RGBA: case MODE_BGRA: case MODE_ARGB:
    case MODE_rgbA: case MODE_bgrA: case MODE_Argb: return 4;
    case MODE_RGBA_4444: case MODE_RGB_565: case MODE_rgbA_4444: return 2;
    default: return 0;
  }
}

// Hash (and optionally append to out) the decoded area. Returns -1 when no output is available, else last_y.
// *w_out/*h_out receive the buffer dimensions.
static int idec_dump(WebPIDecoder* idec, int mode, int skip_uv, uint64_t* hash, uint8_t* out, size_t cap, size_t* written,
                     int* w_out, int* h_out) {
  int last_y = 0, w = 0, h = 0, stride = 0, uv_stride = 0, a_stride = 0, y;
  uint64_t hh = 0xcbf29ce484222325ULL;
  size_t o = 0;
  *hash = 0;
  if (mode < MODE_YUV) {
    uint8_t* rgba = WebPIDecGetRGB(idec, &last_y, &w, &h, &stride);
    size_t rb;
    if (rgba == NULL) return -1;
    rb = (size_t)w * idec_bpp(mode);
    for (y = 0; y < last_y; ++y) {
      hh = fnv(hh, rgba + (ptrdiff_t)y * stride, rb);
      if (out != NULL && o + rb <= cap) { memcpy(out + o, rgba + (ptrdiff_t)y * stride, rb); o += rb; }
    }
  } else {
    uint8_t *u = NULL, *v = NULL, *a = NULL;
    uint8_t* yp = WebPIDecGetYUVA(idec, &last_y, &u, &v, &a, &w, &h, &stride, &uv_stride, &a_stride);
    int uvw = (w + 1) / 2, uvh = (last_y + 1) / 2;
    if (yp == NULL) return -1;
    if (skip_uv && last_y < h) uvh = 0;  /* rescaled chroma rows may lag behind luma */
    for (y = 0; y < last_y; ++y) {
      hh = fnv(hh, yp + (ptrdiff_t)y * stride, (size_t)w);
      if (out != NULL && o + w <= cap) { memcpy(out + o, yp + (ptrdiff_t)y * stride, w); o += w; }
    }
    for (y = 0; y < uvh; ++y) {
      hh = fnv(hh, u + (ptrdiff_t)y * uv_stride, (size_t)uvw);
      if (out != NULL && o + uvw <= cap) { memcpy(out + o, u + (ptrdiff_t)y * uv_stride, uvw); o += uvw; }
    }
    for (y = 0; y < uvh; ++y) {
      hh = fnv(hh, v + (ptrdiff_t)y * uv_stride, (size_t)uvw);
      if (out != NULL && o + uvw <= cap) { memcpy(out + o, v + (ptrdiff_t)y * uv_stride, uvw); o += uvw; }
    }
    if (mode == MODE_YUVA && a != NULL) {
      for (y = 0; y < last_y; ++y) {
        hh = fnv(hh, a + (ptrdiff_t)y * a_stride, (size_t)w);
        if (out != NULL && o + w <= cap) { memcpy(out + o, a + (ptrdiff_t)y * a_stride, w); o += w; }
      }
    }
  }
  *hash = hh;
  *written = o;
  *w_out = w; *h_out = h;
  return last_y;
}

// opt: 14 ints (WebPDecoderOptions order of shim_dec_api_buffer.c) used when use_cfg != 0.
// ext: 0 internal buffer; 1 caller-supplied RGB buffer (stride = w*bpp + ext_extra); 2 as 1 with
//      is_external_memory = 2 ("slow memory"); only for RGB modes.
// Per chunk i: statuses[i], last_ys[i] (-1 = no output yet), hashes[i].
// wh = [width, height, last_y(-1 if none), dec_area_w, dec_area_h, dec_area_last_y]; out = final decoded area.
// Returns the last status (or -1 when the decoder could not be created).
int shim_dec_idec_run(const uint8_t* d, size_t n, const int32_t* chunks, int nchunks, int mode, int use_append,
                      int use_cfg, const int32_t* opt, int ext, int ext_extra, int32_t* statuses,
                      int32_t* last_ys, uint64_t* hashes, uint8_t* out, size_t cap, int32_t* wh,
                      size_t* written) {
  WebPIDecoder* idec = NULL;
  WebPDecoderConfig c;
  uint8_t* ebuf = NULL;
  size_t pos = 0;
  int st = (int)VP8_STATUS_SUSPENDED, i;
  WebPBitstreamFeatures f;
  memset(&f, 0, sizeof(f));
  *written = 0; wh[0] = wh[1] = 0; wh[2] = -1; wh[3] = wh[4] = wh[5] = 0;
  if (ext && mode < MODE_YUV) WebPGetFeatures(d, n, &f);
  if (use_cfg) {
    if (!WebPInitDecoderConfig(&c)) return -1;
    c.output.colorspace = (WEBP_CSP_MODE)mode;
    c.options.bypass_filtering = opt[0]; c.options.no_fancy_upsampling = opt[1];
    c.options.use_cropping = opt[2]; c.options.crop_left = opt[3]; c.options.crop_top = opt[4];
    c.options.crop_width = opt[5]; c.options.crop_height = opt[6]; c.options.use_scaling = opt[7];
    c.options.scaled_width = opt[8]; c.options.scaled_height = opt[9]; c.options.use_threads = opt[10];
    c.options.dithering_strength = opt[11]; c.options.flip = opt[12];
    c.options.alpha_dithering_strength = opt[13];
    if (ext) {
      int stride = f.width * idec_bpp(mode) + ext_extra;
      size_t size = (size_t)stride * (f.height > 0 ? f.height : 1);
      ebuf = (uint8_t*)calloc(size ? size : 1, 1);
      c.output.is_external_memory = ext;
      c.output.u.RGBA.rgba = ebuf; c.output.u.RGBA.stride = stride; c.output.u.RGBA.size = size;
    }
    idec = WebPIDecode(d, n, &c);
  } else if (ext) {
    int stride = f.width * idec_bpp(mode) + ext_extra;
    size_t size = (size_t)stride * (f.height > 0 ? f.height : 1);
    ebuf = (uint8_t*)calloc(size ? size : 1, 1);
    idec = WebPINewRGB((WEBP_CSP_MODE)mode, ebuf, size, stride);
  } else if (mode == MODE_YUV) {
    idec = WebPINewYUV(NULL, 0, 0, NULL, 0, 0, NULL, 0, 0);
  } else if (mode == MODE_YUVA) {
    idec = WebPINewYUVA(NULL, 0, 0, NULL, 0, 0, NULL, 0, 0, NULL, 0, 0);
  } else {
    idec = WebPINewRGB((WEBP_CSP_MODE)mode, NULL, 0, 0);
  }
  if (!idec) { free(ebuf); return -1; }
  for (i = 0; i < nchunks; ++i) {
    size_t cs = (size_t)chunks[i];
    uint64_t hh = 0;
    size_t wr = 0;
    int w = 0, h = 0, ly;
    if (pos + cs > n) cs = n - pos;
    if (use_append) {
      st = (int)WebPIAppend(idec, d + pos, cs);
      pos += cs;
    } else {
      pos += cs;
      st = (int)WebPIUpdate(idec, d, pos);
    }
    statuses[i] = st;
    ly = idec_dump(idec, mode, use_cfg && opt[7], &hh, NULL, 0, &wr, &w, &h);
    last_ys[i] = ly;
    hashes[i] = hh;
  }
  {
    uint64_t hh;
    int w = 0, h = 0, ly, aw, ah;
    ly = idec_dump(idec, mode, use_cfg && opt[7], &hh, out, cap, written, &w, &h);
    wh[0] = w; wh[1] = h; wh[2] = ly;
    {
      int left, top;
      const WebPDecBuffer* b = WebPIDecodedArea(idec, &left, &top, &aw, &ah);
      (void)left; (void)top;
      wh[3] = aw; wh[4] = ah; wh[5] = (b != NULL);
    }
  }
  WebPIDelete(idec);
  free(ebuf);
  return st;
}
