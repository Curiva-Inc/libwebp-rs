// Flat shims that call the ORIGINAL sharpyuv DSP function pointers (sharpyuv_dsp.c) directly, with the CPU level the
// caller asks for, so the x86 kernels of the port (SSE2 / AVX2) can be compared one by one with the C's own.
// Level: 0 = C scalar, 1 = SSE2 table, 2 = SSE2 + AVX2 tables (what `SharpYuvInitDsp` installs on an AVX2 CPU),
// 3 = whatever the real CPU detection (`VP8GetCPUInfo`) selects.
#include <stdint.h>
#include <stddef.h>
#include "sharpyuv/sharpyuv_dsp.h"
#include "sharpyuv/sharpyuv_gamma.h"

extern VP8CPUInfo SharpYuvGetCPUInfo;
static int g_level;

static int level_cpu_info(CPUFeature feature) {
  switch (feature) {
    case kSSE2: return g_level >= 1;
    case kAVX2: return g_level >= 2;
    default: return 0;
  }
}

// Returns 1 when the level's ISA can run on this CPU (the real detection says so), 0 otherwise. (sharpyuv_cpu.h makes
// VP8GetCPUInfo a macro for SharpYuvGetCPUInfo, the pointer the real detection function was installed in.)
int shim_sy_set_level(int level) {
  static VP8CPUInfo real;
  static int have_real;
  if (!have_real) {
    real = SharpYuvGetCPUInfo;
    have_real = 1;
  }
  g_level = level;
  SharpYuvInitGammaTables();
  if (level == 3) {
    SharpYuvGetCPUInfo = real;
  } else {
    if (level >= 1 && (real == NULL || !real(kSSE2))) return 0;
    if (level >= 2 && !real(kAVX2)) return 0;
    SharpYuvGetCPUInfo = (level == 0) ? NULL : level_cpu_info;
  }
  SharpYuvInitDsp();
  return 1;
}

uint64_t shim_sy_update_y(const uint16_t* ref, const uint16_t* src, uint16_t* dst, int len, int bd) {
  return SharpYuvUpdateY(ref, src, dst, len, bd);
}
void shim_sy_update_rgb(const int16_t* ref, const int16_t* src, int16_t* dst, int len) {
  SharpYuvUpdateRGB(ref, src, dst, len);
}
void shim_sy_filter_row(const int16_t* a, const int16_t* b, int len, const uint16_t* best_y, uint16_t* out, int bd) {
  SharpYuvFilterRow(a, b, len, best_y, out, bd);
}
void shim_sy_convert_row_y(const uint16_t* best_y, const int16_t* best_uv, int width, int uv_w, const int* coeffs,
                           int sfix, int ybd, void* y_out) {
  SharpYuvConvertRowY(best_y, best_uv, width, uv_w, coeffs, sfix, ybd, y_out);
}
void shim_sy_convert_row_uv(const int16_t* best_uv, int uv_w, const int* cu, const int* cv, int sfix, int ybd,
                            void* u_out, void* v_out) {
  SharpYuvConvertRowUV(best_uv, uv_w, cu, cv, sfix, ybd, u_out, v_out);
}
void shim_sy_update_w709(const uint16_t* src, uint16_t* dst, int w, int bd) { SharpYuvUpdateW709(src, dst, w, bd); }
void shim_sy_update_chroma709(const uint16_t* s1, const uint16_t* s2, int16_t* dst, int uv_w, int bd) {
  SharpYuvUpdateChroma709(s1, s2, dst, uv_w, bd);
}
void shim_sy_update_w_srgb(const uint16_t* src, uint16_t* dst, int w, int bd) { SharpYuvUpdateWSrgb(src, dst, w, bd); }
void shim_sy_update_chroma_srgb(const uint16_t* s1, const uint16_t* s2, int16_t* dst, int uv_w, int bd) {
  SharpYuvUpdateChromaSrgb(s1, s2, dst, uv_w, bd);
}
