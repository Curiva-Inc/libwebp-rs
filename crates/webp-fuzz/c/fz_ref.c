// Reference side of the differential fuzz harnesses: the logic of upstream's tests/fuzzer/*.cc harnesses,
// flattened into plain C operations on the ORIGINAL libwebp. Every operation appends an "observation"
// (statuses, dimensions, FNV-1a hashes of output buffers) to a FzObs; the Rust side builds the same
// observation from the port and the two are compared word by word.
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#include "src/dec/vp8li_dec.h"
#include "src/utils/bit_reader_utils.h"
#include "src/utils/huffman_utils.h"
#include "src/utils/rescaler_utils.h"
#include "src/utils/utils.h"
#include "webp/decode.h"
#include "webp/demux.h"
#include "webp/encode.h"
#include "webp/format_constants.h"
#include "webp/mux.h"
#include "sharpyuv/sharpyuv.h"
#include "sharpyuv/sharpyuv_csp.h"

// ---------------------------------------------------------------------------------------------------------
// Observation buffer

typedef struct FzObs {
  uint64_t* v;
  size_t n, cap;
} FzObs;

FzObs* fz_obs_new(void) { return (FzObs*)calloc(1, sizeof(FzObs)); }
void fz_obs_free(FzObs* o) {
  if (o != NULL) {
    free(o->v);
    free(o);
  }
}
size_t fz_obs_len(const FzObs* o) { return o->n; }
const uint64_t* fz_obs_data(const FzObs* o) { return o->v; }

static void P(FzObs* o, int64_t x) {
  if (o->n == o->cap) {
    o->cap = o->cap ? o->cap * 2 : 256;
    o->v = (uint64_t*)realloc(o->v, o->cap * sizeof(uint64_t));
  }
  o->v[o->n++] = (uint64_t)x;
}

static uint64_t fnv(const uint8_t* d, size_t n) {
  uint64_t h = 0xcbf29ce484222325ull;
  for (size_t i = 0; i < n; ++i) {
    h ^= d[i];
    h *= 0x100000001b3ull;
  }
  return h;
}

void fz_obs_push(FzObs* o, int64_t v) { P(o, v); }
// length + hash of a byte string
static void PB(FzObs* o, const uint8_t* d, size_t n) {
  P(o, (int64_t)n);
  P(o, (int64_t)fnv(d, n));
}
void fz_obs_push_bytes(FzObs* o, const uint8_t* d, size_t n) { PB(o, d, n); }

// hash of rows (`rows` rows of `rb` bytes, `stride` apart)
static void PRows(FzObs* o, const uint8_t* p, int64_t stride, size_t rb, int rows) {
  uint64_t h = 0xcbf29ce484222325ull;
  for (int y = 0; y < rows; ++y) {
    const uint8_t* r = p + (int64_t)y * stride;
    for (size_t i = 0; i < rb; ++i) {
      h ^= r[i];
      h *= 0x100000001b3ull;
    }
  }
  P(o, (int64_t)rb);
  P(o, rows);
  P(o, (int64_t)h);
}

static int bpp_of(int mode) {
  switch (mode) {
    case MODE_RGB: case MODE_BGR: return 3;
    case MODE_RGBA: case MODE_BGRA: case MODE_ARGB:
    case MODE_rgbA: case MODE_bgrA: case MODE_Argb: return 4;
    case MODE_RGBA_4444: case MODE_RGB_565: case MODE_rgbA_4444: return 2;
    default: return 0;
  }
}

static void obs_decbuf(FzObs* o, const WebPDecBuffer* b) {
  P(o, b->colorspace);
  P(o, b->width);
  P(o, b->height);
  if (b->colorspace < MODE_YUV) {
    PRows(o, b->u.RGBA.rgba, b->u.RGBA.stride, (size_t)b->width * bpp_of(b->colorspace), b->height);
  } else {
    const int uvw = (b->width + 1) / 2, uvh = (b->height + 1) / 2;
    PRows(o, b->u.YUVA.y, b->u.YUVA.y_stride, b->width, b->height);
    PRows(o, b->u.YUVA.u, b->u.YUVA.u_stride, uvw, uvh);
    PRows(o, b->u.YUVA.v, b->u.YUVA.v_stride, uvw, uvh);
    P(o, b->u.YUVA.a != NULL);
    if (b->u.YUVA.a != NULL) PRows(o, b->u.YUVA.a, b->u.YUVA.a_stride, b->width, b->height);
  }
}

static void set_options(WebPDecoderOptions* op, const int32_t* p) {
  op->bypass_filtering = p[0];
  op->no_fancy_upsampling = p[1];
  op->use_cropping = p[2];
  op->crop_left = p[3];
  op->crop_top = p[4];
  op->crop_width = p[5];
  op->crop_height = p[6];
  op->use_scaling = p[7];
  op->scaled_width = p[8];
  op->scaled_height = p[9];
  op->use_threads = p[10];
  op->dithering_strength = p[11];
  op->flip = p[12];
  op->alpha_dithering_strength = p[13];
}

static void obs_features(FzObs* o, VP8StatusCode st, const WebPBitstreamFeatures* f) {
  P(o, st);
  P(o, f->width);
  P(o, f->height);
  P(o, f->has_alpha);
  P(o, f->has_animation);
  P(o, f->format);
}

// ---------------------------------------------------------------------------------------------------------
// dec_fuzzer / advanced_api (one-shot)

void fz_c_features(const uint8_t* d, size_t n, FzObs* o) {
  WebPBitstreamFeatures f;
  int w = 0, h = 0;
  memset(&f, 0, sizeof(f));
  obs_features(o, WebPGetFeatures(d, n, &f), &f);
  P(o, WebPGetInfo(d, n, &w, &h));
  P(o, w);
  P(o, h);
}

