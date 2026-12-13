// Flat shims over the ORIGINAL libwebp picture_enc.c / picture_csp_enc.c / picture_rescale_enc.c /
// picture_tools_enc.c / picture_psnr_enc.c.
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include "src/webp/encode.h"

extern void WebPReplaceTransparentPixels(WebPPicture* pic, uint32_t color);

// Pictures are exchanged as flat buffers: ARGB (w*h uint32) or Y (w*h), U/V (((w+1)/2)*((h+1)/2)), A (w*h).
// info[0..8] = {w, h, use_argb, colorspace, error_code, has_transparency, is_view, ret, 0}

static void store(const WebPPicture* p, uint32_t* argb, uint8_t* y, uint8_t* u, uint8_t* v, uint8_t* a,
                  int cap, int32_t* info) {
  int j;
  const int w = p->width, h = p->height, uw = (w + 1) >> 1, uh = (h + 1) >> 1;
  info[0] = w; info[1] = h; info[2] = p->use_argb; info[3] = p->colorspace; info[4] = p->error_code;
  info[5] = WebPPictureHasTransparency(p); info[6] = WebPPictureIsView(p);
  if (w <= 0 || h <= 0 || (long)w * h > cap) return;
  if (p->use_argb) {
    if (p->argb == NULL) return;
    for (j = 0; j < h; ++j) memcpy(argb + (size_t)j * w, p->argb + (size_t)j * p->argb_stride, 4 * (size_t)w);
  } else {
    if (p->y == NULL) return;
    for (j = 0; j < h; ++j) memcpy(y + (size_t)j * w, p->y + (size_t)j * p->y_stride, w);
    for (j = 0; j < uh; ++j) {
      memcpy(u + (size_t)j * uw, p->u + (size_t)j * p->uv_stride, uw);
      memcpy(v + (size_t)j * uw, p->v + (size_t)j * p->uv_stride, uw);
    }
    if (p->a != NULL) for (j = 0; j < h; ++j) memcpy(a + (size_t)j * w, p->a + (size_t)j * p->a_stride, w);
  }
}

static int load(WebPPicture* p, int use_argb, int w, int h, int has_alpha, const uint32_t* argb,
                const uint8_t* y, const uint8_t* u, const uint8_t* v, const uint8_t* a) {
  int j;
  const int uw = (w + 1) >> 1, uh = (h + 1) >> 1;
  if (!WebPPictureInit(p)) return 0;
  p->width = w; p->height = h; p->use_argb = use_argb;
  p->colorspace = (!use_argb && has_alpha) ? WEBP_YUV420A : WEBP_YUV420;
  if (!WebPPictureAlloc(p)) return 0;
  if (use_argb) {
    for (j = 0; j < h; ++j) memcpy(p->argb + (size_t)j * p->argb_stride, argb + (size_t)j * w, 4 * (size_t)w);
  } else {
    for (j = 0; j < h; ++j) memcpy(p->y + (size_t)j * p->y_stride, y + (size_t)j * w, w);
    for (j = 0; j < uh; ++j) {
      memcpy(p->u + (size_t)j * p->uv_stride, u + (size_t)j * uw, uw);
      memcpy(p->v + (size_t)j * p->uv_stride, v + (size_t)j * uw, uw);
    }
    if (has_alpha) for (j = 0; j < h; ++j) memcpy(p->a + (size_t)j * p->a_stride, a + (size_t)j * w, w);
  }
  return 1;
}

// fmt: 0 RGBA 1 BGRA 2 RGB 3 BGR 4 RGBX 5 BGRX. The picture's use_argb/w/h are set from the arguments.
int shim_pic_import(int fmt, int use_argb, int w, int h, const uint8_t* px, int stride, int cap,
                    uint32_t* argb, uint8_t* y, uint8_t* u, uint8_t* v, uint8_t* a, int32_t* info) {
  WebPPicture p;
  int ok;
  memset(info, 0, 9 * sizeof(int32_t));
  if (!WebPPictureInit(&p)) return 0;
  p.width = w; p.height = h; p.use_argb = use_argb;
  switch (fmt) {
    case 0: ok = WebPPictureImportRGBA(&p, px, stride); break;
    case 1: ok = WebPPictureImportBGRA(&p, px, stride); break;
    case 2: ok = WebPPictureImportRGB(&p, px, stride); break;
    case 3: ok = WebPPictureImportBGR(&p, px, stride); break;
    case 4: ok = WebPPictureImportRGBX(&p, px, stride); break;
    default: ok = WebPPictureImportBGRX(&p, px, stride); break;
  }
  if (ok) store(&p, argb, y, u, v, a, cap, info); else info[4] = p.error_code;
  info[7] = ok;
  WebPPictureFree(&p);
  return ok;
}

