// Runs every libwebp dispatch initialiser touched by the MIPS code paths.
#include "src/dsp/dsp.h"
#include "src/dsp/lossless.h"
#include "src/dsp/lossless_common.h"
#include "src/dsp/yuv.h"
#include "src/dec/vp8i_dec.h"
#include "src/enc/vp8i_enc.h"
#include "src/utils/rescaler_utils.h"
#include "src/webp/decode.h"

#include "runner.h"

void mips_init_libwebp(void) {
  VP8DspInit();
  VP8EncDspInit();
  VP8EncDspCostInit();
  VP8LDspInit();
  VP8LEncDspInit();
  WebPInitAlphaProcessing();
  VP8FiltersInit();
  WebPRescalerDspInit();
  WebPInitUpsamplers();
  WebPInitSamplers();
  WebPInitYUV444Converters();
  VP8SSIMDspInit();
}
