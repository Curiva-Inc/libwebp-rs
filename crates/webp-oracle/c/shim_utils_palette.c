// Flat shims over the ORIGINAL libwebp palette.c / utils.c helpers (they take a WebPPicture).
#include <stdint.h>
#include <stddef.h>
#include <string.h>
#include "src/utils/palette.h"
#include "src/utils/utils.h"
#include "src/webp/encode.h"

static void MakePic(WebPPicture* pic, const uint32_t* argb, int stride, int w, int h) {
  memset(pic, 0, sizeof(*pic));
  pic->use_argb = 1;
  pic->argb = (uint32_t*)argb;
  pic->argb_stride = stride;
  pic->width = w;
  pic->height = h;
}

int shim_search_color(const uint32_t* sorted, uint32_t color, int n) { return SearchColorNoIdx(sorted, color, n); }

void shim_prepare_map(const uint32_t* palette, uint32_t n, uint32_t* sorted, uint32_t* idx_map) {
  PrepareMapToPalette(palette, n, sorted, idx_map);
}

// palette_out has room for 256 entries; when with_palette == 0, NULL is passed.
int shim_get_color_palette(const uint32_t* argb, int stride, int w, int h, int with_palette, uint32_t* palette_out) {
  WebPPicture pic;
  MakePic(&pic, argb, stride, w, h);
  return GetColorPalette(&pic, with_palette ? palette_out : NULL);
}

int shim_webp_get_color_palette(const uint32_t* argb, int stride, int w, int h, int with_palette,
                                uint32_t* palette_out) {
  WebPPicture pic;
  MakePic(&pic, argb, stride, w, h);
  return WebPGetColorPalette(&pic, with_palette ? palette_out : NULL);
}

int shim_palette_sort(int method, const uint32_t* argb, int stride, int w, int h, const uint32_t* palette_sorted,
                      uint32_t n, uint32_t* palette_out) {
  WebPPicture pic;
  MakePic(&pic, argb, stride, w, h);
  return PaletteSort((PaletteSorting)method, &pic, palette_sorted, n, palette_out);
}
