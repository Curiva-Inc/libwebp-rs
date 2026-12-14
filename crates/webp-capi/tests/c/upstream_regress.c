// upstream_regress.c: regression cases for port bugs found by running upstream libwebp's own test suite through the
// C ABI (cargo xtask run-upstream-tests). Self-contained (generates its own data); output is compared between libs.
// Uses the ORIGINAL libwebp headers; BSD-3-Clause (libwebp).
#include "common.h"
#include "webp/decode.h"
#include "webp/demux.h"
#include "webp/encode.h"
#include "webp/mux.h"

#define W 24
#define H 16

static void make_rgba(uint8_t* p) {
  int x, y;
  for (y = 0; y < H; ++y) {
    for (x = 0; x < W; ++x) {
      uint8_t* q = p + 4 * (y * W + x);
      q[0] = (uint8_t)(x * 10); q[1] = (uint8_t)(y * 15); q[2] = (uint8_t)(x * y); q[3] = (uint8_t)(255 - 3 * x);
    }
  }
}

static WebPData encode_lossless(const uint8_t* rgba) {
  WebPData d = {NULL, 0};
  uint8_t* out = NULL;
  d.size = WebPEncodeLosslessRGBA(rgba, W, H, 4 * W, &out);
  d.bytes = out;
  return d;
}

// WebPMuxGetFrame hands out caller-owned memory (WebPDataClear); the mux must not free it again.
static void mux_get_frame_ownership(const WebPData* a, const WebPData* b) {
  int copy, i;
  for (copy = 0; copy <= 1; ++copy) {
    WebPMux* mux = WebPMuxNew();
    WebPData assembled;
    WebPMuxFrameInfo f1 = {*a, 0, 0, 100, WEBP_CHUNK_ANMF, WEBP_MUX_DISPOSE_NONE, WEBP_MUX_BLEND, {0}};
    WebPMuxFrameInfo f2 = {*b, 0, 0, 100, WEBP_CHUNK_ANMF, WEBP_MUX_DISPOSE_BACKGROUND, WEBP_MUX_BLEND, {0}};
    WebPMuxAnimParams params = {0, 100};
    printf("copy=%d push %d %d anim %d\n", copy, (int)WebPMuxPushFrame(mux, &f1, copy),
           (int)WebPMuxPushFrame(mux, &f2, copy), (int)WebPMuxSetAnimationParams(mux, &params));
    for (i = 1; i <= 2; ++i) {
      WebPMuxFrameInfo out;
      WebPMuxError e = WebPMuxGetFrame(mux, i, &out);
      WebPMux* single = WebPMuxCreate(&out.bitstream, copy);
      printf("  frame %d err=%d size=%zu single=%d\n", i, (int)e, out.bitstream.size, single != NULL);
      WebPMuxDelete(single);
      WebPDataClear(&out.bitstream);
    }
    printf("  assemble=%d\n", (int)WebPMuxAssemble(mux, &assembled));
    WebPMuxDelete(mux);
    printf("  assembled size=%zu hash=%016llx\n", assembled.size, (unsigned long long)fnv(assembled.bytes, assembled.size, FNV0));
    WebPDataClear(&assembled);
  }
}

// Decoding into an external RGBA buffer with a negative stride (rows bottom-up), and into a buffer whose declared size
// is far larger than the real one (must be rejected without reading it).
static void decode_negative_stride(const WebPData* d) {
  uint8_t* buf = (uint8_t*)calloc((size_t)W * H * 4, 1);
  WebPDecoderConfig config;
  VP8StatusCode st;
  WebPInitDecoderConfig(&config);
  config.output.colorspace = MODE_RGBA;
  config.output.is_external_memory = 1;
  config.output.u.RGBA.rgba = buf + (size_t)(H - 1) * W * 4;
  config.output.u.RGBA.stride = -W * 4;
  config.output.u.RGBA.size = (size_t)W * H * 4;
  st = WebPDecode(d->bytes, d->size, &config);
  printf("negative stride decode: status=%d hash=%016llx\n", (int)st, (unsigned long long)fnv(buf, (size_t)W * H * 4, FNV0));
  free(buf);

  buf = (uint8_t*)calloc(16, 1);
  WebPInitDecoderConfig(&config);
  config.options.use_scaling = 1;
  config.options.scaled_width = 1 << 29;  // width * 4 overflows 'int'
  config.options.scaled_height = 1;
  config.output.colorspace = MODE_RGBA;
  config.output.is_external_memory = 1;
  config.output.u.RGBA.rgba = buf;
  config.output.u.RGBA.stride = 4;
  config.output.u.RGBA.size = ((size_t)1 << 31) + 4;  // declared size far beyond the 16 real bytes
  st = WebPDecode(d->bytes, d->size, &config);
  printf("bogus declared size: status=%d\n", (int)st);

  WebPInitDecoderConfig(&config);
  config.output.colorspace = MODE_RGBA;
  config.output.is_external_memory = 1;
  config.output.u.RGBA.rgba = buf;
  config.output.u.RGBA.stride = (-2147483647 - 1);  // INT_MIN
  config.output.u.RGBA.size = 16;
  st = WebPDecode(d->bytes, d->size, &config);
  printf("INT_MIN stride: status=%d\n", (int)st);
  free(buf);
}