void fz_c_decode(const uint8_t* d, size_t n, const int32_t* opts, int csp, FzObs* o) {
  WebPDecoderConfig c;
  if (!WebPInitDecoderConfig(&c)) abort();
  VP8StatusCode st = WebPGetFeatures(d, n, &c.input);
  obs_features(o, st, &c.input);
  if (st != VP8_STATUS_OK) return;
  set_options(&c.options, opts);
  c.output.colorspace = (WEBP_CSP_MODE)csp;
  P(o, WebPValidateDecoderConfig(&c));
  st = WebPDecode(d, n, &c);
  P(o, st);
  if (st == VP8_STATUS_OK) obs_decbuf(o, &c.output);
  WebPFreeDecBuffer(&c.output);
}

// ---------------------------------------------------------------------------------------------------------
// advanced_api (incremental)

// mode 0: WebPIUpdate with a growing prefix; mode 1: WebPIAppend. step0 = first chunk size.
void fz_c_idec(const uint8_t* d, size_t n, const int32_t* opts, int csp, int mode, size_t step0,
               FzObs* o) {
  WebPDecoderConfig c;
  if (!WebPInitDecoderConfig(&c)) abort();
  VP8StatusCode st = WebPGetFeatures(d, n, &c.input);
  obs_features(o, st, &c.input);
  if (st != VP8_STATUS_OK) return;
  set_options(&c.options, opts);
  c.output.colorspace = (WEBP_CSP_MODE)csp;
  WebPIDecoder* idec = WebPIDecode(NULL, 0, &c);
  P(o, idec != NULL);
  if (idec == NULL) {
    WebPFreeDecBuffer(&c.output);
    return;
  }
  if (mode == 0) {
    size_t avail = step0;
    while (1) {
      if (avail > n) avail = n;
      st = WebPIUpdate(idec, d, avail);
      P(o, st);
      if (st != VP8_STATUS_SUSPENDED || avail == n) break;
      avail *= 2;
    }
  } else {
    const uint8_t* nd = d;
    size_t ns = step0;
    while (1) {
      if (nd + ns > d + n) ns = d + n - nd;
      st = WebPIAppend(idec, nd, ns);
      P(o, st);
      if (st != VP8_STATUS_SUSPENDED || ns == 0) break;
      nd += ns;
      ns *= 2;
    }
  }
  {
    int left, top, width, height, last_y, stride, uv_stride, a_stride;
    uint8_t *u, *v, *a, *y;
    const WebPDecBuffer* area = WebPIDecodedArea(idec, &left, &top, &width, &height);
    P(o, area != NULL);
    if (area != NULL) {
      P(o, left);
      P(o, top);
      P(o, width);
      P(o, height);
    }
    uint8_t* rgb = WebPIDecGetRGB(idec, &last_y, &width, &height, &stride);
    P(o, rgb != NULL);
    if (rgb != NULL) {
      P(o, last_y);
      P(o, width);
      P(o, height);
      P(o, stride);
      PRows(o, rgb, stride, (size_t)width * bpp_of(csp), last_y);
    }
    y = WebPIDecGetYUVA(idec, &last_y, &u, &v, &a, &width, &height, &stride, &uv_stride, &a_stride);
    P(o, y != NULL);
    if (y != NULL) {
      P(o, last_y);
      P(o, width);
      P(o, height);
      P(o, stride);
      P(o, uv_stride);
      P(o, a != NULL);
      PRows(o, y, stride, width, last_y);
      // The chroma rows of a partial decode can include a row the decoder has not written yet (odd crop
      // offsets, flipping), which is uninitialised memory in the original: compare them once decoding is done.
      if (st == VP8_STATUS_OK) {
        PRows(o, u, uv_stride, (width + 1) / 2, (last_y + 1) / 2);
        PRows(o, v, uv_stride, (width + 1) / 2, (last_y + 1) / 2);
      }
      if (a != NULL) {
        P(o, a_stride);
        PRows(o, a, a_stride, width, last_y);
      }
    }
  }
  WebPIDelete(idec);
  if (st == VP8_STATUS_OK) obs_decbuf(o, &c.output);
  WebPFreeDecBuffer(&c.output);
}

// ---------------------------------------------------------------------------------------------------------
// simple_api_fuzzer

