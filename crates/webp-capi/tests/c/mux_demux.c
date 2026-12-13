// mux_demux.c: C test program exercising the libwebp C ABI (headers from the original libwebp); output is compared between libs.
// Uses the ORIGINAL libwebp headers; BSD-3-Clause (libwebp).
#include "common.h"
#include "webp/decode.h"
#include "webp/demux.h"
#include "webp/mux.h"

static uint64_t hash_data(const WebPData* d) { return d->bytes ? fnv(d->bytes, d->size, FNV0) : 0; }
static void pr_err(const char* what, WebPMuxError e) { printf("%s -> %d\n", what, (int)e); }

static void dump_demux(const char* tag, const uint8_t* bytes, size_t size, int partial) {
  WebPData d;
  WebPDemuxState st = (WebPDemuxState)99;
  WebPDemuxer* dmux;
  WebPIterator it;
  WebPChunkIterator ci;
  static const char* kFourcc[] = {"ICCP", "EXIF", "XMP ", "ZZZZ"};
  size_t k;
  d.bytes = bytes; d.size = size;
  dmux = WebPDemuxInternal(&d, partial, &st, WEBP_DEMUX_ABI_VERSION);
  printf("%s demux=%s state=%d\n", tag, dmux ? "ok" : "null", (int)st);
  if (dmux == NULL) return;
  printf("  flags=%x w=%u h=%u loop=%u bg=%08x frames=%u\n", WebPDemuxGetI(dmux, WEBP_FF_FORMAT_FLAGS),
         WebPDemuxGetI(dmux, WEBP_FF_CANVAS_WIDTH), WebPDemuxGetI(dmux, WEBP_FF_CANVAS_HEIGHT),
         WebPDemuxGetI(dmux, WEBP_FF_LOOP_COUNT), WebPDemuxGetI(dmux, WEBP_FF_BACKGROUND_COLOR),
         WebPDemuxGetI(dmux, WEBP_FF_FRAME_COUNT));
  if (WebPDemuxGetFrame(dmux, 1, &it)) {
    do {
      WebPData frag = it.fragment;
      printf("  frame %d/%d off=%d,%d %dx%d dur=%d disp=%d blend=%d alpha=%d complete=%d frag=%zu hash=%016llx\n",
             it.frame_num, it.num_frames, it.x_offset, it.y_offset, it.width, it.height, it.duration,
             (int)it.dispose_method, (int)it.blend_method, it.has_alpha, it.complete, frag.size,
             (unsigned long long)hash_data(&frag));
    } while (WebPDemuxNextFrame(&it));
    printf("  prev-from-last=%d", WebPDemuxPrevFrame(&it));
    printf(" frame=%d\n", it.frame_num);
    WebPDemuxReleaseIterator(&it);
  }
  printf("  last-frame=%d no-frame=%d frame0=%d\n", WebPDemuxGetFrame(dmux, 0, &it), WebPDemuxGetFrame(dmux, 99, &it),
         WebPDemuxGetFrame(dmux, -1, &it));
  for (k = 0; k < sizeof(kFourcc) / sizeof(kFourcc[0]); ++k) {
    if (WebPDemuxGetChunk(dmux, kFourcc[k], 1, &ci)) {
      do {
        printf("  chunk %s %d/%d size=%zu hash=%016llx\n", kFourcc[k], ci.chunk_num, ci.num_chunks, ci.chunk.size,
               (unsigned long long)hash_data(&ci.chunk));
      } while (WebPDemuxNextChunk(&ci));
      printf("  prev=%d\n", WebPDemuxPrevChunk(&ci));
      WebPDemuxReleaseChunkIterator(&ci);
    } else {
      printf("  chunk %s none\n", kFourcc[k]);
    }
  }
  printf("  chunk-last=%d\n", WebPDemuxGetChunk(dmux, "EXIF", 0, &ci));
  WebPDemuxDelete(dmux);
}

