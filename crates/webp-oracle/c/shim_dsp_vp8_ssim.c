// Flat shims over the original libwebp ssim.c, used by webp-difftest.
#include <stdint.h>
#include <stddef.h>

#include "src/dsp/dsp.h"

void shim_vp8ssim_init(void) { VP8SSIMDspInit(); }

// stats = {w, xm, ym, xxm, xym, yym}
double shim_vp8ssim_from_stats(const uint32_t* s, int clipped) {
  VP8DistoStats st;
  st.w = s[0]; st.xm = s[1]; st.ym = s[2];
  st.xxm = s[3]; st.xym = s[4]; st.yym = s[5];
  return clipped ? VP8SSIMFromStatsClipped(&st) : VP8SSIMFromStats(&st);
}
double shim_vp8ssim_get(const uint8_t* src1, int stride1, const uint8_t* src2,
                        int stride2) {
  return VP8SSIMGet(src1, stride1, src2, stride2);
}
double shim_vp8ssim_get_clipped(const uint8_t* src1, int stride1,
                                const uint8_t* src2, int stride2, int xo,
                                int yo, int w, int h) {
  return VP8SSIMGetClipped(src1, stride1, src2, stride2, xo, yo, w, h);
}
uint32_t shim_vp8ssim_accumulate_sse(const uint8_t* src1, const uint8_t* src2,
                                     int len) {
  return VP8AccumulateSSE(src1, src2, len);
}
