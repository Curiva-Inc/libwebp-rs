// Flat C shims over the ORIGINAL libwebp for the dsp_pixel differential tests (random_utils.c).
#include <stdint.h>
#include <string.h>

#include "src/utils/random_utils.h"

// Runs VP8InitRandom then n draws: bits[i] amplitude bits, amps[i] (< 0: use the generator's own amp via
// VP8RandomBits). st[0..3] = amp, index1, index2 afterwards; tab receives the final 55-entry table.
void shim_random_run(float dithering, const int* bits, const int* amps, int n, int* out,
                     int* st, uint32_t* tab) {
  VP8Random rg;
  int i;
  VP8InitRandom(&rg, dithering);
  st[3] = rg.amp;  // amp right after init
  for (i = 0; i < n; ++i) {
    out[i] = (amps[i] < 0) ? VP8RandomBits(&rg, bits[i]) : VP8RandomBits2(&rg, bits[i], amps[i]);
  }
  st[0] = rg.amp;
  st[1] = rg.index1;
  st[2] = rg.index2;
  memcpy(tab, rg.tab, sizeof(rg.tab));
}
