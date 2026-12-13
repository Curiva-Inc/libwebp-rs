// Flat shims over the ORIGINAL libwebp anim_decode.c. The file is #included here (public symbols renamed so they do
// not clash with the library copy) to reach its static helpers; the public WebPAnimDecoder API is exercised through
// the same renamed code.
#include <stdint.h>
#include <stddef.h>
#include <string.h>
#include <stdlib.h>

#define WebPAnimDecoderOptionsInitInternal shim_inc_WebPAnimDecoderOptionsInitInternal
#define WebPAnimDecoderNewInternal shim_inc_WebPAnimDecoderNewInternal
#define WebPAnimDecoderGetInfo shim_inc_WebPAnimDecoderGetInfo
#define WebPAnimDecoderGetNext shim_inc_WebPAnimDecoderGetNext
#define WebPAnimDecoderHasMoreFrames shim_inc_WebPAnimDecoderHasMoreFrames
#define WebPAnimDecoderReset shim_inc_WebPAnimDecoderReset
#define WebPAnimDecoderGetDemuxer shim_inc_WebPAnimDecoderGetDemuxer
#define WebPAnimDecoderDelete shim_inc_WebPAnimDecoderDelete
#include "src/demux/anim_decode.c"

uint32_t shim_anim_blend_pixel_non_premult(uint32_t s, uint32_t d) { return BlendPixelNonPremult(s, d); }
uint32_t shim_anim_blend_pixel_premult(uint32_t s, uint32_t d) { return BlendPixelPremult(s, d); }
void shim_anim_blend_row_non_premult(uint32_t* s, const uint32_t* d, int n) { BlendPixelRowNonPremult(s, d, n); }
void shim_anim_blend_row_premult(uint32_t* s, const uint32_t* d, int n) { BlendPixelRowPremult(s, d, n); }

// it layout: frame_num, x_offset, y_offset, width, height, has_alpha, dispose, blend
static void fill_iter(WebPIterator* it, const int* a) {
  memset(it, 0, sizeof(*it));
  it->frame_num = a[0]; it->x_offset = a[1]; it->y_offset = a[2]; it->width = a[3]; it->height = a[4];
  it->has_alpha = a[5]; it->dispose_method = (WebPMuxAnimDispose)a[6]; it->blend_method = (WebPMuxAnimBlend)a[7];
}
int shim_anim_is_key_frame(const int* cur, const int* prev, int prev_was_key, int cw, int ch) {
  WebPIterator c, p;
  fill_iter(&c, cur); fill_iter(&p, prev);
  return IsKeyFrame(&c, &p, prev_was_key, cw, ch);
}
void shim_anim_find_blend_range(const int* src, const int* dst, int canvas_y, int* out4) {
  WebPIterator s, d;
  fill_iter(&s, src); fill_iter(&d, dst);
  FindBlendRangeAtRow(&s, &d, canvas_y, &out4[0], &out4[1], &out4[2], &out4[3]);
}
void shim_anim_zero_fill(uint8_t* buf, int stride, int x, int y, int w, int h) { ZeroFillFrameRect(buf, stride, x, y, w, h); }
void shim_anim_copy_rect(const uint8_t* src, int stride, uint8_t* dst, int x, int y, int w, int h) {
  CopyFromCanvasRect(src, stride, dst, x, y, w, h);
}

// Decodes the whole animation twice (with a Reset in between). hdr = canvas_w, canvas_h, loop_count, bgcolor,
// frame_count. For each pass and frame: timestamp -> ts[], canvas -> canvas_out (frames appended). counts[pass] =
// frames returned. Returns 0 on success, -1 if the decoder could not be created, -2 on output overflow.
int shim_anim_decode(const uint8_t* data, size_t size, int mode, uint32_t* hdr, uint8_t* canvas_out, size_t cap,
                     int32_t* ts, size_t ts_cap, int32_t* counts) {
  WebPData wd;
  WebPAnimDecoderOptions opt;
  WebPAnimDecoder* dec;
  WebPAnimInfo info;
  size_t off = 0, nts = 0;
  int pass;
  wd.bytes = data; wd.size = size;
  if (!WebPAnimDecoderOptionsInit(&opt)) return -1;
  opt.color_mode = (WEBP_CSP_MODE)mode;
  dec = WebPAnimDecoderNew(&wd, &opt);
  if (dec == NULL) return -1;
  WebPAnimDecoderGetInfo(dec, &info);
  hdr[0] = info.canvas_width; hdr[1] = info.canvas_height; hdr[2] = info.loop_count; hdr[3] = info.bgcolor;
  hdr[4] = info.frame_count;
  for (pass = 0; pass < 2; ++pass) {
    int n = 0;
    uint8_t* buf;
    int t;
    while (WebPAnimDecoderHasMoreFrames(dec) && WebPAnimDecoderGetNext(dec, &buf, &t)) {
      size_t sz = (size_t)info.canvas_width * info.canvas_height * 4;
      if (off + sz > cap || nts >= ts_cap) { WebPAnimDecoderDelete(dec); return -2; }
      memcpy(canvas_out + off, buf, sz);
      off += sz;
      ts[nts++] = t;
      ++n;
    }
    counts[pass] = n;
    WebPAnimDecoderReset(dec);
  }
  WebPAnimDecoderDelete(dec);
  return 0;
}
