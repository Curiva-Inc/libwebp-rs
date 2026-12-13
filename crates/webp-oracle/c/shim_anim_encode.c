// Flat script interpreter over the ORIGINAL libwebp WebPAnimEncoder API (src/mux/anim_encode.c).
// The script is a flat int32 array plus a byte blob of RGBA frames; results are a flat int32 array plus a byte
// stream. See crates/webp-difftest/tests/anim_encode_common/mod.rs (the Rust side runs the same script).
//
// Header:  w h use_default_opts minimize_size kmin kmax allow_mixed loop_count bgcolor abi_mode nops
//   abi_mode: 0 normal, 1 pass an incompatible ABI to WebPAnimEncoderNewInternal / OptionsInitInternal
// Ops:     0 ADD     ts fw fh blob_off use_yuv cfg_mode np p[np]   (cfg_mode 0 = NULL config, 1 = given)
//          1 ADDNULL ts cfg_mode np p[np]
//          2 ASSEMBLE
// Results: res[0] = options-init status, res[1] = encoder-new status (1 = non-NULL); then per op
//          status, frame error_code (-1 = none), error-string length; out gets the error string and, for
//          ASSEMBLE, the data size (as 4 little-endian bytes, 0xffffffff = NULL bytes) and the bytes.
#include <stdint.h>
#include <stddef.h>
#include <string.h>
#include "src/webp/encode.h"
#include "src/webp/mux.h"
#include "src/webp/mux_types.h"

typedef struct {
  int32_t* res;
  size_t res_cap, res_len;
  uint8_t* out;
  size_t out_cap, out_len;
  int overflow;
} AeSink;

static void AePutW(AeSink* s, int32_t v) {
  if (s->res_len >= s->res_cap) { s->overflow = 1; return; }
  s->res[s->res_len++] = v;
}

static void AePutBytes(AeSink* s, const uint8_t* b, size_t n) {
  if (s->out_len + n > s->out_cap) { s->overflow = 1; return; }
  if (n > 0) memcpy(s->out + s->out_len, b, n);
  s->out_len += n;
}

static void AePutU32(AeSink* s, uint32_t v) {
  uint8_t b[4];
  b[0] = (uint8_t)(v & 0xff); b[1] = (uint8_t)((v >> 8) & 0xff);
  b[2] = (uint8_t)((v >> 16) & 0xff); b[3] = (uint8_t)((v >> 24) & 0xff);
  AePutBytes(s, b, 4);
}

static void AeConfig(WebPConfig* c, const int32_t* p, int np) {
#define HAS(i) ((i) < np && p[i] != -1)
  WebPConfigInit(c);
  if (HAS(0)) c->lossless = p[0];
  if (HAS(1)) c->quality = (float)p[1] / 100.f;
  if (HAS(2)) c->method = p[2];
  if (HAS(3)) c->image_hint = (WebPImageHint)p[3];
  if (HAS(4)) c->target_size = p[4];
  if (HAS(5)) c->target_PSNR = (float)p[5] / 100.f;
  if (HAS(6)) c->segments = p[6];
  if (HAS(7)) c->sns_strength = p[7];
  if (HAS(8)) c->filter_strength = p[8];
  if (HAS(9)) c->filter_sharpness = p[9];
  if (HAS(10)) c->filter_type = p[10];
  if (HAS(11)) c->autofilter = p[11];
  if (HAS(12)) c->alpha_compression = p[12];
  if (HAS(13)) c->alpha_filtering = p[13];
  if (HAS(14)) c->alpha_quality = p[14];
  if (HAS(15)) c->pass = p[15];
  if (HAS(16)) c->preprocessing = p[16];
  if (HAS(17)) c->partitions = p[17];
  if (HAS(18)) c->partition_limit = p[18];
  if (HAS(19)) c->emulate_jpeg_size = p[19];
  if (HAS(20)) c->thread_level = p[20];
  if (HAS(21)) c->low_memory = p[21];
  if (HAS(22)) c->near_lossless = p[22];
  if (HAS(23)) c->exact = p[23];
  if (HAS(24)) c->use_delta_palette = p[24];
  if (HAS(25)) c->use_sharp_yuv = p[25];
  if (HAS(26)) c->qmin = p[26];
  if (HAS(27)) c->qmax = p[27];
#undef HAS
}

static void AeReport(AeSink* s, WebPAnimEncoder* enc, int status, int err_code) {
  const char* e = WebPAnimEncoderGetError(enc);
  const size_t n = e ? strlen(e) : 0;
  AePutW(s, status);
  AePutW(s, err_code);
  AePutW(s, (int32_t)n);
  AePutBytes(s, (const uint8_t*)e, n);
}

