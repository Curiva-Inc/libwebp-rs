// Case handlers for the original libwebp cost_dsp code (build variant DSP). See runner.h for the handler contract.
#include "runner.h"

#if defined(MIPS_VARIANT_DSP)
#include <string.h>

#include "src/dsp/dsp.h"
#include "src/enc/cost_enc.h"
#include "src/enc/vp8i_enc.h"

// params: first, last, ctx0.
// buf: prob[8][3][11] u8 (264) | costs[8][3][68] u16 (3264) | coeffs[16] i16 (32) | result i32 (4)
// The C `res->costs` is the band-remapped pointer table (what VP8CalculateLevelCosts builds): costs[n][ctx] points at
// level_cost[VP8EncBands[n]][ctx].
static void h_residual_cost(const int32_t* params, int nparams, uint8_t* buf, uint32_t len) {
  (void)nparams;
  static uint8_t scratch[264 + 3264 + 32 + 4] __attribute__((aligned(16)));
  static const uint16_t* remap[17][NUM_CTX];
  memcpy(scratch, buf, len);
  const ProbaArray* prob = (const ProbaArray*)scratch;
  const CostArray* level_cost = (const CostArray*)(scratch + 264);
  const int16_t* coeffs = (const int16_t*)(scratch + 264 + 3264);
  for (int n = 0; n < 17; ++n) {
    for (int ctx = 0; ctx < NUM_CTX; ++ctx) remap[n][ctx] = level_cost[VP8EncBands[n]][ctx];
  }
  VP8Residual res;
  memset(&res, 0, sizeof(res));
  res.first = params[0];
  res.last = params[1];
  res.coeffs = coeffs;
  res.coeff_type = 0;
  res.prob = (ProbaArray*)prob;
  res.stats = NULL;
  res.costs = remap;
  int r = VP8GetResidualCost(params[2], &res);
  memcpy(buf + 264 + 3264 + 32, &r, 4);
}

// Reports the address of the VP8GetResidualCost / VP8SetResidualCoeffs dispatch pointers (2 x u32).
static void h_cost_pointers(const int32_t* params, int nparams, uint8_t* buf, uint32_t len) {
  (void)params; (void)nparams; (void)len;
  uint32_t a[2] = {(uint32_t)(uintptr_t)VP8GetResidualCost, (uint32_t)(uintptr_t)VP8SetResidualCoeffs};
  memcpy(buf, a, sizeof(a));
}

void mips_reg_cost_dsp(void) {
  mips_register("dsp/VP8GetResidualCost", h_residual_cost);
  mips_register("dsp/CostPointers", h_cost_pointers);
}
#else
void mips_reg_cost_dsp(void) {}
#endif
