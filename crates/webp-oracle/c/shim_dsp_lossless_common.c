// Flat C shims over the static-inline helpers of src/dsp/lossless_common.h, for the dsp_lossless differential
// tests. Everything here only forwards to the original; no logic.
#include <stdint.h>

#include "src/dsp/lossless.h"
#include "src/dsp/lossless_common.h"

uint32_t shim_ll_sub_sample_size(uint32_t size, uint32_t bits) { return VP8LSubSampleSize(size, bits); }
int shim_ll_near_lossless_bits(int q) { return VP8LNearLosslessBits(q); }
uint64_t shim_ll_right_shift_round(uint64_t v, uint32_t shift) { return RightShiftRound(v, shift); }
int64_t shim_ll_div_round(int64_t a, int64_t b) { return DivRound(a, b); }
uint32_t shim_ll_add_pixels(uint32_t a, uint32_t b) { return VP8LAddPixels(a, b); }
uint32_t shim_ll_sub_pixels(uint32_t a, uint32_t b) { return VP8LSubPixels(a, b); }
uint32_t shim_ll_get_argb_index(uint32_t v) { return VP8GetARGBIndex(v); }
uint32_t shim_ll_get_alpha_value(uint32_t v) { return VP8GetAlphaValue(v); }

// Requires VP8LEncDspInit() to have run (the slow paths go through function pointers).
uint32_t shim_ll_fast_log2(uint32_t v) { return VP8LFastLog2(v); }
uint64_t shim_ll_fast_slog2(uint32_t v) { return VP8LFastSLog2(v); }

void shim_ll_prefix_encode_bits_no_lut(int distance, int* code, int* extra_bits) {
  VP8LPrefixEncodeBitsNoLUT(distance, code, extra_bits);
}
void shim_ll_prefix_encode_no_lut(int distance, int* code, int* extra_bits, int* extra_bits_value) {
  VP8LPrefixEncodeNoLUT(distance, code, extra_bits, extra_bits_value);
}
void shim_ll_prefix_encode_bits(int distance, int* code, int* extra_bits) {
  VP8LPrefixEncodeBits(distance, code, extra_bits);
}
void shim_ll_prefix_encode(int distance, int* code, int* extra_bits, int* extra_bits_value) {
  VP8LPrefixEncode(distance, code, extra_bits, extra_bits_value);
}
