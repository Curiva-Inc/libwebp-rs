// Flat C shim over the ORIGINAL zlib (and, further down, libpng) for differential tests (test-only).
#include <stdlib.h>
#include <string.h>
#include <stdint.h>
#include "zlib.h"

typedef struct { z_stream strm; gz_header head; uint8_t* extra; char* name; char* comment; } ZpStream;

ZpStream* zp_deflate_new(int level, int method, int wbits, int mem_level, int strategy, int* err) {
  ZpStream* s = (ZpStream*)calloc(1, sizeof(*s));
  *err = deflateInit2(&s->strm, level, method, wbits, mem_level, strategy);
  if (*err != Z_OK) { free(s); return NULL; }
  return s;
}
int zp_deflate_set_dictionary(ZpStream* s, const uint8_t* d, unsigned n) { return deflateSetDictionary(&s->strm, d, n); }
int zp_deflate_get_dictionary(ZpStream* s, uint8_t* d, unsigned* n) { uInt l = 0; int r = deflateGetDictionary(&s->strm, d, &l); *n = l; return r; }
int zp_deflate_params(ZpStream* s, int level, int strategy, const uint8_t* in, unsigned inlen, uint8_t* out,
                      unsigned outcap, unsigned* used_in, unsigned* used_out) {
  int r;
  s->strm.next_in = (Bytef*)in; s->strm.avail_in = inlen;
  s->strm.next_out = out; s->strm.avail_out = outcap;
  r = deflateParams(&s->strm, level, strategy);
  *used_in = inlen - s->strm.avail_in;
  *used_out = outcap - s->strm.avail_out;
  return r;
}
int zp_deflate_end_ret(ZpStream* s) { int r = deflateEnd(&s->strm); free(s->extra); free(s->name); free(s->comment); free(s); return r; }
// has_* flags: 0 = field absent (NULL pointer in the C header)
int zp_deflate_set_header(ZpStream* s, int text, unsigned long time, int os, int hcrc, int has_extra,
                          const uint8_t* extra, unsigned extra_len, int has_name, const char* name, int has_comment,
                          const char* comment) {
  memset(&s->head, 0, sizeof(s->head));
  s->head.text = text; s->head.time = time; s->head.os = os; s->head.hcrc = hcrc;
  if (has_extra) {
    s->extra = (uint8_t*)calloc(1, (size_t)extra_len + 1);
    memcpy(s->extra, extra, extra_len);
    s->head.extra = s->extra; s->head.extra_len = extra_len;
  }
  if (has_name) { s->name = strdup(name); s->head.name = (Bytef*)s->name; }
  if (has_comment) { s->comment = strdup(comment); s->head.comment = (Bytef*)s->comment; }
  return deflateSetHeader(&s->strm, &s->head);
}
int zp_deflate_tune(ZpStream* s, int g, int l, int n, int c) { return deflateTune(&s->strm, g, l, n, c); }
int zp_deflate_reset(ZpStream* s) { return deflateReset(&s->strm); }
int zp_deflate_prime(ZpStream* s, int bits, int value) { return deflatePrime(&s->strm, bits, value); }
int zp_deflate_pending(ZpStream* s, unsigned* pending, int* bits) { return deflatePending(&s->strm, pending, bits); }
unsigned long zp_deflate_bound(ZpStream* s, unsigned long n) { return deflateBound(&s->strm, n); }
ZpStream* zp_deflate_copy(ZpStream* s, int* err) {
  ZpStream* d = (ZpStream*)calloc(1, sizeof(*d));
  *err = deflateCopy(&d->strm, &s->strm);
  if (*err != Z_OK) { free(d); return NULL; }
  return d;
}
int zp_deflate(ZpStream* s, const uint8_t* in, unsigned inlen, uint8_t* out, unsigned outcap, int flush,
               unsigned* used_in, unsigned* used_out) {
  int r;
  s->strm.next_in = (Bytef*)in; s->strm.avail_in = inlen;
  s->strm.next_out = out; s->strm.avail_out = outcap;
  r = deflate(&s->strm, flush);
  *used_in = inlen - s->strm.avail_in;
  *used_out = outcap - s->strm.avail_out;
  return r;
}
unsigned long zp_total_in(ZpStream* s) { return s->strm.total_in; }
unsigned long zp_total_out(ZpStream* s) { return s->strm.total_out; }
unsigned long zp_adler(ZpStream* s) { return s->strm.adler; }
int zp_data_type(ZpStream* s) { return s->strm.data_type; }
const char* zp_msg(ZpStream* s) { return s->strm.msg; }
int zp_deflate_end(ZpStream* s) { int r = deflateEnd(&s->strm); free(s); return r; }

