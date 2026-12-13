// Flat shims over the ORIGINAL libwebp config_enc.c. A config is passed as 29 int32 (floats bit-cast) in
// struct order: lossless quality method image_hint target_size target_PSNR segments sns_strength
// filter_strength filter_sharpness filter_type autofilter alpha_compression alpha_filtering alpha_quality
// pass show_compressed preprocessing partitions partition_limit emulate_jpeg_size thread_level low_memory
// near_lossless exact use_delta_palette use_sharp_yuv qmin qmax
#include <stdint.h>
#include <string.h>
#include "src/webp/encode.h"

#define NFIELDS 29

static void cfg_to_arr(const WebPConfig* c, int32_t* a) {
  memcpy(a, c, sizeof(WebPConfig));
}
static void arr_to_cfg(const int32_t* a, WebPConfig* c) {
  memcpy(c, a, sizeof(WebPConfig));
}

int shim_config_nfields(void) { return (int)(sizeof(WebPConfig) / 4); }

int shim_config_preset(int preset, float quality, int32_t* out) {
  WebPConfig c;
  int ok;
  memset(&c, 0, sizeof(c));
  ok = WebPConfigPreset(&c, (WebPPreset)preset, quality);
  cfg_to_arr(&c, out);
  return ok;
}

int shim_config_lossless_preset(const int32_t* in, int level, int32_t* out) {
  WebPConfig c;
  int ok;
  arr_to_cfg(in, &c);
  ok = WebPConfigLosslessPreset(&c, level);
  cfg_to_arr(&c, out);
  return ok;
}

int shim_config_validate(const int32_t* in) {
  WebPConfig c;
  arr_to_cfg(in, &c);
  return WebPValidateConfig(&c);
}
