/* Advanced encoding API: WebPConfig/presets, WebPPicture (import, alloc, copy, crop, view, rescale, csp
   conversions, distortion), memory writer, custom writer callback, progress hook, stats; raw RGBA input. */
#include "common.h"
#include "webp/encode.h"

typedef struct { uint64_t hash; size_t total; int calls; int fail_after; } CustomWriter;
static int custom_write(const uint8_t* data, size_t size, const WebPPicture* pic) {
  CustomWriter* cw = (CustomWriter*)pic->custom_ptr;
  cw->hash = fnv(data, size, cw->hash);
  cw->total += size;
  cw->calls++;
  return cw->fail_after < 0 || cw->calls <= cw->fail_after;
}
typedef struct { int calls; int last; int abort_at; } Progress;
static Progress g_progress;
static int progress_hook(int percent, const WebPPicture* pic) {
  (void)pic;
  g_progress.calls++;
  g_progress.last = percent;
  return !(g_progress.abort_at >= 0 && percent >= g_progress.abort_at);
}

static uint64_t pic_hash(const WebPPicture* p) {
  uint64_t h = FNV0;
  int y;
  if (p->use_argb) {
    for (y = 0; y < p->height; ++y) h = fnv(p->argb + (ptrdiff_t)y * p->argb_stride, (size_t)p->width * 4, h);
  } else {
    int uvw = (p->width + 1) / 2, uvh = (p->height + 1) / 2;
    for (y = 0; y < p->height; ++y) h = fnv(p->y + (ptrdiff_t)y * p->y_stride, (size_t)p->width, h);
    for (y = 0; y < uvh; ++y) {
      h = fnv(p->u + (ptrdiff_t)y * p->uv_stride, (size_t)uvw, h);
      h = fnv(p->v + (ptrdiff_t)y * p->uv_stride, (size_t)uvw, h);
    }
    if (p->a != NULL)
      for (y = 0; y < p->height; ++y) h = fnv(p->a + (ptrdiff_t)y * p->a_stride, (size_t)p->width, h);
  }
  return h;
}

static void print_pic(const char* tag, const WebPPicture* p, int ok) {
  printf("%s ok=%d err=%d use_argb=%d %dx%d view=%d ", tag, ok, (int)p->error_code, p->use_argb, p->width, p->height,
         WebPPictureIsView(p));
  if (ok) printf("hash=%016llx", (unsigned long long)pic_hash(p));
  printf("\n");
}

static void print_stats(const WebPAuxStats* s) {
  int i;
  printf("  stats size=%d psnr=%.3f/%.3f/%.3f/%.3f/%.3f blocks=%d/%d/%d hdr=%d/%d seg=%d/%d/%d/%d q=%d/%d/%d/%d "
         "alpha=%d layer=%d llf=%u hb=%d tb=%d cb=%d pal=%d lls=%d llh=%d lld=%d ccb=%d\n",
         s->coded_size, (double)s->PSNR[0], (double)s->PSNR[1], (double)s->PSNR[2], (double)s->PSNR[3],
         (double)s->PSNR[4], s->block_count[0], s->block_count[1], s->block_count[2], s->header_bytes[0],
         s->header_bytes[1], s->segment_size[0], s->segment_size[1], s->segment_size[2], s->segment_size[3],
         s->segment_quant[0], s->segment_quant[1], s->segment_quant[2], s->segment_quant[3], s->alpha_data_size,
         s->layer_data_size, s->lossless_features, s->histogram_bits, s->transform_bits, s->cache_bits,
         s->palette_size, s->lossless_size, s->lossless_hdr_size, s->lossless_data_size,
         s->cross_color_transform_bits);
  for (i = 0; i < 3; ++i)
    printf("  resid%d=%d/%d/%d/%d\n", i, s->residual_bytes[i][0], s->residual_bytes[i][1], s->residual_bytes[i][2],
           s->residual_bytes[i][3]);
}

typedef struct { const char* name; int preset; float quality; int lossless; int method; int use_progress;
  int abort_at; int fail_after; int custom; int hint; int exact; int target_size; int alpha_q; int sharp; } Case;