ZpStream* zp_inflate_new(int wbits, int* err) {
  ZpStream* s = (ZpStream*)calloc(1, sizeof(*s));
  *err = inflateInit2(&s->strm, wbits);
  if (*err != Z_OK) { free(s); return NULL; }
  return s;
}
int zp_inflate(ZpStream* s, const uint8_t* in, unsigned inlen, uint8_t* out, unsigned outcap, int flush,
               unsigned* used_in, unsigned* used_out) {
  int r;
  s->strm.next_in = (Bytef*)in; s->strm.avail_in = inlen;
  s->strm.next_out = out; s->strm.avail_out = outcap;
  r = inflate(&s->strm, flush);
  *used_in = inlen - s->strm.avail_in;
  *used_out = outcap - s->strm.avail_out;
  return r;
}
int zp_inflate_set_dictionary(ZpStream* s, const uint8_t* d, unsigned n) { return inflateSetDictionary(&s->strm, d, n); }
int zp_inflate_get_dictionary(ZpStream* s, uint8_t* d, unsigned* n) { uInt l = 0; int r = inflateGetDictionary(&s->strm, d, &l); *n = l; return r; }
int zp_inflate_sync(ZpStream* s, const uint8_t* in, unsigned inlen, unsigned* used_in) {
  int r;
  s->strm.next_in = (Bytef*)in; s->strm.avail_in = inlen;
  r = inflateSync(&s->strm);
  *used_in = inlen - s->strm.avail_in;
  return r;
}
int zp_inflate_reset(ZpStream* s) { return inflateReset(&s->strm); }
int zp_inflate_reset2(ZpStream* s, int wbits) { return inflateReset2(&s->strm, wbits); }
int zp_inflate_prime(ZpStream* s, int bits, int value) { return inflatePrime(&s->strm, bits, value); }
long zp_inflate_mark(ZpStream* s) { return inflateMark(&s->strm); }
int zp_inflate_validate(ZpStream* s, int check) { return inflateValidate(&s->strm, check); }
unsigned long zp_inflate_codes_used(ZpStream* s) { return inflateCodesUsed(&s->strm); }
int zp_inflate_sync_point(ZpStream* s) { return inflateSyncPoint(&s->strm); }
ZpStream* zp_inflate_copy(ZpStream* s, int* err) {
  ZpStream* d = (ZpStream*)calloc(1, sizeof(*d));
  *err = inflateCopy(&d->strm, &s->strm);
  if (*err != Z_OK) { free(d); return NULL; }
  return d;
}
int zp_inflate_end(ZpStream* s) { int r = inflateEnd(&s->strm); free(s); return r; }

int zp_compress2(uint8_t* dst, unsigned long* dstlen, const uint8_t* src, unsigned long n, int level) {
  uLongf l = *dstlen; int r = compress2(dst, &l, src, n, level); *dstlen = l; return r;
}
unsigned long zp_compress_bound(unsigned long n) { return compressBound(n); }
int zp_uncompress2(uint8_t* dst, unsigned long* dstlen, const uint8_t* src, unsigned long* srclen) {
  uLongf l = *dstlen; uLong sl = *srclen; int r = uncompress2(dst, &l, src, &sl); *dstlen = l; *srclen = sl; return r;
}
unsigned long zp_crc32(unsigned long crc, const uint8_t* d, unsigned n) { return crc32(crc, d, n); }
unsigned long zp_crc32_combine(unsigned long a, unsigned long b, long len2) { return crc32_combine(a, b, len2); }
unsigned long zp_adler32(unsigned long a, const uint8_t* d, unsigned n) { return adler32(a, d, n); }
unsigned long zp_adler32_combine(unsigned long a, unsigned long b, long len2) { return adler32_combine(a, b, len2); }
const char* zp_zlib_version(void) { return zlibVersion(); }

/* ===================================================================================================================
 * libpng section (rs-libpng read-path tests): a direct "read with these libpng options" entry and a libpng WRITER
 * entry that can emit palettes, tRNS and every ancillary chunk. Test-only. All messages are collected (not printed).
 * ================================================================================================================= */
#include <limits.h>
#include <setjmp.h>
#include <stdarg.h>
#include <stdio.h>
#include "png.h"

typedef struct { uint8_t* p; size_t len, cap; } ZpBuf;

static void zpb_put(ZpBuf* b, const void* d, size_t n) {
  if (b->len + n + 1 > b->cap) {
    size_t nc = b->cap ? b->cap : 4096;
    while (nc < b->len + n + 1) nc *= 2;
    b->p = (uint8_t*)realloc(b->p, nc);
    b->cap = nc;
  }
  memcpy(b->p + b->len, d, n);
  b->len += n;
  b->p[b->len] = 0;
}
static void zpb_str(ZpBuf* b, const char* s) { zpb_put(b, s, strlen(s)); }
static void zpb_fmt(ZpBuf* b, const char* fmt, ...) {
  char tmp[512];
  va_list ap;
  va_start(ap, fmt);
  vsnprintf(tmp, sizeof tmp, fmt, ap);
  va_end(ap);
  zpb_str(b, tmp);
}
static void zpb_hex(ZpBuf* b, const uint8_t* d, size_t n) {
  static const char H[] = "0123456789abcdef";
  size_t i;
  for (i = 0; i < n; ++i) { char c[2]; c[0] = H[d[i] >> 4]; c[1] = H[d[i] & 15]; zpb_put(b, c, 2); }
}

