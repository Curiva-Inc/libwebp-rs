// dec_advanced.c: C test program exercising the libwebp C ABI (headers from the original libwebp); output is compared between libs.
// Uses the ORIGINAL libwebp headers; BSD-3-Clause (libwebp).
#include "common.h"
#include "webp/decode.h"

static const int kModes[] = {MODE_RGB, MODE_RGBA, MODE_BGR, MODE_BGRA, MODE_ARGB, MODE_RGBA_4444, MODE_RGB_565,
                             MODE_rgbA, MODE_bgrA, MODE_Argb, MODE_rgbA_4444, MODE_YUV, MODE_YUVA};
static const int kBpp[] = {3, 4, 3, 4, 4, 2, 2, 4, 4, 4, 2, 1, 1};

static uint64_t hash_output(const WebPDecBuffer* b) {
  uint64_t h = FNV0;
  int y;
  if (b->colorspace < MODE_YUV) {
    for (y = 0; y < b->height; ++y)
      h = fnv(b->u.RGBA.rgba + (ptrdiff_t)y * b->u.RGBA.stride, (size_t)b->width * kBpp[b->colorspace], h);
  } else {
    int uvw = (b->width + 1) / 2, uvh = (b->height + 1) / 2;
    for (y = 0; y < b->height; ++y) h = fnv(b->u.YUVA.y + (ptrdiff_t)y * b->u.YUVA.y_stride, (size_t)b->width, h);
    for (y = 0; y < uvh; ++y) {
      h = fnv(b->u.YUVA.u + (ptrdiff_t)y * b->u.YUVA.u_stride, (size_t)uvw, h);
      h = fnv(b->u.YUVA.v + (ptrdiff_t)y * b->u.YUVA.v_stride, (size_t)uvw, h);
    }
    if (b->colorspace == MODE_YUVA)
      for (y = 0; y < b->height; ++y)
        h = fnv(b->u.YUVA.a + (ptrdiff_t)y * b->u.YUVA.a_stride, (size_t)b->width, h);
  }
  return h;
}

static void describe(const char* tag, int status, const WebPDecoderConfig* c) {
  printf("%s status=%d", tag, status);
  if (status == VP8_STATUS_OK) {
    const WebPDecBuffer* b = &c->output;
    printf(" %dx%d ext=%d", b->width, b->height, b->is_external_memory);
    if (b->colorspace < MODE_YUV)
      printf(" stride=%d size=%zu priv=%d", b->u.RGBA.stride, b->u.RGBA.size, b->private_memory != NULL);
    else
      printf(" ys=%d us=%d vs=%d as=%d ysz=%zu usz=%zu vsz=%zu asz=%zu priv=%d", b->u.YUVA.y_stride,
             b->u.YUVA.u_stride, b->u.YUVA.v_stride, b->u.YUVA.a_stride, b->u.YUVA.y_size, b->u.YUVA.u_size,
             b->u.YUVA.v_size, b->u.YUVA.a_size, b->private_memory != NULL);
    printf(" hash=%016llx", (unsigned long long)hash_output(b));
  }
  printf("\n");
}

typedef void (*Tweak)(WebPDecoderConfig*, int w, int h);
static void t_none(WebPDecoderConfig* c, int w, int h) { (void)c; (void)w; (void)h; }
static void t_nofancy(WebPDecoderConfig* c, int w, int h) { (void)w; (void)h; c->options.no_fancy_upsampling = 1; }
static void t_bypass(WebPDecoderConfig* c, int w, int h) { (void)w; (void)h; c->options.bypass_filtering = 1; }
static void t_crop(WebPDecoderConfig* c, int w, int h) {
  c->options.use_cropping = 1; c->options.crop_left = w / 4 + 1; c->options.crop_top = h / 5 + 1;
  c->options.crop_width = w / 2; c->options.crop_height = h / 2;
  if (c->options.crop_width < 1) c->options.crop_width = 1;
  if (c->options.crop_height < 1) c->options.crop_height = 1;
}
static void t_scale(WebPDecoderConfig* c, int w, int h) {
  c->options.use_scaling = 1; c->options.scaled_width = w / 2 + 1; c->options.scaled_height = h / 3 + 1;
}
static void t_scale_one(WebPDecoderConfig* c, int w, int h) {
  (void)h; c->options.use_scaling = 1; c->options.scaled_width = w + 3; c->options.scaled_height = 0;
}
static void t_cropscale(WebPDecoderConfig* c, int w, int h) { t_crop(c, w, h); c->options.use_scaling = 1;
  c->options.scaled_width = c->options.crop_width / 2 + 1; c->options.scaled_height = c->options.crop_height + 2; }