int shim_anim_encode_run(const int32_t* sc, size_t nwords, const uint8_t* blob, size_t blob_len,
                         int32_t* res, size_t res_cap, size_t* res_len, uint8_t* out, size_t out_cap,
                         size_t* out_len) {
  AeSink s;
  WebPAnimEncoderOptions opts;
  WebPAnimEncoder* enc;
  size_t p = 0;
  int w, h, use_default, abi_bad, nops, i, opts_ok;
  (void)blob_len;
  s.res = res; s.res_cap = res_cap; s.res_len = 0;
  s.out = out; s.out_cap = out_cap; s.out_len = 0; s.overflow = 0;
  if (nwords < 11) return -1;
  w = sc[p++]; h = sc[p++]; use_default = sc[p++];
  memset(&opts, 0, sizeof(opts));
  abi_bad = sc[p + 6] == 1;
  opts_ok = abi_bad ? WebPAnimEncoderOptionsInitInternal(&opts, 0x0000)
                    : WebPAnimEncoderOptionsInit(&opts);
  AePutW(&s, opts_ok);
  opts.minimize_size = sc[p++]; opts.kmin = sc[p++]; opts.kmax = sc[p++]; opts.allow_mixed = sc[p++];
  opts.anim_params.loop_count = sc[p++]; opts.anim_params.bgcolor = (uint32_t)sc[p++];
  p++;  // abi_mode
  nops = sc[p++];
  if (abi_bad) {
    enc = WebPAnimEncoderNewInternal(w, h, use_default ? NULL : &opts, 0x0000);
  } else {
    enc = WebPAnimEncoderNew(w, h, use_default ? NULL : &opts);
  }
  AePutW(&s, enc != NULL);
  if (enc == NULL) { *res_len = s.res_len; *out_len = s.out_len; return s.overflow ? -2 : 0; }
  for (i = 0; i < nops && p < nwords; ++i) {
    const int op = sc[p++];
    if (op == 0 || op == 1) {
      const int ts = sc[p++];
      WebPPicture pic;
      WebPConfig cfg;
      const WebPConfig* cfgp = NULL;
      WebPPicture* picp = NULL;
      int status;
      if (op == 0) {
        const int fw = sc[p++], fh = sc[p++];
        const size_t off = (size_t)sc[p++];
        const int use_yuv = sc[p++];
        WebPPictureInit(&pic);
        pic.width = fw; pic.height = fh;
        pic.use_argb = !use_yuv;
        if (!WebPPictureImportRGBA(&pic, blob + off, fw * 4)) {
          AePutW(&s, -100); AePutW(&s, (int32_t)pic.error_code); AePutW(&s, 0);
          // skip the config part
          {
            const int cm = sc[p++]; const int np = sc[p++];
            (void)cm; p += np;
          }
          WebPPictureFree(&pic);
          continue;
        }
        picp = &pic;
      }
      {
        const int cm = sc[p++];
        const int np = sc[p++];
        if (cm == 1) { AeConfig(&cfg, sc + p, np); cfgp = &cfg; }
        p += np;
      }
      status = WebPAnimEncoderAdd(enc, picp, ts, cfgp);
      AeReport(&s, enc, status, picp ? (int)picp->error_code : -1);
      if (picp) WebPPictureFree(picp);
    } else {
      WebPData data;
      int status;
      WebPDataInit(&data);
      status = WebPAnimEncoderAssemble(enc, &data);
      AeReport(&s, enc, status, -1);
      if (data.bytes == NULL) {
        AePutU32(&s, 0xffffffffu);
      } else {
        AePutU32(&s, (uint32_t)data.size);
        AePutBytes(&s, data.bytes, data.size);
      }
      WebPDataClear(&data);
    }
  }
  WebPAnimEncoderDelete(enc);
  *res_len = s.res_len;
  *out_len = s.out_len;
  return s.overflow ? -2 : 0;
}

// WebPAnimEncoderRefineRect (src/mux/animi.h) on two RGBA pictures imported as ARGB. rect = {x, y, w, h}
// in/out. Returns the function's return value (0/1), or -1 if an import failed.
#include "src/mux/animi.h"
int shim_anim_refine_rect(const uint8_t* prev_rgba, const uint8_t* curr_rgba, int w, int h, int is_lossless,
                          float quality, int32_t* rect) {
  WebPPicture a, b;
  int ret;
  WebPPictureInit(&a); WebPPictureInit(&b);
  a.width = b.width = w; a.height = b.height = h;
  a.use_argb = b.use_argb = 1;
  if (!WebPPictureImportRGBA(&a, prev_rgba, w * 4) || !WebPPictureImportRGBA(&b, curr_rgba, w * 4)) {
    WebPPictureFree(&a); WebPPictureFree(&b);
    return -1;
  }
  ret = WebPAnimEncoderRefineRect(&a, &b, is_lossless, quality, &rect[0], &rect[1], &rect[2], &rect[3]);
  WebPPictureFree(&a); WebPPictureFree(&b);
  return ret;
}
