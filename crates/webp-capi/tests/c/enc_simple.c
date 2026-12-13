// enc_simple.c: C test program exercising the libwebp C ABI (headers from the original libwebp); output is compared between libs.
// Uses the ORIGINAL libwebp headers; BSD-3-Clause (libwebp).
#include "common.h"
#include "webp/encode.h"

typedef size_t (*EncFn)(const uint8_t*, int, int, int, float, uint8_t**);
typedef size_t (*LlFn)(const uint8_t*, int, int, int, uint8_t**);

static void run(const char* name, EncFn fn, const uint8_t* px, int w, int h, int stride, float q) {
  uint8_t* out = NULL;
  size_t sz = fn(px, w, h, stride, q, &out);
  printf("%s q=%g stride=%d size=%zu hash=%016llx\n", name, (double)q, stride, sz,
         out ? (unsigned long long)fnv(out, sz, FNV0) : 0ULL);
  WebPFree(out);
}
static void run_ll(const char* name, LlFn fn, const uint8_t* px, int w, int h, int stride) {
  uint8_t* out = NULL;
  size_t sz = fn(px, w, h, stride, &out);
  printf("%s stride=%d size=%zu hash=%016llx\n", name, stride, sz,
         out ? (unsigned long long)fnv(out, sz, FNV0) : 0ULL);
  WebPFree(out);
}

int main(int argc, char** argv) {
  size_t n, i, qi;
  int w, h, x, y;
  uint8_t *rgba, *rgb, *bgr, *bgra, *pad;
  static const float kQ[] = {0.f, 40.f, 75.f, 100.f};
  if (argc < 4) return 2;
  w = atoi(argv[1]); h = atoi(argv[2]);
  rgba = read_file(argv[3], &n);
  if (n != (size_t)w * h * 4) return 3;
  rgb = (uint8_t*)malloc((size_t)w * h * 3); bgr = (uint8_t*)malloc((size_t)w * h * 3);
  bgra = (uint8_t*)malloc((size_t)w * h * 4);
  pad = (uint8_t*)malloc((size_t)(w * 4 + 12) * h);
  for (i = 0; i < (size_t)w * h; ++i) {
    rgb[3 * i] = rgba[4 * i]; rgb[3 * i + 1] = rgba[4 * i + 1]; rgb[3 * i + 2] = rgba[4 * i + 2];
    bgr[3 * i] = rgba[4 * i + 2]; bgr[3 * i + 1] = rgba[4 * i + 1]; bgr[3 * i + 2] = rgba[4 * i];
    bgra[4 * i] = rgba[4 * i + 2]; bgra[4 * i + 1] = rgba[4 * i + 1]; bgra[4 * i + 2] = rgba[4 * i];
    bgra[4 * i + 3] = rgba[4 * i + 3];
  }
  for (y = 0; y < h; ++y) {
    memcpy(pad + (size_t)y * (w * 4 + 12), rgba + (size_t)y * w * 4, (size_t)w * 4);
    for (x = 0; x < 12; ++x) pad[(size_t)y * (w * 4 + 12) + w * 4 + x] = 0xee;
  }
  printf("version %x\n", WebPGetEncoderVersion());
  for (qi = 0; qi < sizeof(kQ) / sizeof(kQ[0]); ++qi) {
    run("RGB", WebPEncodeRGB, rgb, w, h, w * 3, kQ[qi]);
    run("BGR", WebPEncodeBGR, bgr, w, h, w * 3, kQ[qi]);
    run("RGBA", WebPEncodeRGBA, rgba, w, h, w * 4, kQ[qi]);
    run("BGRA", WebPEncodeBGRA, bgra, w, h, w * 4, kQ[qi]);
  }
  run("RGBA-padded", WebPEncodeRGBA, pad, w, h, w * 4 + 12, 75.f);
  run_ll("LosslessRGB", WebPEncodeLosslessRGB, rgb, w, h, w * 3);
  run_ll("LosslessBGR", WebPEncodeLosslessBGR, bgr, w, h, w * 3);
  run_ll("LosslessRGBA", WebPEncodeLosslessRGBA, rgba, w, h, w * 4);
  run_ll("LosslessBGRA", WebPEncodeLosslessBGRA, bgra, w, h, w * 4);
  run_ll("LosslessRGBA-padded", WebPEncodeLosslessRGBA, pad, w, h, w * 4 + 12);
  /* error paths */
  run("bad-q", WebPEncodeRGBA, rgba, w, h, w * 4, 101.f);
  run("bad-w", WebPEncodeRGBA, rgba, 0, h, w * 4, 50.f);
  run("bad-h", WebPEncodeRGBA, rgba, w, -3, w * 4, 50.f);
  run("big", WebPEncodeRGBA, rgba, 16384, 1, 16384 * 4, 50.f);
  run("small-stride", WebPEncodeRGBA, rgba, w, h, 2, 50.f);
  printf("null-output=%zu\n", WebPEncodeRGBA(rgba, w, h, w * 4, 50.f, NULL));
  free(rgba); free(rgb); free(bgr); free(bgra); free(pad);
  return 0;
}
