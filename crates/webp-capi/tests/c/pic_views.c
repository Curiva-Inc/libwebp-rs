// pic_views.c: C test program for WebPPictureView aliasing through the libwebp C ABI; output is compared between libs.
// Uses the ORIGINAL libwebp headers; BSD-3-Clause (libwebp).
// A view's plane pointers point into the source picture's memory: writes through a view must show up in the source.
#include "common.h"
#include "webp/encode.h"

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

static void line(const char* tag, const WebPPicture* p) {
  printf("%s %dx%d use_argb=%d view=%d err=%d hash=%016llx\n", tag, p->width, p->height, p->use_argb,
         WebPPictureIsView(p), (int)p->error_code, (unsigned long long)pic_hash(p));
}

// Writes a pattern through the picture's own plane pointers.
static void fill(WebPPicture* p, int seed) {
  int x, y;
  const int uw = (p->width + 1) / 2, uh = (p->height + 1) / 2;
  if (p->use_argb) {
    for (y = 0; y < p->height; ++y)
      for (x = 0; x < p->width; ++x)
        p->argb[(ptrdiff_t)y * p->argb_stride + x] = 0xff000000u ^ (uint32_t)(seed * 2654435761u + x * 97 + y * 193);
    return;
  }
  for (y = 0; y < p->height; ++y) {
    for (x = 0; x < p->width; ++x) {
      p->y[(ptrdiff_t)y * p->y_stride + x] = (uint8_t)(seed * 31 + x * 7 + y * 13);
      if (p->a != NULL) p->a[(ptrdiff_t)y * p->a_stride + x] = (uint8_t)(seed * 17 + x + y * 3);
    }
  }
  for (y = 0; y < uh; ++y)
    for (x = 0; x < uw; ++x) {
      p->u[(ptrdiff_t)y * p->uv_stride + x] = (uint8_t)(seed * 5 + x * 11 + y);
      p->v[(ptrdiff_t)y * p->uv_stride + x] = (uint8_t)(seed * 3 + x + y * 11);
    }
}

static void views_of(WebPPicture* pic, const char* tag, int w, int h) {
  WebPPicture v, n, c, cp;
  int ok;
  char buf[64];
  line(tag, pic);
  // 1. a view at an odd offset; its pointers lie inside the source planes.
  ok = WebPPictureView(pic, 3, 5, w / 2, h / 2, &v);
  printf("%s view ok=%d is_view=%d\n", tag, ok, ok ? WebPPictureIsView(&v) : -1);
  if (!ok) return;
  if (pic->use_argb) {
    printf("%s view argb-offset=%td stride-same=%d\n", tag, v.argb - pic->argb, v.argb_stride == pic->argb_stride);
  } else {
    printf("%s view y=%td u=%td v=%td a=%td stride-same=%d/%d\n", tag, v.y - pic->y, v.u - pic->u, v.v - pic->v,
           pic->a != NULL ? v.a - pic->a : (ptrdiff_t)-1, v.y_stride == pic->y_stride, v.uv_stride == pic->uv_stride);
  }
  // 2. write through the view, read the source.
  fill(&v, 7);
  snprintf(buf, sizeof(buf), "%s after-write-through-view", tag);
  line(buf, pic);
  line("  view", &v);
  // 3. a nested view, written through, then freed.
  ok = WebPPictureView(&v, 1, 1, v.width - 2, v.height - 2, &n);
  printf("%s nested ok=%d\n", tag, ok);
  if (ok) {
    fill(&n, 11);
    line("  nested", &n);
    WebPPictureFree(&n);
  }
  // 4. freeing views does not free the source.
  WebPPictureFree(&v);
  snprintf(buf, sizeof(buf), "%s after-free-views", tag);
  line(buf, pic);
  // 5. crop of a view detaches it: the view owns new memory, the source is untouched.
  ok = WebPPictureView(pic, 2, 2, w - 4, h - 4, &c);
  if (ok) {
    ok = WebPPictureCrop(&c, 1, 1, c.width - 3, c.height - 3);
    printf("%s crop-of-view ok=%d is_view=%d %dx%d\n", tag, ok, WebPPictureIsView(&c), c.width, c.height);
    fill(&c, 13);
    snprintf(buf, sizeof(buf), "%s after-write-to-cropped-view", tag);
    line(buf, pic);
    WebPPictureFree(&c);
  }
  // 6. rescale of a view; copy of a view.
  ok = WebPPictureView(pic, 4, 4, w - 8, h - 8, &c);
  if (ok) {
    ok = WebPPictureCopy(&c, &cp);
    printf("%s copy-of-view ok=%d is_view=%d\n", tag, ok, ok ? WebPPictureIsView(&cp) : -1);
    if (ok) {
      fill(&cp, 17);
      snprintf(buf, sizeof(buf), "%s after-write-to-copy", tag);
      line(buf, pic);
      WebPPictureFree(&cp);
    }
    ok = WebPPictureRescale(&c, c.width / 2 + 1, c.height / 2 + 1);
    printf("%s rescale-of-view ok=%d is_view=%d\n", tag, ok, WebPPictureIsView(&c));
    snprintf(buf, sizeof(buf), "%s after-rescale-of-view", tag);
    line(buf, pic);
    WebPPictureFree(&c);
  }
  // 7. out-of-range rectangles fail and leave the source's error code alone.
  printf("%s bad-views=%d%d%d%d err=%d\n", tag, WebPPictureView(pic, -1, 0, 4, 4, &v),
         WebPPictureView(pic, 0, 0, w + 1, 4, &v), WebPPictureView(pic, 0, 0, 4, 0, &v),
         WebPPictureView(pic, w - 1, h - 1, 4, 4, &v), (int)pic->error_code);
}

int main(int argc, char** argv) {
  size_t n;
  int w, h, ok;
  uint8_t* rgba;
  WebPPicture pic, view;
  WebPConfig config;
  WebPMemoryWriter mw;
  if (argc < 4) return 2;
  w = atoi(argv[1]);
  h = atoi(argv[2]);
  rgba = read_file(argv[3], &n);
  if (w < 16 || h < 16) { printf("skip %dx%d\n", w, h); free(rgba); return 0; }
  if (n < (size_t)w * h * 4) return 2;

  // ARGB
  WebPPictureInit(&pic);
  pic.width = w; pic.height = h; pic.use_argb = 1;
  ok = WebPPictureImportRGBA(&pic, rgba, w * 4);
  printf("import ok=%d\n", ok);
  views_of(&pic, "argb", w, h);

  // Encode a view (reads through the aliased planes) and compare the bytes.
  ok = WebPPictureView(&pic, 2, 2, w - 5, h - 5, &view);
  if (ok && WebPConfigInit(&config)) {
    WebPMemoryWriterInit(&mw);
    config.lossless = 1;
    view.writer = WebPMemoryWrite; view.custom_ptr = &mw;
    ok = WebPEncode(&config, &view);
    printf("encode-view ok=%d err=%d size=%zu hash=%016llx\n", ok, (int)view.error_code, mw.size,
           (unsigned long long)fnv(mw.mem, mw.size, FNV0));
    WebPMemoryWriterClear(&mw);
    WebPPictureFree(&view);
  }

  // YUVA (odd offsets are snapped to even ones)
  ok = WebPPictureARGBToYUVA(&pic, WEBP_YUV420A);
  printf("to-yuva ok=%d\n", ok);
  views_of(&pic, "yuva", w, h);
  WebPPictureFree(&pic);
  free(rgba);
  return 0;
}
