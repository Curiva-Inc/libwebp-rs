/*
 * A libtiff-style decode driver over the original libjpeg API: the call sequence of tif_jpeg.c's JPEGSetupDecode
 * (optional JPEGTables stream read with jpeg_read_header(FALSE)), JPEGPreDecode (jpeg_abort, jpeg_read_header(TRUE),
 * colour-space override, raw_data_out, jpeg_start_decompress with a progress monitor) and JPEGDecode /
 * JPEGDecodeRaw (jpeg_read_scanlines one row at a time / jpeg_read_raw_data one iMCU row at a time,
 * jpeg_finish_decompress), with libtiff's source manager (fake EOI on exhaustion, skip that takes the refill path).
 * It exists to test the three pieces of the Rust decoder that only libtiff uses: jpeg_read_raw_data, the
 * TiffFakeEoi source and the scan-number limit of the progress monitor.
 */
#include <setjmp.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "jpeglib.h"
#include "jerror.h"
#include "oracle.h"

typedef struct {
  struct jpeg_error_mgr pub; /* must stay first */
  jmp_buf jb;
  ot_result *res;
  int max_scan;
} ot_err;

typedef struct {
  struct jpeg_source_mgr pub; /* must stay first */
  const uint8_t *data;
  size_t size;
} ot_src;

typedef struct {
  struct jpeg_decompress_struct cinfo;
  ot_err jerr;
  ot_src src;
  struct jpeg_progress_mgr progress;
} ot_state;

static void ot_error_exit(j_common_ptr c) {
  ot_err *e = (ot_err *)c->err;
  ot_result *r = e->res;
  if (!r->has_error) {
    r->has_error = 1;
    r->error_code = e->pub.msg_code;
    e->pub.format_message(c, r->error_message);
    r->error_message[OJ_MSG_LEN - 1] = 0;
  }
  jpeg_abort(c);
  longjmp(e->jb, 1);
}

static void ot_output_message(j_common_ptr c) {
  /* libtiff's TIFFjpeg_output_message: only reached for the first warning of the error manager */
  ot_err *e = (ot_err *)c->err;
  ot_result *r = e->res;
  if (r->n_printed < 8) {
    e->pub.format_message(c, r->printed[r->n_printed]);
    r->printed[r->n_printed][OJ_MSG_LEN - 1] = 0;
    r->n_printed++;
  }
}

static void ot_emit_message(j_common_ptr c, int level) {
  /* the stock emit_message with the stock output_message routed to ot_output_message */
  ot_err *e = (ot_err *)c->err;
  ot_result *r = e->res;
  if (level < 0) {
    if (r->n_warnings < OT_MAX_WARNINGS) {
      r->warn_code[r->n_warnings] = e->pub.msg_code;
      r->warn_parm[r->n_warnings] = 0; /* parameters are not compared (stale in the C for parameterless warnings) */
      r->n_warnings++;
    }
    if (e->pub.num_warnings == 0 || e->pub.trace_level >= 3) (*e->pub.output_message)(c);
    e->pub.num_warnings++;
  }
}

static void ot_progress(j_common_ptr c) {
  ot_err *e = (ot_err *)c->err;
  if (c->is_decompressor) {
    const int scan_no = ((j_decompress_ptr)c)->input_scan_number;
    if (scan_no >= e->max_scan) {
      e->res->progress_abort = 1;
      jpeg_abort(c);
      longjmp(e->jb, 1);
    }
  }
}

static void s_init(j_decompress_ptr cinfo) {
  ot_src *s = (ot_src *)cinfo->src;
  s->pub.next_input_byte = s->data;
  s->pub.bytes_in_buffer = s->size;
}
static boolean s_fill(j_decompress_ptr cinfo) {
  static const JOCTET dummy_EOI[2] = {0xFF, JPEG_EOI};
  WARNMS(cinfo, JWRN_JPEG_EOF);
  cinfo->src->next_input_byte = dummy_EOI;
  cinfo->src->bytes_in_buffer = 2;
  return TRUE;
}
static void s_skip(j_decompress_ptr cinfo, long num_bytes) {
  if (num_bytes > 0) {
    if ((size_t)num_bytes > cinfo->src->bytes_in_buffer) {
      (void)s_fill(cinfo);
    } else {
      cinfo->src->next_input_byte += (size_t)num_bytes;
      cinfo->src->bytes_in_buffer -= (size_t)num_bytes;
    }
  }
}
static void s_term(j_decompress_ptr cinfo) { (void)cinfo; }

static void set_src(ot_state *st, const uint8_t *d, size_t n) {
  st->src.data = d;
  st->src.size = n;
  st->cinfo.src = &st->src.pub;
  st->src.pub.init_source = s_init;
  st->src.pub.fill_input_buffer = s_fill;
  st->src.pub.skip_input_data = s_skip;
  st->src.pub.resync_to_restart = jpeg_resync_to_restart;
  st->src.pub.term_source = s_term;
  st->src.pub.bytes_in_buffer = 0;
  st->src.pub.next_input_byte = NULL;
}

