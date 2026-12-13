// Flat op-script interpreter over the ORIGINAL libwebp mux API (src/mux/{muxinternal,muxread,muxedit}.c).
// The script is a flat int32 array; results are a flat int32 array plus a byte stream. See
// crates/webp-difftest/tests/mux_common/mod.rs for the op table (the Rust side runs the same script).
#include <stdint.h>
#include <stddef.h>
#include <string.h>
#include "src/webp/mux.h"

typedef struct {
  int32_t* res;
  size_t res_cap, res_len;
  uint8_t* out;
  size_t out_cap, out_len;
  int overflow;
} Sink;

static void PutW(Sink* s, int32_t v) {
  if (s->res_len >= s->res_cap) { s->overflow = 1; return; }
  s->res[s->res_len++] = v;
}

static void PutData(Sink* s, const WebPData* d) {
  if (d->bytes == NULL) { PutW(s, -1); return; }
  PutW(s, (int32_t)d->size);
  if (s->out_len + d->size > s->out_cap) { s->overflow = 1; return; }
  if (d->size > 0) memcpy(s->out + s->out_len, d->bytes, d->size);
  s->out_len += d->size;
}

static void Fourcc(int32_t tag, char f[4]) {
  uint32_t t = (uint32_t)tag;
  f[0] = (char)(t & 0xff); f[1] = (char)((t >> 8) & 0xff);
  f[2] = (char)((t >> 16) & 0xff); f[3] = (char)((t >> 24) & 0xff);
}

static void Probe(Sink* s, WebPMux* mux) {
  uint32_t flags = 0xdeadbeefu;
  int w = -777, h = -777, n = -777, i;
  PutW(s, (int32_t)WebPMuxGetFeatures(mux, &flags));
  PutW(s, (int32_t)flags);
  PutW(s, (int32_t)WebPMuxGetCanvasSize(mux, &w, &h));
  PutW(s, w); PutW(s, h);
  for (i = 0; i < 11; ++i) {
    n = -777;
    PutW(s, (int32_t)WebPMuxNumChunks(mux, (WebPChunkId)i, &n));
    PutW(s, n);
  }
}