void fz_c_simple(const uint8_t* data, size_t size, uint8_t value, FzObs* o) {
  int w, h;
  uint8_t* buf = NULL;
  if (!WebPGetInfo(data, size, &w, &h)) {
    P(o, 0);
    return;
  }
  P(o, 1);
  P(o, w);
  P(o, h);
  if (value < 0x16) {
    buf = WebPDecodeRGBA(data, size, &w, &h);
  } else if (value < 0x2b) {
    buf = WebPDecodeBGRA(data, size, &w, &h);
  } else if (value < 0x40) {
    buf = WebPDecodeARGB(data, size, &w, &h);
  } else if (value < 0x55) {
    buf = WebPDecodeRGB(data, size, &w, &h);
  } else if (value < 0x6a) {
    buf = WebPDecodeBGR(data, size, &w, &h);
  } else if (value < 0x7f) {
    uint8_t *u, *v;
    int stride, uv_stride;
    buf = WebPDecodeYUV(data, size, &w, &h, &u, &v, &stride, &uv_stride);
    P(o, buf != NULL);
    if (buf != NULL) {
      P(o, w);
      P(o, h);
      P(o, stride);
      P(o, uv_stride);
      PRows(o, buf, stride, w, h);
      PRows(o, u, uv_stride, (w + 1) / 2, (h + 1) / 2);
      PRows(o, v, uv_stride, (w + 1) / 2, (h + 1) / 2);
    }
    buf = (uint8_t*)buf;
    if (buf) WebPFree(buf);
    return;
  } else if (value < 0xe8) {
    const int stride = (value < 0xbe ? 4 : 3) * w;
    size_t buf_size = (size_t)stride * h;
    uint8_t* ext_buf;
    int ok;
    if (value % 0x10 == 0) buf_size--;
    ext_buf = (uint8_t*)calloc(buf_size + 1, 1);
    if (value < 0x94) {
      ok = WebPDecodeRGBAInto(data, size, ext_buf, buf_size, stride) != NULL;
    } else if (value < 0xa9) {
      ok = WebPDecodeARGBInto(data, size, ext_buf, buf_size, stride) != NULL;
    } else if (value < 0xbe) {
      ok = WebPDecodeBGRInto(data, size, ext_buf, buf_size, stride) != NULL;
    } else if (value < 0xd3) {
      ok = WebPDecodeRGBInto(data, size, ext_buf, buf_size, stride) != NULL;
    } else {
      ok = WebPDecodeBGRAInto(data, size, ext_buf, buf_size, stride) != NULL;
    }
    P(o, ok);
    if (ok) PB(o, ext_buf, buf_size);
    free(ext_buf);
    return;
  } else {
    size_t luma_size = (size_t)w * h;
    const int uv_stride = (w + 1) / 2;
    size_t u_size = (size_t)uv_stride * (h + 1) / 2;
    size_t v_size = (size_t)uv_stride * (h + 1) / 2;
    uint8_t *luma_buf, *u_buf, *v_buf;
    int ok;
    if (value % 0x10 == 0) {
      if (size & 1) luma_size--;
      if (size & 2) u_size--;
      if (size & 4) v_size--;
    }
    luma_buf = (uint8_t*)calloc(luma_size + 1, 1);
    u_buf = (uint8_t*)calloc(u_size + 1, 1);
    v_buf = (uint8_t*)calloc(v_size + 1, 1);
    ok = WebPDecodeYUVInto(data, size, luma_buf, luma_size, w, u_buf, u_size, uv_stride, v_buf,
                           v_size, uv_stride) != NULL;
    P(o, ok);
    if (ok) {
      PB(o, luma_buf, luma_size);
      PB(o, u_buf, u_size);
      PB(o, v_buf, v_size);
    }
    free(luma_buf);
    free(u_buf);
    free(v_buf);
    return;
  }
  P(o, buf != NULL);
  if (buf != NULL) {
    P(o, w);
    P(o, h);
    // WebPDecode<RGB...> returns tightly packed rows
    {
      const int bpp = value < 0x2b ? 4 : (value < 0x40 ? 4 : (value < 0x55 ? 3 : 3));
      PB(o, buf, (size_t)w * h * bpp);
    }
    WebPFree(buf);
  }
}

// ---------------------------------------------------------------------------------------------------------
// animation_api / animdecoder

// csp < 0 means "NULL options". max_frames bounds the number of decoded frames.
void fz_c_animdec(const uint8_t* d, size_t n, int use_threads, int csp, int max_frames, FzObs* o) {
  WebPData wd;
  WebPAnimDecoderOptions opt;
  WebPAnimDecoder* dec;
  WebPAnimInfo info;
  int i;
  wd.bytes = d;
  wd.size = n;
  if (!WebPAnimDecoderOptionsInit(&opt)) abort();
  opt.use_threads = use_threads;
  if (csp >= 0) opt.color_mode = (WEBP_CSP_MODE)csp;
  dec = WebPAnimDecoderNew(&wd, csp >= 0 ? &opt : NULL);
  P(o, dec != NULL);
  if (dec == NULL) return;
  P(o, WebPAnimDecoderGetInfo(dec, &info));
  P(o, info.canvas_width);
  P(o, info.canvas_height);
  P(o, info.loop_count);
  P(o, info.bgcolor);
  P(o, info.frame_count);
  for (i = 0; i < max_frames; ++i) {
    uint8_t* buf;
    int ts = 0;
    const int more = WebPAnimDecoderHasMoreFrames(dec);
    P(o, more);
    if (!more) break;
    {
      const int ok = WebPAnimDecoderGetNext(dec, &buf, &ts);
      P(o, ok);
      if (!ok) break;
      P(o, ts);
      PB(o, buf, (size_t)info.canvas_width * 4 * info.canvas_height);
    }
  }
  // Reset and decode the first frame again (exercises WebPAnimDecoderReset).
  WebPAnimDecoderReset(dec);
  {
    uint8_t* buf;
    int ts = 0;
    const int ok = WebPAnimDecoderGetNext(dec, &buf, &ts);
    P(o, ok);
    if (ok) {
      P(o, ts);
      PB(o, buf, (size_t)info.canvas_width * 4 * info.canvas_height);
    }
  }
  WebPAnimDecoderDelete(dec);
}

// Demux-level frame size guard used by animation_api_fuzzer: returns the canvas size and the first frames'
// payload sizes (as observed through WebPGetInfo on each fragment).
void fz_c_anim_guard(const uint8_t* d, size_t n, int max_frames, FzObs* o) {
  WebPData wd;
  WebPDemuxer* demux;
  WebPIterator iter;
  int i;
  wd.bytes = d;
  wd.size = n;
  demux = WebPDemux(&wd);
  P(o, demux != NULL);
  if (demux == NULL) return;
  P(o, WebPDemuxGetI(demux, WEBP_FF_CANVAS_WIDTH));
  P(o, WebPDemuxGetI(demux, WEBP_FF_CANVAS_HEIGHT));
  P(o, WebPDemuxGetI(demux, WEBP_FF_FRAME_COUNT));
  for (i = 0; i < max_frames; ++i) {
    int w = 0, h = 0;
    const int ok = WebPDemuxGetFrame(demux, i + 1, &iter);
    P(o, ok);
    if (!ok) break;
    P(o, WebPGetInfo(iter.fragment.bytes, iter.fragment.size, &w, &h));
    P(o, w);
    P(o, h);
    WebPDemuxReleaseIterator(&iter);
  }
  WebPDemuxDelete(demux);
}

