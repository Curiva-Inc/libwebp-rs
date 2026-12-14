// Flat shim over the ORIGINAL libtiff + libwebp imageio/tiffdec.c, for differential tests (test-only).
// All entry points share thread-local message capture; callers serialise calls with a mutex because the libtiff
// error/warning handlers are process-global.
#define _GNU_SOURCE
#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "tiffio.h"
#include "tiffiop.h"
#include "imageio/metadata.h"
#include "imageio/tiffdec.h"
#include "webp/encode.h"

// ---------------------------------------------------------------------------------------------------------------
// message capture
static __thread char* g_log = NULL;
static __thread size_t g_log_len = 0, g_log_cap = 0;

static void log_append(const char* s) {
  size_t n = strlen(s);
  if (g_log_len + n + 1 > g_log_cap) {
    g_log_cap = (g_log_len + n + 1) * 2 + 256;
    g_log = (char*)realloc(g_log, g_log_cap);
  }
  memcpy(g_log + g_log_len, s, n + 1);
  g_log_len += n;
}
static void log_reset(void) {
  g_log_len = 0;
  if (g_log) g_log[0] = 0;
}
static void emit(char kind, const char* module, const char* fmt, va_list ap) {
  char tmp[8192];
  char head[512];
  vsnprintf(tmp, sizeof(tmp), fmt, ap);
  snprintf(head, sizeof(head), "%c|%s|", kind, module ? module : "");
  log_append(head);
  log_append(tmp);
  log_append("\n");
}
static void err_handler(const char* module, const char* fmt, va_list ap) { emit('E', module, fmt, ap); }
static void warn_handler(const char* module, const char* fmt, va_list ap) { emit('W', module, fmt, ap); }
static void install_handlers(void) {
  TIFFSetErrorHandler(err_handler);
  TIFFSetWarningHandler(warn_handler);
}
// Returns the captured log (valid until the next shim call on this thread).
const char* lt_log(void) { return g_log ? g_log : ""; }

// ---------------------------------------------------------------------------------------------------------------
// read from memory: identical to tiffdec.c's callbacks
typedef struct {
  const uint8_t* data;
  toff_t size;
  toff_t pos;
} MyData;
static int MyClose(thandle_t opaque) { (void)opaque; return 0; }
static toff_t MySize(thandle_t opaque) { return ((MyData*)opaque)->size; }
static toff_t MySeek(thandle_t opaque, toff_t offset, int whence) {
  MyData* const my_data = (MyData*)opaque;
  offset += (whence == SEEK_CUR) ? my_data->pos : (whence == SEEK_SET) ? 0 : my_data->size;
  if (offset > my_data->size) return (toff_t)-1;
  my_data->pos = offset;
  return offset;
}
static int MyMapFile(thandle_t opaque, void** base, toff_t* size) { (void)opaque; (void)base; (void)size; return 0; }
static void MyUnmapFile(thandle_t opaque, void* base, toff_t size) { (void)opaque; (void)base; (void)size; }
static tsize_t MyRead(thandle_t opaque, void* dst, tsize_t size) {
  MyData* const my_data = (MyData*)opaque;
  if (my_data->pos + size > my_data->size) size = (tsize_t)(my_data->size - my_data->pos);
  if (size > 0) {
    memcpy(dst, my_data->data + my_data->pos, size);
    my_data->pos += size;
  }
  return size;
}
static TIFF* open_mem(MyData* d, const uint8_t* data, size_t n) {
  d->data = data;
  d->size = (toff_t)n;
  d->pos = 0;
  return TIFFClientOpen("Memory", "r", d, MyRead, MyRead, MySeek, MyClose, MySize, MyMapFile, MyUnmapFile);
}