void zp_gen_free(void* p) { free(p); }

typedef struct {
  const uint8_t* data;
  size_t size, off;
  ZpBuf log;
} ZpR;

static void zpr_error(png_structp png, png_const_charp text) {
  ZpR* c = (ZpR*)png_get_error_ptr(png);
  zpb_str(&c->log, "E:");
  zpb_str(&c->log, text != NULL ? text : "(null)");
  zpb_str(&c->log, "\n");
  longjmp(png_jmpbuf(png), 1);
}
static void zpr_warning(png_structp png, png_const_charp text) {
  ZpR* c = (ZpR*)png_get_error_ptr(png);
  zpb_str(&c->log, "W:");
  zpb_str(&c->log, text != NULL ? text : "(null)");
  zpb_str(&c->log, "\n");
}
/* pngdec.c's MallocFunc: ImgIoUtilCheckSizeArgumentsOverflow(size, 1) fails above INT_MAX. */
static png_voidp zpr_malloc(png_structp png, png_alloc_size_t size) {
  (void)png;
  if (size > (png_alloc_size_t)INT_MAX) return NULL;
  return malloc(size);
}
static void zpr_free(png_structp png, png_voidp p) { (void)png; free(p); }
static void zpr_read(png_structp png, png_bytep data, size_t length) {
  ZpR* c = (ZpR*)png_get_io_ptr(png);
  if (c->size - c->off < length) png_error(png, "ReadFunc: invalid read length (overflow)!");
  memcpy(data, c->data + c->off, length);
  c->off += length;
}