// ---------------------------------------------------------------------------------------------------------
// mux_demux_api_fuzzer

static const char* const kFourCCs[10] = {"VP8X", "ICCP", "ANIM", "EXIF", "XMP ",
                                         "ANMF", "ALPH", "VP8 ", "VP8L", "FUZZ"};

static void obs_data(FzObs* o, const WebPData* d) {
  P(o, d->bytes != NULL);
  if (d->bytes != NULL) PB(o, d->bytes, d->size);
}

static void obs_frameinfo(FzObs* o, const WebPMuxFrameInfo* f) {
  obs_data(o, &f->bitstream);
  P(o, f->x_offset);
  P(o, f->y_offset);
  P(o, f->duration);
  P(o, f->id);
  P(o, f->dispose_method);
  P(o, f->blend_method);
}

void fz_c_mux_read(const uint8_t* d, size_t size, int copy, const int32_t* chunk_flags, int max_frames,
                   FzObs* o) {
  WebPData wd;
  WebPMux* mux;
  WebPData chunk;
  uint32_t flags = 0;
  int width = 0, height = 0, i;
  WebPMuxAnimParams params;
  WebPMuxFrameInfo info;
  WebPData assembled;
  wd.bytes = d;
  wd.size = size;
  mux = WebPMuxCreate(&wd, copy);
  P(o, mux != NULL);
  if (mux == NULL) return;
  memset(&chunk, 0, sizeof(chunk));
  for (i = 0; i < 3; ++i) {
    static const char* const names[3] = {"EXIF", "ICCP", "FUZZ"};
    memset(&chunk, 0, sizeof(chunk));
    P(o, WebPMuxGetChunk(mux, names[i], &chunk));
    obs_data(o, &chunk);
  }
  P(o, WebPMuxGetFeatures(mux, &flags));
  P(o, flags);
  P(o, WebPMuxGetCanvasSize(mux, &width, &height));
  P(o, width);
  P(o, height);
  memset(&params, 0, sizeof(params));
  P(o, WebPMuxGetAnimationParams(mux, &params));
  P(o, params.bgcolor);
  P(o, params.loop_count);
  for (i = 0; i < max_frames; ++i) {
    WebPMuxError st;
    memset(&info, 0, sizeof(info));
    st = WebPMuxGetFrame(mux, i + 1, &info);
    P(o, st);
    if (st == WEBP_MUX_OK) {
      obs_frameinfo(o, &info);
      WebPDataClear(&info.bitstream);
    } else if (st == WEBP_MUX_NOT_FOUND) {
      break;
    }
  }
  if (size > 20) {
    WebPData custom;
    int ci;
    custom.bytes = d + 4;
    custom.size = size - 4;
    for (ci = 0; ci < 10; ++ci) {
      int k;
      for (k = 0; k < chunk_flags[ci]; ++k) P(o, WebPMuxSetChunk(mux, kFourCCs[ci], &custom, 0));
    }
  }
  WebPDataInit(&assembled);
  P(o, WebPMuxAssemble(mux, &assembled));
  obs_data(o, &assembled);
  WebPDataClear(&assembled);
  for (i = WEBP_CHUNK_VP8X; i <= WEBP_CHUNK_NIL; ++i) {
    int num = 0;
    P(o, WebPMuxNumChunks(mux, (WebPChunkId)i, &num));
    P(o, num);
  }
  WebPMuxDelete(mux);
}

// Mirrors MuxEditApiTest. `ints`: canvas_w, canvas_h, loop_count, x_offset, y_offset, duration, dispose_bg,
// no_blend, use_set_image, copy_data, delete_frame_nth; bgcolor separately.
void fz_c_mux_edit(const uint8_t* d, size_t size, const int32_t* chunk_flags, const int32_t* ints,
                   uint32_t bgcolor, FzObs* o) {
  WebPMux* mux = WebPMuxNew();
  WebPMuxAnimParams params;
  WebPData wd;
  WebPMuxError st;
  const int copy_data = ints[9];
  P(o, mux != NULL);
  if (mux == NULL) return;
  st = WebPMuxSetCanvasSize(mux, ints[0], ints[1]);
  P(o, st);
  if (st != WEBP_MUX_OK) goto End;
  params.bgcolor = bgcolor;
  params.loop_count = ints[2];
  st = WebPMuxSetAnimationParams(mux, &params);
  P(o, st);
  if (st != WEBP_MUX_OK) goto End;
  wd.bytes = d;
  wd.size = size;
  if (ints[8]) {
    st = WebPMuxSetImage(mux, &wd, copy_data);
  } else {
    WebPMuxFrameInfo fi;
    memset(&fi, 0, sizeof(fi));
    fi.bitstream = wd;
    fi.x_offset = ints[3];
    fi.y_offset = ints[4];
    fi.duration = ints[5];
    fi.id = WEBP_CHUNK_ANMF;
    fi.dispose_method = ints[6] ? WEBP_MUX_DISPOSE_BACKGROUND : WEBP_MUX_DISPOSE_NONE;
    fi.blend_method = ints[7] ? WEBP_MUX_NO_BLEND : WEBP_MUX_BLEND;
    st = WebPMuxPushFrame(mux, &fi, copy_data);
  }
  P(o, st);
  if (st != WEBP_MUX_OK) goto End;
  if (size > 20) {
    WebPData custom;
    int ci;
    custom.bytes = d + 4;
    custom.size = size - 4;
    for (ci = 0; ci < 10; ++ci) {
      if (chunk_flags[ci] == 1) {
        st = WebPMuxSetChunk(mux, kFourCCs[ci], &custom, copy_data);
        P(o, st);
        if (st != WEBP_MUX_OK) goto End;
      } else if (chunk_flags[ci] == 2) {
        st = WebPMuxDeleteChunk(mux, kFourCCs[ci]);
        P(o, st);
        if (st != WEBP_MUX_OK) goto End;
      }
    }
  }
  if (ints[10] > 0) {
    st = WebPMuxDeleteFrame(mux, (uint32_t)ints[10]);
    P(o, st);
    if (st != WEBP_MUX_OK) goto End;
  }
  {
    WebPData assembled;
    WebPDemuxer* demux;
    WebPDataInit(&assembled);
    st = WebPMuxAssemble(mux, &assembled);
    P(o, st);
    if (st == WEBP_MUX_OK) {
      obs_data(o, &assembled);
      demux = WebPDemux(&assembled);
      P(o, demux != NULL);
      WebPDemuxDelete(demux);
    }
    WebPDataClear(&assembled);
  }
End:
  WebPMuxDelete(mux);
}

