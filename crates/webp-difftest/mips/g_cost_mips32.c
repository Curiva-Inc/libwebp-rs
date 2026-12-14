// Case handlers for the original libwebp cost_mips32 code (build variant MIPS32). See runner.h for the handler contract.
//
// Buffer layouts (mirrored by crates/webp-difftest/tests/mips_enc32.rs):
//   GetResidualCost  : params {first, ctx0};  coeffs[16 x i16] | prob[8][3][11 x u8] | level_cost[8][3][68 x u16]
//                      | last[i32] | cost[i32]
//     The handler builds VP8Residual exactly as VP8InitResidual does: `costs` is the remapped table
//     costs[n][ctx] = &level_cost[VP8EncBands[n]][ctx][0] (n = 0..15); `last` is the index of the last non-zero
//     coefficient (computed by the handler; the result is stored at `last`, the cost at `cost`).
//   SetResidualCoeffs: params {first, off};   [2 bytes pad] coeffs at byte offset 2*off (16 x i16) ... last[i32] at 36,
//                      coeffs_ok[i32] at 40 (1 if res.coeffs == coeffs afterwards). Buffer length 44.
#include <stdint.h>
#include <string.h>

#include "runner.h"

#if defined(MIPS_VARIANT_MIPS32)
#include "src/dsp/dsp.h"
#include "src/enc/cost_enc.h"
#include "src/enc/vp8i_enc.h"

// runner_init.c does not call VP8EncDspCostInit (it is not part of VP8EncDspInit); the handlers do it themselves
// (idempotent), so that VP8GetResidualCost / VP8SetResidualCoeffs point at the variant's code.
extern void VP8EncDspCostInit(void);

#define OFF_PROBA 32
#define OFF_COST (OFF_PROBA + NUM_BANDS * NUM_CTX * NUM_PROBAS)
#define OFF_OUT (OFF_COST + NUM_BANDS * NUM_CTX * (MAX_VARIABLE_LEVEL + 1) * 2)

static void h_get_residual_cost(const int32_t* p, int np, uint8_t* buf, uint32_t len) {
  (void)np; (void)len;
  VP8EncDspCostInit();
  const int16_t* coeffs = (const int16_t*)buf;
  CostArray* level_cost = (CostArray*)(buf + OFF_COST);  // [NUM_BANDS] x [NUM_CTX][MAX_VARIABLE_LEVEL + 1]
  const uint16_t* remapped[16][NUM_CTX];
  int n, ctx;
  for (n = 0; n < 16; ++n) {
    for (ctx = 0; ctx < NUM_CTX; ++ctx) {
      remapped[n][ctx] = level_cost[VP8EncBands[n]][ctx];
    }
  }
  VP8Residual res;
  memset(&res, 0, sizeof(res));
  res.first = p[0];
  res.last = -1;
  for (n = 15; n >= 0; --n) {
    if (coeffs[n] != 0) {
      res.last = n;
      break;
    }
  }
  res.coeffs = coeffs;
  res.prob = (ProbaArray*)(buf + OFF_PROBA);
  res.costs = (CostArrayPtr)remapped;
  {
    int last = res.last;
    int cost = VP8GetResidualCost(p[1], &res);
    memcpy(buf + OFF_OUT, &last, 4);
    memcpy(buf + OFF_OUT + 4, &cost, 4);
  }
}

static void h_set_residual_coeffs(const int32_t* p, int np, uint8_t* buf, uint32_t len) {
  (void)np; (void)len;
  VP8EncDspCostInit();
  const int16_t* coeffs = (const int16_t*)(buf + 2 * p[1]);
  VP8Residual res;
  memset(&res, 0, sizeof(res));
  res.first = p[0];
  res.last = -2;
  VP8SetResidualCoeffs(coeffs, &res);
  {
    int last = res.last;
    int ok = (res.coeffs == coeffs);
    memcpy(buf + 36, &last, 4);
    memcpy(buf + 40, &ok, 4);
  }
}

void mips_reg_cost_mips32(void) {
  mips_register("mips32/GetResidualCost", h_get_residual_cost);
  mips_register("mips32/SetResidualCoeffs", h_set_residual_coeffs);
}
#else
void mips_reg_cost_mips32(void) {}
#endif
