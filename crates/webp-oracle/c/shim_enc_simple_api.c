// Flat shim over the simple encoding API of the original (src/enc/picture_enc.c: WebPEncodeRGB/BGR/RGBA/BGRA and
// WebPEncodeLosslessRGB/BGR/RGBA/BGRA).
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include "src/webp/encode.h"

// kind: 0 RGB, 1 BGR, 2 RGBA, 3 BGRA lossy at `quality`; 4..7 the same four, lossless (`quality` unused).
// Returns the size (0 on failure) and copies the bitstream to out (<= cap).
size_t shim_simple_encode(int kind, const uint8_t* px, int w, int h, int stride, float quality, uint8_t* out,
                          size_t cap) {
  uint8_t* o = NULL;
  size_t n = 0;
  switch (kind) {
    case 0: n = WebPEncodeRGB(px, w, h, stride, quality, &o); break;
    case 1: n = WebPEncodeBGR(px, w, h, stride, quality, &o); break;
    case 2: n = WebPEncodeRGBA(px, w, h, stride, quality, &o); break;
    case 3: n = WebPEncodeBGRA(px, w, h, stride, quality, &o); break;
    case 4: n = WebPEncodeLosslessRGB(px, w, h, stride, &o); break;
    case 5: n = WebPEncodeLosslessBGR(px, w, h, stride, &o); break;
    case 6: n = WebPEncodeLosslessRGBA(px, w, h, stride, &o); break;
    default: n = WebPEncodeLosslessBGRA(px, w, h, stride, &o); break;
  }
  if (n == 0 || n > cap) {
    if (o != NULL) WebPFree(o);
    return 0;
  }
  memcpy(out, o, n);
  WebPFree(o);
  return n;
}
