// Flat shims over the ORIGINAL libwebp backward references / histogram stages (enc-vp8l-b).
// backward_references_enc.c is #included with its external symbols renamed so that its static functions
// (RLE, LZ77, box, cache search, local cache) can be driven directly without clashing with the library copy.
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#define VP8LDistanceToPlaneCode shimb_VP8LDistanceToPlaneCode
#define VP8LClearBackwardRefs shimb_VP8LClearBackwardRefs
#define VP8LBackwardRefsClear shimb_VP8LBackwardRefsClear
#define VP8LBackwardRefsInit shimb_VP8LBackwardRefsInit
#define VP8LRefsCursorInit shimb_VP8LRefsCursorInit
#define VP8LRefsCursorNextBlock shimb_VP8LRefsCursorNextBlock
#define VP8LBackwardRefsCursorAdd shimb_VP8LBackwardRefsCursorAdd
#define VP8LHashChainInit shimb_VP8LHashChainInit
#define VP8LHashChainClear shimb_VP8LHashChainClear
#define VP8LHashChainFill shimb_VP8LHashChainFill
#define VP8LGetBackwardReferences shimb_VP8LGetBackwardReferences
#include "src/enc/backward_references_enc.c"
#undef VP8LDistanceToPlaneCode
#undef VP8LClearBackwardRefs
#undef VP8LBackwardRefsClear
#undef VP8LBackwardRefsInit
#undef VP8LRefsCursorInit
#undef VP8LRefsCursorNextBlock
#undef VP8LBackwardRefsCursorAdd
#undef VP8LHashChainInit
#undef VP8LHashChainClear
#undef VP8LHashChainFill
#undef VP8LGetBackwardReferences

static void shimb_init(void) { VP8LDspInit(); VP8LEncDspInit(); }

static int64_t shimb_dump(const VP8LBackwardRefs* refs, uint32_t* out) {
  VP8LRefsCursor c = shimb_VP8LRefsCursorInit(refs);
  int64_t n = 0;
  while (VP8LRefsCursorOk(&c)) {
    out[3 * n + 0] = c.cur_pos->mode;
    out[3 * n + 1] = c.cur_pos->len;
    out[3 * n + 2] = c.cur_pos->argb_or_distance;
    ++n;
    VP8LRefsCursorNext(&c);
  }
  return n;
}

// Hash chain: out[0..xsize*ysize] = offset_length. Returns 1 on success; *out_percent = final progress store.
int shim_b_hash_chain(const uint32_t* argb, int xsize, int ysize, int quality, int low_effort, uint32_t* out,
                      int* out_percent) {
  shimb_init();
  WebPPicture pic;
  VP8LHashChain hc;
  int percent = 0, ok;
  memset(&pic, 0, sizeof(pic));
  memset(&hc, 0, sizeof(hc));
  if (!shimb_VP8LHashChainInit(&hc, xsize * ysize)) return 0;
  ok = shimb_VP8LHashChainFill(&hc, quality, argb, xsize, ysize, low_effort, &pic, 100, &percent);
  if (ok) memcpy(out, hc.offset_length, sizeof(uint32_t) * xsize * ysize);
  *out_percent = percent;
  shimb_VP8LHashChainClear(&hc);
  return ok;
}

