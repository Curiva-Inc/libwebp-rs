/* Flat libpng *writer* shim for differential tests: writes an IHDR-only PNG (no PLTE, no ancillary chunks, no
 * transforms) the way libwebp's WebPWritePNG does, but for any colour type / bit depth / interlace setting. Every
 * png_error()/png_warning() text is appended to `msg` as "E:<text>\n" / "W:<text>\n". */
#include <setjmp.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "png.h"

typedef struct {
  uint8_t* buf;
  size_t len, cap;
  char* msg;
  size_t msg_cap, msg_len;
  size_t fail_after; /* write error once this many bytes were written (SIZE_MAX = never) */
} ZpW;

static void zpw_msg(ZpW* c, const char* tag, const char* text) {
  size_t n = strlen(tag) + strlen(text) + 1;
  if (c->msg != NULL && c->msg_len + n + 1 <= c->msg_cap) {
    memcpy(c->msg + c->msg_len, tag, strlen(tag));
    memcpy(c->msg + c->msg_len + strlen(tag), text, strlen(text));
    c->msg[c->msg_len + n - 1] = '\n';
    c->msg_len += n;
    c->msg[c->msg_len] = 0;
  }
}

static void zpw_err(png_structp png, png_const_charp text) {
  zpw_msg((ZpW*)png_get_error_ptr(png), "E:", text);
  longjmp(png_jmpbuf(png), 1);
}
static void zpw_warn(png_structp png, png_const_charp text) {
  zpw_msg((ZpW*)png_get_error_ptr(png), "W:", text);
}
static void zpw_write(png_structp png, png_bytep data, size_t n) {
  ZpW* c = (ZpW*)png_get_io_ptr(png);
  if (c->len + n > c->fail_after) png_error(png, "Write Error");
  if (c->len + n > c->cap) {
    size_t nc = c->cap ? c->cap : 1024;
    while (nc < c->len + n) nc *= 2;
    c->buf = (uint8_t*)realloc(c->buf, nc);
    c->cap = nc;
  }
  memcpy(c->buf + c->len, data, n);
  c->len += n;
}
static void zpw_flush(png_structp png) { (void)png; }

static const int kStart[7] = {0, 4, 0, 2, 0, 1, 0};
static const int kInc[7] = {8, 8, 4, 4, 2, 2, 1};
static const int kYStart[7] = {0, 0, 4, 0, 2, 0, 1};
static const int kYInc[7] = {8, 8, 8, 4, 4, 2, 2};

static size_t rowbytes(int pixel_bits, uint32_t w) {
  return pixel_bits >= 8 ? (size_t)w * (pixel_bits >> 3) : ((size_t)w * pixel_bits + 7) >> 3;
}

/* Returns 1 on success, 0 on png_error. `rows` holds the rows back to back (for interlace = 1: pass by pass, only
 * non-empty passes). Output bytes (also those written before an error) are returned through out/out_len (free with
 * zp_png_free). `data_len` guards against reading past the supplied rows. */
int zp_png_write(uint32_t w, uint32_t h, int bit_depth, int color_type, int interlace, const uint8_t* rows,
                 size_t data_len, size_t fail_after, uint8_t** out, size_t* out_len, char* msg, size_t msg_cap) {
  ZpW ctx;
  volatile png_structp png;
  volatile png_infop info;
  int ok = 0;
  memset(&ctx, 0, sizeof(ctx));
  ctx.msg = msg;
  ctx.msg_cap = msg_cap;
  ctx.fail_after = fail_after;
  if (msg != NULL && msg_cap > 0) msg[0] = 0;
  png = png_create_write_struct(PNG_LIBPNG_VER_STRING, &ctx, zpw_err, zpw_warn);
  if (png == NULL) return 0;
  info = png_create_info_struct(png);
  if (info == NULL) {
    png_destroy_write_struct((png_structpp)&png, NULL);
    return 0;
  }
  if (setjmp(png_jmpbuf(png))) {
    png_destroy_write_struct((png_structpp)&png, (png_infopp)&info);
    goto done;
  }
  png_set_write_fn(png, &ctx, zpw_write, zpw_flush);
  png_set_IHDR(png, info, w, h, bit_depth, color_type, interlace,
               PNG_COMPRESSION_TYPE_DEFAULT, PNG_FILTER_TYPE_DEFAULT);
  png_write_info(png, info);
  {
    int channels = color_type == PNG_COLOR_TYPE_PALETTE ? 1
                   : (color_type & PNG_COLOR_MASK_COLOR) ? 3 : 1;
    int pixel_bits;
    size_t pos = 0;
    if (color_type & PNG_COLOR_MASK_ALPHA) channels++;
    pixel_bits = channels * bit_depth;
    if (interlace != 1) {
      uint32_t y;
      size_t rb = rowbytes(pixel_bits, w);
      for (y = 0; y < h; ++y) {
        png_bytep row;
        if (pos + rb > data_len) png_error(png, "test shim: not enough row data");
        row = (png_bytep)(rows + pos);
        png_write_rows(png, &row, 1);
        pos += rb;
      }
    } else {
      int pass;
      for (pass = 0; pass < 7; ++pass) {
        uint32_t pw = (w + kInc[pass] - 1 - kStart[pass]) / kInc[pass];
        uint32_t ph = (h + kYInc[pass] - 1 - kYStart[pass]) / kYInc[pass];
        uint32_t y;
        size_t rb = rowbytes(pixel_bits, pw);
        if (pw == 0 || ph == 0) continue;
        for (y = 0; y < ph; ++y) {
          png_bytep row;
          if (pos + rb > data_len) png_error(png, "test shim: not enough row data");
          row = (png_bytep)(rows + pos);
          png_write_rows(png, &row, 1);
          pos += rb;
        }
      }
    }
  }
  png_write_end(png, info);
  png_destroy_write_struct((png_structpp)&png, (png_infopp)&info);
  ok = 1;
done:
  *out = ctx.buf;
  *out_len = ctx.len;
  return ok;
}

void zp_png_free(uint8_t* p) { free(p); }
