// anim_enc.c: C test program exercising the libwebp C ABI (headers from the original libwebp); output is compared between libs.
// Uses the ORIGINAL libwebp headers; BSD-3-Clause (libwebp).
#include "common.h"
#include "webp/decode.h"
#include "webp/encode.h"
#include "webp/demux.h"
#include "webp/mux.h"

static void tweak(uint8_t* rgba, int w, int h, int frame) {
  int x, y;
  for (y = 0; y < h; ++y)
    for (x = 0; x < w; ++x) {
      uint8_t* p = rgba + ((size_t)y * w + x) * 4;
      if (((x - frame * 3) % 17 + 17) % 17 < 4 && (y % 11) < 5) { p[0] ^= 0x40; p[1] += 20; p[3] = 255; }
      if (frame % 3 == 2 && x < w / 3 && y < h / 3) p[3] = 0;
    }
}

static void run(const char* tag, const WebPAnimEncoderOptions* opt, int lossless, int quality, const uint8_t* base,
                int w, int h, int nframes, int bad_size) {
  WebPAnimEncoder* enc = WebPAnimEncoderNew(w, h, opt);
  WebPConfig config;
  WebPData out;
  int i, ok = 1;
  uint8_t* px = (uint8_t*)malloc((size_t)w * h * 4);
  printf("%s: enc=%s\n", tag, enc ? "ok" : "null");
  if (enc == NULL) { free(px); return; }
  WebPConfigInit(&config);
  config.lossless = lossless;
  config.quality = (float)quality;
  config.method = 2;
  for (i = 0; i < nframes; ++i) {
    WebPPicture pic;
    memcpy(px, base, (size_t)w * h * 4);
    tweak(px, w, h, i);
    WebPPictureInit(&pic);
    pic.width = (bad_size && i == 2) ? w - 1 : w;
    pic.height = h;
    pic.use_argb = 1;
    if (!WebPPictureImportRGBA(&pic, px, w * 4)) { printf(" import fail\n"); ok = 0; break; }
    ok = WebPAnimEncoderAdd(enc, &pic, i * 60, &config);
    printf(" add %d -> %d err=%d msg='%s'\n", i, ok, (int)pic.error_code, WebPAnimEncoderGetError(enc));
    WebPPictureFree(&pic);
    if (!ok) break;
  }
  if (ok) {
    printf(" final add -> %d\n", WebPAnimEncoderAdd(enc, NULL, nframes * 60, NULL));
    {
      WebPData x;
      uint32_t flags = 0;
      static const char kXmp[] = "<x/>";
      x.bytes = (const uint8_t*)kXmp; x.size = 4;
      printf(" set-chunk=%d", (int)WebPAnimEncoderSetChunk(enc, "XMP ", &x, 1));
      printf(" get-chunk=%d", (int)WebPAnimEncoderGetChunk(enc, "XMP ", &x));
      printf(" size=%zu", x.size);
      printf(" delete-missing=%d", (int)WebPAnimEncoderDeleteChunk(enc, "EXIF"));
      printf(" flags=%u\n", flags);
    }
    ok = WebPAnimEncoderAssemble(enc, &out);
    printf(" assemble -> %d size=%zu hash=%016llx msg='%s'\n", ok, out.size, ok ? (unsigned long long)fnv(out.bytes, out.size, FNV0) : 0ULL,
           WebPAnimEncoderGetError(enc));
    if (ok) {
      WebPDemuxer* dm = WebPDemux(&out);
      if (dm) {
        WebPIterator it;
        printf("  demux frames=%u flags=%x loop=%u bg=%08x\n", WebPDemuxGetI(dm, WEBP_FF_FRAME_COUNT),
               WebPDemuxGetI(dm, WEBP_FF_FORMAT_FLAGS), WebPDemuxGetI(dm, WEBP_FF_LOOP_COUNT),
               WebPDemuxGetI(dm, WEBP_FF_BACKGROUND_COLOR));
        if (WebPDemuxGetFrame(dm, 1, &it)) {
          do {
            printf("  frame %d off=%d,%d %dx%d dur=%d disp=%d blend=%d\n", it.frame_num, it.x_offset, it.y_offset,
                   it.width, it.height, it.duration, (int)it.dispose_method, (int)it.blend_method);
          } while (WebPDemuxNextFrame(&it));
        }
        WebPDemuxDelete(dm);
      }
      WebPDataClear(&out);
    }
  } else {
    ok = WebPAnimEncoderAssemble(enc, &out);
    printf(" assemble-after-failure -> %d msg='%s'\n", ok, WebPAnimEncoderGetError(enc));
  }
  WebPAnimEncoderDelete(enc);
  free(px);
}

int main(int argc, char** argv) {
  size_t n;
  uint8_t *d, *base;
  int w, h;
  WebPAnimEncoderOptions opt;
  if (argc < 2) return 2;
  d = read_file(argv[1], &n);
  base = WebPDecodeRGBA(d, n, &w, &h);
  if (base == NULL) { printf("nodecode\n"); return 0; }
  printf("abi-bad=%d null=%d\n", WebPAnimEncoderOptionsInitInternal(&opt, 0x0210), WebPAnimEncoderOptionsInitInternal(NULL, WEBP_MUX_ABI_VERSION));
  printf("new-bad-abi=%p new-zero=%p\n", (void*)WebPAnimEncoderNewInternal(5, 5, NULL, 0x0210), (void*)WebPAnimEncoderNew(0, 5, NULL));
  if (!WebPAnimEncoderOptionsInit(&opt)) return 3;
  printf("defaults: bg=%08x loop=%d min=%d kmin=%d kmax=%d mixed=%d verbose=%d\n", opt.anim_params.bgcolor,
         opt.anim_params.loop_count, opt.minimize_size, opt.kmin, opt.kmax, opt.allow_mixed, opt.verbose);
  run("default-lossless", &opt, 1, 70, base, w, h, 4, 0);
  run("default-lossy", &opt, 0, 60, base, w, h, 4, 0);
  run("null-options", NULL, 1, 70, base, w, h, 3, 0);
  opt.kmin = 2; opt.kmax = 4; opt.anim_params.loop_count = 5; opt.anim_params.bgcolor = 0xff00ff00u;
  run("keyframes", &opt, 0, 50, base, w, h, 6, 0);
  opt.minimize_size = 1;
  run("minimize", &opt, 1, 70, base, w, h, 4, 0);
  opt.minimize_size = 0; opt.allow_mixed = 1; opt.kmin = 0; opt.kmax = 0;
  run("mixed", &opt, 0, 70, base, w, h, 4, 0);
  run("bad-frame-size", &opt, 1, 70, base, w, h, 4, 1);
  WebPFree(base);
  free(d);
  return 0;
}
