// idec.c: C test program exercising the libwebp C ABI (headers from the original libwebp); output is compared between libs.
// Uses the ORIGINAL libwebp headers; BSD-3-Clause (libwebp).
#include "common.h"
#include "webp/decode.h"

static const int kBpp[] = {3, 4, 3, 4, 4, 2, 2, 4, 4, 4, 2};

static uint64_t hash_rgb(const uint8_t* rgba, int stride, int width, int bpp, int rows) {
  uint64_t h = FNV0;
  int y;
  for (y = 0; y < rows; ++y) h = fnv(rgba + (ptrdiff_t)y * stride, (size_t)width * bpp, h);
  return h;
}

static void report_rgb(WebPIDecoder* idec, int mode) {
  int last_y = -1, w = -1, h = -1, stride = -1, left = -1, top = -1, aw = -1, ah = -1;
  uint8_t* p = WebPIDecGetRGB(idec, &last_y, &w, &h, &stride);
  const WebPDecBuffer* b = WebPIDecodedArea(idec, &left, &top, &aw, &ah);
  printf("  rgb=%s last_y=%d %dx%d stride=%d area=%s(%d,%d %dx%d)", p ? "yes" : "null", last_y, w, h, stride,
         b ? "buf" : "null", left, top, aw, ah);
  if (p != NULL && last_y > 0)
    printf(" hash=%016llx", (unsigned long long)hash_rgb(p, stride, w, kBpp[mode], last_y));
  if (b != NULL) printf(" bufcs=%d %dx%d", (int)b->colorspace, b->width, b->height);
  printf("\n");
}

static void report_yuva(WebPIDecoder* idec, int alpha) {
  int last_y = -1, w = -1, h = -1, stride = -1, uvs = -1, as = -1;
  uint8_t *u = NULL, *v = NULL, *a = NULL;
  uint8_t* y = WebPIDecGetYUVA(idec, &last_y, &u, &v, &a, &w, &h, &stride, &uvs, &as);
  printf("  yuva=%s last_y=%d %dx%d ys=%d uvs=%d as=%d a=%s", y ? "yes" : "null", last_y, w, h, stride, uvs, as,
         a ? "yes" : "null");
  if (y != NULL && last_y > 0) {
    int r, uvrows = (last_y + 1) / 2, uvw = (w + 1) / 2;
    uint64_t hh = FNV0;
    for (r = 0; r < last_y; ++r) hh = fnv(y + (ptrdiff_t)r * stride, (size_t)w, hh);
    for (r = 0; r < uvrows; ++r) {
      hh = fnv(u + (ptrdiff_t)r * uvs, (size_t)uvw, hh);
      hh = fnv(v + (ptrdiff_t)r * uvs, (size_t)uvw, hh);
    }
    if (alpha && a != NULL)
      for (r = 0; r < last_y; ++r) hh = fnv(a + (ptrdiff_t)r * as, (size_t)w, hh);
    printf(" hash=%016llx", (unsigned long long)hh);
  }
  printf("\n");
}

/* Feeds `n` bytes in steps following a schedule, with Append (use_update == 0) or Update. */
static void feed(WebPIDecoder* idec, const uint8_t* d, size_t n, int use_update, int mode, int yuv, int alpha) {
  static const size_t kSteps[] = {1, 5, 40, 200, 700, 3000, 0};
  size_t pos = 0, si = 0;
  int calls = 0;
  while (pos < n && calls < 60) {
    size_t step = kSteps[si] ? kSteps[si] : n / 8 + 1;
    VP8StatusCode st;
    if (kSteps[si]) ++si;
    if (step > n - pos) step = n - pos;
    st = use_update ? WebPIUpdate(idec, d, pos + step) : WebPIAppend(idec, d + pos, step);
    pos += step;
    ++calls;
    printf(" feed pos=%zu status=%d\n", pos, (int)st);
    if (yuv) report_yuva(idec, alpha); else report_rgb(idec, mode);
    if (st != VP8_STATUS_SUSPENDED) break;
  }
  if (pos < n) {
    VP8StatusCode st = use_update ? WebPIUpdate(idec, d, n) : WebPIAppend(idec, d + pos, n - pos);
    printf(" rest status=%d\n", (int)st);
    if (yuv) report_yuva(idec, alpha); else report_rgb(idec, mode);
  }
}