static void zp_dump_info(ZpBuf* b, png_structp png, png_infop info, const char* tag) {
  png_uint_32 w = 0, h = 0, v;
  int bd = 0, ct = 0, il = 0, cm = 0, ft = 0;
  png_colorp pal = NULL;
  int npal = 0, i, n;
  zpb_fmt(b, "[%s]\n", tag);
  zpb_fmt(b, "valid=%08x trnsvalid=%08x\n", (unsigned)png_get_valid(png, info, 0xffffffffU),
          (unsigned)png_get_valid(png, info, PNG_INFO_tRNS));
  if (strcmp(tag, "end") != 0) { /* the end_info never holds an IHDR: png_get_IHDR would raise on it */
    png_get_IHDR(png, info, &w, &h, &bd, &ct, &il, &cm, &ft);
    zpb_fmt(b, "ihdr=%u,%u,%d,%d,%d,%d,%d ch=%d rowbytes=%zu\n", (unsigned)w, (unsigned)h, bd, ct, il, cm, ft,
            (int)png_get_channels(png, info), (size_t)png_get_rowbytes(png, info));
  }
  if (png_get_PLTE(png, info, &pal, &npal) != 0) {
    zpb_fmt(b, "plte=%d:", npal);
    for (i = 0; i < npal; ++i) { uint8_t c3[3]; c3[0] = pal[i].red; c3[1] = pal[i].green; c3[2] = pal[i].blue; zpb_hex(b, c3, 3); }
    zpb_str(b, "\n");
  }
  {
    png_bytep ta = NULL;
    int nt = 0;
    png_color_16p tc = NULL;
    v = png_get_tRNS(png, info, &ta, &nt, &tc);
    if (v != 0) {
      zpb_fmt(b, "trns=%u n=%d alpha=", (unsigned)v, nt);
      if (ta != NULL) zpb_hex(b, ta, nt > 0 ? (size_t)nt : 0);
      if (tc != NULL) zpb_fmt(b, " color=%u,%u,%u,%u,%u", tc->index, tc->red, tc->green, tc->blue, tc->gray);
      zpb_str(b, "\n");
    }
  }
  {
    png_fixed_point g;
    int intent;
    png_fixed_point wx, wy, rx, ry, gx, gy, bx, by;
    if (png_get_gAMA_fixed(png, info, &g) != 0) zpb_fmt(b, "gama=%d\n", (int)g);
    if (png_get_sRGB(png, info, &intent) != 0) zpb_fmt(b, "srgb=%d\n", intent);
    if (png_get_cHRM_fixed(png, info, &wx, &wy, &rx, &ry, &gx, &gy, &bx, &by) != 0)
      zpb_fmt(b, "chrm=%d,%d,%d,%d,%d,%d,%d,%d\n", wx, wy, rx, ry, gx, gy, bx, by);
  }
  {
    png_color_8p sb = NULL;
    png_color_16p bg = NULL;
    png_uint_16p hist = NULL;
    png_uint_32 rx, ry;
    int unit;
    png_int_32 ox, oy;
    png_timep tm = NULL;
    if (png_get_sBIT(png, info, &sb) != 0 && sb != NULL)
      zpb_fmt(b, "sbit=%u,%u,%u,%u,%u\n", sb->red, sb->green, sb->blue, sb->gray, sb->alpha);
    if (png_get_bKGD(png, info, &bg) != 0 && bg != NULL)
      zpb_fmt(b, "bkgd=%u,%u,%u,%u,%u\n", bg->index, bg->red, bg->green, bg->blue, bg->gray);
    if (png_get_hIST(png, info, &hist) != 0 && hist != NULL) {
      zpb_fmt(b, "hist=");
      for (i = 0; i < npal; ++i) zpb_fmt(b, "%04x", hist[i]);
      zpb_str(b, "\n");
    }
    if (png_get_pHYs(png, info, &rx, &ry, &unit) != 0) zpb_fmt(b, "phys=%u,%u,%d\n", (unsigned)rx, (unsigned)ry, unit);
    if (png_get_oFFs(png, info, &ox, &oy, &unit) != 0) zpb_fmt(b, "offs=%d,%d,%d\n", (int)ox, (int)oy, unit);
    if (png_get_tIME(png, info, &tm) != 0 && tm != NULL)
      zpb_fmt(b, "time=%u,%u,%u,%u,%u,%u\n", tm->year, tm->month, tm->day, tm->hour, tm->minute, tm->second);
  }
  {
    png_charp purpose = NULL, units = NULL;
    png_charpp params = NULL;
    png_int_32 x0, x1;
    int type, np, unit;
    png_charp sw = NULL, sh = NULL;
    if (png_get_pCAL(png, info, &purpose, &x0, &x1, &type, &np, &units, &params) != 0) {
      zpb_str(b, "pcal=");
      zpb_hex(b, (const uint8_t*)purpose, strlen(purpose));
      zpb_fmt(b, ",%d,%d,%d,%d,", (int)x0, (int)x1, type, np);
      zpb_hex(b, (const uint8_t*)units, strlen(units));
      for (i = 0; i < np; ++i) { zpb_str(b, ","); zpb_hex(b, (const uint8_t*)params[i], strlen(params[i])); }
      zpb_str(b, "\n");
    }
    if (png_get_sCAL_s(png, info, &unit, &sw, &sh) != 0) {
      zpb_fmt(b, "scal=%d,", unit);
      zpb_hex(b, (const uint8_t*)sw, strlen(sw));
      zpb_str(b, ",");
      zpb_hex(b, (const uint8_t*)sh, strlen(sh));
      zpb_str(b, "\n");
    }
  }
  {
    png_sPLT_tp sp = NULL;
    n = png_get_sPLT(png, info, &sp);
    for (i = 0; i < n; ++i) {
      png_int_32 e;
      zpb_str(b, "splt=");
      zpb_hex(b, (const uint8_t*)sp[i].name, strlen(sp[i].name));
      zpb_fmt(b, ",%d,%d:", sp[i].depth, (int)sp[i].nentries);
      for (e = 0; e < sp[i].nentries; ++e)
        zpb_fmt(b, "%u/%u/%u/%u/%u;", sp[i].entries[e].red, sp[i].entries[e].green, sp[i].entries[e].blue,
                sp[i].entries[e].alpha, sp[i].entries[e].frequency);
      zpb_str(b, "\n");
    }
  }
  {
    png_textp tx = NULL;
    int nt = 0;
    png_get_text(png, info, &tx, &nt);
    for (i = 0; i < nt; ++i) {
      zpb_fmt(b, "text=%d,", tx[i].compression);
      zpb_hex(b, (const uint8_t*)tx[i].key, strlen(tx[i].key));
      zpb_fmt(b, ",%zu,%zu,", (size_t)tx[i].text_length, (size_t)tx[i].itxt_length);
      zpb_hex(b, (const uint8_t*)tx[i].text, tx[i].compression > 0 ? tx[i].itxt_length : tx[i].text_length);
      zpb_str(b, ",");
      if (tx[i].lang != NULL) zpb_hex(b, (const uint8_t*)tx[i].lang, strlen(tx[i].lang)); else zpb_str(b, "-");
      zpb_str(b, ",");
      if (tx[i].lang_key != NULL) zpb_hex(b, (const uint8_t*)tx[i].lang_key, strlen(tx[i].lang_key)); else zpb_str(b, "-");
      zpb_str(b, "\n");
    }
  }
  {
    png_charp name = NULL;
    int comp = 0;
    png_bytep prof = NULL;
    png_uint_32 plen = 0;
    png_bytep ex = NULL;
    png_uint_32 elen = 0;
    png_byte cp, tf, mc, fr;
    png_uint_32 cll, fall;
    png_fixed_point wx, wy, rx, ry, gx, gy, bx, by;
    png_uint_32 maxdl, mindl;
    if (png_get_iCCP(png, info, &name, &comp, &prof, &plen) != 0) {
      zpb_str(b, "iccp=");
      zpb_hex(b, (const uint8_t*)name, strlen(name));
      zpb_fmt(b, ",%d,%u,", comp, (unsigned)plen);
      zpb_hex(b, prof, plen);
      zpb_str(b, "\n");
    }
    if (png_get_eXIf_1(png, info, &elen, &ex) != 0) {
      zpb_fmt(b, "exif=%u,", (unsigned)elen);
      zpb_hex(b, ex, elen);
      zpb_str(b, "\n");
    }
    if (png_get_cICP(png, info, &cp, &tf, &mc, &fr) != 0) zpb_fmt(b, "cicp=%u,%u,%u,%u\n", cp, tf, mc, fr);
    if (png_get_cLLI_fixed(png, info, &cll, &fall) != 0) zpb_fmt(b, "clli=%u,%u\n", (unsigned)cll, (unsigned)fall);
    if (png_get_mDCV_fixed(png, info, &wx, &wy, &rx, &ry, &gx, &gy, &bx, &by, &maxdl, &mindl) != 0)
      zpb_fmt(b, "mdcv=%d,%d,%d,%d,%d,%d,%d,%d,%u,%u\n", wx, wy, rx, ry, gx, gy, bx, by, (unsigned)maxdl,
              (unsigned)mindl);
  }
}