// TIFFReadRGBAImageOriented on a memory file. Returns: -1 open failed, -2 bad dims, 0 read failed, 1 ok.
// *out is a malloc'd raster (w*h uint32, zero-initialised) that the caller frees with lt_free.
int lt_rgba(const uint8_t* data, size_t n, int orientation, int stoponerr, uint32_t* w, uint32_t* h,
            uint32_t** out) {
  MyData d;
  TIFF* tif;
  uint32_t iw = 0, ih = 0;
  int st;
  log_reset();
  install_handlers();
  *out = NULL;
  tif = open_mem(&d, data, n);
  if (tif == NULL) return -1;
  if (!(TIFFGetField(tif, TIFFTAG_IMAGEWIDTH, &iw) && TIFFGetField(tif, TIFFTAG_IMAGELENGTH, &ih)) || iw == 0 ||
      ih == 0 || (uint64_t)iw * ih > (1u << 24)) {
    TIFFClose(tif);
    return -2;
  }
  *w = iw;
  *h = ih;
  *out = (uint32_t*)calloc((size_t)iw * ih, 4);
  st = TIFFReadRGBAImageOriented(tif, iw, ih, *out, orientation, stoponerr);
  TIFFClose(tif);
  return st;
}
void lt_free(void* p) { free(p); }

// TIFFReadEncodedStrip / Tile of strip (or tile) `index` of the first directory.
// Returns the byte count (>=0) or -1 on error; out is malloc'd (size of the (v)strip/tile).
int64_t lt_read_encoded(const uint8_t* data, size_t n, int tiled, uint32_t index, int colormode, uint8_t** out) {
  MyData d;
  TIFF* tif;
  tmsize_t size, r;
  log_reset();
  install_handlers();
  *out = NULL;
  tif = open_mem(&d, data, n);
  if (tif == NULL) return -2;
  if (colormode >= 0) TIFFSetField(tif, TIFFTAG_JPEGCOLORMODE, colormode);
  size = tiled ? TIFFTileSize(tif) : TIFFStripSize(tif);
  if (size <= 0 || size > (1 << 28)) {
    TIFFClose(tif);
    return -3;
  }
  *out = (uint8_t*)calloc((size_t)size, 1);
  r = tiled ? TIFFReadEncodedTile(tif, index, *out, size) : TIFFReadEncodedStrip(tif, index, *out, size);
  TIFFClose(tif);
  return r;
}

// ---------------------------------------------------------------------------------------------------------------
// text dump of the directory state through the public API
typedef struct {
  char* p;
  size_t len, cap;
} Sb;
static void sb_printf(Sb* s, const char* fmt, ...) {
  char tmp[2048];
  va_list ap;
  size_t n;
  va_start(ap, fmt);
  vsnprintf(tmp, sizeof(tmp), fmt, ap);
  va_end(ap);
  n = strlen(tmp);
  if (s->len + n + 1 > s->cap) {
    s->cap = (s->len + n + 1) * 2 + 256;
    s->p = (char*)realloc(s->p, s->cap);
  }
  memcpy(s->p + s->len, tmp, n + 1);
  s->len += n;
}
static uint32_t fnv(const uint8_t* b, size_t n) {
  uint32_t h = 2166136261u;
  size_t i;
  for (i = 0; i < n; ++i) h = (h ^ b[i]) * 16777619u;
  return h;
}