int main(int argc, char** argv) {
  size_t n;
  uint8_t* d;
  int w, h, mi, upd;
  static const int kModes[] = {MODE_RGBA, MODE_BGR, MODE_rgbA, MODE_RGB_565, MODE_ARGB};
  if (argc < 2) return 2;
  d = read_file(argv[1], &n);
  if (!WebPGetInfo(d, n, &w, &h)) { printf("noinfo\n"); return 0; }
  printf("NULL calls: append=%d update=%d rgb=%p\n", (int)WebPIAppend(NULL, d, n), (int)WebPIUpdate(NULL, d, n),
         (void*)WebPIDecGetRGB(NULL, NULL, NULL, NULL, NULL));
  /* internal output memory (WebPINewRGB with NULL buffer) */
  for (mi = 0; mi < 5; ++mi) {
    for (upd = 0; upd < 2; ++upd) {
      WebPIDecoder* idec = WebPINewRGB((WEBP_CSP_MODE)kModes[mi], NULL, 0, 0);
      printf("new-rgb-internal mode=%d update=%d idec=%s\n", kModes[mi], upd, idec ? "ok" : "null");
      if (idec == NULL) continue;
      feed(idec, d, n, upd, kModes[mi], 0, 0);
      WebPIDelete(idec);
    }
  }
  /* external RGBA memory, padded stride, pre-filled */
  for (upd = 0; upd < 2; ++upd) {
    int stride = w * 4 + 6;
    size_t size = (size_t)stride * h;
    uint8_t* buf = (uint8_t*)malloc(size);
    WebPIDecoder* idec;
    memset(buf, 0x77, size);
    idec = WebPINewRGB(MODE_RGBA, buf, size, stride);
    printf("new-rgb-external update=%d idec=%s\n", upd, idec ? "ok" : "null");
    if (idec != NULL) {
      feed(idec, d, n, upd, MODE_RGBA, 0, 0);
      printf(" whole-buffer hash=%016llx\n", (unsigned long long)fnv(buf, size, FNV0));
      WebPIDelete(idec);
    }
    printf("bad-external=%p\n", (void*)WebPINewRGB(MODE_YUV, buf, size, stride));
    printf("bad-external2=%p\n", (void*)WebPINewRGB(MODE_RGBA, buf, 0, stride));
    free(buf);
  }
  /* YUVA / YUV, internal and external */
  for (upd = 0; upd < 2; ++upd) {
    WebPIDecoder* idec = WebPINewYUVA(NULL, 0, 0, NULL, 0, 0, NULL, 0, 0, NULL, 0, 0);
    printf("new-yuva-internal update=%d idec=%s\n", upd, idec ? "ok" : "null");
    if (idec != NULL) { feed(idec, d, n, upd, 0, 1, 1); WebPIDelete(idec); }
  }
  {
    int ys = w + 2, us = (w + 1) / 2 + 1, uvh = (h + 1) / 2;
    size_t ysz = (size_t)ys * h, usz = (size_t)us * uvh;
    uint8_t* yb = (uint8_t*)calloc(ysz, 1);
    uint8_t* ub = (uint8_t*)calloc(usz, 1);
    uint8_t* vb = (uint8_t*)calloc(usz, 1);
    WebPIDecoder* idec = WebPINewYUV(yb, ysz, ys, ub, usz, us, vb, usz, us);
    printf("new-yuv-external idec=%s\n", idec ? "ok" : "null");
    if (idec != NULL) {
      uint64_t hh;
      feed(idec, d, n, 0, 0, 1, 0);
      hh = fnv(yb, ysz, FNV0); hh = fnv(ub, usz, hh); hh = fnv(vb, usz, hh);
      printf(" whole-buffer hash=%016llx\n", (unsigned long long)hh);
      WebPIDelete(idec);
    }
    free(yb); free(ub); free(vb);
  }
  /* WebPINewDecoder with a caller-provided buffer struct, and WebPIDecode with a config */
  {
    WebPDecBuffer buf;
    WebPIDecoder* idec;
    WebPInitDecBuffer(&buf);
    buf.colorspace = MODE_BGRA;
    idec = WebPINewDecoder(&buf);
    printf("new-decoder-buffer idec=%s\n", idec ? "ok" : "null");
    if (idec != NULL) {
      feed(idec, d, n, 0, MODE_BGRA, 0, 0);
      printf(" buf cs=%d %dx%d stride=%d priv=%d hash=%016llx\n", (int)buf.colorspace, buf.width, buf.height,
             buf.u.RGBA.stride, buf.private_memory != NULL,
             buf.u.RGBA.rgba ? (unsigned long long)hash_rgb(buf.u.RGBA.rgba, buf.u.RGBA.stride, buf.width, 4, buf.height) : 0ULL);
      WebPIDelete(idec);
      WebPFreeDecBuffer(&buf);
    }
    printf("new-decoder-null=%s\n", (idec = WebPINewDecoder(NULL)) ? "ok" : "null");
    if (idec) { feed(idec, d, n, 0, MODE_RGB, 0, 0); WebPIDelete(idec); }
  }
  for (mi = 0; mi < 4; ++mi) {
    WebPDecoderConfig c;
    WebPIDecoder* idec;
    WebPInitDecoderConfig(&c);
    c.output.colorspace = (WEBP_CSP_MODE)kModes[mi];
    if (mi == 1) { c.options.use_cropping = 1; c.options.crop_left = 2; c.options.crop_top = 2;
      c.options.crop_width = w > 4 ? w - 4 : 1; c.options.crop_height = h > 4 ? h - 4 : 1; }
    if (mi == 2) { c.options.use_scaling = 1; c.options.scaled_width = w / 2 + 1; c.options.scaled_height = h / 2 + 1; }
    if (mi == 3) { c.options.flip = 1; c.options.no_fancy_upsampling = 1; }
    idec = WebPIDecode(d, 30 < n ? 30 : n, &c);
    printf("decode-config mode=%d idec=%s features=%dx%d fmt=%d alpha=%d\n", kModes[mi], idec ? "ok" : "null",
           c.input.width, c.input.height, c.input.format, c.input.has_alpha);
    if (idec != NULL) {
      feed(idec, d, n, 0, kModes[mi], 0, 0);
      printf(" out cs=%d %dx%d stride=%d priv=%d ext=%d hash=%016llx\n", (int)c.output.colorspace, c.output.width,
             c.output.height, c.output.u.RGBA.stride, c.output.private_memory != NULL, c.output.is_external_memory,
             c.output.u.RGBA.rgba ? (unsigned long long)hash_rgb(c.output.u.RGBA.rgba, c.output.u.RGBA.stride,
                                                                 c.output.width, kBpp[kModes[mi]], c.output.height) : 0ULL);
      WebPIDelete(idec);
      WebPFreeDecBuffer(&c.output);
    }
  }
  {
    WebPIDecoder* idec = WebPIDecode(NULL, 0, NULL);
    printf("decode-null idec=%s\n", idec ? "ok" : "null");
    if (idec) WebPIDelete(idec);
    printf("decode-garbage=%p\n", (void*)WebPIDecode((const uint8_t*)"garbage-data-garbage-data", 25, NULL));
  }
  /* damaged stream */
  if (n > 60) {
    uint8_t* c = (uint8_t*)malloc(n);
    WebPIDecoder* idec = WebPINewRGB(MODE_RGBA, NULL, 0, 0);
    size_t i;
    memcpy(c, d, n);
    for (i = 40; i < n; i += 29) c[i] ^= 0xa5;
    printf("damaged\n");
    feed(idec, c, n, 0, MODE_RGBA, 0, 0);
    WebPIDelete(idec);
    free(c);
  }
  free(d);
  return 0;
}