// ---------------------------------------------------------------------------------------------------------
// Pictures (enc_fuzzer, enc_dec_fuzzer, animencoder_fuzzer)

typedef struct FzPicSpec {
  int kind;  // 0: ARGB words, 1: YUV(A) planes, 2: import RGBA bytes
  int use_argb;
  int colorspace;  // WEBP_YUV420 / WEBP_YUV420A (kind 1)
  int w, h;
  const uint32_t* argb;
  const uint8_t *y, *u, *v, *a, *rgba;
} FzPicSpec;

static int fz_make_pic(const FzPicSpec* s, WebPPicture* pic) {
  int x, y;
  if (!WebPPictureInit(pic)) abort();
  pic->use_argb = s->use_argb;
  pic->width = s->w;
  pic->height = s->h;
  if (s->kind == 2) {
    return WebPPictureImportRGBA(pic, s->rgba, s->w * 4);
  }
  pic->colorspace = (WebPEncCSP)s->colorspace;
  if (!WebPPictureAlloc(pic)) return 0;
  if (s->kind == 0) {
    for (y = 0; y < s->h; ++y)
      memcpy(pic->argb + (size_t)y * pic->argb_stride, s->argb + (size_t)y * s->w, (size_t)s->w * 4);
  } else {
    const int uvw = (s->w + 1) / 2, uvh = (s->h + 1) / 2;
    for (y = 0; y < s->h; ++y) memcpy(pic->y + (size_t)y * pic->y_stride, s->y + (size_t)y * s->w, s->w);
    for (y = 0; y < uvh; ++y) {
      memcpy(pic->u + (size_t)y * pic->uv_stride, s->u + (size_t)y * uvw, uvw);
      memcpy(pic->v + (size_t)y * pic->uv_stride, s->v + (size_t)y * uvw, uvw);
    }
    if (s->colorspace & WEBP_CSP_ALPHA_BIT) {
      for (y = 0; y < s->h; ++y) memcpy(pic->a + (size_t)y * pic->a_stride, s->a + (size_t)y * s->w, s->w);
    }
    (void)x;
  }
  return 1;
}

static void fz_make_config(WebPConfig* c, const int32_t* a) {
  memset(c, 0, sizeof(*c));
  c->lossless = a[0];
  { float f; memcpy(&f, &a[1], 4); c->quality = f; }
  c->method = a[2];
  c->image_hint = (WebPImageHint)a[3];
  c->target_size = a[4];
  { float f; memcpy(&f, &a[5], 4); c->target_PSNR = f; }
  c->segments = a[6];
  c->sns_strength = a[7];
  c->filter_strength = a[8];
  c->filter_sharpness = a[9];
  c->filter_type = a[10];
  c->autofilter = a[11];
  c->alpha_compression = a[12];
  c->alpha_filtering = a[13];
  c->alpha_quality = a[14];
  c->pass = a[15];
  c->show_compressed = a[16];
  c->preprocessing = a[17];
  c->partitions = a[18];
  c->partition_limit = a[19];
  c->emulate_jpeg_size = a[20];
  c->thread_level = a[21];
  c->low_memory = a[22];
  c->near_lossless = a[23];
  c->exact = a[24];
  c->use_delta_palette = a[25];
  c->use_sharp_yuv = a[26];
  c->qmin = a[27];
  c->qmax = a[28];
}

// cs: alter_input, crop_or_scale, width_ratio, height_ratio, left_ratio, top_ratio
static int fz_crop_or_scale(WebPPicture* pic, const int32_t* cs) {
  if (cs[0]) {
    if (cs[1]) {
      int cw = pic->width / cs[2], ch = pic->height / cs[3], cl, ct;
      if (cw < 1) cw = 1;
      if (ch < 1) ch = 1;
      cl = (pic->width - cw) / cs[4];
      ct = (pic->height - ch) / cs[5];
      return WebPPictureCrop(pic, cl, ct, cw, ch);
    } else {
      const int sw = 1 + (pic->width * cs[2]) / 8;
      const int sh = 1 + (pic->height * cs[3]) / 8;
      return WebPPictureRescale(pic, sw, sh);
    }
  }
  return 1;
}

