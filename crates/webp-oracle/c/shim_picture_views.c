// Flat shim over the ORIGINAL libwebp picture_rescale_enc.c views: runs a small program of picture operations
// (view / fill through a picture / free / crop / rescale / copy / dump / is_view) on a pool of pictures; the source
// is slot 0. Used to check that a view ALIASES its source (writes through the view show up in the source).
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include "src/webp/encode.h"

#define MAXP 24
enum { UNUSED = 0, LIVE = 1, FREED = 2 };
#define SKIPPED (-999)

static uint8_t pat(int seed, int x, int y, int plane) {
  return (uint8_t)(seed * 31 + x * 7 + y * 13 + plane * 101 + ((x * y) >> 1));
}

static void fill(WebPPicture* p, int seed) {
  int x, y;
  const int w = p->width, h = p->height, uw = (w + 1) >> 1, uh = (h + 1) >> 1;
  if (p->use_argb) {
    for (y = 0; y < h; ++y) {
      for (x = 0; x < w; ++x) {
        p->argb[(size_t)y * p->argb_stride + x] =
            ((uint32_t)pat(seed, x, y, 0) << 24) | ((uint32_t)pat(seed, x, y, 1) << 16) |
            ((uint32_t)pat(seed, x, y, 2) << 8) | pat(seed, x, y, 3);
      }
    }
    return;
  }
  for (y = 0; y < h; ++y) {
    for (x = 0; x < w; ++x) {
      p->y[(size_t)y * p->y_stride + x] = pat(seed, x, y, 0);
      if (p->a != NULL) p->a[(size_t)y * p->a_stride + x] = pat(seed, x, y, 3);
    }
  }
  for (y = 0; y < uh; ++y) {
    for (x = 0; x < uw; ++x) {
      p->u[(size_t)y * p->uv_stride + x] = pat(seed, x, y, 1);
      p->v[(size_t)y * p->uv_stride + x] = pat(seed, x, y, 2);
    }
  }
}

static int dump(const WebPPicture* p, uint8_t* out, int cap) {
  int j, n = 0;
  const int w = p->width, h = p->height, uw = (w + 1) >> 1, uh = (h + 1) >> 1;
  int32_t hdr[4];
  hdr[0] = w; hdr[1] = h; hdr[2] = p->use_argb; hdr[3] = (!p->use_argb && p->a != NULL);
  if (cap < 16) return -1;
  memcpy(out, hdr, 16);
  n = 16;
  if (p->use_argb) {
    if (cap - n < 4 * w * h) return -1;
    for (j = 0; j < h; ++j) {
      memcpy(out + n, p->argb + (size_t)j * p->argb_stride, 4 * (size_t)w);
      n += 4 * w;
    }
  } else {
    if (cap - n < 2 * w * h + 2 * uw * uh) return -1;
    for (j = 0; j < h; ++j) { memcpy(out + n, p->y + (size_t)j * p->y_stride, w); n += w; }
    for (j = 0; j < uh; ++j) { memcpy(out + n, p->u + (size_t)j * p->uv_stride, uw); n += uw; }
    for (j = 0; j < uh; ++j) { memcpy(out + n, p->v + (size_t)j * p->uv_stride, uw); n += uw; }
    if (p->a != NULL) {
      for (j = 0; j < h; ++j) { memcpy(out + n, p->a + (size_t)j * p->a_stride, w); n += w; }
    }
  }
  return n;
}

