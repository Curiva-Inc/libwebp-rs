// Flat C shims over the ORIGINAL libwebp for the dsp_pixel differential tests (filters.c).
#include <stdint.h>
#include <string.h>

#include "src/dsp/dsp.h"

// Returns 0 if there is no forward filter for this type (WEBP_FILTER_NONE is NULL in C).
int shim_filter(int type, const uint8_t* in, int width, int height, int stride, uint8_t* out) {
  VP8FiltersInit();
  if (type < 0 || type >= WEBP_FILTER_LAST || WebPFilters[type] == NULL) return 0;
  WebPFilters[type](in, width, height, stride, out);
  return 1;
}

// 'in' may equal 'out' (in-place), 'prev' may be NULL.
int shim_unfilter(int type, const uint8_t* prev, const uint8_t* in, uint8_t* out, int width) {
  VP8FiltersInit();
  if (type < 0 || type >= WEBP_FILTER_LAST || WebPUnfilters[type] == NULL) return 0;
  WebPUnfilters[type](prev, in, out, width);
  return 1;
}

// The WEBP_FILTER_TYPE enumerators: out = [NONE, HORIZONTAL, VERTICAL, GRADIENT, LAST, BEST, FAST].
void shim_filter_consts(int* out) {
  out[0] = WEBP_FILTER_NONE; out[1] = WEBP_FILTER_HORIZONTAL; out[2] = WEBP_FILTER_VERTICAL;
  out[3] = WEBP_FILTER_GRADIENT; out[4] = WEBP_FILTER_LAST; out[5] = WEBP_FILTER_BEST;
  out[6] = WEBP_FILTER_FAST;
}