static void fz_slow_settings(WebPConfig* config, const WebPPicture* pic) {
  if (pic->width * pic->height > 32 * 32) {
    if (config->lossless) {
      if (config->quality > 99.0f && config->method >= 5) {
        config->quality = 99.0f;
        config->method = 5;
      }
    } else {
      if (config->quality > 99.0f && config->method == 6) config->quality = 99.0f;
    }
    if (config->alpha_quality == 100 && config->method == 6) config->alpha_quality = 99;
  }
}

void fz_c_encode(const FzPicSpec* spec, const int32_t* cfg, const int32_t* cs, FzObs* o) {
  WebPPicture pic;
  WebPConfig config;
  WebPMemoryWriter wr;
  const int ok_pic = fz_make_pic(spec, &pic);
  P(o, ok_pic);
  if (!ok_pic) {
    P(o, pic.error_code);
    WebPPictureFree(&pic);
    return;
  }
  fz_make_config(&config, cfg);
  P(o, WebPValidateConfig(&config));
  {
    const int ok = fz_crop_or_scale(&pic, cs);
    P(o, ok);
    P(o, pic.error_code);
    if (!ok) {
      WebPPictureFree(&pic);
      return;
    }
  }
  P(o, pic.width);
  P(o, pic.height);
  fz_slow_settings(&config, &pic);
  WebPMemoryWriterInit(&wr);
  pic.writer = WebPMemoryWrite;
  pic.custom_ptr = &wr;
  {
    const int ok = WebPEncode(&config, &pic);
    P(o, ok);
    P(o, pic.error_code);
    if (ok) PB(o, wr.mem, wr.size);
  }
  WebPMemoryWriterClear(&wr);
  WebPPictureFree(&pic);
}

// ---------------------------------------------------------------------------------------------------------
// animencoder_fuzzer

typedef struct FzFrame {
  FzPicSpec spec;
  int32_t timestamp;
  int32_t cfg[29];
  int32_t cs[6];
} FzFrame;

void fz_c_animenc(int minimize_size, int kmin, int kmax, int allow_mixed, const FzFrame* frames,
                  int nframes, FzObs* o) {
  WebPAnimEncoder* enc = NULL;
  WebPAnimEncoderOptions ac;
  int width = 0, height = 0, timestamp_ms = 0, i;
  WebPData wd;
  if (!WebPAnimEncoderOptionsInit(&ac)) abort();
  ac.minimize_size = minimize_size;
  ac.kmin = kmin;
  ac.kmax = kmax;
  ac.allow_mixed = allow_mixed;
  ac.verbose = 0;
  for (i = 0; i < nframes; ++i) {
    const FzFrame* f = &frames[i];
    WebPPicture pic;
    WebPConfig config;
    if (!fz_make_pic(&f->spec, &pic)) {
      P(o, -1);
      P(o, pic.error_code);
      WebPPictureFree(&pic);
      goto End;
    }
    if (enc == NULL) {
      const int ok = fz_crop_or_scale(&pic, f->cs);
      P(o, ok);
      P(o, pic.error_code);
      if (!ok) {
        WebPPictureFree(&pic);
        goto End;
      }
    } else {
      const int ok = WebPPictureRescale(&pic, width, height);
      P(o, ok);
      P(o, pic.error_code);
      if (!ok) {
        WebPPictureFree(&pic);
        goto End;
      }
    }
    if (enc == NULL) {
      width = pic.width;
      height = pic.height;
      enc = WebPAnimEncoderNew(width, height, &ac);
      P(o, enc != NULL);
      if (enc == NULL) {
        WebPPictureFree(&pic);
        goto End;
      }
    }
    fz_make_config(&config, f->cfg);
    if (pic.width * pic.height > 32 * 32) {
      config.method = config.method > 4 ? 4 : config.method;
      config.quality = config.quality > 99.0f ? 99.0f : config.quality;
      config.alpha_quality = config.alpha_quality > 99 ? 99 : config.alpha_quality;
    }
    {
      const int ok = WebPAnimEncoderAdd(enc, &pic, timestamp_ms, &config);
      P(o, ok);
      P(o, pic.error_code);
      WebPPictureFree(&pic);
      if (!ok) goto End;
    }
    timestamp_ms += f->timestamp;
  }
  {
    const int ok = WebPAnimEncoderAdd(enc, NULL, timestamp_ms, NULL);
    P(o, ok);
    if (!ok) goto End;
  }
  WebPDataInit(&wd);
  {
    const int ok = WebPAnimEncoderAssemble(enc, &wd);
    P(o, ok);
    if (ok) PB(o, wd.bytes, wd.size);
  }
  WebPDataClear(&wd);
End:
  if (enc != NULL) {
    const char* e = WebPAnimEncoderGetError(enc);
    PB(o, (const uint8_t*)e, strlen(e));
    WebPAnimEncoderDelete(enc);
  }
}

// ---------------------------------------------------------------------------------------------------------
// Extra checks from enc_fuzzer / advanced_api_fuzzer

void fz_c_plane_dist(const uint8_t* src, size_t src_stride, const uint8_t* ref, size_t ref_stride,
                     int width, int height, size_t x_step, int type, FzObs* o) {
  float dist = 0.f, res = 0.f;
  const int ok = WebPPlaneDistortion(src, src_stride, ref, ref_stride, width, height, x_step, type, &dist,
                                     &res);
  uint32_t a, b;
  P(o, ok);
  memcpy(&a, &dist, 4);
  memcpy(&b, &res, 4);
  P(o, a);
  P(o, b);
}