static void anim_decode(const char* tag, const uint8_t* bytes, size_t size, WEBP_CSP_MODE mode) {
  WebPData d;
  WebPAnimDecoderOptions o;
  WebPAnimDecoder* dec;
  WebPAnimInfo info;
  d.bytes = bytes; d.size = size;
  printf("%s anim mode=%d: abi-bad=%d ", tag, (int)mode, WebPAnimDecoderOptionsInitInternal(&o, 0x0310));
  if (!WebPAnimDecoderOptionsInit(&o)) { printf("opts-fail\n"); return; }
  o.color_mode = mode;
  dec = WebPAnimDecoderNew(&d, &o);
  if (dec == NULL) { printf("null\n"); return; }
  memset(&info, 0, sizeof(info));
  printf("info=%d %ux%u loop=%u bg=%08x frames=%u\n", WebPAnimDecoderGetInfo(dec, &info), info.canvas_width,
         info.canvas_height, info.loop_count, info.bgcolor, info.frame_count);
  {
    int pass;
    for (pass = 0; pass < 2; ++pass) {
      while (WebPAnimDecoderHasMoreFrames(dec)) {
        uint8_t* buf = NULL;
        int ts = -1;
        int ok = WebPAnimDecoderGetNext(dec, &buf, &ts);
        printf("  pass%d next ok=%d ts=%d hash=%016llx\n", pass, ok, ts,
               ok ? (unsigned long long)fnv(buf, (size_t)info.canvas_width * info.canvas_height * 4, FNV0) : 0ULL);
      }
      printf("  more=%d\n", WebPAnimDecoderHasMoreFrames(dec));
      WebPAnimDecoderReset(dec);
    }
  }
  {
    const WebPDemuxer* dm = WebPAnimDecoderGetDemuxer(dec);
    printf("  demuxer frames=%u\n", WebPDemuxGetI(dm, WEBP_FF_FRAME_COUNT));
  }
  WebPAnimDecoderDelete(dec);
}

