// Flat shims over the ORIGINAL libwebp quant_levels_utils.c / quant_levels_dec_utils.c.
#include <stdint.h>
#include <stddef.h>
#include "src/utils/quant_levels_utils.h"
#include "src/utils/quant_levels_dec_utils.h"

// data is quantized in place. Returns the QuantizeLevels result; *sse_out gets the sse.
int shim_quantize_levels(uint8_t* data, int w, int h, int num_levels, uint64_t* sse_out) {
  return QuantizeLevels(data, w, h, num_levels, sse_out);
}

int shim_dequantize_levels(uint8_t* data, int w, int h, int stride, int strength) {
  return WebPDequantizeLevels(data, w, h, stride, strength);
}