static void encode_case(const Case* c, const uint8_t* rgba, int w, int h, int use_bgra_import) {
  WebPConfig config;
  WebPPicture pic;
  WebPMemoryWriter mw;
  CustomWriter cw;
  WebPAuxStats stats;
  int ok;
  printf("case %s: ", c->name);
  if (!WebPConfigPreset(&config, (WebPPreset)c->preset, c->quality)) { printf("config-fail\n"); return; }
  if (c->lossless) WebPConfigLosslessPreset(&config, c->method);
  else config.method = c->method;
  config.image_hint = (WebPImageHint)c->hint;
  config.exact = c->exact;
  config.target_size = c->target_size;
  config.alpha_quality = c->alpha_q;
  config.use_sharp_yuv = c->sharp;
  if (c->lossless) config.lossless = 1;
  printf("valid=%d ", WebPValidateConfig(&config));
  if (!WebPPictureInit(&pic)) { printf("pic-init-fail\n"); return; }
  pic.width = w; pic.height = h;
  pic.use_argb = c->lossless;
  if (use_bgra_import) {
    ok = WebPPictureImportRGBA(&pic, rgba, w * 4);
  } else {
    ok = WebPPictureImportRGBA(&pic, rgba, w * 4);
  }
  if (!ok) { printf("import-fail err=%d\n", (int)pic.error_code); WebPPictureFree(&pic); return; }
  WebPMemoryWriterInit(&mw);
  memset(&cw, 0, sizeof(cw)); cw.hash = FNV0; cw.fail_after = c->fail_after;
  if (c->custom) { pic.writer = custom_write; pic.custom_ptr = &cw; }
  else { pic.writer = WebPMemoryWrite; pic.custom_ptr = &mw; }
  memset(&stats, 0, sizeof(stats));
  pic.stats = &stats;
  g_progress.calls = 0; g_progress.last = -1; g_progress.abort_at = c->abort_at;
  if (c->use_progress) pic.progress_hook = progress_hook;
  ok = WebPEncode(&config, &pic);
  printf("encode ok=%d err=%d ", ok, (int)pic.error_code);
  if (c->custom) printf("custom total=%zu calls=%d hash=%016llx ", cw.total, cw.calls, (unsigned long long)cw.hash);
  else printf("mem size=%zu max>=size=%d hash=%016llx ", mw.size, mw.max_size >= mw.size,
              (unsigned long long)fnv(mw.mem, mw.size, FNV0));
  printf("progress calls=%d last=%d\n", g_progress.calls, g_progress.last);
  if (ok) print_stats(&stats);
  WebPMemoryWriterClear(&mw);
  printf("  cleared mem=%d size=%zu\n", mw.mem == NULL, mw.size);
  WebPPictureFree(&pic);
}

