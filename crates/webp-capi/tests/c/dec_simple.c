// dec_simple.c: C test program exercising the libwebp C ABI (headers from the original libwebp); output is compared between libs.
// Uses the ORIGINAL libwebp headers; BSD-3-Clause (libwebp).
#include "common.h"
#include "webp/decode.h"

typedef uint8_t* (*DecFn)(const uint8_t*, size_t, int*, int*);
typedef uint8_t* (*IntoFn)(const uint8_t*, size_t, uint8_t*, size_t, int);

static void run_dec(const char* name, DecFn fn, int bpp, const uint8_t* d, size_t n) {
  int w = -7, h = -7;
  uint8_t* out = fn(d, n, &w, &h);
  if (out == NULL) { printf("%s fail w=%d h=%d\n", name, w, h); return; }
  printf("%s ok %dx%d hash=%016llx\n", name, w, h,
         (unsigned long long)fnv(out, (size_t)w * h * bpp, FNV0));
  WebPFree(out);
}

static void run_into(const char* name, IntoFn fn, int bpp, const uint8_t* d, size_t n) {
  int w = 0, h = 0, stride;
  uint8_t *buf, *r;
  size_t size;
  if (!WebPGetInfo(d, n, &w, &h)) { printf("%s noinfo\n", name); return; }
  stride = w * bpp + 7;
  size = (size_t)stride * h;
  buf = (uint8_t*)malloc(size);
  memset(buf, 0xab, size);
  r = fn(d, n, buf, size, stride);
  if (r == NULL) printf("%s fail\n", name);
  else printf("%s ok same=%d hash=%016llx\n", name, r == buf, (unsigned long long)fnv(buf, size, FNV0));
  /* a buffer that is one byte too small must be refused */
  r = fn(d, n, buf, size - 8, stride);
  printf("%s small=%s\n", name, r == NULL ? "null" : "ok");
  r = fn(d, n, NULL, 0, stride);
  printf("%s null=%s\n", name, r == NULL ? "null" : "ok");
  free(buf);
}

int main(int argc, char** argv) {
  size_t n, i;
  uint8_t* d;
  WebPBitstreamFeatures f;
  int w = -1, h = -1, ok, stride = 0, uv_stride = 0;
  uint8_t *u = NULL, *v = NULL, *y;
  if (argc < 2) return 2;
  d = read_file(argv[1], &n);
  printf("version %x abi %x\n", WebPGetDecoderVersion(), WEBP_DECODER_ABI_VERSION);
  ok = WebPGetInfo(d, n, &w, &h);
  printf("info ok=%d %dx%d\n", ok, w, h);
  ok = WebPGetInfo(d, n, NULL, NULL);
  printf("info-null ok=%d\n", ok);
  memset(&f, 0, sizeof(f));
  printf("features status=%d %d %d %d %d %d\n", (int)WebPGetFeatures(d, n, &f), f.width, f.height, f.has_alpha,
         f.has_animation, f.format);
  printf("features-badabi status=%d\n", (int)WebPGetFeaturesInternal(d, n, &f, 0x0310));
  printf("features-null status=%d\n", (int)WebPGetFeatures(d, n, NULL));
  run_dec("RGBA", WebPDecodeRGBA, 4, d, n);
  run_dec("ARGB", WebPDecodeARGB, 4, d, n);
  run_dec("BGRA", WebPDecodeBGRA, 4, d, n);
  run_dec("RGB", WebPDecodeRGB, 3, d, n);
  run_dec("BGR", WebPDecodeBGR, 3, d, n);
  y = WebPDecodeYUV(d, n, &w, &h, &u, &v, &stride, &uv_stride);
  if (y == NULL) {
    printf("YUV fail\n");
  } else {
    int uvh = (h + 1) / 2;
    uint64_t hh = fnv(y, (size_t)stride * h, FNV0);
    hh = fnv(u, (size_t)uv_stride * uvh, hh);
    hh = fnv(v, (size_t)uv_stride * uvh, hh);
    printf("YUV ok %dx%d stride=%d uv=%d uoff=%ld voff=%ld hash=%016llx\n", w, h, stride, uv_stride,
           (long)(u - y), (long)(v - y), (unsigned long long)hh);
    WebPFree(y);
  }
  run_into("RGBAInto", WebPDecodeRGBAInto, 4, d, n);
  run_into("ARGBInto", WebPDecodeARGBInto, 4, d, n);
  run_into("BGRAInto", WebPDecodeBGRAInto, 4, d, n);
  run_into("RGBInto", WebPDecodeRGBInto, 3, d, n);
  run_into("BGRInto", WebPDecodeBGRInto, 3, d, n);
  if (WebPGetInfo(d, n, &w, &h)) {
    int ys = w + 5, us = (w + 1) / 2 + 3;
    int uvh = (h + 1) / 2;
    size_t ysz = (size_t)ys * h, usz = (size_t)us * uvh;
    uint8_t* yb = (uint8_t*)malloc(ysz);
    uint8_t* ub = (uint8_t*)malloc(usz);
    uint8_t* vb = (uint8_t*)malloc(usz);
    uint8_t* r;
    memset(yb, 0x11, ysz); memset(ub, 0x22, usz); memset(vb, 0x33, usz);
    r = WebPDecodeYUVInto(d, n, yb, ysz, ys, ub, usz, us, vb, usz, us);
    if (r == NULL) printf("YUVInto fail\n");
    else {
      uint64_t hh = fnv(yb, ysz, FNV0);
      hh = fnv(ub, usz, hh); hh = fnv(vb, usz, hh);
      printf("YUVInto ok same=%d hash=%016llx\n", r == yb, (unsigned long long)hh);
    }
    r = WebPDecodeYUVInto(d, n, yb, ysz, ys, ub, usz - 8, us, vb, usz, us);
    printf("YUVInto small=%s\n", r == NULL ? "null" : "ok");
    free(yb); free(ub); free(vb);
  }
  /* truncated / corrupted inputs: statuses and results must agree */
  for (i = 1; i < 6; ++i) {
    size_t cut = n * i / 6;
    int tw = 0, th = 0;
    uint8_t* o;
    memset(&f, 0, sizeof(f));
    printf("cut%zu status=%d info=%d", cut, (int)WebPGetFeatures(d, cut, &f), WebPGetInfo(d, cut, &tw, &th));
    o = WebPDecodeRGBA(d, cut, &tw, &th);
    printf(" dec=%s\n", o == NULL ? "null" : "ok");
    WebPFree(o);
  }
  if (n > 40) {
    uint8_t* c = (uint8_t*)malloc(n);
    memcpy(c, d, n);
    for (i = 30; i < n; i += 37) c[i] ^= 0x5a;
    {
      int tw = 0, th = 0;
      uint8_t* o = WebPDecodeRGBA(c, n, &tw, &th);
      printf("corrupt dec=%s hash=%016llx\n", o == NULL ? "null" : "ok",
             o == NULL ? 0ULL : (unsigned long long)fnv(o, (size_t)tw * th * 4, FNV0));
      WebPFree(o);
    }
    free(c);
  }
  free(d);
  return 0;
}
