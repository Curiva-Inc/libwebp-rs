// Flat shim over WebPISetIOHooks (src/dec/idec_dec.c): the original incremental decoder run with recording
// put/setup/teardown hooks (or all-NULL hooks); returns the per-chunk statuses and the sequence of hook calls.
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include "src/dec/webpi_dec.h"
#include "src/webp/decode.h"

typedef struct {
  WebPDecParams params;  // must stay first: the lossless decoder reads io->opaque as a WebPDecParams*
  int bypass, crop_left, crop_top, crop_right, crop_bottom;  // crop_right > 0: cropping
  int abort_after, setup_fail, calls;
  int32_t* log;
  int cap, n;
} HookCtx;

static void push(HookCtx* c, int32_t v) {
  if (c->n < c->cap) c->log[c->n] = v;
  c->n++;
}

static uint64_t fnv(uint64_t h, const uint8_t* p, size_t n) {
  size_t i;
  for (i = 0; i < n; ++i) { h ^= p[i]; h *= 0x100000001b3ULL; }
  return h;
}

static int hk_setup(VP8Io* io) {
  HookCtx* c = (HookCtx*)io->opaque;
  push(c, 1);
  push(c, io->width); push(c, io->height); push(c, io->fancy_upsampling);
  push(c, io->bypass_filtering); push(c, io->use_cropping); push(c, io->use_scaling);
  push(c, io->mb_w); push(c, io->mb_h);
  if (c->setup_fail) return 0;
  io->bypass_filtering = c->bypass;
  if (c->crop_right > 0) {
    io->use_cropping = 1;
    io->crop_left = c->crop_left; io->crop_top = c->crop_top;
    io->crop_right = c->crop_right; io->crop_bottom = c->crop_bottom;
  }
  return 1;
}

static int hk_put(const VP8Io* io) {
  HookCtx* c = (HookCtx*)io->opaque;
  uint64_t h = 0xcbf29ce484222325ULL;
  const int uvw = (io->mb_w + 1) >> 1;
  int j;
  c->calls++;
  for (j = 0; j < io->mb_h; ++j) h = fnv(h, io->y + (ptrdiff_t)j * io->y_stride, (size_t)io->mb_w);
  for (j = 0; j < ((io->mb_h + 1) >> 1); ++j) {
    h = fnv(h, io->u + (ptrdiff_t)j * io->uv_stride, (size_t)uvw);
    h = fnv(h, io->v + (ptrdiff_t)j * io->uv_stride, (size_t)uvw);
  }
  if (io->a != NULL) {
    for (j = 0; j < io->mb_h; ++j) h = fnv(h, io->a + (ptrdiff_t)j * io->width, (size_t)io->mb_w);
  }
  push(c, 2);
  push(c, io->mb_y); push(c, io->mb_w); push(c, io->mb_h);
  push(c, io->y_stride); push(c, io->uv_stride); push(c, io->a != NULL);
  push(c, (int32_t)(uint32_t)h); push(c, (int32_t)(uint32_t)(h >> 32));
  return !(c->abort_after > 0 && c->calls >= c->abort_after);
}

static void hk_teardown(const VP8Io* io) {
  HookCtx* c = (HookCtx*)io->opaque;
  push(c, 3);
}

// hook_mode: 0 recording hooks, 1 all-NULL hooks, 2 no WebPISetIOHooks call at all.
// ext: 1 caller RGB buffer (stride = w*bpp, from `bpp`), 0 decoder-owned output (lossy only: the lossless
// decoder needs `user_data` to be a WebPDecParams over the buffer, which needs a caller buffer).
// Per chunk i: statuses[i], last_ys[i] (-1: no output), set_rets[i] (a second WebPISetIOHooks after the chunk).
// log[0..*nlog) are the recorded events (setup: 1 + 8 ints, put: 2 + 8 ints, teardown: 3).
// *buf_hash = FNV of the whole external buffer (ext == 1).
int shim_dec_idec_hooks(const uint8_t* d, size_t n, const int32_t* chunks, int nchunks, int mode, int use_append,
                        int hook_mode, int ext, int bpp, const int32_t* hk, int32_t* statuses, int32_t* last_ys,
                        int32_t* set_rets, int32_t* log, int log_cap, int32_t* nlog, uint64_t* buf_hash) {
  WebPIDecoder* idec;
  WebPDecoderConfig c;
  HookCtx ctx;
  WebPBitstreamFeatures f;
  uint8_t* ebuf = NULL;
  size_t pos = 0, esize = 0;
  int st = (int)VP8_STATUS_SUSPENDED, i, stride = 0;
  memset(&ctx, 0, sizeof(ctx));
  memset(&f, 0, sizeof(f));
  ctx.bypass = hk[0]; ctx.crop_left = hk[1]; ctx.crop_top = hk[2]; ctx.crop_right = hk[3];
  ctx.crop_bottom = hk[4]; ctx.abort_after = hk[5]; ctx.setup_fail = hk[6];
  ctx.log = log; ctx.cap = log_cap;
  *nlog = 0; *buf_hash = 0;
  if (!WebPInitDecoderConfig(&c)) return -1;
  c.output.colorspace = (WEBP_CSP_MODE)mode;
  if (ext) {
    WebPGetFeatures(d, n, &f);
    stride = f.width * bpp;
    esize = (size_t)stride * (f.height > 0 ? f.height : 1);
    ebuf = (uint8_t*)calloc(esize ? esize : 1, 1);
    c.output.is_external_memory = 1;
    c.output.u.RGBA.rgba = ebuf; c.output.u.RGBA.stride = stride; c.output.u.RGBA.size = esize;
  }
  ctx.params.output = &c.output;
  ctx.params.options = &c.options;
  idec = WebPIDecode(d, n, &c);
  if (idec == NULL) { free(ebuf); return -1; }
  if (hook_mode == 0) {
    WebPISetIOHooks(idec, hk_put, hk_setup, hk_teardown, &ctx);
  } else if (hook_mode == 1) {
    WebPISetIOHooks(idec, NULL, NULL, NULL, &ctx);
  }
  for (i = 0; i < nchunks; ++i) {
    size_t cs = (size_t)chunks[i];
    int last_y = 0, w = 0, h = 0, s = 0;
    if (pos + cs > n) cs = n - pos;
    if (use_append) {
      st = (int)WebPIAppend(idec, d + pos, cs);
      pos += cs;
    } else {
      pos += cs;
      st = (int)WebPIUpdate(idec, d, pos);
    }
    statuses[i] = st;
    if (mode < MODE_YUV) {
      last_ys[i] = WebPIDecGetRGB(idec, &last_y, &w, &h, &s) != NULL ? last_y : -1;
    } else {
      uint8_t *u, *v, *a; int us, as;
      last_ys[i] = WebPIDecGetYUVA(idec, &last_y, &u, &v, &a, &w, &h, &s, &us, &as) != NULL ? last_y : -1;
    }
    set_rets[i] = hook_mode == 2 ? -1 : WebPISetIOHooks(idec, hook_mode == 0 ? hk_put : NULL,
                                                        hook_mode == 0 ? hk_setup : NULL,
                                                        hook_mode == 0 ? hk_teardown : NULL, &ctx);
  }
  *nlog = ctx.n;
  if (ext) *buf_hash = fnv(0xcbf29ce484222325ULL, ebuf, esize);
  WebPIDelete(idec);
  free(ebuf);
  return st;
}