void fz_c_has_transparency(const FzPicSpec* spec, int abs_stride, int negative, FzObs* o) {
  // `spec->argb` / `spec->a` hold `total` elements with row pitch abs_stride (as in upstream's test).
  WebPPicture pic;
  if (!WebPPictureInit(&pic)) abort();
  pic.use_argb = spec->use_argb;
  pic.width = spec->w;
  pic.height = spec->h;
  if (spec->use_argb) {
    pic.argb = (uint32_t*)spec->argb + (negative ? (size_t)(spec->h - 1) * abs_stride : 0);
    pic.argb_stride = negative ? -abs_stride : abs_stride;
  } else {
    pic.a = (uint8_t*)spec->a + (negative ? (size_t)(spec->h - 1) * abs_stride : 0);
    pic.a_stride = negative ? -abs_stride : abs_stride;
  }
  P(o, WebPPictureHasTransparency(&pic));
  P(o, pic.error_code);
}

void fz_c_scaled_dims(int sw, int sh, int iw, int ih, FzObs* o) {
  int w = iw, h = ih;
  const int ok = WebPRescalerGetScaledDimensions(sw, sh, &w, &h);
  P(o, ok);
  P(o, w);
  P(o, h);
}

void fz_c_rescale(int src_w, int src_h, int dst_w, int dst_h, int nch, const uint8_t* src_row, FzObs* o) {
  const uint64_t work_size = WebPRescalerWorkSize(src_w, src_h, dst_w, dst_h, nch);
  const size_t nwork = (size_t)((work_size + sizeof(rescaler_accum_t) - 1) / sizeof(rescaler_accum_t));
  rescaler_accum_t* work = (rescaler_accum_t*)calloc(nwork + 1, sizeof(rescaler_accum_t));
  uint8_t* dst = (uint8_t*)calloc((size_t)dst_w * dst_h * nch + 1, 1);
  WebPRescaler r;
  int y = 0;
  if (!WebPRescalerInit(&r, src_w, src_h, dst, dst_w, dst_h, dst_w * nch, nch, (rescaler_t*)work)) {
    P(o, 0);
    free(work);
    free(dst);
    return;
  }
  P(o, 1);
  P(o, r.y_expand && r.fy_scale == 0);
  while (y < src_h) {
    y += WebPRescalerImport(&r, src_h - y, src_row, 0);
    WebPRescalerExport(&r);
  }
  P(o, WebPRescalerInputDone(&r));
  P(o, WebPRescalerOutputDone(&r));
  PB(o, dst, (size_t)dst_w * dst_h * nch);
  free(work);
  free(dst);
}

// ---------------------------------------------------------------------------------------------------------
// sharpyuv_fuzzer

static SharpYuvConversionMatrix fz_get_matrix(int matrix_type, int yuv_bit_depth) {
  SharpYuvColorSpace cs = {0.2990f, 0.1140f, yuv_bit_depth, kSharpYuvRangeLimited};
  SharpYuvConversionMatrix m;
  if (yuv_bit_depth == 8) {
    const SharpYuvConversionMatrix* const mm = SharpYuvGetConversionMatrix((SharpYuvMatrixType)matrix_type);
    if (mm != NULL) return *mm;
  }
  switch (matrix_type) {
    case kSharpYuvMatrixRec601Full:
      cs.range = kSharpYuvRangeFull;
      break;
    case kSharpYuvMatrixRec709Limited:
      cs.kr = 0.2126f;
      cs.kb = 0.0722f;
      break;
    case kSharpYuvMatrixRec709Full:
      cs.kr = 0.2126f;
      cs.kb = 0.0722f;
      cs.range = kSharpYuvRangeFull;
      break;
    default:
      break;
  }
  SharpYuvComputeConversionMatrix(&cs, &m);
  return m;
}

void fz_c_sharpyuv(int w, int h, int rgb_bd, int yuv_bd, const uint16_t* r, const uint16_t* g,
                   const uint16_t* b, int matrix_type, int transfer_type, FzObs* o) {
  const size_t np = (size_t)w * h;
  const int yuv_bytes = yuv_bd > 8 ? 2 : 1;
  const int y_stride = w * yuv_bytes, uv_stride = ((w + 1) / 2) * yuv_bytes;
  const size_t ysz = (size_t)y_stride * h, uvsz = (size_t)uv_stride * ((h + 1) / 2);
  uint8_t* y = (uint8_t*)calloc(ysz + 1, 1);
  uint8_t* u = (uint8_t*)calloc(uvsz + 1, 1);
  uint8_t* v = (uint8_t*)calloc(uvsz + 1, 1);
  const SharpYuvConversionMatrix m = fz_get_matrix(matrix_type, yuv_bd);
  SharpYuvOptions opt;
  int ok;
  size_t i;
  if (!SharpYuvOptionsInit(&m, &opt)) abort();
  opt.transfer_type = (SharpYuvTransferFunctionType)transfer_type;
  if (rgb_bd == 8) {
    uint8_t* r8 = (uint8_t*)malloc(np), *g8 = (uint8_t*)malloc(np), *b8 = (uint8_t*)malloc(np);
    for (i = 0; i < np; ++i) {
      r8[i] = (uint8_t)r[i];
      g8[i] = (uint8_t)g[i];
      b8[i] = (uint8_t)b[i];
    }
    ok = SharpYuvConvertWithOptions(r8, g8, b8, 1, w, rgb_bd, y, y_stride, u, uv_stride, v, uv_stride,
                                    yuv_bd, w, h, &opt);
    free(r8);
    free(g8);
    free(b8);
  } else {
    ok = SharpYuvConvertWithOptions(r, g, b, 2, w * 2, rgb_bd, y, y_stride, u, uv_stride, v, uv_stride,
                                    yuv_bd, w, h, &opt);
  }
  P(o, ok);
  if (ok) {
    PB(o, y, ysz);
    PB(o, u, uvsz);
    PB(o, v, uvsz);
  }
  free(y);
  free(u);
  free(v);
}

