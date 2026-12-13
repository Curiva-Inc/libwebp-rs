// Flat shims over the ORIGINAL libwebp extras/extras.c (compiled here by including the source, since it lives
// outside src/).
#include <stdint.h>
#include <stddef.h>
#include <string.h>
#include "../../../oracle/libwebp/extras/sharpyuv_risk_table.c"
#include "../../../oracle/libwebp/extras/extras.c"

int shim_extras_version(void) { return WebPGetExtrasVersion(); }

// kind: 0 gray, 1 rgb565, 2 rgb4444. Outputs: gray -> y (w*h), u, v ((w+1)/2 * (h+1)/2) tightly packed;
// others -> argb (w*h) in y_out (as uint32 array).
int shim_extras_import(int kind, const uint8_t* src, int w, int h, uint8_t* y_out, uint8_t* u_out,
                       uint8_t* v_out) {
  WebPPicture pic;
  int ok, y;
  if (!WebPPictureInit(&pic)) return -1;
  pic.width = w;
  pic.height = h;
  if (kind == 0) ok = WebPImportGray(src, &pic);
  else if (kind == 1) ok = WebPImportRGB565(src, &pic);
  else ok = WebPImportRGB4444(src, &pic);
  if (ok) {
    if (kind == 0) {
      const int uvw = (w + 1) / 2, uvh = (h + 1) / 2;
      for (y = 0; y < h; ++y) memcpy(y_out + y * w, pic.y + y * pic.y_stride, w);
      for (y = 0; y < uvh; ++y) {
        memcpy(u_out + y * uvw, pic.u + y * pic.uv_stride, uvw);
        memcpy(v_out + y * uvw, pic.v + y * pic.uv_stride, uvw);
      }
    } else {
      for (y = 0; y < h; ++y) memcpy(y_out + (size_t)y * w * 4, pic.argb + y * pic.argb_stride, (size_t)w * 4);
    }
  }
  WebPPictureFree(&pic);
  return ok;
}

int shim_extras_import_mapped(const uint8_t* indexed, int stride, const uint32_t* palette, int palette_size,
                              int w, int h, uint32_t* out) {
  WebPPicture pic;
  int ok, y;
  if (!WebPPictureInit(&pic)) return -1;
  pic.width = w;
  pic.height = h;
  ok = WebPImportColorMappedARGB(indexed, stride, palette, palette_size, &pic);
  if (ok) {
    for (y = 0; y < h; ++y) memcpy(out + (size_t)y * w, pic.argb + y * pic.argb_stride, (size_t)w * 4);
  }
  WebPPictureFree(&pic);
  return ok;
}

int shim_extras_unmultiply(uint32_t* argb, int w, int h) {
  WebPPicture pic;
  int ok;
  if (!WebPPictureInit(&pic)) return -1;
  pic.width = w;
  pic.height = h;
  pic.use_argb = 1;
  pic.argb = argb;
  pic.argb_stride = w;
  ok = WebPUnmultiplyARGB(&pic);
  pic.argb = NULL;
  return ok;
}

// matrix: 12 ints. Returns the C return value; *score gets the result.
int shim_extras_risk(const uint8_t* r, const uint8_t* g, const uint8_t* b, int step, int stride, int depth,
                     int w, int h, const int* matrix, int full, float* score) {
  SharpYuvConversionMatrix m;
  SharpYuvOptions opt;
  memcpy(&m, matrix, sizeof(m));
  memset(&opt, 0, sizeof(opt));
  opt.yuv_matrix = &m;
  *score = -1.f;
  return full ? SharpYuvEstimate420RiskFull(r, g, b, step, stride, depth, w, h, &opt, score)
              : SharpYuvEstimate420Risk(r, g, b, step, stride, depth, w, h, &opt, score);
}