// kind: 0 RLE(cache_bits)  1 LZ77(cache_bits)  2 box(cache_bits)  3 LZ77(0) + TraceBackwards(cache_bits)
//       4 LZ77(0) + CalculateBestCacheSize(max=cache_bits) + local cache (best bits in extra[0])
//       5 box(0) + TraceBackwards(cache_bits) using the box hash chain
// out: 3 uint32 per reference. Returns the number of references, or -1 on failure.
int64_t shim_b_refs(int kind, const uint32_t* argb, int xsize, int ysize, int quality, int low_effort,
                    int cache_bits, uint32_t* out, int* extra) {
  shimb_init();
  WebPPicture pic;
  VP8LHashChain hc, hcb;
  VP8LBackwardRefs r0, r1;
  int percent = 0, ok = 1;
  int64_t n = -1;
  const int bs = ((xsize * ysize) - 1) / MAX_REFS_BLOCK_PER_IMAGE + 1;
  memset(&pic, 0, sizeof(pic));
  memset(&hc, 0, sizeof(hc));
  memset(&hcb, 0, sizeof(hcb));
  shimb_VP8LBackwardRefsInit(&r0, bs);
  shimb_VP8LBackwardRefsInit(&r1, bs);
  if (!shimb_VP8LHashChainInit(&hc, xsize * ysize)) return -1;
  if (!shimb_VP8LHashChainFill(&hc, quality, argb, xsize, ysize, low_effort, &pic, 100, &percent)) return -1;
  switch (kind) {
    case 0: ok = BackwardReferencesRle(xsize, ysize, argb, cache_bits, &r0); break;
    case 1: ok = BackwardReferencesLz77(xsize, ysize, argb, cache_bits, &hc, &r0); break;
    case 2:
      ok = shimb_VP8LHashChainInit(&hcb, xsize * ysize) &&
           BackwardReferencesLz77Box(xsize, ysize, argb, cache_bits, &hc, &hcb, &r0);
      break;
    case 3:
      ok = BackwardReferencesLz77(xsize, ysize, argb, 0, &hc, &r1) &&
           VP8LBackwardReferencesTraceBackwards(xsize, ysize, argb, cache_bits, &hc, &r1, &r0);
      break;
    case 4: {
      int best = cache_bits;
      ok = BackwardReferencesLz77(xsize, ysize, argb, 0, &hc, &r0) &&
           CalculateBestCacheSize(argb, quality, &r0, &best);
      if (ok && best > 0) ok = BackwardRefsWithLocalCache(argb, best, &r0);
      extra[0] = best;
      break;
    }
    case 5:
      ok = shimb_VP8LHashChainInit(&hcb, xsize * ysize) &&
           BackwardReferencesLz77Box(xsize, ysize, argb, 0, &hc, &hcb, &r1) &&
           VP8LBackwardReferencesTraceBackwards(xsize, ysize, argb, cache_bits, &hcb, &r1, &r0);
      break;
    default: ok = 0;
  }
  if (ok) n = shimb_dump(&r0, out);
  shimb_VP8LBackwardRefsClear(&r0);
  shimb_VP8LBackwardRefsClear(&r1);
  shimb_VP8LHashChainClear(&hc);
  shimb_VP8LHashChainClear(&hcb);
  return n;
}

// Full VP8LGetBackwardReferences. out0/out1: refs[0] / refs[1] dumps; n[0], n[1] their lengths;
// extra[0] = cache_bits_best, extra[1] = final percent. Returns 1 on success.
int shim_b_get_backward_references(const uint32_t* argb, int xsize, int ysize, int quality, int low_effort,
                                   int lz77_types, int cache_bits_max, int do_no_cache, uint32_t* out0,
                                   uint32_t* out1, int64_t* n, int* extra) {
  shimb_init();
  WebPPicture pic;
  VP8LHashChain hc;
  VP8LBackwardRefs refs[3];
  int percent = 0, best = -123, ok, i;
  const int bs = ((xsize * ysize) - 1) / MAX_REFS_BLOCK_PER_IMAGE + 1;
  memset(&pic, 0, sizeof(pic));
  memset(&hc, 0, sizeof(hc));
  for (i = 0; i < 3; ++i) shimb_VP8LBackwardRefsInit(&refs[i], bs);
  if (!shimb_VP8LHashChainInit(&hc, xsize * ysize)) return 0;
  if (!shimb_VP8LHashChainFill(&hc, quality, argb, xsize, ysize, low_effort, &pic, 20, &percent)) return 0;
  ok = shimb_VP8LGetBackwardReferences(xsize, ysize, argb, quality, low_effort, lz77_types, cache_bits_max,
                                       do_no_cache, &hc, refs, &best, &pic, 30, &percent);
  if (ok) {
    n[0] = shimb_dump(&refs[0], out0);
    n[1] = do_no_cache ? shimb_dump(&refs[1], out1) : 0;
  }
  extra[0] = best;
  extra[1] = percent;
  for (i = 0; i < 3; ++i) shimb_VP8LBackwardRefsClear(&refs[i]);
  shimb_VP8LHashChainClear(&hc);
  return ok;
}

