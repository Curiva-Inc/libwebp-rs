// Case handlers for the original libwebp dec_mips32 code (build variant MIPS32). See runner.h for the handler contract.
//
// Buffer layouts (shared with crates/webp-difftest/tests/mips_dec.rs):
//   transforms : coefficients (int16[64], 128 bytes) then the 8-row work area (8 * BPS bytes); dst = buf + 128.
//   filters    : plane u (1024 bytes) then plane v (1024 bytes); the filtered edge is at (row 4, col 4) of each
//                plane (params[0] = stride): p = plane + 4 * stride + 4.
#include "runner.h"

#if defined(MIPS_VARIANT_MIPS32)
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

void mips_reg_dec_mips32(void) {
  mips_register("mips32/VP8Transform", h_transform);
  mips_register("mips32/VP8TransformUV", h_transform_uv);
  mips_register("mips32/VP8VFilter16", h_vfilter16);
  mips_register("mips32/VP8HFilter16", h_hfilter16);
  mips_register("mips32/VP8VFilter16i", h_vfilter16i);
  mips_register("mips32/VP8HFilter16i", h_hfilter16i);
  mips_register("mips32/VP8VFilter8", h_vfilter8);
  mips_register("mips32/VP8HFilter8", h_hfilter8);
  mips_register("mips32/VP8VFilter8i", h_vfilter8i);
  mips_register("mips32/VP8HFilter8i", h_hfilter8i);
  mips_register("mips32/VP8SimpleVFilter16", h_simple_vfilter16);
  mips_register("mips32/VP8SimpleHFilter16", h_simple_hfilter16);
  mips_register("mips32/VP8SimpleVFilter16i", h_simple_vfilter16i);
  mips_register("mips32/VP8SimpleHFilter16i", h_simple_hfilter16i);
}
#else
void mips_reg_dec_mips32(void) {}
#endif