/* flags */
#define ZPF_STRIP16 0x1u
#define ZPF_PACKING 0x2u
#define ZPF_PALETTE_TO_RGB 0x4u
#define ZPF_EXPAND_GRAY 0x8u
#define ZPF_GRAY_TO_RGB 0x10u
#define ZPF_TRNS_TO_ALPHA 0x20u
#define ZPF_STRIP_ALPHA 0x40u
#define ZPF_INTERLACE 0x80u
#define ZPF_GAMMA 0x100u
#define ZPF_DIMS_ONLY 0x200u
#define ZPF_EXPAND 0x400u
#define ZPF_NO_ROWS 0x800u
#define ZPF_TRNS_IF_VALID 0x1000u /* png_set_tRNS_to_alpha only when png_get_valid(tRNS) */

/* Reads `data` with the given libpng options and returns (as text) the message log, the info after png_read_info,
 * the info after png_read_update_info, the row data read so far (hex) and the end info. 1 = no png_error. */
int zp_png_read(const uint8_t* data, size_t size, uint32_t flags, double scrn_gamma, double file_gamma,
                size_t malloc_max, uint32_t cache_max, uint8_t** out, size_t* out_len) {
  ZpR ctx;
  ZpBuf* volatile dump = (ZpBuf*)calloc(1, sizeof(ZpBuf)); /* heap: must survive longjmp (non-volatile locals may live in registers) */
  volatile png_structp png = NULL;
  volatile png_infop info = NULL, end_info = NULL;
  uint8_t* volatile rows = NULL;
  volatile size_t rows_len = 0;
  volatile int ok = 0, stage = 0;
  memset(&ctx, 0, sizeof ctx);
    ctx.data = data;
  ctx.size = size;
  png = png_create_read_struct_2(PNG_LIBPNG_VER_STRING, &ctx, zpr_error, zpr_warning, NULL, zpr_malloc, zpr_free);
  if (png == NULL) goto done;
  if (setjmp(png_jmpbuf(png))) goto done;
  if (malloc_max != 0) png_set_chunk_malloc_max(png, malloc_max);
  if (cache_max != 0xffffffffu) png_set_chunk_cache_max(png, cache_max);
  info = png_create_info_struct(png);
  end_info = png_create_info_struct(png);
  png_set_read_fn(png, &ctx, zpr_read);
  png_read_info(png, info);
  stage = 1;
  {
    png_uint_32 w, h;
    int bd, ct, il;
    int passes, ch;
    size_t stride;
    png_uint_32 y;
    int p;
    png_get_IHDR(png, info, &w, &h, &bd, &ct, &il, NULL, NULL);
    zp_dump_info(dump, png, info, "head");
    if (flags & ZPF_DIMS_ONLY) { ok = 1; goto done; }
    if (flags & ZPF_STRIP16) png_set_strip_16(png);
    if (flags & ZPF_PACKING) png_set_packing(png);
    if (flags & ZPF_PALETTE_TO_RGB) png_set_palette_to_rgb(png);
    if (flags & ZPF_EXPAND) png_set_expand(png);
    if (flags & ZPF_EXPAND_GRAY) png_set_expand_gray_1_2_4_to_8(png);
    if (flags & ZPF_GRAY_TO_RGB) png_set_gray_to_rgb(png);
    if (flags & ZPF_TRNS_TO_ALPHA) {
      if (!(flags & ZPF_TRNS_IF_VALID) || png_get_valid(png, info, PNG_INFO_tRNS)) png_set_tRNS_to_alpha(png);
    }
    if (flags & ZPF_GAMMA) png_set_gamma(png, scrn_gamma, file_gamma);
    if (flags & ZPF_STRIP_ALPHA) png_set_strip_alpha(png);
    passes = (flags & ZPF_INTERLACE) ? png_set_interlace_handling(png) : 1;
    png_read_update_info(png, info);
    stage = 2;
    zp_dump_info(dump, png, info, "updated");
    ch = png_get_channels(png, info);
    stride = png_get_rowbytes(png, info);
    (void)ch;
    if (flags & ZPF_NO_ROWS) { png_read_end(png, end_info); stage = 4; ok = 1; goto done; }
    if (stride == 0 || (uint64_t)stride * h > (1u << 26)) {
      zpb_str(dump, "[skipped rows: too large]\n");
      ok = 1;
      goto done;
    }
    rows_len = stride * (size_t)h;
    rows = (uint8_t*)calloc(rows_len, 1);
    for (p = 0; p < passes; ++p) {
      for (y = 0; y < h; ++y) {
        png_bytep row = rows + (size_t)y * stride;
        png_read_rows(png, &row, NULL, 1);
      }
    }
    stage = 3;
    png_read_end(png, end_info);
    stage = 4;
    ok = 1;
  }
done:
  {
    ZpBuf res;
    memset(&res, 0, sizeof res);
    zpb_put(&res, ctx.log.p, ctx.log.len);
    zpb_fmt(&res, "status=%d stage=%d\n", (int)ok, (int)stage);
    zpb_put(&res, dump->p, dump->len);
    if (rows != NULL) {
      zpb_str(&res, "[rows]\n");
      zpb_hex(&res, rows, rows_len);
      zpb_str(&res, "\n");
    }
    if (stage == 4 && end_info != NULL && !(flags & ZPF_DIMS_ONLY)) zp_dump_info(&res, png, end_info, "end");
    free(ctx.log.p);
    free(dump->p);
    free(dump);
    free(rows);
    if (png != NULL) png_destroy_read_struct((png_structpp)&png, (png_infopp)&info, (png_infopp)&end_info);
    *out = res.p;
    *out_len = res.len;
  }
  return ok;
}

