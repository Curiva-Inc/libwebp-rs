// Flat shims over the original libwebp cost.c, used by webp-difftest.
#include <stdint.h>
#include <stddef.h>

#include "src/dsp/dsp.h"
#include "src/enc/cost_enc.h"
#include "src/enc/vp8i_enc.h"

void shim_vp8cost_init(void) { VP8EncDspCostInit(); }

int shim_vp8cost_entropy_cost(int i) { return VP8EntropyCost[i]; }
int shim_vp8cost_level_fixed_cost(int i) { return VP8LevelFixedCosts[i]; }
int shim_vp8cost_enc_band(int i) { return VP8EncBands[i]; }
int shim_vp8cost_bit_cost(int bit, int proba) { return VP8BitCost(bit, (uint8_t)proba); }

// prob: uint8_t[NUM_BANDS][NUM_CTX][NUM_PROBAS], costs: uint16_t[NUM_BANDS][NUM_CTX][MAX_VARIABLE_LEVEL + 1].
// Builds the same remapped cost table as VP8CalculateLevelCosts(). Runs SetResidualCoeffs then GetResidualCost.
int shim_vp8cost_residual(int first, const int16_t* coeffs, const uint8_t* prob,
                          const uint16_t* costs, int ctx0, int* out_last) {
  const uint16_t* remapped[16][NUM_CTX];
  VP8Residual res;
  int n, ctx;
  for (n = 0; n < 16; ++n) {
    for (ctx = 0; ctx < NUM_CTX; ++ctx) {
      remapped[n][ctx] =
          costs + (VP8EncBands[n] * NUM_CTX + ctx) * (MAX_VARIABLE_LEVEL + 1);
    }
  }
  res.first = first;
  res.last = -2;
  res.coeffs = NULL;
  res.coeff_type = 0;
  res.prob = (ProbaArray*)prob;
  res.stats = NULL;
  res.costs = remapped;
  VP8SetResidualCoeffs(coeffs, &res);
  *out_last = res.last;
  return VP8GetResidualCost(ctx0, &res);
}
