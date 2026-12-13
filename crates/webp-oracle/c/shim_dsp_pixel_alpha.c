// Flat C shims over the ORIGINAL libwebp for the dsp_pixel differential tests (alpha_processing.c).
#include <stdint.h>
#include <string.h>

#include "src/dsp/dsp.h"

void shim_mult_argb_row(uint32_t* ptr, int width, int inverse) {
  WebPInitAlphaProcessing();
  WebPMultARGBRow(ptr, width, inverse);
}
void shim_mult_row(uint8_t* ptr, const uint8_t* alpha, int width, int inverse) {
  WebPInitAlphaProcessing();
  WebPMultRow(ptr, alpha, width, inverse);
}
// ptr must be 4-byte aligned.
void shim_mult_argb_rows(uint8_t* ptr, int stride, int width, int num_rows, int inverse) {
  WebPInitAlphaProcessing();
  WebPMultARGBRows(ptr, stride, width, num_rows, inverse);
}
void shim_mult_rows(uint8_t* ptr, int stride, const uint8_t* alpha, int alpha_stride,
                    int width, int num_rows, int inverse) {
  WebPInitAlphaProcessing();
  WebPMultRows(ptr, stride, alpha, alpha_stride, width, num_rows, inverse);
}
void shim_apply_alpha_multiply(uint8_t* rgba, int alpha_first, int w, int h, int stride) {
  WebPInitAlphaProcessing();
  WebPApplyAlphaMultiply(rgba, alpha_first, w, h, stride);
}
void shim_apply_alpha_multiply4444(uint8_t* rgba4444, int w, int h, int stride) {
  WebPInitAlphaProcessing();
  WebPApplyAlphaMultiply4444(rgba4444, w, h, stride);
}
int shim_dispatch_alpha(const uint8_t* alpha, int alpha_stride, int width, int height,
                        uint8_t* dst, int dst_stride) {
  WebPInitAlphaProcessing();
  return WebPDispatchAlpha(alpha, alpha_stride, width, height, dst, dst_stride);
}
void shim_dispatch_alpha_to_green(const uint8_t* alpha, int alpha_stride, int width,
                                  int height, uint32_t* dst, int dst_stride) {
  WebPInitAlphaProcessing();
  WebPDispatchAlphaToGreen(alpha, alpha_stride, width, height, dst, dst_stride);
}
int shim_extract_alpha(const uint8_t* argb, int argb_stride, int width, int height,
                       uint8_t* alpha, int alpha_stride) {
  WebPInitAlphaProcessing();
  return WebPExtractAlpha(argb, argb_stride, width, height, alpha, alpha_stride);
}
void shim_extract_green(const uint32_t* argb, uint8_t* alpha, int size) {
  WebPInitAlphaProcessing();
  WebPExtractGreen(argb, alpha, size);
}
int shim_has_alpha8b(const uint8_t* src, int length) {
  WebPInitAlphaProcessing();
  return WebPHasAlpha8b(src, length);
}
int shim_has_alpha32b(const uint8_t* src, int length) {
  WebPInitAlphaProcessing();
  return WebPHasAlpha32b(src, length);
}
void shim_alpha_replace(uint32_t* src, int length, uint32_t color) {
  WebPInitAlphaProcessing();
  WebPAlphaReplace(src, length, color);
}
void shim_pack_rgb(const uint8_t* r, const uint8_t* g, const uint8_t* b, int len, int step,
                   uint32_t* out) {
  WebPInitAlphaProcessing();
  WebPPackRGB(r, g, b, len, step, out);
}