// Returns a malloc'd C string (free with lt_free), or NULL when the file does not open.
char* lt_dump(const uint8_t* data, size_t n) {
  MyData d;
  TIFF* tif;
  Sb sb = {NULL, 0, 0};
  uint32_t u32;
  uint16_t u16, u16b, cnt;
  uint16_t* pu16;
  float f32, f32b;
  void* vp;
  uint32_t c32;
  log_reset();
  install_handlers();
  tif = open_mem(&d, data, n);
  if (tif == NULL) return NULL;
  sb_printf(&sb, "bigendian=%d bigtiff=%d tiled=%d swab=%d\n", TIFFIsBigEndian(tif), TIFFIsBigTIFF(tif),
            TIFFIsTiled(tif), TIFFIsByteSwapped(tif));
  if (TIFFGetField(tif, TIFFTAG_IMAGEWIDTH, &u32)) sb_printf(&sb, "width=%u\n", u32);
  if (TIFFGetField(tif, TIFFTAG_IMAGELENGTH, &u32)) sb_printf(&sb, "length=%u\n", u32);
  if (TIFFGetFieldDefaulted(tif, TIFFTAG_BITSPERSAMPLE, &u16)) sb_printf(&sb, "bps=%u\n", u16);
  if (TIFFGetFieldDefaulted(tif, TIFFTAG_SAMPLESPERPIXEL, &u16)) sb_printf(&sb, "spp=%u\n", u16);
  if (TIFFGetField(tif, TIFFTAG_PHOTOMETRIC, &u16)) sb_printf(&sb, "photometric=%u\n", u16);
  if (TIFFGetFieldDefaulted(tif, TIFFTAG_COMPRESSION, &u16)) sb_printf(&sb, "compression=%u\n", u16);
  if (TIFFGetFieldDefaulted(tif, TIFFTAG_PLANARCONFIG, &u16)) sb_printf(&sb, "planar=%u\n", u16);
  if (TIFFGetFieldDefaulted(tif, TIFFTAG_ORIENTATION, &u16)) sb_printf(&sb, "orientation=%u\n", u16);
  if (TIFFGetFieldDefaulted(tif, TIFFTAG_FILLORDER, &u16)) sb_printf(&sb, "fillorder=%u\n", u16);
  if (TIFFGetFieldDefaulted(tif, TIFFTAG_SAMPLEFORMAT, &u16)) sb_printf(&sb, "sampleformat=%u\n", u16);
  if (TIFFGetFieldDefaulted(tif, TIFFTAG_ROWSPERSTRIP, &u32)) sb_printf(&sb, "rowsperstrip=%u\n", u32);
  if (TIFFGetField(tif, TIFFTAG_TILEWIDTH, &u32)) sb_printf(&sb, "tilewidth=%u\n", u32);
  if (TIFFGetField(tif, TIFFTAG_TILELENGTH, &u32)) sb_printf(&sb, "tilelength=%u\n", u32);
  if (TIFFGetField(tif, TIFFTAG_EXTRASAMPLES, &cnt, &pu16)) {
    uint16_t i;
    sb_printf(&sb, "extrasamples=%u:", cnt);
    for (i = 0; i < cnt; ++i) sb_printf(&sb, " %u", pu16[i]);
    sb_printf(&sb, "\n");
  }
  if (TIFFGetFieldDefaulted(tif, TIFFTAG_YCBCRSUBSAMPLING, &u16, &u16b)) sb_printf(&sb, "ycbcrsub=%u,%u\n", u16, u16b);
  if (TIFFGetFieldDefaulted(tif, TIFFTAG_YCBCRPOSITIONING, &u16)) sb_printf(&sb, "ycbcrpos=%u\n", u16);
  if (TIFFGetField(tif, TIFFTAG_SUBFILETYPE, &u32)) sb_printf(&sb, "subfiletype=%u\n", u32);
  if (TIFFGetFieldDefaulted(tif, TIFFTAG_RESOLUTIONUNIT, &u16)) sb_printf(&sb, "resunit=%u\n", u16);
  if (TIFFGetFieldDefaulted(tif, TIFFTAG_XRESOLUTION, &f32)) sb_printf(&sb, "xres=%08x\n", *(uint32_t*)&f32);
  if (TIFFGetFieldDefaulted(tif, TIFFTAG_YRESOLUTION, &f32)) sb_printf(&sb, "yres=%08x\n", *(uint32_t*)&f32);
  if (TIFFGetFieldDefaulted(tif, TIFFTAG_MINSAMPLEVALUE, &u16)) sb_printf(&sb, "minsample=%u\n", u16);
  if (TIFFGetFieldDefaulted(tif, TIFFTAG_MAXSAMPLEVALUE, &u16)) sb_printf(&sb, "maxsample=%u\n", u16);
  if (TIFFGetField(tif, TIFFTAG_PREDICTOR, &u16)) sb_printf(&sb, "predictor=%u\n", u16);
  if (TIFFGetField(tif, TIFFTAG_GROUP3OPTIONS, &u32)) sb_printf(&sb, "group3options=%u\n", u32);
  if (TIFFGetField(tif, TIFFTAG_GROUP4OPTIONS, &u32)) sb_printf(&sb, "group4options=%u\n", u32);
  {
    int cm = 0;
    uint32_t jc = 0;
    void* jt = NULL;
    if (TIFFGetField(tif, TIFFTAG_JPEGCOLORMODE, &cm)) sb_printf(&sb, "jpegcolormode=%d\n", cm);
    if (TIFFGetField(tif, TIFFTAG_JPEGTABLES, &jc, &jt)) sb_printf(&sb, "jpegtables=%u %08x\n", jc, fnv((uint8_t*)jt, jc));
  }
  {
    uint16_t *r, *g, *b;
    if (TIFFGetField(tif, TIFFTAG_COLORMAP, &r, &g, &b)) {
      u16 = 0;
      TIFFGetFieldDefaulted(tif, TIFFTAG_BITSPERSAMPLE, &u16);
      if (u16 > 0 && u16 <= 16) {
        size_t cn = (size_t)1 << u16;
        sb_printf(&sb, "colormap: %08x %08x %08x\n", fnv((uint8_t*)r, cn * 2), fnv((uint8_t*)g, cn * 2),
                  fnv((uint8_t*)b, cn * 2));
      }
    }
  }
  if (TIFFGetField(tif, TIFFTAG_ICCPROFILE, &c32, &vp)) sb_printf(&sb, "icc=%u %08x\n", c32, fnv((uint8_t*)vp, c32));
  if (TIFFGetField(tif, TIFFTAG_XMLPACKET, &c32, &vp)) sb_printf(&sb, "xmp=%u %08x\n", c32, fnv((uint8_t*)vp, c32));
  {
    toff_t exif;
    if (TIFFGetField(tif, TIFFTAG_EXIFIFD, &exif)) sb_printf(&sb, "exififd=%llu\n", (unsigned long long)exif);
  }
  {
    float* rbw;
    if (TIFFGetField(tif, TIFFTAG_REFERENCEBLACKWHITE, &rbw)) {
      sb_printf(&sb, "refbw=%08x\n", fnv((uint8_t*)rbw, 24));
    }
  }
  (void)f32b;
  sb_printf(&sb, "nstrips=%u scanline=%lld stripsize=%lld\n", TIFFNumberOfStrips(tif), (long long)TIFFScanlineSize(tif),
            (long long)TIFFStripSize(tif));
  if (TIFFIsTiled(tif)) sb_printf(&sb, "ntiles=%u tilesize=%lld\n", TIFFNumberOfTiles(tif), (long long)TIFFTileSize(tif));
  {
    uint32_t k, ns = TIFFIsTiled(tif) ? TIFFNumberOfTiles(tif) : TIFFNumberOfStrips(tif);
    for (k = 0; k < ns && k < 3; ++k)
      sb_printf(&sb, "strile%u: off=%llu bc=%llu\n", k, (unsigned long long)TIFFGetStrileOffset(tif, k),
                (unsigned long long)TIFFGetStrileByteCount(tif, k));
  }
  sb_printf(&sb, "ndirs=%u\n", TIFFNumberOfDirectories(tif));
  TIFFClose(tif);
  return sb.p;
}