// ops: 1 ARGBToYUVA 2 dithered(f0) 3 sharp 4 YUVAToARGB 5 rescale(p0,p1) 6 crop(p0..p3) 7 view(p0..p3)
//      8 cleanup transparent 9 replace transparent(p0 = colour) 10 blend alpha(p0 = colour) 11 copy
//      12 (nothing; just reports has_transparency)
int shim_pic_op(int op, int p0, int p1, int p2, int p3, float f0, int use_argb, int w, int h,
                int has_alpha, const uint32_t* in_argb, const uint8_t* in_y, const uint8_t* in_u,
                const uint8_t* in_v, const uint8_t* in_a, int cap, uint32_t* argb, uint8_t* y, uint8_t* u,
                uint8_t* v, uint8_t* a, int32_t* info) {
  WebPPicture p, q;
  int ok = 1;
  memset(info, 0, 9 * sizeof(int32_t));
  if (!load(&p, use_argb, w, h, has_alpha, in_argb, in_y, in_u, in_v, in_a)) return 0;
  switch (op) {
    case 1: ok = WebPPictureARGBToYUVA(&p, WEBP_YUV420); break;
    case 2: ok = WebPPictureARGBToYUVADithered(&p, WEBP_YUV420, f0); break;
    case 3: ok = WebPPictureSharpARGBToYUVA(&p); break;
    case 4: ok = WebPPictureYUVAToARGB(&p); break;
    case 5: ok = WebPPictureRescale(&p, p0, p1); break;
    case 6: ok = WebPPictureCrop(&p, p0, p1, p2, p3); break;
    case 7:
      ok = WebPPictureView(&p, p0, p1, p2, p3, &q);
      if (ok) { store(&q, argb, y, u, v, a, cap, info); info[7] = 1; WebPPictureFree(&p); return 1; }
      break;
    case 8: WebPCleanupTransparentArea(&p); break;
    case 9: WebPReplaceTransparentPixels(&p, (uint32_t)p0); break;
    case 10: WebPBlendAlpha(&p, (uint32_t)p0); break;
    case 11:
      ok = WebPPictureCopy(&p, &q);
      if (ok) { store(&q, argb, y, u, v, a, cap, info); info[7] = 1; WebPPictureFree(&q); WebPPictureFree(&p); return 1; }
      break;
    default: break;
  }
  if (ok) store(&p, argb, y, u, v, a, cap, info); else info[4] = p.error_code;
  info[7] = ok;
  WebPPictureFree(&p);
  return ok;
}

int shim_plane_distortion(const uint8_t* src, size_t src_stride, const uint8_t* ref, size_t ref_stride,
                          int w, int h, size_t x_step, int type, float* distortion, float* result) {
  return WebPPlaneDistortion(src, src_stride, ref, ref_stride, w, h, x_step, type, distortion, result);
}

// Distortion between two pictures given as flat buffers (same use_argb / w / h / has_alpha for both).
int shim_pic_distortion(int use_argb, int w, int h, int has_alpha, const uint32_t* a_argb, const uint8_t* a_y,
                        const uint8_t* a_u, const uint8_t* a_v, const uint8_t* a_a, const uint32_t* b_argb,
                        const uint8_t* b_y, const uint8_t* b_u, const uint8_t* b_v, const uint8_t* b_a,
                        int type, float* res) {
  WebPPicture p, q;
  int ok = 0;
  if (!load(&p, use_argb, w, h, has_alpha, a_argb, a_y, a_u, a_v, a_a)) return 0;
  if (!load(&q, use_argb, w, h, has_alpha, b_argb, b_y, b_u, b_v, b_a)) { WebPPictureFree(&p); return 0; }
  ok = WebPPictureDistortion(&p, &q, type, res);
  WebPPictureFree(&p);
  WebPPictureFree(&q);
  return ok;
}