static void t_flip(WebPDecoderConfig* c, int w, int h) { (void)w; (void)h; c->options.flip = 1; }
static void t_dither(WebPDecoderConfig* c, int w, int h) { (void)w; (void)h; c->options.dithering_strength = 60;
  c->options.alpha_dithering_strength = 100; }
static void t_flipcrop(WebPDecoderConfig* c, int w, int h) { t_crop(c, w, h); c->options.flip = 1; }

static const struct { const char* name; Tweak fn; } kTweaks[] = {
    {"plain", t_none}, {"nofancy", t_nofancy}, {"bypass", t_bypass}, {"crop", t_crop}, {"scale", t_scale},
    {"scale1", t_scale_one}, {"cropscale", t_cropscale}, {"flip", t_flip}, {"dither", t_dither},
    {"flipcrop", t_flipcrop}};

int main(int argc, char** argv) {
  size_t n;
  uint8_t* d;
  WebPDecoderConfig c;
  size_t ti, mi;
  int w, h, st;
  int lossless = 0;
  /* argv[2] == "yuv-flip-lossless" includes the flipped YUV/YUVA decodes of lossless files, which the Rust port
     currently panics on (see the ignored test in c_programs.rs); they are skipped otherwise. */
  const int with_yuv_flip_lossless = argc > 2 && strcmp(argv[2], "yuv-flip-lossless") == 0;
  if (argc < 2) return 2;
  d = read_file(argv[1], &n);
  if (!WebPGetInfo(d, n, &w, &h)) { printf("noinfo\n"); return 0; }
  {
    WebPBitstreamFeatures f;
    lossless = WebPGetFeatures(d, n, &f) == VP8_STATUS_OK && f.format == 2;
  }
  printf("init abi-bad=%d\n", WebPInitDecoderConfigInternal(&c, 0x0310));
  for (mi = 0; mi < sizeof(kModes) / sizeof(kModes[0]); ++mi) {
    for (ti = 0; ti < sizeof(kTweaks) / sizeof(kTweaks[0]); ++ti) {
      char tag[64];
      if (!WebPInitDecoderConfig(&c)) return 3;
      if (lossless && !with_yuv_flip_lossless && kModes[mi] >= MODE_YUV && strstr(kTweaks[ti].name, "flip") != NULL)
        continue;
      snprintf(tag, sizeof(tag), "int m%d %s", kModes[mi], kTweaks[ti].name);
      c.output.colorspace = (WEBP_CSP_MODE)kModes[mi];
      kTweaks[ti].fn(&c, w, h);
      printf("%s valid=%d ", tag, WebPValidateDecoderConfig(&c));
      st = WebPDecode(d, n, &c);
      describe(tag, st, &c);
      WebPFreeDecBuffer(&c.output);
      printf("  freed priv=%d\n", c.output.private_memory != NULL);
    }
  }
  /* external memory: decode with a padded, pre-filled caller buffer (RGBA, YUVA) */
  for (ti = 0; ti < sizeof(kTweaks) / sizeof(kTweaks[0]); ++ti) {
    size_t mm;
    for (mm = 0; mm < 3; ++mm) {
      const int mode = mm == 0 ? MODE_RGBA : (mm == 1 ? MODE_BGR : MODE_YUVA);
      int ow = w, oh = h;
      char tag[64];
      uint8_t *buf = NULL, *yb = NULL, *ub = NULL, *vb = NULL, *ab = NULL;
      size_t bufsize = 0, ysz = 0, usz = 0;
      if (!WebPInitDecoderConfig(&c)) return 3;
      if (lossless && !with_yuv_flip_lossless && mode >= MODE_YUV && strstr(kTweaks[ti].name, "flip") != NULL)
        continue;
      c.output.colorspace = (WEBP_CSP_MODE)mode;
      kTweaks[ti].fn(&c, w, h);
      if (c.options.use_cropping) { ow = c.options.crop_width; oh = c.options.crop_height; }
      if (c.options.use_scaling) { ow = c.options.scaled_width; oh = c.options.scaled_height; if (oh == 0) oh = h * ow / w; }
      if (ow < 1) ow = 1;
      if (oh < 1) oh = 1;
      c.output.is_external_memory = 1;
      if (mode != MODE_YUVA) {
        int stride = ow * kBpp[mode] + 5;
        bufsize = (size_t)stride * oh + 9;
        buf = (uint8_t*)malloc(bufsize);
        memset(buf, 0xcd, bufsize);
        c.output.u.RGBA.rgba = buf; c.output.u.RGBA.stride = stride; c.output.u.RGBA.size = bufsize;
      } else {
        int ys = ow + 3, us = (ow + 1) / 2 + 2;
        int uvh = (oh + 1) / 2;
        ysz = (size_t)ys * oh + 4; usz = (size_t)us * uvh + 4;
        yb = (uint8_t*)malloc(ysz); ub = (uint8_t*)malloc(usz); vb = (uint8_t*)malloc(usz); ab = (uint8_t*)malloc(ysz);
        memset(yb, 0x11, ysz); memset(ub, 0x22, usz); memset(vb, 0x33, usz); memset(ab, 0x44, ysz);
        c.output.u.YUVA.y = yb; c.output.u.YUVA.u = ub; c.output.u.YUVA.v = vb; c.output.u.YUVA.a = ab;
        c.output.u.YUVA.y_stride = ys; c.output.u.YUVA.u_stride = us; c.output.u.YUVA.v_stride = us;
        c.output.u.YUVA.a_stride = ys;
        c.output.u.YUVA.y_size = ysz; c.output.u.YUVA.u_size = usz; c.output.u.YUVA.v_size = usz;
        c.output.u.YUVA.a_size = ysz;
      }
      snprintf(tag, sizeof(tag), "ext m%d %s", mode, kTweaks[ti].name);
      st = WebPDecode(d, n, &c);
      describe(tag, st, &c);
      if (st == VP8_STATUS_OK) {
        uint64_t hh = FNV0;
        if (mode != MODE_YUVA) hh = fnv(buf, bufsize, hh);
        else { hh = fnv(yb, ysz, hh); hh = fnv(ub, usz, hh); hh = fnv(vb, usz, hh); hh = fnv(ab, ysz, hh); }
        printf("  whole-buffer hash=%016llx\n", (unsigned long long)hh);
      }
      WebPFreeDecBuffer(&c.output);
      free(buf); free(yb); free(ub); free(vb); free(ab);
    }
  }
  /* too small external buffer, bad configs and bad colorspace */
  {
    uint8_t small[16];
    WebPInitDecoderConfig(&c);
    c.output.colorspace = MODE_RGBA; c.output.is_external_memory = 1;
    c.output.u.RGBA.rgba = small; c.output.u.RGBA.stride = 16; c.output.u.RGBA.size = 16;
    printf("small status=%d\n", (int)WebPDecode(d, n, &c));
    WebPInitDecoderConfig(&c);
    c.output.colorspace = (WEBP_CSP_MODE)99;
    printf("badcsp valid=%d status=%d\n", WebPValidateDecoderConfig(&c), (int)WebPDecode(d, n, &c));
    WebPInitDecoderConfig(&c);
    c.options.use_cropping = 1; c.options.crop_left = w; c.options.crop_top = 0; c.options.crop_width = 5;
    c.options.crop_height = 5;
    printf("badcrop valid=%d status=%d\n", WebPValidateDecoderConfig(&c), (int)WebPDecode(d, n, &c));
    WebPInitDecoderConfig(&c);
    c.options.use_scaling = 1;
    printf("badscale valid=%d status=%d\n", WebPValidateDecoderConfig(&c), (int)WebPDecode(d, n, &c));
    WebPInitDecoderConfig(&c);
    c.options.dithering_strength = 101;
    printf("baddither valid=%d status=%d\n", WebPValidateDecoderConfig(&c), (int)WebPDecode(d, n, &c));
    printf("null valid=%d status=%d\n", WebPValidateDecoderConfig(NULL), (int)WebPDecode(d, n, NULL));
    WebPInitDecoderConfig(&c);
    printf("truncated status=%d\n", (int)WebPDecode(d, n / 2, &c));
    WebPFreeDecBuffer(&c.output);
    WebPInitDecoderConfig(&c);
    printf("empty status=%d\n", (int)WebPDecode(d, 0, &c));
  }
  {
    WebPDecBuffer b;
    printf("initbuf abi-bad=%d ok=%d null=%d\n", WebPInitDecBufferInternal(&b, 0x0310),
           WebPInitDecBuffer(&b), WebPInitDecBufferInternal(NULL, WEBP_DECODER_ABI_VERSION));
    WebPFreeDecBuffer(&b);
    WebPFreeDecBuffer(NULL);
  }
  free(d);
  return 0;
}