// ---------------------------------------------------------------------------------------------------------------
// the original tiffdec.c
typedef struct {
  WebPPicture pic;
  Metadata meta;
  int ok;
} LtDec;

LtDec* lt_dec(const uint8_t* data, size_t n, int keep_alpha, int use_argb, int want_meta) {
  LtDec* s = (LtDec*)calloc(1, sizeof(*s));
  log_reset();
  install_handlers();
  MetadataInit(&s->meta);
  WebPPictureInit(&s->pic);
  s->pic.use_argb = use_argb;
  s->ok = ReadTIFF(data, n, &s->pic, keep_alpha, want_meta ? &s->meta : NULL);
  return s;
}
int lt_dec_ok(const LtDec* s) { return s->ok; }
int lt_dec_width(const LtDec* s) { return s->pic.width; }
int lt_dec_height(const LtDec* s) { return s->pic.height; }
int lt_dec_use_argb(const LtDec* s) { return s->pic.use_argb; }
void lt_dec_get_argb(const LtDec* s, uint32_t* out) {
  int y;
  for (y = 0; y < s->pic.height; ++y)
    memcpy(out + (size_t)y * s->pic.width, s->pic.argb + (size_t)y * s->pic.argb_stride, s->pic.width * 4);
}
void lt_dec_get_yuva(const LtDec* s, uint8_t* y, uint8_t* u, uint8_t* v, uint8_t* a) {
  int j;
  const int uvw = (s->pic.width + 1) / 2, uvh = (s->pic.height + 1) / 2;
  for (j = 0; j < s->pic.height; ++j) {
    memcpy(y + (size_t)j * s->pic.width, s->pic.y + (size_t)j * s->pic.y_stride, s->pic.width);
    if (a != NULL && s->pic.a != NULL)
      memcpy(a + (size_t)j * s->pic.width, s->pic.a + (size_t)j * s->pic.a_stride, s->pic.width);
  }
  for (j = 0; j < uvh; ++j) {
    memcpy(u + (size_t)j * uvw, s->pic.u + (size_t)j * s->pic.uv_stride, uvw);
    memcpy(v + (size_t)j * uvw, s->pic.v + (size_t)j * s->pic.uv_stride, uvw);
  }
}
int lt_dec_has_a(const LtDec* s) { return s->pic.a != NULL; }
size_t lt_dec_meta(const LtDec* s, int kind, const uint8_t** out) {
  const MetadataPayload* p = (kind == 0) ? &s->meta.exif : (kind == 1) ? &s->meta.iccp : &s->meta.xmp;
  *out = p->bytes;
  return p->size;
}
void lt_dec_free(LtDec* s) {
  MetadataFree(&s->meta);
  WebPPictureFree(&s->pic);
  free(s);
}
int lt_dims(const uint8_t* data, size_t n, int* w, int* h) {
  log_reset();
  install_handlers();
  return ReadTiffDimensions(data, n, w, h);
}