/* ------------------------------------------------------------------------------------------------------------- */
/* Writer with a TLV description of everything except the pixel data. */

typedef struct { const uint8_t* p; size_t n, off; int bad; } ZpC;
static uint32_t zc_u8(ZpC* c) { if (c->off + 1 > c->n) { c->bad = 1; return 0; } return c->p[c->off++]; }
static uint32_t zc_u16(ZpC* c) { uint32_t a = zc_u8(c); return (a << 8) | zc_u8(c); }
static uint32_t zc_u32(ZpC* c) { uint32_t a = zc_u16(c); return (a << 16) | zc_u16(c); }
static const char* zc_str(ZpC* c) {
  const char* s = (const char*)c->p + c->off;
  while (c->off < c->n && c->p[c->off] != 0) c->off++;
  if (c->off >= c->n) { c->bad = 1; return ""; }
  c->off++;
  return s;
}

typedef struct { uint8_t* p; size_t len, cap; ZpBuf log; } ZpOut;
static void zpo_err(png_structp png, png_const_charp t) {
  ZpOut* o = (ZpOut*)png_get_error_ptr(png);
  zpb_str(&o->log, "E:"); zpb_str(&o->log, t); zpb_str(&o->log, "\n");
  longjmp(png_jmpbuf(png), 1);
}
static void zpo_warn(png_structp png, png_const_charp t) {
  ZpOut* o = (ZpOut*)png_get_error_ptr(png);
  zpb_str(&o->log, "W:"); zpb_str(&o->log, t); zpb_str(&o->log, "\n");
}
static void zpo_write(png_structp png, png_bytep d, size_t n) {
  ZpOut* o = (ZpOut*)png_get_io_ptr(png);
  if (o->len + n > o->cap) {
    size_t nc = o->cap ? o->cap : 4096;
    while (nc < o->len + n) nc *= 2;
    o->p = (uint8_t*)realloc(o->p, nc);
    o->cap = nc;
  }
  memcpy(o->p + o->len, d, n);
  o->len += n;
}
static void zpo_flush(png_structp png) { (void)png; }

#define ZP_MAX_TEXT 64
/* `rows`: `h` full rows of `rowbytes` each (interlaced images are written with png_set_interlace_handling).
 * `tlv`: see tests/imageio_png_support for the tag list. Returns 1 when png_error was not raised. */
