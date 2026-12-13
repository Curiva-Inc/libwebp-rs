// Flat shims over the ORIGINAL libwebp sharpyuv/*.c.
#include <stdint.h>
#include <stddef.h>
#include <string.h>
#include "sharpyuv/sharpyuv.h"
#include "sharpyuv/sharpyuv_csp.h"
#include "sharpyuv/sharpyuv_gamma.h"

// matrix: 12 ints (y[4], u[4], v[4]); transfer_type: raw value (may be invalid).
// use_options: 0 -> SharpYuvConvert (default BT.709), 1 -> SharpYuvConvertWithOptions.
// null_mask: bit0 r, bit1 g, bit2 b, bit3 y, bit4 u, bit5 v, bit6 matrix, bit7 options pointers passed as NULL.
int shim_sharpyuv_convert(const void* r, const void* g, const void* b, int rgb_step, int rgb_stride,
                          int rgb_bit_depth, void* y, int y_stride, void* u, int u_stride, void* v,
                          int v_stride, int yuv_bit_depth, int width, int height, const int* matrix,
                          int transfer_type, int use_options, int null_mask) {
  SharpYuvConversionMatrix m;
  SharpYuvOptions opt;
  if (null_mask & 1) r = NULL;
  if (null_mask & 2) g = NULL;
  if (null_mask & 4) b = NULL;
  if (null_mask & 8) y = NULL;
  if (null_mask & 16) u = NULL;
  if (null_mask & 32) v = NULL;
  memcpy(&m, matrix, sizeof(m));
  if (!use_options) {
    return SharpYuvConvert(r, g, b, rgb_step, rgb_stride, rgb_bit_depth, y, y_stride, u, u_stride, v,
                           v_stride, yuv_bit_depth, width, height, (null_mask & 64) ? NULL : &m);
  }
  if (!SharpYuvOptionsInit(&m, &opt)) return -1;
  opt.transfer_type = (SharpYuvTransferFunctionType)transfer_type;
  if (null_mask & 64) opt.yuv_matrix = NULL;
  return SharpYuvConvertWithOptions(r, g, b, rgb_step, rgb_stride, rgb_bit_depth, y, y_stride, u, u_stride,
                                    v, v_stride, yuv_bit_depth, width, height,
                                    (null_mask & 128) ? NULL : &opt);
}

int shim_sharpyuv_options_init(const int* matrix, int version, int* transfer_out) {
  SharpYuvConversionMatrix m;
  SharpYuvOptions opt;
  int ok;
  memcpy(&m, matrix, sizeof(m));
  opt.transfer_type = (SharpYuvTransferFunctionType)-99;
  ok = SharpYuvOptionsInitInternal(matrix ? &m : NULL, &opt, version);
  *transfer_out = (int)opt.transfer_type;
  return ok;
}

int shim_sharpyuv_version(void) { return SharpYuvGetVersion(); }

// out: 12 ints. Returns 0 if the matrix type is invalid (NULL).
int shim_sharpyuv_get_matrix(int type, int* out) {
  const SharpYuvConversionMatrix* m = SharpYuvGetConversionMatrix((SharpYuvMatrixType)type);
  if (m == NULL) return 0;
  memcpy(out, m, sizeof(*m));
  return 1;
}

void shim_sharpyuv_compute_matrix(float kr, float kb, int bit_depth, int range, int* out) {
  SharpYuvColorSpace cs;
  SharpYuvConversionMatrix m;
  cs.kr = kr;
  cs.kb = kb;
  cs.bit_depth = bit_depth;
  cs.range = (SharpYuvRange)range;
  SharpYuvComputeConversionMatrix(&cs, &m);
  memcpy(out, &m, sizeof(m));
}

uint32_t shim_sharpyuv_gamma_to_linear(uint16_t v, int bit_depth, int tt) {
  SharpYuvInitGammaTables();
  return SharpYuvGammaToLinear(v, bit_depth, (SharpYuvTransferFunctionType)tt);
}

uint16_t shim_sharpyuv_linear_to_gamma(uint32_t v, int bit_depth, int tt) {
  SharpYuvInitGammaTables();
  return SharpYuvLinearToGamma(v, bit_depth, (SharpYuvTransferFunctionType)tt);
}

// Dumps the four tables: 1026 + 514 + 1026 + 514 uint32 values.
void shim_sharpyuv_dump_tables(uint32_t* out) {
  SharpYuvInitGammaTables();
  memcpy(out, kSharpYuvGammaToLinearTabS, 1026 * 4);
  memcpy(out + 1026, kSharpYuvLinearToGammaTabS, 514 * 4);
  memcpy(out + 1026 + 514, kSharpYuvGammaToLinearTabSrgb, 1026 * 4);
  memcpy(out + 1026 + 514 + 1026, kSharpYuvLinearToGammaTabSrgb, 514 * 4);
}