static int sink(const uint8_t* data, size_t size, const WebPPicture* pic) {
  WebPData* out = (WebPData*)pic->custom_ptr;
  out->bytes = (uint8_t*)realloc((void*)out->bytes, out->size + size);
  memcpy((uint8_t*)out->bytes + out->size, data, size);
  out->size += size;
  return 1;
}

static void pic_negative_strides(const uint8_t* rgba) {
  WebPPicture pic;
  WebPConfig config;
  WebPData out = {NULL, 0};
  int ok;
  uint32_t argb[4 * 4];
  int i;
  // Import with a negative stride: rows are read bottom-up from the last row.
  WebPPictureInit(&pic);
  WebPConfigInit(&config);
  config.lossless = 1;
  config.method = 0;
  pic.use_argb = 1; pic.width = W; pic.height = H;
  pic.writer = sink; pic.custom_ptr = &out;
  ok = WebPPictureImportRGBA(&pic, rgba + (size_t)(H - 1) * W * 4, -4 * W);
  printf("import negative stride: ok=%d err=%d\n", ok, (int)pic.error_code);
  ok = WebPEncode(&config, &pic);
  printf("  encode ok=%d size=%zu hash=%016llx\n", ok, out.size, (unsigned long long)fnv(out.bytes, out.size, FNV0));
  WebPPictureFree(&pic);
  WebPDataClear(&out);
  // Encode a picture whose ARGB plane has a negative stride, and ask for its transparency.
  for (i = 0; i < 16; ++i) argb[i] = 0x80112233u;
  WebPPictureInit(&pic);
  pic.use_argb = 1; pic.width = 4; pic.height = 4;
  pic.argb = argb + 12; pic.argb_stride = -4;
  printf("has transparency (negative argb stride): %d\n", WebPPictureHasTransparency(&pic));
  // Unbounded stride: rejected with BAD_DIMENSION, before any pixel is read.
  WebPPictureInit(&pic);
  pic.use_argb = 1; pic.width = 4; pic.height = 4;
  pic.argb = argb; pic.argb_stride = 1 << 30;
  printf("encode with unbounded stride: %d err=%d\n", WebPEncode(&config, &pic), (int)pic.error_code);
  // NULL pixels: error recorded, picture untouched.
  WebPPictureInit(&pic);
  pic.use_argb = 1; pic.width = 8; pic.height = 8;
  ok = WebPPictureAlloc(&pic);
  pic.argb[0] = 0x12345678u;
  printf("import NULL: %d err=%d keeps=%d first=%08x\n", WebPPictureImportRGB(&pic, NULL, 24), (int)pic.error_code,
         pic.argb != NULL, pic.argb != NULL ? pic.argb[0] : 0u);
  // Copying a picture onto itself succeeds.
  printf("copy onto itself: %d\n", WebPPictureCopy(&pic, &pic));
  WebPPictureFree(&pic);
}

// A 65536 x 65536 ARGB picture must be refused up front (argb_size + alignment overflows the allocation limit),
// not attempted.
static void huge_alloc(void) {
  WebPPicture pic;
  WebPPictureInit(&pic);
  pic.use_argb = 1; pic.width = 65536; pic.height = 65536;
  printf("alloc 65536x65536 argb: %d err=%d\n", WebPPictureAlloc(&pic), (int)pic.error_code);
  WebPPictureFree(&pic);
}

int main(void) {
  uint8_t rgba[W * H * 4];
  WebPData a, b;
  make_rgba(rgba);
  a = encode_lossless(rgba);
  rgba[0] ^= 0x55; rgba[5] ^= 0xaa;
  b = encode_lossless(rgba);
  rgba[0] ^= 0x55; rgba[5] ^= 0xaa;
  mux_get_frame_ownership(&a, &b);
  decode_negative_stride(&a);
  pic_negative_strides(rgba);
  huge_alloc();
  WebPDataClear(&a);
  WebPDataClear(&b);
  return 0;
}
