// Driver for the WIC differential run: links the ORIGINAL imageio/wicdec.c (HAVE_WINCODEC_H) and prints, for each
// input file, whether ReadWIC / ReadPictureWithWIC succeeded and a hash of the decoded ARGB picture and ICC profile.
// crates/webp-imageio/examples/wic_smoke.rs (`hash` mode) prints the same lines for the Rust port; the two outputs
// are diffed. Usage: wic_hash <file>...
#include <inttypes.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "imageio/imageio_util.h"
#include "imageio/metadata.h"
#include "imageio/wicdec.h"
#include "webp/encode.h"

static uint64_t Fnv(const uint8_t* p, size_t n) {
  uint64_t h = 0xcbf29ce484222325ull;
  size_t i;
  for (i = 0; i < n; ++i) h = (h ^ p[i]) * 0x100000001b3ull;
  return h;
}

static void Report(const char* name, int keep, const char* how, int ok, WebPPicture* pic, Metadata* md) {
  printf("%s keep=%d %s ok=%d", name, keep, how, ok);
  if (ok) {
    const int w = pic->width, h = pic->height;
    uint8_t* bytes = (uint8_t*)malloc((size_t)w * h * 4 + 1);
    int x, y;
    size_t o = 0;
    for (y = 0; y < h; ++y) {
      for (x = 0; x < w; ++x) {
        const uint32_t v = pic->argb[y * pic->argb_stride + x];
        bytes[o++] = (uint8_t)v;
        bytes[o++] = (uint8_t)(v >> 8);
        bytes[o++] = (uint8_t)(v >> 16);
        bytes[o++] = (uint8_t)(v >> 24);
      }
    }
    printf(" %dx%d use_argb=%d argb=%016" PRIx64 " iccp=%zu:%016" PRIx64, w, h, pic->use_argb, Fnv(bytes, o),
           md->iccp.size, md->iccp.bytes ? Fnv(md->iccp.bytes, md->iccp.size) : 0);
    free(bytes);
  }
  printf("\n");
  fflush(stdout);
}

int main(int argc, char** argv) {
  int i, keep;
  for (i = 1; i < argc; ++i) {
    const char* base = strrchr(argv[i], '\\');
    base = base ? base + 1 : argv[i];
    for (keep = 1; keep >= 0; --keep) {
      const uint8_t* data = NULL;
      size_t size = 0;
      WebPPicture pic;
      Metadata md;
      int ok;
      MetadataInit(&md);
      if (!WebPPictureInit(&pic)) return 1;
      if (!ImgIoUtilReadFile(argv[i], &data, &size)) {
        printf("%s keep=%d read-failed\n", base, keep);
        continue;
      }
      ok = ReadWIC(data, size, &pic, keep, &md);
      Report(base, keep, "mem", ok, &pic, &md);
      if (ok) WebPPictureFree(&pic);
      MetadataFree(&md);
      WebPFree((void*)data);

      MetadataInit(&md);
      WebPPictureInit(&pic);
      ok = ReadPictureWithWIC(argv[i], &pic, keep, &md);
      Report(base, keep, "file", ok, &pic, &md);
      if (ok) WebPPictureFree(&pic);
      MetadataFree(&md);
    }
  }
  return 0;
}
