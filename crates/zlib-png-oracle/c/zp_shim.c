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