// ---------------------------------------------------------------------------------------------------------------
// writer: builds a TIFF in memory with the C libtiff
typedef struct {
  uint8_t* p;
  size_t len, cap;
  uint64_t pos;
} WBuf;
static tsize_t WRead(thandle_t h, void* dst, tsize_t size) {
  WBuf* b = (WBuf*)h;
  if (b->pos + (uint64_t)size > b->len) size = (tsize_t)(b->len - b->pos);
  if (size > 0) {
    memcpy(dst, b->p + b->pos, size);
    b->pos += size;
  }
  return size;
}
static tsize_t WWrite(thandle_t h, void* src, tsize_t size) {
  WBuf* b = (WBuf*)h;
  size_t need = (size_t)(b->pos + (uint64_t)size);
  if (need > b->cap) {
    b->cap = need * 2 + 4096;
    b->p = (uint8_t*)realloc(b->p, b->cap);
  }
  if (b->pos > b->len) memset(b->p + b->len, 0, (size_t)(b->pos - b->len));
  memcpy(b->p + b->pos, src, size);
  b->pos += size;
  if (b->pos > b->len) b->len = (size_t)b->pos;
  return size;
}
static toff_t WSeek(thandle_t h, toff_t off, int whence) {
  WBuf* b = (WBuf*)h;
  uint64_t o = off;
  if (whence == SEEK_CUR) o += b->pos;
  else if (whence == SEEK_END) o += b->len;
  b->pos = o;
  return o;
}
static int WClose(thandle_t h) { (void)h; return 0; }
static toff_t WSize(thandle_t h) { return ((WBuf*)h)->len; }

typedef struct {
  uint32_t width, height;
  uint16_t spp, bps, photometric, planar, compression, predictor, orientation, sampleformat, fillorder;
  uint32_t rows_per_strip;     // 0: library default
  uint32_t tile_w, tile_h;     // both non-zero: tiled
  uint16_t extra_count;
  uint16_t extra[8];
  int bigtiff, bigendian;
  uint16_t ycc_h, ycc_v, ycc_pos;  // 0: unset
  int palette;                 // add a deterministic ColorMap
  uint32_t seed;
  int entropy;                 // 0 gradient, 1 runs, 2 random
  uint32_t group3opts, group4opts;
  int jpeg_quality, jpeg_colormode;
  int jpeg_tablesmode;         // 0: unset (library default), n > 0: TIFFTAG_JPEGTABLESMODE = n - 1
  int zip_level;
  const uint8_t* icc;
  uint32_t icc_len;
  const uint8_t* xmp;
  uint32_t xmp_len;
  int exif_ifd;                // add an (empty) EXIFIFD offset tag value
  int refbw;                   // add ReferenceBlackWhite (6 floats) from the seed
  int whitepoint_etc;
  uint32_t strip_limit;        // write only this many strips/tiles (0: all) -> truncated image
} LtSpec;

