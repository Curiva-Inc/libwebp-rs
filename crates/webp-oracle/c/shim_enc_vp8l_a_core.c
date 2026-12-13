// Flat shims over the ORIGINAL libwebp lossless encoder entry points owned by enc-vp8l-a:
// near_lossless_enc.c, predictor_enc.c and vp8l_enc.c.
#include <stdint.h>
#include <stddef.h>
#include <stdlib.h>
#include <string.h>
#include "src/dsp/lossless.h"
#include "src/enc/vp8li_enc.h"
#include "src/utils/utils.h"
#include "src/webp/encode.h"

static void MakePic(WebPPicture* pic, const uint32_t* argb, int stride, int w, int h) {
  WebPPictureInit(pic);
  pic->use_argb = 1;
  pic->argb = (uint32_t*)argb;
  pic->argb_stride = stride;
  pic->width = w;
  pic->height = h;
}

int shim_a_near_lossless(const uint32_t* argb, int stride, int w, int h, int quality, uint32_t* dst) {
  WebPPicture pic;
  MakePic(&pic, argb, stride, w, h);
  return VP8ApplyNearLossless(&pic, quality, dst);
}

void shim_a_optimize_sampling(uint32_t* image, int fw, int fh, int bits, int max_bits, int* best_bits) {
  VP8LOptimizeSampling(image, fw, fh, bits, max_bits, best_bits);
}

// argb is transformed in place; image receives the predictor image. Returns the C return value.
int shim_a_residual_image(int width, int height, int min_bits, int max_bits, int low_effort, uint32_t* argb,
                          uint32_t* image, int near_lossless, int exact, int used_subtract_green,
                          int* best_bits) {
  WebPPicture pic;
  int percent = 0;
  int ok;
  // Same sizing as AllocateTransformBuffer() (plus slack).
  VP8LEncDspInit();
  const size_t scratch_size = (size_t)(width + 1) * 2 + ((size_t)width * 2 + 3) / 4 + 16;
  uint32_t* scratch = (uint32_t*)calloc(scratch_size, sizeof(*scratch));
  MakePic(&pic, argb, width, width, height);
  ok = VP8LResidualImage(width, height, min_bits, max_bits, low_effort, argb, scratch, image, near_lossless,
                         exact, used_subtract_green, &pic, 100, &percent, best_bits);
  free(scratch);
  return ok;
}

int shim_a_color_space_transform(int width, int height, int bits, int quality, uint32_t* argb, uint32_t* image,
                                 int* best_bits) {
  WebPPicture pic;
  int percent = 0;
  VP8LEncDspInit();
  MakePic(&pic, argb, width, width, height);
  return VP8LColorSpaceTransform(width, height, bits, quality, argb, image, &pic, 100, &percent, best_bits);
}

// p: [quality*100, method, image_hint, near_lossless, exact, thread_level]
static void MakeConfig(WebPConfig* c, const int32_t* p) {
  WebPConfigInit(c);
  c->lossless = 1;
  c->quality = (float)p[0] / 100.f;
  c->method = p[1];
  c->image_hint = (WebPImageHint)p[2];
  c->near_lossless = p[3];
  c->exact = p[4];
  c->thread_level = p[5];
}

// stats_out[10] = lossless_features, histogram_bits, transform_bits, cross_color_transform_bits, cache_bits,
// palette_size, lossless_size, lossless_hdr_size, lossless_data_size, coded_size.
size_t shim_a_encode_image(const uint32_t* argb, int stride, int w, int h, const int32_t* p, uint8_t* out,
                           size_t cap, int32_t* err, int32_t* stats_out) {
  WebPConfig c;
  WebPPicture pic;
  WebPMemoryWriter wr;
  WebPAuxStats stats;
  size_t n = 0;
  int ok;
  MakeConfig(&c, p);
  MakePic(&pic, argb, stride, w, h);
  WebPMemoryWriterInit(&wr);
  pic.writer = WebPMemoryWrite;
  pic.custom_ptr = &wr;
  pic.stats = &stats;
  ok = VP8LEncodeImage(&c, &pic);
  *err = (int32_t)pic.error_code;
  if (ok && wr.size <= cap) {
    memcpy(out, wr.mem, wr.size);
    n = wr.size;
    stats_out[0] = (int32_t)stats.lossless_features;
    stats_out[1] = stats.histogram_bits;
    stats_out[2] = stats.transform_bits;
    stats_out[3] = stats.cross_color_transform_bits;
    stats_out[4] = stats.cache_bits;
    stats_out[5] = stats.palette_size;
    stats_out[6] = stats.lossless_size;
    stats_out[7] = stats.lossless_hdr_size;
    stats_out[8] = stats.lossless_data_size;
    stats_out[9] = stats.coded_size;
  }
  WebPMemoryWriterClear(&wr);
  return n;
}

// VP8LEncodeStream on a fresh bit writer (no header). Returns the byte count (0 on failure).
size_t shim_a_encode_stream(const uint32_t* argb, int stride, int w, int h, const int32_t* p, uint8_t* out,
                            size_t cap, int32_t* err) {
  WebPConfig c;
  WebPPicture pic;
  VP8LBitWriter bw;
  size_t n = 0;
  MakeConfig(&c, p);
  MakePic(&pic, argb, stride, w, h);
  if (!VP8LBitWriterInit(&bw, 0)) return 0;
  if (VP8LEncodeStream(&c, &pic, &bw)) {
    const uint8_t* data = VP8LBitWriterFinish(&bw);
    n = VP8LBitWriterNumBytes(&bw);
    if (n <= cap) memcpy(out, data, n); else n = 0;
  }
  *err = (int32_t)pic.error_code;
  VP8LBitWriterWipeOut(&bw);
  return n;
}
