// Flat shim over the ORIGINAL libwebp filters_utils.c.
#include <stdint.h>
#include <stddef.h>
#include <string.h>
#include "src/utils/filters_utils.h"

int shim_estimate_best_filter(const uint8_t* data, int w, int h) { return (int)WebPEstimateBestFilter(data, w, h); }