static uint32_t rng_next(uint32_t* s) {
  *s = *s * 1664525u + 1013904223u;
  return *s >> 8;
}
static void fill(uint8_t* b, size_t n, uint32_t* s, int entropy) {
  size_t i = 0;
  if (entropy == 0) {
    uint32_t v = rng_next(s);
    for (i = 0; i < n; ++i) b[i] = (uint8_t)(v + i * 3);
  } else if (entropy == 1) {
    while (i < n) {
      uint32_t r = rng_next(s);
      size_t run = 1 + (r & 31);
      uint8_t val = (r & 0x100) ? 0xFF : (r & 0x200) ? 0x00 : (uint8_t)(r >> 10);
      while (run-- && i < n) b[i++] = val;
    }
  } else if (entropy == 3) {
    // slowly varying walk: compresses like a photograph
    int v = (int)(rng_next(s) & 255);
    for (i = 0; i < n; ++i) {
      v += (int)(rng_next(s) & 7) - 3;
      if (v < 0) v = 0;
      if (v > 255) v = 255;
      b[i] = (uint8_t)v;
    }
  } else {
    for (i = 0; i < n; ++i) b[i] = (uint8_t)rng_next(s);
  }
}

// Returns malloc'd bytes (lt_free) or NULL on failure (message in the log).
uint8_t* lt_write(const LtSpec* sp, size_t* out_len) {
  WBuf wb = {NULL, 0, 0, 0};
  char mode[8];
  TIFF* tif;
  uint32_t seed = sp->seed ? sp->seed : 1u;
  uint32_t i, nstrips;
  tmsize_t sz;
  uint8_t* buf;
  *out_len = 0;
  log_reset();
  install_handlers();
  snprintf(mode, sizeof(mode), "w%s%s", sp->bigtiff ? "8" : "", sp->bigendian ? "b" : "l");
  tif = TIFFClientOpen("wmem", mode, &wb, WRead, WWrite, WSeek, WClose, WSize, NULL, NULL);
  if (tif == NULL) return NULL;
  TIFFSetField(tif, TIFFTAG_IMAGEWIDTH, sp->width);
  TIFFSetField(tif, TIFFTAG_IMAGELENGTH, sp->height);
  TIFFSetField(tif, TIFFTAG_SAMPLESPERPIXEL, (int)sp->spp);
  TIFFSetField(tif, TIFFTAG_BITSPERSAMPLE, (int)sp->bps);
  TIFFSetField(tif, TIFFTAG_PHOTOMETRIC, (int)sp->photometric);
  TIFFSetField(tif, TIFFTAG_PLANARCONFIG, (int)sp->planar);
  TIFFSetField(tif, TIFFTAG_COMPRESSION, (int)sp->compression);
  if (sp->orientation) TIFFSetField(tif, TIFFTAG_ORIENTATION, (int)sp->orientation);
  if (sp->sampleformat) TIFFSetField(tif, TIFFTAG_SAMPLEFORMAT, (int)sp->sampleformat);
  if (sp->fillorder) TIFFSetField(tif, TIFFTAG_FILLORDER, (int)sp->fillorder);
  if (sp->predictor) TIFFSetField(tif, TIFFTAG_PREDICTOR, (int)sp->predictor);
  if (sp->group3opts) TIFFSetField(tif, TIFFTAG_GROUP3OPTIONS, sp->group3opts);
  if (sp->group4opts) TIFFSetField(tif, TIFFTAG_GROUP4OPTIONS, sp->group4opts);
  if (sp->extra_count) {
    uint16_t ex[8];
    memcpy(ex, sp->extra, sizeof(ex));
    TIFFSetField(tif, TIFFTAG_EXTRASAMPLES, (int)sp->extra_count, ex);
  }
  if (sp->ycc_h) TIFFSetField(tif, TIFFTAG_YCBCRSUBSAMPLING, (int)sp->ycc_h, (int)sp->ycc_v);
  if (sp->ycc_pos) TIFFSetField(tif, TIFFTAG_YCBCRPOSITIONING, (int)sp->ycc_pos);
  if (sp->compression == COMPRESSION_JPEG) {
    if (sp->jpeg_quality) TIFFSetField(tif, TIFFTAG_JPEGQUALITY, sp->jpeg_quality);
    if (sp->jpeg_colormode) TIFFSetField(tif, TIFFTAG_JPEGCOLORMODE, sp->jpeg_colormode);
    if (sp->jpeg_tablesmode > 0) TIFFSetField(tif, TIFFTAG_JPEGTABLESMODE, sp->jpeg_tablesmode - 1);
  }
  if (sp->zip_level) TIFFSetField(tif, TIFFTAG_ZIPQUALITY, sp->zip_level);
  if (sp->tile_w && sp->tile_h) {
    TIFFSetField(tif, TIFFTAG_TILEWIDTH, sp->tile_w);
    TIFFSetField(tif, TIFFTAG_TILELENGTH, sp->tile_h);
  } else {
    TIFFSetField(tif, TIFFTAG_ROWSPERSTRIP, sp->rows_per_strip ? sp->rows_per_strip : TIFFDefaultStripSize(tif, 0));
  }
  if (sp->palette && sp->bps <= 16) {
    size_t cn = (size_t)1 << sp->bps, k;
    uint16_t* m = (uint16_t*)malloc(cn * 3 * 2);
    uint32_t s2 = seed ^ 0x9e3779b9u;
    for (k = 0; k < cn * 3; ++k) m[k] = (uint16_t)rng_next(&s2);
    TIFFSetField(tif, TIFFTAG_COLORMAP, m, m + cn, m + 2 * cn);
    free(m);
  }
  if (sp->icc_len) TIFFSetField(tif, TIFFTAG_ICCPROFILE, sp->icc_len, sp->icc);
  if (sp->xmp_len) TIFFSetField(tif, TIFFTAG_XMLPACKET, sp->xmp_len, sp->xmp);
  if (sp->refbw) {
    float rb[6] = {0, 255, 128, 255, 128, 255};
    uint32_t s2 = seed;
    if (sp->refbw == 2) {
      rb[0] = (float)(rng_next(&s2) & 31);
      rb[1] = 200.0f + (float)(rng_next(&s2) & 55);
    }
    TIFFSetField(tif, TIFFTAG_REFERENCEBLACKWHITE, rb);
  }
  if (TIFFIsTiled(tif)) {
    nstrips = TIFFNumberOfTiles(tif);
    sz = TIFFTileSize(tif);
    buf = (uint8_t*)malloc((size_t)sz);
    for (i = 0; i < nstrips && (sp->strip_limit == 0 || i < sp->strip_limit); ++i) {
      fill(buf, (size_t)sz, &seed, sp->entropy);
      if (TIFFWriteEncodedTile(tif, i, buf, sz) < 0) {
        free(buf);
        TIFFClose(tif);
        free(wb.p);
        return NULL;
      }
    }
  } else {
    uint32_t rps = 0, spi;
    TIFFGetField(tif, TIFFTAG_ROWSPERSTRIP, &rps);
    nstrips = TIFFNumberOfStrips(tif);
    spi = (sp->planar == PLANARCONFIG_SEPARATE) ? nstrips / sp->spp : nstrips;
    sz = TIFFStripSize(tif);
    buf = (uint8_t*)malloc((size_t)sz + 8);
    for (i = 0; i < nstrips && (sp->strip_limit == 0 || i < sp->strip_limit); ++i) {
      uint32_t within = i % spi;
      uint32_t rows = rps;
      tmsize_t vs;
      if ((within + 1) * rps > sp->height) rows = sp->height - within * rps;
      vs = TIFFVStripSize(tif, rows);
      fill(buf, (size_t)vs, &seed, sp->entropy);
      if (TIFFWriteEncodedStrip(tif, i, buf, vs) < 0) {
        free(buf);
        TIFFClose(tif);
        free(wb.p);
        return NULL;
      }
    }
  }
  free(buf);
  TIFFClose(tif);
  *out_len = wb.len;
  return wb.p;
}
