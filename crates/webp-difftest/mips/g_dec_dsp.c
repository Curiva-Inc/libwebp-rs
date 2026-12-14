// Case handlers for the original libwebp dec_mips_dsp_r2 code (build variant DSP). See runner.h for the handler contract.
//
// Buffer layouts (shared with crates/webp-difftest/tests/mips_dec.rs):
//   transforms : coefficients (int16[64], 128 bytes) then the 8-row work area (8 * BPS bytes); dst = buf + 128.
//   filters    : plane u (1024 bytes) then plane v (1024 bytes); the filtered edge is at (row 4, col 4) of each
//                plane (params[0] = stride): p = plane + 4 * stride + 4.
#include "runner.h"

#if defined(MIPS_VARIANT_DSP)
#include "src/dsp/dsp.h"

#define COEFS_BYTES 128
#define PLANE 1024

static void h_transform(const int32_t* p, int n, uint8_t* buf, uint32_t len) {
  (void)n; (void)len;
  VP8Transform((const int16_t*)buf, buf + COEFS_BYTES, p[0]);
}
static void h_transform_uv(const int32_t* p, int n, uint8_t* buf, uint32_t len) {
  (void)p; (void)n; (void)len;
  VP8TransformUV((const int16_t*)buf, buf + COEFS_BYTES);
}

static void h_transform_dc(const int32_t* p, int n, uint8_t* buf, uint32_t len) {
  (void)p; (void)n; (void)len;
  VP8TransformDC((const int16_t*)buf, buf + COEFS_BYTES);
}
static void h_transform_ac3(const int32_t* p, int n, uint8_t* buf, uint32_t len) {
  (void)p; (void)n; (void)len;
  VP8TransformAC3((const int16_t*)buf, buf + COEFS_BYTES);
}
static void h_transform_dcuv(const int32_t* p, int n, uint8_t* buf, uint32_t len) {
  (void)p; (void)n; (void)len;
  VP8TransformDCUV((const int16_t*)buf, buf + COEFS_BYTES);
}

// Predictors: params = {mode, d} where d is the byte offset of the C `dst` pointer in buf (stride BPS).
static void h_pred_luma4(const int32_t* p, int n, uint8_t* buf, uint32_t len) {
  (void)n; (void)len;
  VP8PredLuma4[p[0]](buf + p[1]);
}
static void h_pred_chroma8(const int32_t* p, int n, uint8_t* buf, uint32_t len) {
  (void)n; (void)len;
  VP8PredChroma8[p[0]](buf + p[1]);
}
static void h_pred_luma16(const int32_t* p, int n, uint8_t* buf, uint32_t len) {
  (void)n; (void)len;
  VP8PredLuma16[p[0]](buf + p[1]);
}

#define PTR(plane) (buf + (plane) * PLANE + 4 * p[0] + 4)

static void h_vfilter16(const int32_t* p, int n, uint8_t* buf, uint32_t len) {
  (void)n; (void)len;
  VP8VFilter16(PTR(0), p[0], p[1], p[2], p[3]);
}
static void h_hfilter16(const int32_t* p, int n, uint8_t* buf, uint32_t len) {
  (void)n; (void)len;
  VP8HFilter16(PTR(0), p[0], p[1], p[2], p[3]);
}
static void h_vfilter16i(const int32_t* p, int n, uint8_t* buf, uint32_t len) {
  (void)n; (void)len;
  VP8VFilter16i(PTR(0), p[0], p[1], p[2], p[3]);
}
static void h_hfilter16i(const int32_t* p, int n, uint8_t* buf, uint32_t len) {
  (void)n; (void)len;
  VP8HFilter16i(PTR(0), p[0], p[1], p[2], p[3]);
}
static void h_vfilter8(const int32_t* p, int n, uint8_t* buf, uint32_t len) {
  (void)n; (void)len;
  VP8VFilter8(PTR(0), PTR(1), p[0], p[1], p[2], p[3]);
}
static void h_hfilter8(const int32_t* p, int n, uint8_t* buf, uint32_t len) {
  (void)n; (void)len;
  VP8HFilter8(PTR(0), PTR(1), p[0], p[1], p[2], p[3]);
}
static void h_vfilter8i(const int32_t* p, int n, uint8_t* buf, uint32_t len) {
  (void)n; (void)len;
  VP8VFilter8i(PTR(0), PTR(1), p[0], p[1], p[2], p[3]);
}
static void h_hfilter8i(const int32_t* p, int n, uint8_t* buf, uint32_t len) {
  (void)n; (void)len;
  VP8HFilter8i(PTR(0), PTR(1), p[0], p[1], p[2], p[3]);
}
static void h_simple_vfilter16(const int32_t* p, int n, uint8_t* buf, uint32_t len) {
  (void)n; (void)len;
  VP8SimpleVFilter16(PTR(0), p[0], p[1]);
}
static void h_simple_hfilter16(const int32_t* p, int n, uint8_t* buf, uint32_t len) {
  (void)n; (void)len;
  VP8SimpleHFilter16(PTR(0), p[0], p[1]);
}
static void h_simple_vfilter16i(const int32_t* p, int n, uint8_t* buf, uint32_t len) {
  (void)n; (void)len;
  VP8SimpleVFilter16i(PTR(0), p[0], p[1]);
}
static void h_simple_hfilter16i(const int32_t* p, int n, uint8_t* buf, uint32_t len) {
  (void)n; (void)len;
  VP8SimpleHFilter16i(PTR(0), p[0], p[1]);
}

void mips_reg_dec_dsp(void) {
  mips_register("dsp/VP8Transform", h_transform);
  mips_register("dsp/VP8TransformUV", h_transform_uv);
  mips_register("dsp/VP8TransformDC", h_transform_dc);
  mips_register("dsp/VP8TransformAC3", h_transform_ac3);
  mips_register("dsp/VP8TransformDCUV", h_transform_dcuv);
  mips_register("dsp/VP8PredLuma4", h_pred_luma4);
  mips_register("dsp/VP8PredChroma8", h_pred_chroma8);
  mips_register("dsp/VP8PredLuma16", h_pred_luma16);
  mips_register("dsp/VP8VFilter16", h_vfilter16);
  mips_register("dsp/VP8HFilter16", h_hfilter16);
  mips_register("dsp/VP8VFilter16i", h_vfilter16i);
  mips_register("dsp/VP8HFilter16i", h_hfilter16i);
  mips_register("dsp/VP8VFilter8", h_vfilter8);
  mips_register("dsp/VP8HFilter8", h_hfilter8);
  mips_register("dsp/VP8VFilter8i", h_vfilter8i);
  mips_register("dsp/VP8HFilter8i", h_hfilter8i);
  mips_register("dsp/VP8SimpleVFilter16", h_simple_vfilter16);
  mips_register("dsp/VP8SimpleHFilter16", h_simple_hfilter16);
  mips_register("dsp/VP8SimpleVFilter16i", h_simple_vfilter16i);
  mips_register("dsp/VP8SimpleHFilter16i", h_simple_hfilter16i);
}
#else
void mips_reg_dec_dsp(void) {}
#endif