int zp_png_gen(uint32_t w, uint32_t h, int bit_depth, int color_type, int interlace, const uint8_t* rows,
               size_t rowbytes, const uint8_t* tlv, size_t tlv_len, uint8_t** out, size_t* out_len, uint8_t** log,
               size_t* log_len) {
  ZpOut o;
  ZpC c;
  volatile png_structp png = NULL;
  volatile png_infop info = NULL, end_info = NULL;
  png_text head_text[ZP_MAX_TEXT], end_text[ZP_MAX_TEXT];
  int nhead = 0, nend = 0;
  volatile int ok = 0;
  uint32_t filter_mask = 0xffffffffu, idat_size = 0;
  int level = -2, strategy = -1, memlevel = -1, wbits = -1;
  png_color palette[256];
  int npal = 0;
  png_byte trans_alpha[256];
  int ntrans = 0, has_trans_color = 0;
  png_color_16 trans_color, bkgd;
  int has_bkgd = 0;
  png_uint_16 hist[256];
  int has_hist = 0;
  int i;
  memset(&o, 0, sizeof o);
  memset(&c, 0, sizeof c);
  memset(&trans_color, 0, sizeof trans_color);
  memset(&bkgd, 0, sizeof bkgd);
  c.p = tlv; c.n = tlv_len;
  png = png_create_write_struct(PNG_LIBPNG_VER_STRING, &o, zpo_err, zpo_warn);
  if (png == NULL) goto done;
  info = png_create_info_struct(png);
  end_info = png_create_info_struct(png);
  if (setjmp(png_jmpbuf(png))) goto done;
  png_set_write_fn(png, &o, zpo_write, zpo_flush);
  png_set_IHDR(png, info, w, h, bit_depth, color_type, interlace, PNG_COMPRESSION_TYPE_DEFAULT,
               PNG_FILTER_TYPE_DEFAULT);
  while (c.off < c.n && !c.bad) {
    int tag = (int)zc_u8(&c);
    switch (tag) {
      case 'g': png_set_gAMA_fixed(png, info, (png_fixed_point)zc_u32(&c)); break;
      case 's': png_set_sRGB(png, info, (int)zc_u8(&c)); break;
      case 'c': {
        png_fixed_point v[8];
        for (i = 0; i < 8; ++i) v[i] = (png_fixed_point)zc_u32(&c);
        png_set_cHRM_fixed(png, info, v[0], v[1], v[2], v[3], v[4], v[5], v[6], v[7]);
        break;
      }
      case 'i': {
        const char* name = zc_str(&c);
        uint32_t n = zc_u32(&c);
        if (c.off + n > c.n) { c.bad = 1; break; }
        png_set_iCCP(png, info, name, 0, (png_const_bytep)(c.p + c.off), n);
        c.off += n;
        break;
      }
      case 'b': {
        png_color_8 sb;
        sb.red = (png_byte)zc_u8(&c); sb.green = (png_byte)zc_u8(&c); sb.blue = (png_byte)zc_u8(&c);
        sb.gray = (png_byte)zc_u8(&c); sb.alpha = (png_byte)zc_u8(&c);
        png_set_sBIT(png, info, &sb);
        break;
      }
      case 'k':
        bkgd.index = (png_byte)zc_u8(&c); bkgd.red = (png_uint_16)zc_u16(&c); bkgd.green = (png_uint_16)zc_u16(&c);
        bkgd.blue = (png_uint_16)zc_u16(&c); bkgd.gray = (png_uint_16)zc_u16(&c);
        has_bkgd = 1;
        break;
      case 'p': {
        uint32_t x = zc_u32(&c), y = zc_u32(&c);
        png_set_pHYs(png, info, x, y, (int)zc_u8(&c));
        break;
      }
      case 't': {
        png_time tm;
        tm.year = (png_uint_16)zc_u16(&c); tm.month = (png_byte)zc_u8(&c); tm.day = (png_byte)zc_u8(&c);
        tm.hour = (png_byte)zc_u8(&c); tm.minute = (png_byte)zc_u8(&c); tm.second = (png_byte)zc_u8(&c);
        png_set_tIME(png, info, &tm);
        break;
      }
      case 'x': {
        int place = (int)zc_u8(&c);
        png_text* t = place ? &end_text[nend] : &head_text[nhead];
        if ((place ? nend : nhead) >= ZP_MAX_TEXT) { c.bad = 1; break; }
        memset(t, 0, sizeof *t);
        t->compression = (int)(int8_t)zc_u8(&c);
        t->key = (png_charp)zc_str(&c);
        t->lang = (png_charp)zc_str(&c);
        t->lang_key = (png_charp)zc_str(&c);
        t->text = (png_charp)zc_str(&c);
        t->text_length = strlen(t->text);
        t->itxt_length = t->text_length;
        if (place) nend++; else nhead++;
        break;
      }
      case 'e': {
        uint32_t n = zc_u32(&c);
        if (c.off + n > c.n) { c.bad = 1; break; }
        png_set_eXIf_1(png, info, n, (png_bytep)(c.p + c.off));
        c.off += n;
        break;
      }
      case 'l': {
        png_sPLT_t sp;
        uint32_t n, k;
        png_sPLT_entry* ents;
        sp.name = (png_charp)zc_str(&c);
        sp.depth = (png_byte)zc_u8(&c);
        n = zc_u16(&c);
        ents = (png_sPLT_entry*)calloc(n ? n : 1, sizeof *ents);
        for (k = 0; k < n; ++k) {
          ents[k].red = (png_uint_16)zc_u16(&c); ents[k].green = (png_uint_16)zc_u16(&c);
          ents[k].blue = (png_uint_16)zc_u16(&c); ents[k].alpha = (png_uint_16)zc_u16(&c);
          ents[k].frequency = (png_uint_16)zc_u16(&c);
        }
        sp.entries = ents;
        sp.nentries = (png_int_32)n;
        png_set_sPLT(png, info, &sp, 1);
        free(ents);
        break;
      }
      case 'o': {
        int32_t x = (int32_t)zc_u32(&c), y = (int32_t)zc_u32(&c);
        png_set_oFFs(png, info, x, y, (int)zc_u8(&c));
        break;
      }
      case 'a': {
        const char* purpose = zc_str(&c);
        int32_t x0 = (int32_t)zc_u32(&c), x1 = (int32_t)zc_u32(&c);
        int type = (int)zc_u8(&c), np = (int)zc_u8(&c);
        const char* units = zc_str(&c);
        char* params[16];
        for (i = 0; i < np && i < 16; ++i) params[i] = (char*)zc_str(&c);
        png_set_pCAL(png, info, purpose, x0, x1, type, np, units, params);
        break;
      }
      case 'S': {
        int unit = (int)zc_u8(&c);
        const char* sw = zc_str(&c);
        const char* sh = zc_str(&c);
        png_set_sCAL_s(png, info, unit, sw, sh);
        break;
      }
      case 'h': {
        uint32_t n = zc_u16(&c);
        for (i = 0; i < 256; ++i) hist[i] = 0;
        for (i = 0; i < (int)n && i < 256; ++i) hist[i] = (png_uint_16)zc_u16(&c);
        has_hist = 1;
        break;
      }
      case 'P': {
        uint32_t n = zc_u16(&c);
        for (i = 0; i < (int)n && i < 256; ++i) {
          palette[i].red = (png_byte)zc_u8(&c); palette[i].green = (png_byte)zc_u8(&c); palette[i].blue = (png_byte)zc_u8(&c);
        }
        npal = (int)n;
        break;
      }
      case 'T': {
        uint32_t n = zc_u16(&c);
        for (i = 0; i < (int)n && i < 256; ++i) trans_alpha[i] = (png_byte)zc_u8(&c);
        ntrans = (int)n;
        break;
      }
      case 'U':
        trans_color.index = (png_byte)zc_u16(&c); trans_color.red = (png_uint_16)zc_u16(&c);
        trans_color.green = (png_uint_16)zc_u16(&c); trans_color.blue = (png_uint_16)zc_u16(&c);
        trans_color.gray = (png_uint_16)zc_u16(&c);
        has_trans_color = 1;
        break;
      case 'C': {
        png_byte a = (png_byte)zc_u8(&c), b = (png_byte)zc_u8(&c), d = (png_byte)zc_u8(&c), e = (png_byte)zc_u8(&c);
        png_set_cICP(png, info, a, b, d, e);
        break;
      }
      case 'L': {
        uint32_t a = zc_u32(&c), b = zc_u32(&c);
        png_set_cLLI_fixed(png, info, a, b);
        break;
      }
      case 'M': {
        png_fixed_point v[8];
        uint32_t a, b;
        for (i = 0; i < 8; ++i) v[i] = (png_fixed_point)zc_u32(&c);
        a = zc_u32(&c); b = zc_u32(&c);
        png_set_mDCV_fixed(png, info, v[0], v[1], v[2], v[3], v[4], v[5], v[6], v[7], a, b);
        break;
      }
      case 'F': filter_mask = zc_u32(&c); break;
      case 'V': level = (int)zc_u32(&c); break;
      case 'R': strategy = (int)zc_u32(&c); break;
      case 'Y': memlevel = (int)zc_u32(&c); break;
      case 'W': wbits = (int)zc_u32(&c); break;
      case 'Z': idat_size = zc_u32(&c); break;
      default: c.bad = 1; break;
    }
  }
  if (c.bad) { zpb_str(&o.log, "E:test shim: bad TLV\n"); goto done; }
  if (npal > 0) png_set_PLTE(png, info, palette, npal);
  if (ntrans > 0 || has_trans_color) png_set_tRNS(png, info, ntrans > 0 ? trans_alpha : NULL, ntrans, has_trans_color ? &trans_color : NULL);
  if (has_bkgd) png_set_bKGD(png, info, &bkgd);
  if (has_hist) png_set_hIST(png, info, hist);
  if (nhead > 0) png_set_text(png, info, head_text, nhead);
  if (nend > 0) png_set_text(png, end_info, end_text, nend);
  if (filter_mask != 0xffffffffu) png_set_filter(png, 0, (int)filter_mask);
  if (level != -2) png_set_compression_level(png, level);
  if (strategy != -1) png_set_compression_strategy(png, strategy);
  if (memlevel != -1) png_set_compression_mem_level(png, memlevel);
  if (wbits != -1) png_set_compression_window_bits(png, wbits);
  if (idat_size != 0) png_set_compression_buffer_size(png, idat_size);
  png_write_info(png, info);
  {
    int passes = interlace ? png_set_interlace_handling(png) : 1;
    int pass;
    uint32_t y;
    for (pass = 0; pass < passes; ++pass)
      for (y = 0; y < h; ++y) {
        png_bytep row = (png_bytep)(rows + (size_t)y * rowbytes);
        png_write_row(png, row);
      }
  }
  png_write_end(png, end_info);
  ok = 1;
done:
  *out = o.p; *out_len = o.len;
  *log = o.log.p; *log_len = o.log.len;
  if (png != NULL) {
    if (ok) png_destroy_write_struct((png_structpp)&png, (png_infopp)&info);
    else png_destroy_write_struct((png_structpp)&png, (png_infopp)&info);
  }
  if (end_info != NULL && png == NULL) { /* png_destroy_write_struct above freed info only */ }
  return ok;
}
