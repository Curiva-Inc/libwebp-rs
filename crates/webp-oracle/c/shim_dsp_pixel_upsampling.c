// Flat C shims over the ORIGINAL libwebp for the dsp_pixel differential tests (upsampling.c).
#include <stdint.h>
#include <string.h>

#include "src/dsp/dsp.h"
#include "src/webp/decode.h"

// Returns 0 if the original has no function for this mode.
int shim_upsample(int mode, const uint8_t* top_y, const uint8_t* bottom_y,
                  const uint8_t* top_u, const uint8_t* top_v, const uint8_t* cur_u,
                  const uint8_t* cur_v, uint8_t* top_dst, uint8_t* bottom_dst, int len) {
  WebPInitUpsamplers();
  if (WebPUpsamplers[mode] == NULL) return 0;
  WebPUpsamplers[mode](top_y, bottom_y, top_u, top_v, cur_u, cur_v, top_dst, bottom_dst, len);
  return 1;
}

int shim_line_pair_converter(int alpha_is_last, const uint8_t* top_y, const uint8_t* bottom_y,
                             const uint8_t* top_u, const uint8_t* top_v, const uint8_t* cur_u,
                             const uint8_t* cur_v, uint8_t* top_dst, uint8_t* bottom_dst,
                             int len) {
  WebPUpsampleLinePairFunc f = WebPGetLinePairConverter(alpha_is_last);
  if (f == NULL) return 0;
  f(top_y, bottom_y, top_u, top_v, cur_u, cur_v, top_dst, bottom_dst, len);
  return 1;
}

int shim_yuv444(int mode, const uint8_t* y, const uint8_t* u, const uint8_t* v, uint8_t* dst,
                int len) {
  WebPInitYUV444Converters();
  if (WebPYUV444Converters[mode] == NULL) return 0;
  WebPYUV444Converters[mode](y, u, v, dst, len);
  return 1;
}