// ---------------------------------------------------------------------------------------------------------
// huffman_fuzzer

void fz_c_huffman(const uint8_t* data, size_t size, FzObs* o) {
  HuffmanTables tables;
  HTreeGroup* groups = NULL;
  int ok = 0, color_cache_bits, num_groups;
  VP8LDecoder* dec;
  VP8LBitReader* br;
  memset(&tables, 0, sizeof(tables));
  if (size * sizeof(*data) < 4 + 16) {
    P(o, -1);
    return;
  }
  dec = VP8LNew();
  if (dec == NULL) {
    P(o, -2);
    return;
  }
  br = &dec->br;
  VP8LInitBitReader(br, data, size);
  color_cache_bits = VP8LReadBits(br, 4);
  if (color_cache_bits < 1 || color_cache_bits > MAX_CACHE_BITS) {
    P(o, -3);
    goto End;
  }
  num_groups = VP8LReadBits(br, 16);
  if (num_groups == 0) {
    P(o, -4);
    goto End;
  }
  ok = ReadHuffmanCodesHelper(color_cache_bits, num_groups, num_groups, NULL, dec, &tables, &groups);
  P(o, ok);
  P(o, dec->status);
  P(o, br->eos);
  if (ok) {
    const HuffmanTablesSegment* seg;
    int i, j;
    P(o, num_groups);
    for (seg = &tables.root; seg != NULL; seg = seg->next) {
      // Only the number of entries in use is compared per segment: entries the builder never writes are
      // uninitialised memory in the original. The entries a decoder can reach are hashed per tree below.
      P(o, (int64_t)(seg->curr_table - seg->start));
    }
    for (i = 0; i < num_groups; ++i) {
      const HTreeGroup* g = &groups[i];
      uint64_t h = 0xcbf29ce484222325ull;
      P(o, g->is_trivial_literal);
      P(o, g->literal_arb);
      P(o, g->is_trivial_code);
      P(o, g->is_trivial_alpha);
      P(o, g->packed_table != NULL);
      for (j = 0; j < HUFFMAN_CODES_PER_META_CODE; ++j) {
        // position of each tree inside the first segment (offset) is part of the layout
        const HuffmanCode* t = g->htrees[j];
        const HuffmanTablesSegment* s2;
        int64_t off = -1, base = 0;
        for (s2 = &tables.root; s2 != NULL; s2 = s2->next) {
          if (t >= s2->start && t < s2->start + s2->size) {
            off = base + (t - s2->start);
            break;
          }
          base += s2->size;
        }
        h = (h ^ (uint64_t)off) * 0x100000001b3ull;
        h = (h ^ t->bits) * 0x100000001b3ull;
        h = (h ^ t->value) * 0x100000001b3ull;
        {
          // every entry reachable from the root table: the root entries and the second-level tables
          int k;
          for (k = 0; k < (1 << HUFFMAN_TABLE_BITS); ++k) {
            const HuffmanCode* e = t + k;
            h = (h ^ e->bits) * 0x100000001b3ull;
            h = (h ^ e->value) * 0x100000001b3ull;
            if (e->bits > HUFFMAN_TABLE_BITS) {
              const HuffmanCode* sub = e + e->value;
              int m;
              for (m = 0; m < (1 << (e->bits - HUFFMAN_TABLE_BITS)); ++m) {
                h = (h ^ sub[m].bits) * 0x100000001b3ull;
                h = (h ^ sub[m].value) * 0x100000001b3ull;
              }
            }
          }
        }
      }
      P(o, (int64_t)h);
      if (g->packed_table != NULL) {
        uint64_t hp = 0xcbf29ce484222325ull;
        for (j = 0; j < HUFFMAN_PACKED_TABLE_SIZE; ++j) {
          hp = (hp ^ (uint64_t)g->packed_table[j].bits) * 0x100000001b3ull;
          hp = (hp ^ g->packed_table[j].value) * 0x100000001b3ull;
        }
        P(o, (int64_t)hp);
      }
    }
  }
End:
  VP8LHtreeGroupsFree(groups);
  VP8LHuffmanTablesDeallocate(&tables);
  VP8LDelete(dec);
}

// Debug aid: the entries (bits << 16 | value) of the first Huffman table segment after ReadHuffmanCodesHelper.
size_t fz_c_huffman_dump(const uint8_t* data, size_t size, uint32_t* out, size_t cap) {
  HuffmanTables tables;
  HTreeGroup* groups = NULL;
  size_t n = 0;
  int color_cache_bits, num_groups;
  VP8LDecoder* dec;
  VP8LBitReader* br;
  memset(&tables, 0, sizeof(tables));
  if (size < 3) return 0;
  dec = VP8LNew();
  br = &dec->br;
  VP8LInitBitReader(br, data, size);
  color_cache_bits = VP8LReadBits(br, 4);
  num_groups = VP8LReadBits(br, 16);
  if (color_cache_bits >= 1 && color_cache_bits <= MAX_CACHE_BITS && num_groups != 0 &&
      ReadHuffmanCodesHelper(color_cache_bits, num_groups, num_groups, NULL, dec, &tables, &groups)) {
    const HuffmanCode* c;
    for (c = tables.root.start; c < tables.root.curr_table && n < cap; ++c) {
      out[n++] = ((uint32_t)c->bits << 16) | c->value;
    }
  }
  VP8LHtreeGroupsFree(groups);
  VP8LHuffmanTablesDeallocate(&tables);
  VP8LDelete(dec);
  return n;
}