int main(int argc, char** argv) {
  int i, nframes = argc - 1;
  WebPMux* mux;
  WebPData assembled, chunk, img;
  WebPMuxAnimParams params;
  WebPMuxFrameInfo fi;
  uint32_t flags = 0;
  int w, h, num;
  uint8_t** files;
  size_t* sizes;
  WebPMuxError e;
  if (argc < 2) return 2;
  files = (uint8_t**)malloc(sizeof(*files) * nframes);
  sizes = (size_t*)malloc(sizeof(*sizes) * nframes);
  for (i = 0; i < nframes; ++i) files[i] = read_file(argv[i + 1], &sizes[i]);
  printf("mux version %x demux version %x abi %x/%x\n", WebPGetMuxVersion(), WebPGetDemuxVersion(),
         WEBP_MUX_ABI_VERSION, WEBP_DEMUX_ABI_VERSION);
  printf("new abi-bad=%p\n", (void*)WebPNewInternal(0x0210));

  /* ---- still image with metadata ---- */
  mux = WebPMuxNew();
  img.bytes = files[0]; img.size = sizes[0];
  pr_err("set-image", WebPMuxSetImage(mux, &img, 1));
  chunk.bytes = (const uint8_t*)"ICCP-PROFILE-DATA"; chunk.size = 17;
  pr_err("set-iccp", WebPMuxSetChunk(mux, "ICCP", &chunk, 1));
  chunk.bytes = (const uint8_t*)"Exif\0\0MM-data"; chunk.size = 13;
  pr_err("set-exif", WebPMuxSetChunk(mux, "EXIF", &chunk, 1));
  chunk.bytes = (const uint8_t*)"<xmp>hello</xmp>"; chunk.size = 16;
  pr_err("set-xmp", WebPMuxSetChunk(mux, "XMP ", &chunk, 0));
  chunk.bytes = (const uint8_t*)"custom!"; chunk.size = 7;
  pr_err("set-unknown", WebPMuxSetChunk(mux, "ABCD", &chunk, 1));
  pr_err("set-unknown2", WebPMuxSetChunk(mux, "ABCD", &chunk, 1));
  chunk.bytes = NULL; chunk.size = 0;
  pr_err("set-null", WebPMuxSetChunk(mux, "ZZZZ", &chunk, 1));
  pr_err("set-null-mux", WebPMuxSetChunk(NULL, "ZZZZ", &chunk, 1));
  pr_err("get-features", WebPMuxGetFeatures(mux, &flags));
  printf("  flags=%x\n", flags);
  pr_err("canvas", WebPMuxGetCanvasSize(mux, &w, &h));
  printf("  canvas %dx%d\n", w, h);
  for (i = 0; i < 4; ++i) {
    static const char* kF[] = {"ICCP", "EXIF", "XMP ", "ABCD"};
    e = WebPMuxGetChunk(mux, kF[i], &chunk);
    printf("get %s -> %d size=%zu hash=%016llx\n", kF[i], (int)e, chunk.size, (unsigned long long)hash_data(&chunk));
  }
  pr_err("get-missing", WebPMuxGetChunk(mux, "NOPE", &chunk));
  pr_err("get-image-fourcc", WebPMuxGetChunk(mux, "VP8 ", &chunk));
  pr_err("num-chunks-exif", WebPMuxNumChunks(mux, WEBP_CHUNK_EXIF, &num));
  printf("  num=%d\n", num);
  pr_err("num-chunks-image", WebPMuxNumChunks(mux, WEBP_CHUNK_IMAGE, &num));
  printf("  num=%d\n", num);
  pr_err("get-frame1", WebPMuxGetFrame(mux, 1, &fi));
  printf("  frame id=%d size=%zu hash=%016llx\n", (int)fi.id, fi.bitstream.size, (unsigned long long)hash_data(&fi.bitstream));
  pr_err("get-frame9", WebPMuxGetFrame(mux, 9, &fi));
  pr_err("delete-exif", WebPMuxDeleteChunk(mux, "EXIF"));
  pr_err("delete-exif-again", WebPMuxDeleteChunk(mux, "EXIF"));
  e = WebPMuxAssemble(mux, &assembled);
  printf("assemble -> %d size=%zu hash=%016llx\n", (int)e, assembled.size, (unsigned long long)hash_data(&assembled));
  if (e == WEBP_MUX_OK) {
    WebPMux* m2 = WebPMuxCreate(&assembled, 1);
    printf("recreate=%s\n", m2 ? "ok" : "null");
    if (m2) {
      e = WebPMuxGetChunk(m2, "ICCP", &chunk);
      printf("  iccp -> %d hash=%016llx\n", (int)e, (unsigned long long)hash_data(&chunk));
      WebPMuxDelete(m2);
    }
    dump_demux("still", assembled.bytes, assembled.size, 0);
    WebPDataClear(&assembled);
  }
  WebPMuxDelete(mux);

  /* ---- animation from every input as a frame ---- */
  mux = WebPMuxNew();
  for (i = 0; i < nframes; ++i) {
    memset(&fi, 0, sizeof(fi));
    fi.bitstream.bytes = files[i]; fi.bitstream.size = sizes[i];
    fi.x_offset = (i * 2) & ~1; fi.y_offset = 0; fi.duration = 40 + 10 * i;
    fi.id = WEBP_CHUNK_ANMF;
    fi.dispose_method = (i & 1) ? WEBP_MUX_DISPOSE_BACKGROUND : WEBP_MUX_DISPOSE_NONE;
    fi.blend_method = (i & 2) ? WEBP_MUX_NO_BLEND : WEBP_MUX_BLEND;
    e = WebPMuxPushFrame(mux, &fi, 1);
    printf("push %d -> %d\n", i, (int)e);
  }
  params.bgcolor = 0xff102030u; params.loop_count = 3;
  pr_err("set-anim", WebPMuxSetAnimationParams(mux, &params));
  pr_err("set-canvas-bad", WebPMuxSetCanvasSize(mux, 0, 5));
  {
    int cw = 0, ch = 0;
    for (i = 0; i < nframes; ++i) {
      int fw, fh;
      if (WebPGetInfo(files[i], sizes[i], &fw, &fh)) { if (fw + 2 * i > cw) cw = fw + 2 * i; if (fh > ch) ch = fh; }
    }
    pr_err("set-canvas", WebPMuxSetCanvasSize(mux, cw, ch));
  }
  memset(&params, 0, sizeof(params));
  pr_err("get-anim", WebPMuxGetAnimationParams(mux, &params));
  printf("  anim bg=%08x loop=%d\n", params.bgcolor, params.loop_count);
  pr_err("get-features", WebPMuxGetFeatures(mux, &flags));
  printf("  flags=%x\n", flags);
  pr_err("num-frames", WebPMuxNumChunks(mux, WEBP_CHUNK_ANMF, &num));
  printf("  num=%d\n", num);
  for (i = 1; i <= nframes + 1; ++i) {
    e = WebPMuxGetFrame(mux, (uint32_t)i, &fi);
    printf("get-frame %d -> %d", i, (int)e);
    if (e == WEBP_MUX_OK)
      printf(" id=%d off=%d,%d dur=%d disp=%d blend=%d size=%zu hash=%016llx", (int)fi.id, fi.x_offset, fi.y_offset,
             fi.duration, (int)fi.dispose_method, (int)fi.blend_method, fi.bitstream.size,
             (unsigned long long)hash_data(&fi.bitstream));
    printf("\n");
  }
  chunk.bytes = (const uint8_t*)"<anim-xmp/>"; chunk.size = 11;
  pr_err("set-xmp", WebPMuxSetChunk(mux, "XMP ", &chunk, 1));
  e = WebPMuxAssemble(mux, &assembled);
  printf("assemble-anim -> %d size=%zu hash=%016llx\n", (int)e, assembled.size, (unsigned long long)hash_data(&assembled));
  if (e == WEBP_MUX_OK) {
    int d;
    dump_demux("anim", assembled.bytes, assembled.size, 0);
    dump_demux("anim-partial", assembled.bytes, assembled.size / 2, 1);
    dump_demux("anim-truncated-strict", assembled.bytes, assembled.size / 2, 0);
    anim_decode("anim", assembled.bytes, assembled.size, MODE_RGBA);
    anim_decode("anim", assembled.bytes, assembled.size, MODE_BGRA);
    anim_decode("anim", assembled.bytes, assembled.size, MODE_rgbA);
    anim_decode("anim", assembled.bytes, assembled.size, MODE_RGB);
    for (d = 0; d < 2; ++d) {
      WebPMux* m2 = WebPMuxCreate(&assembled, d);
      printf("recreate copy=%d -> %s\n", d, m2 ? "ok" : "null");
      if (m2) {
        pr_err("delete-frame-1", WebPMuxDeleteFrame(m2, 1));
        pr_err("delete-frame-99", WebPMuxDeleteFrame(m2, 99));
        {
          WebPData a2;
          e = WebPMuxAssemble(m2, &a2);
          printf("  reassemble -> %d size=%zu hash=%016llx\n", (int)e, a2.size, (unsigned long long)hash_data(&a2));
          WebPDataClear(&a2);
        }
        WebPMuxDelete(m2);
      }
    }
    WebPDataClear(&assembled);
  }
  WebPMuxDelete(mux);
  /* a mux built from garbage */
  chunk.bytes = (const uint8_t*)"not a webp file at all"; chunk.size = 22;
  printf("create-garbage=%p\n", (void*)WebPMuxCreate(&chunk, 1));
  img.bytes = files[0]; img.size = sizes[0] / 2;
  {
    WebPMux* m = WebPMuxCreate(&img, 1);
    printf("create-truncated=%s\n", m ? "ok" : "null");
    WebPMuxDelete(m);
  }
  for (i = 0; i < nframes; ++i) free(files[i]);
  free(files); free(sizes);
  return 0;
}