static size_t shimb_dump_histo(const VP8LHistogram* h, uint32_t* out) {
  const int nl = VP8LHistogramNumCodes(h->palette_code_bits);
  size_t p = 0;
  int i;
  for (i = 0; i < nl; ++i) out[p++] = h->literal[i];
  for (i = 0; i < 256; ++i) out[p++] = h->red[i];
  for (i = 0; i < 256; ++i) out[p++] = h->blue[i];
  for (i = 0; i < 256; ++i) out[p++] = h->alpha[i];
  for (i = 0; i < 40; ++i) out[p++] = h->distance[i];
  out[p++] = (uint32_t)h->bit_cost;
  out[p++] = (uint32_t)(h->bit_cost >> 32);
  for (i = 0; i < 5; ++i) {
    out[p++] = (uint32_t)h->costs[i];
    out[p++] = (uint32_t)(h->costs[i] >> 32);
  }
  for (i = 0; i < 5; ++i) out[p++] = h->trivial_symbol[i];
  for (i = 0; i < 5; ++i) out[p++] = h->is_used[i];
  return p;
}

// LZ77(cache_bits) refs -> VP8LHistogramCreate. out = dumped histogram, est[0] = VP8LHistogramEstimateBits.
// Returns the number of u32 written.
int64_t shim_b_histogram_from_refs(const uint32_t* argb, int xsize, int ysize, int quality, int cache_bits,
                                   uint32_t* out, uint64_t* est) {
  shimb_init();
  WebPPicture pic;
  VP8LHashChain hc;
  VP8LBackwardRefs r;
  VP8LHistogram* h;
  int percent = 0;
  int64_t n;
  memset(&pic, 0, sizeof(pic));
  memset(&hc, 0, sizeof(hc));
  shimb_VP8LBackwardRefsInit(&r, ((xsize * ysize) - 1) / MAX_REFS_BLOCK_PER_IMAGE + 1);
  if (!shimb_VP8LHashChainInit(&hc, xsize * ysize)) return -1;
  if (!shimb_VP8LHashChainFill(&hc, quality, argb, xsize, ysize, 0, &pic, 100, &percent)) return -1;
  if (!BackwardReferencesLz77(xsize, ysize, argb, cache_bits, &hc, &r)) return -1;
  h = VP8LAllocateHistogram(cache_bits);
  VP8LHistogramCreate(h, &r, cache_bits);
  est[0] = VP8LHistogramEstimateBits(h);
  n = (int64_t)shimb_dump_histo(h, out);
  VP8LFreeHistogram(h);
  shimb_VP8LBackwardRefsClear(&r);
  shimb_VP8LHashChainClear(&hc);
  return n;
}

uint64_t shim_b_bits_entropy(const uint32_t* a, int n) {
  shimb_init(); return VP8LBitsEntropy(a, n); }

// LZ77(cache_bits) refs -> VP8LGetHistoImageSymbols. symbols: histo_xsize*histo_ysize entries.
// Returns the number of histograms in the result (or -1); each is dumped (stride = n/size) into out; *n_out =
// number of u32 written; extra[0] = final percent.
int shim_b_histo_symbols(const uint32_t* argb, int xsize, int ysize, int quality, int low_effort,
                         int histogram_bits, int cache_bits, uint32_t* symbols, uint32_t* out, int64_t* n_out,
                         int* extra) {
  shimb_init();
  WebPPicture pic;
  VP8LHashChain hc;
  VP8LBackwardRefs r;
  VP8LHistogramSet* set = NULL;
  int percent = 0, i, ok, size = -1;
  size_t p = 0;
  memset(&pic, 0, sizeof(pic));
  memset(&hc, 0, sizeof(hc));
  shimb_VP8LBackwardRefsInit(&r, ((xsize * ysize) - 1) / MAX_REFS_BLOCK_PER_IMAGE + 1);
  if (!shimb_VP8LHashChainInit(&hc, xsize * ysize)) return -1;
  if (!shimb_VP8LHashChainFill(&hc, quality, argb, xsize, ysize, low_effort, &pic, 100, &percent)) return -1;
  if (!BackwardReferencesLz77(xsize, ysize, argb, cache_bits, &hc, &r)) return -1;
  percent = 0;
  ok = VP8LGetHistoImageSymbols(xsize, ysize, &r, quality, low_effort, histogram_bits, cache_bits, &set,
                                symbols, &pic, 40, &percent);
  if (ok && set != NULL) {
    size = set->size;
    for (i = 0; i < set->size; ++i) p += shimb_dump_histo(set->histograms[i], out + p);
    *n_out = (int64_t)p;
  }
  extra[0] = percent;
  VP8LFreeHistogramSet(set);
  shimb_VP8LBackwardRefsClear(&r);
  shimb_VP8LHashChainClear(&hc);
  return size;
}
