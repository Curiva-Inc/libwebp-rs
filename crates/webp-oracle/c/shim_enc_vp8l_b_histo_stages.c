// Stage-level shim over the ORIGINAL histogram_enc.c (included with renamed externals so statics are callable).
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#define VP8LHistogramCreate shimh_VP8LHistogramCreate
#define VP8LHistogramInit shimh_VP8LHistogramInit
#define VP8LHistogramStoreRefs shimh_VP8LHistogramStoreRefs
#define VP8LFreeHistogram shimh_VP8LFreeHistogram
#define VP8LFreeHistogramSet shimh_VP8LFreeHistogramSet
#define VP8LAllocateHistogramSet shimh_VP8LAllocateHistogramSet
#define VP8LHistogramSetClear shimh_VP8LHistogramSetClear
#define VP8LAllocateHistogram shimh_VP8LAllocateHistogram
#define VP8LGetHistoImageSymbols shimh_VP8LGetHistoImageSymbols
#define VP8LBitsEntropy shimh_VP8LBitsEntropy
#define VP8LHistogramEstimateBits shimh_VP8LHistogramEstimateBits
#include "src/enc/histogram_enc.c"

// Runs the refs -> tiles -> (stochastic [-> greedy]) pipeline on the given refs given as a flat dump
// (3 u32 per ref) and reports the state after each stage: out[0]=size after analyze, out[1]=size after
// stochastic, out[2]=do_greedy, out[3]=size after greedy; then per histogram of the final set bit_cost.
int shim_b_histo_stage(const uint32_t* refs_dump, int64_t nrefs, int xsize, int ysize, int histogram_bits,
                       int cache_bits, int min_cluster_size, uint64_t* out) {
  VP8LBackwardRefs r;
  const int histo_xsize = VP8LSubSampleSize(xsize, histogram_bits);
  const int histo_ysize = VP8LSubSampleSize(ysize, histogram_bits);
  VP8LHistogramSet* set = shimh_VP8LAllocateHistogramSet(histo_xsize * histo_ysize, cache_bits);
  int do_greedy = 0, i;
  int64_t k;
  VP8LDspInit();
  VP8LEncDspInit();
  VP8LBackwardRefsInit(&r, 256);
  for (k = 0; k < nrefs; ++k) {
    PixOrCopy v;
    v.mode = (uint8_t)refs_dump[3 * k];
    v.len = (uint16_t)refs_dump[3 * k + 1];
    v.argb_or_distance = refs_dump[3 * k + 2];
    VP8LBackwardRefsCursorAdd(&r, v);
  }
  HistogramBuild(xsize, histogram_bits, &r, set);
  HistogramAnalyzeInPlace(set);
  out[0] = set->size;
  for (i = 0; i < set->size; ++i) out[4 + histo_xsize * histo_ysize + 4 + i] = set->histograms[i]->bit_cost;
  if (!HistogramCombineStochastic(set, min_cluster_size, &do_greedy)) return 0;
  out[1] = set->size;
  out[2] = do_greedy;
  if (do_greedy && !HistogramCombineGreedy(set)) return 0;
  out[3] = set->size;
  for (i = 0; i < set->size; ++i) out[4 + i] = set->histograms[i]->bit_cost;
  VP8LBackwardRefsClear(&r);
  shimh_VP8LFreeHistogramSet(set);
  return 1;
}