int main(int argc, char** argv) {
  size_t n, i;
  int w, h, ok, x, y;
  uint8_t* rgba;
  WebPPicture pic, p2, p3, v;
  float res[5];
  static const Case kCases[] = {
      {"lossy-default", WEBP_PRESET_DEFAULT, 75.f, 0, 4, 0, -1, -1, 0, 0, 0, 0, 100, 0},
      {"lossy-photo-q30-m6", WEBP_PRESET_PHOTO, 30.f, 0, 6, 1, -1, -1, 0, 0, 0, 0, 100, 0},
      {"lossy-icon-custom", WEBP_PRESET_ICON, 90.f, 0, 2, 1, -1, -1, 1, 0, 0, 0, 100, 0},
      {"lossy-drawing-m0", WEBP_PRESET_DRAWING, 50.f, 0, 0, 0, -1, -1, 1, 0, 0, 0, 50, 0},
      {"lossy-text-exact", WEBP_PRESET_TEXT, 60.f, 0, 4, 0, -1, -1, 0, 0, 1, 0, 100, 0},
      {"lossy-target-size", WEBP_PRESET_DEFAULT, 75.f, 0, 4, 0, -1, -1, 0, 0, 0, 1500, 100, 0},
      {"lossy-sharp", WEBP_PRESET_PICTURE, 75.f, 0, 4, 0, -1, -1, 0, 0, 0, 0, 100, 1},
      {"lossless-l0", WEBP_PRESET_DEFAULT, 75.f, 1, 0, 1, -1, -1, 0, 0, 0, 0, 100, 0},
      {"lossless-l6-custom", WEBP_PRESET_DEFAULT, 75.f, 1, 6, 1, -1, -1, 1, 3, 0, 0, 100, 0},
      {"lossless-l9-exact", WEBP_PRESET_DEFAULT, 75.f, 1, 9, 0, -1, -1, 0, 1, 1, 0, 100, 0},
      {"progress-abort", WEBP_PRESET_DEFAULT, 75.f, 0, 4, 1, 50, -1, 0, 0, 0, 0, 100, 0},
      {"writer-fails", WEBP_PRESET_DEFAULT, 75.f, 0, 4, 0, -1, 0, 1, 0, 0, 0, 100, 0},
      {"bad-quality", WEBP_PRESET_DEFAULT, 150.f, 0, 4, 0, -1, -1, 0, 0, 0, 0, 100, 0},
  };
  if (argc < 4) return 2;
  w = atoi(argv[1]); h = atoi(argv[2]);
  rgba = read_file(argv[3], &n);
  if (n != (size_t)w * h * 4) return 3;
  {
    WebPConfig cfg0;
    printf("abi-bad: config=%d picture=%d\n", WebPConfigInitInternal(&cfg0, WEBP_PRESET_DEFAULT, 75.f, 0x0310),
           WebPPictureInitInternal(&pic, 0x0310));
  }
  for (i = 0; i < sizeof(kCases) / sizeof(kCases[0]); ++i) encode_case(&kCases[i], rgba, w, h, 0);

  /* ---- picture manipulation ---- */
  WebPPictureInit(&pic);
  pic.width = w; pic.height = h; pic.use_argb = 1;
  ok = WebPPictureImportRGBA(&pic, rgba, w * 4);
  print_pic("import-rgba", &pic, ok);
  printf("has-transparency=%d\n", WebPPictureHasTransparency(&pic));
  WebPPictureInit(&p2);
  ok = WebPPictureCopy(&pic, &p2);
  print_pic("copy", &p2, ok);
  ok = WebPPictureARGBToYUVA(&p2, WEBP_YUV420A);
  print_pic("argb-to-yuva", &p2, ok);
  printf("  colorspace=%d ys=%d uvs=%d as=%d\n", (int)p2.colorspace, p2.y_stride, p2.uv_stride, p2.a_stride);
  ok = WebPPictureYUVAToARGB(&p2);
  print_pic("yuva-to-argb", &p2, ok);
  WebPPictureFree(&p2);
  WebPPictureInit(&p2);
  ok = WebPPictureCopy(&pic, &p2);
  ok = WebPPictureSharpARGBToYUVA(&p2);
  print_pic("sharp-yuva", &p2, ok);
  WebPPictureFree(&p2);
  WebPPictureInit(&p2);
  ok = WebPPictureCopy(&pic, &p2);
  ok = WebPPictureARGBToYUVADithered(&p2, WEBP_YUV420, 0.5f);
  print_pic("dithered-yuva", &p2, ok);
  WebPPictureFree(&p2);
  /* view + crop + rescale */
  WebPPictureInit(&v);
  ok = WebPPictureView(&pic, 3, 2, w / 2, h / 2, &v);
  print_pic("view", &v, ok);
  WebPPictureInit(&p3);
  ok = WebPPictureCopy(&v, &p3);
  print_pic("copy-of-view", &p3, ok);
  ok = WebPPictureCrop(&p3, 1, 1, w / 4 > 0 ? w / 4 : 1, h / 4 > 0 ? h / 4 : 1);
  print_pic("crop", &p3, ok);
  ok = WebPPictureRescale(&p3, w / 3 + 2, h / 3 + 3);
  print_pic("rescale", &p3, ok);
  printf("bad-view=%d bad-crop=%d bad-rescale=%d\n", WebPPictureView(&pic, 0, 0, w + 1, h, &v),
         WebPPictureCrop(&p3, 100000, 0, 3, 3), WebPPictureRescale(&p3, 0, 0));
  WebPPictureFree(&p3);
  /* distortion */
  WebPPictureInit(&p2);
  WebPPictureCopy(&pic, &p2);
  for (y = 0; y < p2.height; ++y)
    for (x = 0; x < p2.width; ++x) p2.argb[(size_t)y * p2.argb_stride + x] ^= ((x + y) % 5 == 0) ? 0x00030201u : 0;
  for (i = 0; i < 3; ++i) {
    ok = WebPPictureDistortion(&pic, &p2, (int)i, res);
    printf("distortion type=%zu ok=%d %.3f %.3f %.3f %.3f %.3f\n", i, ok, (double)res[0], (double)res[1],
           (double)res[2], (double)res[3], (double)res[4]);
  }
  {
    float d = -1.f, r = -1.f;
    uint8_t a[16 * 16], b[16 * 16];
    for (i = 0; i < 256; ++i) { a[i] = (uint8_t)i; b[i] = (uint8_t)(i * 3); }
    for (i = 0; i < 3; ++i) {
      ok = WebPPlaneDistortion(a, 16, b, 16, 16, 16, 1, (int)i, &d, &r);
      printf("plane-distortion type=%zu ok=%d %.4f %.4f\n", i, ok, (double)d, (double)r);
    }
    printf("plane-distortion-bad ok=%d\n", WebPPlaneDistortion(a, 16, b, 16, 0, 16, 1, 0, &d, &r));
  }
  WebPPictureFree(&p2);
  /* cleanup + blend + other importers */
  WebPPictureInit(&p2);
  WebPPictureCopy(&pic, &p2);
  WebPCleanupTransparentArea(&p2);
  print_pic("cleanup-transparent", &p2, 1);
  WebPBlendAlpha(&p2, 0x00ff8040u);
  print_pic("blend-alpha", &p2, 1);
  WebPPictureFree(&p2);
  {
    uint8_t* rgb = (uint8_t*)malloc((size_t)w * h * 3);
    for (i = 0; i < (size_t)w * h; ++i) { rgb[3 * i] = rgba[4 * i]; rgb[3 * i + 1] = rgba[4 * i + 1]; rgb[3 * i + 2] = rgba[4 * i + 2]; }
    for (i = 0; i < 6; ++i) {
      WebPPictureInit(&p2);
      p2.width = w; p2.height = h; p2.use_argb = (int)(i & 1);
      switch (i) {
        case 0: ok = WebPPictureImportRGB(&p2, rgb, w * 3); break;
        case 1: ok = WebPPictureImportBGR(&p2, rgb, w * 3); break;
        case 2: ok = WebPPictureImportRGBX(&p2, rgba, w * 4); break;
        case 3: ok = WebPPictureImportBGRA(&p2, rgba, w * 4); break;
        case 4: ok = WebPPictureImportBGRX(&p2, rgba, w * 4); break;
        default: ok = WebPPictureImportRGBA(&p2, rgba, w * 4); break;
      }
      printf("import%zu ", i);
      print_pic("pic", &p2, ok);
      WebPPictureFree(&p2);
    }
    free(rgb);
  }
  /* alloc + manual fill + free, then encode, and a picture with a NULL writer */
  WebPPictureInit(&p2);
  p2.width = 33; p2.height = 21; p2.use_argb = 1;
  ok = WebPPictureAlloc(&p2);
  for (y = 0; y < p2.height; ++y)
    for (x = 0; x < p2.width; ++x) p2.argb[(size_t)y * p2.argb_stride + x] = 0xff000000u | (uint32_t)(x * 7) << 16 | (uint32_t)(y * 11) << 8 | (uint32_t)(x ^ y);
  print_pic("alloc-argb", &p2, ok);
  printf("argb-aligned=%d\n", (((size_t)p2.argb) & 31) == 0);
  {
    WebPConfig config;
    WebPMemoryWriter mw;
    WebPConfigInit(&config);
    WebPMemoryWriterInit(&mw);
    p2.writer = WebPMemoryWrite; p2.custom_ptr = &mw;
    ok = WebPEncode(&config, &p2);
    printf("encode-argb-lossy ok=%d err=%d size=%zu hash=%016llx use_argb=%d\n", ok, (int)p2.error_code, mw.size,
           (unsigned long long)fnv(mw.mem, mw.size, FNV0), p2.use_argb);
    printf("  after: y=%d u=%d v=%d a=%d\n", p2.y != NULL, p2.u != NULL, p2.v != NULL, p2.a != NULL);
    WebPMemoryWriterClear(&mw);
    ok = WebPEncode(NULL, &p2);
    printf("encode-null-config ok=%d err=%d\n", ok, (int)p2.error_code);
  }
  WebPPictureFree(&p2);
  WebPPictureInit(&p2);
  p2.width = 20; p2.height = 20; p2.use_argb = 0; p2.colorspace = WEBP_YUV420A;
  ok = WebPPictureAlloc(&p2);
  memset(p2.y, 100, (size_t)p2.y_stride * 20); memset(p2.u, 128, (size_t)p2.uv_stride * 10);
  memset(p2.v, 140, (size_t)p2.uv_stride * 10); memset(p2.a, 200, (size_t)p2.a_stride * 20);
  print_pic("alloc-yuva", &p2, ok);
  {
    WebPConfig config;
    WebPMemoryWriter mw;
    WebPConfigInit(&config);
    WebPMemoryWriterInit(&mw);
    p2.writer = WebPMemoryWrite; p2.custom_ptr = &mw;
    ok = WebPEncode(&config, &p2);
    printf("encode-yuva ok=%d err=%d size=%zu hash=%016llx\n", ok, (int)p2.error_code, mw.size,
           (unsigned long long)fnv(mw.mem, mw.size, FNV0));
    WebPMemoryWriterClear(&mw);
  }
  WebPPictureFree(&p2);
  printf("free-twice\n");
  WebPPictureFree(&p2);
  p2.width = -1;
  printf("alloc-bad ok=%d err=%d\n", WebPPictureAlloc(&p2), (int)p2.error_code);
  WebPPictureFree(&v);
  WebPPictureFree(&pic);
  free(rgba);
  return 0;
}