// prog: nprog ops of 6 int32 {op, a0, a1, a2, a3, a4}:
//   1 VIEW(src, l, t, w, h)   -> log {ret, is_view, w, h, src.error_code}; takes the next slot even on failure
//   2 FILL(idx, seed)         -> log {0}
//   3 FREE(idx)               -> log {0}
//   4 CROP(idx, l, t, w, h)   -> log {ret, error_code, is_view, w, h}
//   5 RESCALE(idx, w, h)      -> log {ret, error_code, is_view, w, h}
//   6 COPY(idx)               -> log {ret, error_code, is_view}; takes the next slot even on failure
//   7 DUMP(idx)               -> log {n}; appends the picture's flat planes to `out`
//   8 ISVIEW(idx)             -> log {is_view, has_transparency}
// An op on an unused/freed slot logs SKIPPED. Slot 0 is the source built from the flat input.
int shim_view_program(int use_argb, int w, int h, int has_alpha, const uint32_t* in_argb, const uint8_t* in_y,
                      const uint8_t* in_u, const uint8_t* in_v, const uint8_t* in_a, const int32_t* prog,
                      int nprog, int32_t* log, int log_cap, uint8_t* out, int out_cap, int32_t* out_len) {
  WebPPicture P[MAXP];
  int state[MAXP];
  int count = 1, nlog = 0, nout = 0, i, j;
  const int uw = (w + 1) >> 1, uh = (h + 1) >> 1;
  memset(state, 0, sizeof(state));
  memset(P, 0, sizeof(P));
  if (!WebPPictureInit(&P[0])) return -1;
  P[0].width = w; P[0].height = h; P[0].use_argb = use_argb;
  P[0].colorspace = (!use_argb && has_alpha) ? WEBP_YUV420A : WEBP_YUV420;
  if (!WebPPictureAlloc(&P[0])) return -2;
  state[0] = LIVE;
  if (use_argb) {
    for (j = 0; j < h; ++j) memcpy(P[0].argb + (size_t)j * P[0].argb_stride, in_argb + (size_t)j * w, 4 * (size_t)w);
  } else {
    for (j = 0; j < h; ++j) memcpy(P[0].y + (size_t)j * P[0].y_stride, in_y + (size_t)j * w, w);
    for (j = 0; j < uh; ++j) {
      memcpy(P[0].u + (size_t)j * P[0].uv_stride, in_u + (size_t)j * uw, uw);
      memcpy(P[0].v + (size_t)j * P[0].uv_stride, in_v + (size_t)j * uw, uw);
    }
    if (has_alpha) for (j = 0; j < h; ++j) memcpy(P[0].a + (size_t)j * P[0].a_stride, in_a + (size_t)j * w, w);
  }
  for (i = 0; i < nprog; ++i) {
    const int32_t* o = prog + 6 * i;
    const int op = o[0];
    const int idx = o[1];
    int ok;
    if (nlog + 8 > log_cap) return -3;
    if (op == 1 || op == 6) {
      const int slot = count++;
      if (slot >= MAXP) return -4;
      if (idx < 0 || idx >= MAXP || state[idx] != LIVE) { log[nlog++] = SKIPPED; continue; }
      WebPPictureInit(&P[slot]);
      if (op == 1) {
        ok = WebPPictureView(&P[idx], o[2], o[3], o[4], o[5], &P[slot]);
        log[nlog++] = ok;
        if (ok) {
          state[slot] = LIVE;
          log[nlog++] = WebPPictureIsView(&P[slot]); log[nlog++] = P[slot].width; log[nlog++] = P[slot].height;
        } else {
          log[nlog++] = 0; log[nlog++] = 0; log[nlog++] = 0;
        }
        log[nlog++] = P[idx].error_code;
      } else {
        ok = WebPPictureCopy(&P[idx], &P[slot]);
        log[nlog++] = ok;
        log[nlog++] = ok ? P[slot].error_code : P[idx].error_code;
        log[nlog++] = ok ? WebPPictureIsView(&P[slot]) : 0;
        if (ok) state[slot] = LIVE;
      }
      continue;
    }
    if (idx < 0 || idx >= MAXP || state[idx] != LIVE) { log[nlog++] = SKIPPED; continue; }
    switch (op) {
      case 2: fill(&P[idx], o[2]); log[nlog++] = 0; break;
      case 3: WebPPictureFree(&P[idx]); state[idx] = FREED; log[nlog++] = 0; break;
      case 4:
      case 5:
        ok = (op == 4) ? WebPPictureCrop(&P[idx], o[2], o[3], o[4], o[5]) : WebPPictureRescale(&P[idx], o[2], o[3]);
        log[nlog++] = ok; log[nlog++] = P[idx].error_code; log[nlog++] = WebPPictureIsView(&P[idx]);
        log[nlog++] = P[idx].width; log[nlog++] = P[idx].height;
        break;
      case 7: {
        const int n = dump(&P[idx], out + nout, out_cap - nout);
        if (n < 0) return -5;
        nout += n;
        log[nlog++] = n;
        break;
      }
      case 8:
        log[nlog++] = WebPPictureIsView(&P[idx]); log[nlog++] = WebPPictureHasTransparency(&P[idx]);
        break;
      default: log[nlog++] = SKIPPED; break;
    }
  }
  for (i = count - 1; i >= 0; --i) if (state[i] == LIVE) WebPPictureFree(&P[i]);
  *out_len = nout;
  return nlog;
}