int shim_mux_run(const int32_t* sc, size_t nwords, const uint8_t* blob, size_t blob_len,
                 int32_t* res, size_t res_cap, size_t* res_len, uint8_t* out, size_t out_cap,
                 size_t* out_len) {
  Sink s;
  WebPMux* mux = NULL;
  size_t p = 0;
  (void)blob_len;
  s.res = res; s.res_cap = res_cap; s.res_len = 0;
  s.out = out; s.out_cap = out_cap; s.out_len = 0; s.overflow = 0;
  while (p < nwords) {
    const int32_t op = sc[p++];
    switch (op) {
      case 0: {  // NEW
        WebPMuxDelete(mux);
        mux = WebPMuxNew();
        PutW(&s, mux != NULL);
        break;
      }
      case 1: {  // SET_IMAGE copy off len null
        const int copy = sc[p], off = sc[p + 1], len = sc[p + 2], nul = sc[p + 3]; p += 4;
        WebPData d; d.bytes = nul ? NULL : blob + off; d.size = nul ? 0 : (size_t)len;
        if (!mux) { PutW(&s, 99); break; }
        PutW(&s, (int32_t)WebPMuxSetImage(mux, &d, copy));
        Probe(&s, mux);
        break;
      }
      case 2: {  // PUSH_FRAME copy off len null x y dur dispose blend id
        const int copy = sc[p], off = sc[p + 1], len = sc[p + 2], nul = sc[p + 3];
        WebPMuxFrameInfo f;
        memset(&f, 0, sizeof(f));
        f.bitstream.bytes = nul ? NULL : blob + off; f.bitstream.size = nul ? 0 : (size_t)len;
        f.x_offset = sc[p + 4]; f.y_offset = sc[p + 5]; f.duration = sc[p + 6];
        f.dispose_method = (WebPMuxAnimDispose)sc[p + 7];
        f.blend_method = (WebPMuxAnimBlend)sc[p + 8];
        f.id = (WebPChunkId)sc[p + 9];
        p += 10;
        if (!mux) { PutW(&s, 99); break; }
        PutW(&s, (int32_t)WebPMuxPushFrame(mux, &f, copy));
        Probe(&s, mux);
        break;
      }
      case 3: {  // SET_CHUNK copy fourcc off len null
        const int copy = sc[p]; char fc[4]; const int off = sc[p + 2], len = sc[p + 3], nul = sc[p + 4];
        WebPData d;
        Fourcc(sc[p + 1], fc); p += 5;
        d.bytes = nul ? NULL : blob + off; d.size = nul ? 0 : (size_t)len;
        if (!mux) { PutW(&s, 99); break; }
        PutW(&s, (int32_t)WebPMuxSetChunk(mux, fc, &d, copy));
        Probe(&s, mux);
        break;
      }
      case 4: {  // DELETE_CHUNK fourcc
        char fc[4]; Fourcc(sc[p], fc); ++p;
        if (!mux) { PutW(&s, 99); break; }
        PutW(&s, (int32_t)WebPMuxDeleteChunk(mux, fc));
        Probe(&s, mux);
        break;
      }
      case 5: {  // DELETE_FRAME nth
        const uint32_t nth = (uint32_t)sc[p++];
        if (!mux) { PutW(&s, 99); break; }
        PutW(&s, (int32_t)WebPMuxDeleteFrame(mux, nth));
        Probe(&s, mux);
        break;
      }
      case 6: {  // SET_ANIM bgcolor loop
        WebPMuxAnimParams a; a.bgcolor = (uint32_t)sc[p]; a.loop_count = sc[p + 1]; p += 2;
        if (!mux) { PutW(&s, 99); break; }
        PutW(&s, (int32_t)WebPMuxSetAnimationParams(mux, &a));
        Probe(&s, mux);
        break;
      }
      case 7: {  // SET_CANVAS w h
        const int w = sc[p], h = sc[p + 1]; p += 2;
        if (!mux) { PutW(&s, 99); break; }
        PutW(&s, (int32_t)WebPMuxSetCanvasSize(mux, w, h));
        Probe(&s, mux);
        break;
      }
      case 9: {  // GET_CHUNK fourcc
        char fc[4]; WebPData d; Fourcc(sc[p], fc); ++p;
        if (!mux) { PutW(&s, 99); break; }
        PutW(&s, (int32_t)WebPMuxGetChunk(mux, fc, &d));
        PutData(&s, &d);
        break;
      }
      case 11: {  // GET_FRAME nth
        const uint32_t nth = (uint32_t)sc[p++];
        WebPMuxFrameInfo f;
        if (!mux) { PutW(&s, 99); break; }
        memset(&f, 0x5a, sizeof(f));
        PutW(&s, (int32_t)WebPMuxGetFrame(mux, nth, &f));
        PutW(&s, (int32_t)f.id); PutW(&s, f.x_offset); PutW(&s, f.y_offset); PutW(&s, f.duration);
        PutW(&s, (int32_t)f.dispose_method); PutW(&s, (int32_t)f.blend_method);
        PutData(&s, &f.bitstream);
        WebPDataClear(&f.bitstream);
        break;
      }
      case 13: {  // GET_ANIM
        WebPMuxAnimParams a; a.bgcolor = 0xabcdef01u; a.loop_count = -555;
        if (!mux) { PutW(&s, 99); break; }
        PutW(&s, (int32_t)WebPMuxGetAnimationParams(mux, &a));
        PutW(&s, (int32_t)a.bgcolor); PutW(&s, a.loop_count);
        break;
      }
      case 14: {  // ASSEMBLE
        WebPData d;
        if (!mux) { PutW(&s, 99); break; }
        PutW(&s, (int32_t)WebPMuxAssemble(mux, &d));
        PutData(&s, &d);
        WebPDataClear(&d);
        Probe(&s, mux);
        break;
      }
      case 15: {  // CREATE copy off len
        const int copy = sc[p]; WebPData d; d.bytes = blob + sc[p + 1]; d.size = (size_t)sc[p + 2]; p += 3;
        WebPMuxDelete(mux);
        mux = WebPMuxCreate(&d, copy);
        PutW(&s, mux != NULL);
        if (mux) Probe(&s, mux);
        break;
      }
      default: p = nwords; PutW(&s, -12345); break;
    }
  }
  WebPMuxDelete(mux);
  *res_len = s.res_len; *out_len = s.out_len;
  return s.overflow ? -1 : 0;
}
