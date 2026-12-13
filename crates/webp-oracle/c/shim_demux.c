// Flat shim over the ORIGINAL libwebp demux API: serialises demuxer state, frames and chunks to an int32 array.
#include <stdint.h>
#include <stddef.h>
#include <string.h>
#include "src/webp/demux.h"

typedef struct { int32_t* out; size_t cap; size_t n; int overflow; } Sink;
static void push(Sink* s, int32_t v) {
  if (s->n < s->cap) s->out[s->n] = v; else s->overflow = 1;
  s->n++;
}

static void push_frame(Sink* s, const WebPIterator* it, const uint8_t* base) {
  push(s, it->frame_num); push(s, it->num_frames);
  push(s, it->x_offset); push(s, it->y_offset);
  push(s, it->width); push(s, it->height);
  push(s, it->duration); push(s, (int32_t)it->dispose_method);
  push(s, it->complete); push(s, it->has_alpha); push(s, (int32_t)it->blend_method);
  push(s, (int32_t)(it->fragment.bytes - base)); push(s, (int32_t)it->fragment.size);
}

static void push_chunk(Sink* s, const WebPChunkIterator* it, const uint8_t* base) {
  push(s, it->chunk_num); push(s, it->num_chunks);
  push(s, (int32_t)(it->chunk.bytes - base)); push(s, (int32_t)it->chunk.size);
}

static const char* const kFourCCs[] = {"ICCP", "EXIF", "XMP ", "ANIM", "ALPH", "VP8 ", "VP8L", "FOOO", "BARR"};

int shim_demux_version(void) { return WebPGetDemuxVersion(); }

// Returns number of int32 values produced (may exceed cap: then output is truncated), -1 on bad args.
long shim_demux_dump(const uint8_t* data, size_t size, int partial, int32_t* out, size_t cap) {
  Sink s = {out, cap, 0, 0};
  WebPData wd;
  WebPDemuxState state = (WebPDemuxState)-77;
  WebPDemuxer* dmux;
  size_t i, k;
  int nframes;
  wd.bytes = data; wd.size = size;
  dmux = WebPDemuxInternal(&wd, partial, &state, WEBP_DEMUX_ABI_VERSION);
  push(&s, dmux != NULL);
  push(&s, (int32_t)state);
  if (dmux == NULL) return (long)s.n;
  push(&s, (int32_t)WebPDemuxGetI(dmux, WEBP_FF_FORMAT_FLAGS));
  push(&s, (int32_t)WebPDemuxGetI(dmux, WEBP_FF_CANVAS_WIDTH));
  push(&s, (int32_t)WebPDemuxGetI(dmux, WEBP_FF_CANVAS_HEIGHT));
  push(&s, (int32_t)WebPDemuxGetI(dmux, WEBP_FF_LOOP_COUNT));
  push(&s, (int32_t)WebPDemuxGetI(dmux, WEBP_FF_BACKGROUND_COLOR));
  nframes = (int)WebPDemuxGetI(dmux, WEBP_FF_FRAME_COUNT);
  push(&s, nframes);
  {
    WebPIterator it;
    int ok = WebPDemuxGetFrame(dmux, 1, &it);
    push(&s, ok);
    while (ok) {
      push_frame(&s, &it, data);
      ok = WebPDemuxNextFrame(&it);
      push(&s, ok);
    }
    WebPDemuxReleaseIterator(&it);
    // random access, including out-of-range numbers, then Next/Prev from the resulting state.
    for (i = 0; i <= (size_t)nframes + 2; ++i) {
      int n = (int)i - 1;
      ok = WebPDemuxGetFrame(dmux, n, &it);
      push(&s, ok);
      if (ok) push_frame(&s, &it, data);
      if (i == (size_t)nframes + 2 || i == 0) {
        int a = WebPDemuxNextFrame(&it); push(&s, a);
        if (a) push_frame(&s, &it, data);
        a = WebPDemuxPrevFrame(&it); push(&s, a);
        if (a) push_frame(&s, &it, data);
      }
      WebPDemuxReleaseIterator(&it);
    }
    ok = WebPDemuxGetFrame(dmux, 0, &it);
    push(&s, ok);
    while (ok) {
      push_frame(&s, &it, data);
      ok = WebPDemuxPrevFrame(&it);
      push(&s, ok);
    }
    WebPDemuxReleaseIterator(&it);
  }
  for (k = 0; k < sizeof(kFourCCs) / sizeof(kFourCCs[0]); ++k) {
    WebPChunkIterator ci;
    int ok, n;
    for (n = -1; n <= 4; ++n) {
      ok = WebPDemuxGetChunk(dmux, kFourCCs[k], n, &ci);
      push(&s, ok);
      if (ok) {
        push_chunk(&s, &ci, data);
        ok = WebPDemuxNextChunk(&ci); push(&s, ok);
        if (ok) push_chunk(&s, &ci, data);
        ok = WebPDemuxPrevChunk(&ci); push(&s, ok);
        if (ok) push_chunk(&s, &ci, data);
      }
      WebPDemuxReleaseChunkIterator(&ci);
    }
    ok = WebPDemuxGetChunk(dmux, kFourCCs[k], 1, &ci);
    while (ok) {
      push_chunk(&s, &ci, data);
      ok = WebPDemuxNextChunk(&ci);
      push(&s, ok);
    }
    WebPDemuxReleaseChunkIterator(&ci);
  }
  WebPDemuxDelete(dmux);
  return s.overflow ? -(long)s.n : (long)s.n;
}