ot_result *ot_decode(const uint8_t *data, size_t size, const ot_opts *o) {
  ot_result *r = (ot_result *)calloc(1, sizeof(ot_result));
  ot_state *st = (ot_state *)calloc(1, sizeof(ot_state));
  struct jpeg_decompress_struct *c;
  uint8_t *out = NULL;
  size_t out_len = 0, out_cap = 0;
  int ci;
  if (r == NULL || st == NULL) return r;
  c = &st->cinfo;
  r->finish_result = -1;
  r->tables_result = -1;
  st->jerr.res = r;
  st->jerr.max_scan = o->max_scan;
  c->err = jpeg_std_error(&st->jerr.pub);
  st->jerr.pub.error_exit = ot_error_exit;
  st->jerr.pub.output_message = ot_output_message;
  st->jerr.pub.emit_message = ot_emit_message;
  if (setjmp(st->jerr.jb)) goto done;
  jpeg_create_decompress(c);
  if (o->max_scan >= 0) {
    c->progress = &st->progress;
    st->progress.progress_monitor = ot_progress;
  }
  if (o->tables != NULL) {
    r->stage = 0;
    set_src(st, o->tables, o->tables_len);
    r->tables_result = jpeg_read_header(c, FALSE);
    if (r->tables_result != JPEG_HEADER_TABLES_ONLY) {
      r->bogus_tables = 1;
      goto done;
    }
  }
  r->stage = 1;
  set_src(st, data, size);
  jpeg_abort((j_common_ptr)c);
  r->header_result = jpeg_read_header(c, TRUE);
  r->image_width = c->image_width;
  r->image_height = c->image_height;
  r->ncomp = c->num_components;
  r->prec = c->data_precision;
  r->progressive = c->progressive_mode;
  r->multiscan = jpeg_has_multiple_scans(c);
  r->max_h = c->max_h_samp_factor;
  r->max_v = c->max_v_samp_factor;
  for (ci = 0; ci < c->num_components && ci < 4; ci++) {
    r->h[ci] = c->comp_info[ci].h_samp_factor;
    r->v[ci] = c->comp_info[ci].v_samp_factor;
    r->wib[ci] = c->comp_info[ci].width_in_blocks;
    r->hib[ci] = c->comp_info[ci].height_in_blocks;
  }
  if (c->num_components > 4 || c->num_components < 1) goto done;
  if (o->mode == 1) {
    c->jpeg_color_space = JCS_YCbCr;
    c->out_color_space = JCS_RGB;
  } else {
    c->jpeg_color_space = JCS_UNKNOWN;
    c->out_color_space = JCS_UNKNOWN;
  }
  c->raw_data_out = (o->mode == 2) ? TRUE : FALSE;
  r->stage = 2;
  jpeg_start_decompress(c);
  r->out_w = c->output_width;
  r->out_h = c->output_height;
  r->out_comps = c->output_components;
  r->stage = 3;
  if (o->mode == 2) {
    JSAMPARRAY planes[4];
    int n = c->max_v_samp_factor * DCTSIZE;
    for (ci = 0; ci < c->num_components; ci++)
    {
      planes[ci] = (*c->mem->alloc_sarray)((j_common_ptr)c, JPOOL_IMAGE, c->comp_info[ci].width_in_blocks * DCTSIZE,
                                           (JDIMENSION)(c->comp_info[ci].v_samp_factor * DCTSIZE));
      /* libjpeg leaves the rows uninitialised and skips block rows below the image: start from zeros */
      { int kk; for (kk = 0; kk < c->comp_info[ci].v_samp_factor * DCTSIZE; kk++) memset(planes[ci][kk], 0, (size_t)c->comp_info[ci].width_in_blocks * DCTSIZE); }
    }
    while (c->output_scanline < c->output_height) {
      int k;
      if ((int)jpeg_read_raw_data(c, (JSAMPIMAGE)planes, (JDIMENSION)n) != n) goto done;
      r->rows_read += n;
      for (ci = 0; ci < c->num_components; ci++) {
        size_t rowbytes = (size_t)c->comp_info[ci].width_in_blocks * DCTSIZE;
        for (k = 0; k < c->comp_info[ci].v_samp_factor * DCTSIZE; k++) {
          if (out_len + rowbytes > out_cap) {
            out_cap = (out_cap + rowbytes) * 2;
            out = (uint8_t *)realloc(out, out_cap);
          }
          memcpy(out + out_len, planes[ci][k], rowbytes);
          out_len += rowbytes;
        }
      }
    }
  } else {
    size_t rowbytes = (size_t)c->output_width * c->output_components;
    JSAMPROW row = (JSAMPROW)malloc(rowbytes + 1);
    while (c->output_scanline < c->output_height) {
      if ((int)jpeg_read_scanlines(c, &row, 1) != 1) {
        free(row);
        goto done;
      }
      r->rows_read++;
      if (out_len + rowbytes > out_cap) {
        out_cap = (out_cap + rowbytes) * 2;
        out = (uint8_t *)realloc(out, out_cap);
      }
      memcpy(out + out_len, row, rowbytes);
      out_len += rowbytes;
    }
    free(row);
  }
  r->stage = 4;
  r->finish_result = jpeg_finish_decompress(c);
  r->stage = 5;
  r->ok = 1;
done:
  r->num_warnings = st->jerr.pub.num_warnings;
  r->consumed = st->src.size - st->src.pub.bytes_in_buffer;
  r->data = out;
  r->data_len = out_len;
  r->bytes_left = st->src.pub.bytes_in_buffer;
  jpeg_destroy_decompress(c);
  free(st);
  return r;
}

void ot_result_free(ot_result *r) {
  if (r != NULL) {
    free(r->data);
    free(r);
  }
}
size_t ot_sizeof_opts(void) { return sizeof(ot_opts); }
size_t ot_sizeof_result(void) { return sizeof(ot_result); }
