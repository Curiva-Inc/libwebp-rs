/*
 * Decode driver over the original libjpeg API, shaped like ReadJPEGInternal() in libwebp's imageio/jpegdec.c
 * (custom error manager with error_exit = longjmp, a memory source whose fill_input_buffer raises
 * ERREXIT(JERR_FILE_READ) and whose skip_input_data clamps to the buffer, marker saving, one jpeg_read_scanlines
 * call per row) but parametrised so tests can explore the decoder, and reporting everything observable.
 *
 * Ordering note: jpeg_finish_decompress()/jpeg_abort_decompress() free the image pool (comp_info, the saved
 * marker list) and jpeg_read_icc_profile() needs the decoder in the READY/SCANNING state, so the marker list and
 * ICC profile are captured just BEFORE the finish/abort call, exactly where jpegdec.c reads them.
 */
#include <setjmp.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "jpeglib.h"
#include "jerror.h"
#include "jpegint.h" /* struct jpeg_decomp_master: the `lossless` flag has no public accessor */
#include "oracle.h"

typedef struct {
  struct jpeg_error_mgr pub; /* must stay first */
  jmp_buf jb_main;
  jmp_buf jb_clean;
  int phase; /* 0 decode, 1 snapshot (ICC), 2 destroy */
  oj_decode_result *res;
} oj_err;

typedef struct {
  struct jpeg_source_mgr pub; /* must stay first */
  const uint8_t *data;
  size_t size;
} oj_src;

typedef struct {
  struct jpeg_decompress_struct cinfo;
  oj_err jerr;
  oj_src src;
  const uint8_t *data;
  size_t size;
  uint8_t *rowbuf;
  void **rows;
  int snapshot_done;
} oj_state;

static void oj_error_exit(j_common_ptr c) {
  oj_err *e = (oj_err *)c->err;
  oj_decode_result *r = e->res;
  if (e->phase == 0 && !r->has_error) {
    r->has_error = 1;
    r->error_code = e->pub.msg_code;
    memcpy(r->error_parm, e->pub.msg_parm.i, sizeof(r->error_parm));
    e->pub.format_message(c, r->error_message);
    r->error_message[OJ_MSG_LEN - 1] = 0;
  } else if (e->phase == 1) {
    r->icc_error_code = e->pub.msg_code;
  }
  longjmp(e->phase == 0 ? e->jb_main : e->jb_clean, 1);
}

static void oj_emit_message(j_common_ptr c, int level) {
  oj_err *e = (oj_err *)c->err;
  oj_decode_result *r = e->res;
  if (level < 0) {
    /* Same bookkeeping as the stock emit_message, minus the output. */
    if (r->n_warnings < OJ_MAX_WARNINGS) {
      oj_msg *w = (oj_msg *)realloc(r->warnings, (r->n_warnings + 1) * sizeof(oj_msg));
      if (w != NULL) {
        r->warnings = w;
        w[r->n_warnings].msg_code = e->pub.msg_code;
        memcpy(w[r->n_warnings].parm, e->pub.msg_parm.i, sizeof(w[0].parm));
        r->n_warnings++;
      }
    }
    e->pub.num_warnings++;
  }
}

static void oj_output_message(j_common_ptr c) { (void)c; }

/* ---- the jpegdec.c source manager */
static void ctx_init(j_decompress_ptr cinfo) {
  oj_src *ctx = (oj_src *)cinfo->src;
  ctx->pub.next_input_byte = ctx->data;
  ctx->pub.bytes_in_buffer = ctx->size;
}
static boolean ctx_fill(j_decompress_ptr cinfo) {
  ERREXIT(cinfo, JERR_FILE_READ);
  return FALSE;
}
static void ctx_skip(j_decompress_ptr cinfo, long jump_size) {
  oj_src *ctx = (oj_src *)cinfo->src;
  size_t jump;
  if (jump_size <= 0) return;
  jump = (size_t)jump_size;
  if (jump > ctx->pub.bytes_in_buffer) jump = ctx->pub.bytes_in_buffer;
  ctx->pub.bytes_in_buffer -= jump;
  ctx->pub.next_input_byte += jump;
}
static void ctx_term(j_decompress_ptr cinfo) { (void)cinfo; }

static void gather_scalars(oj_state *st, oj_decode_result *r) {
  struct jpeg_decompress_struct *c = &st->cinfo;
  r->image_width = c->image_width;
  r->image_height = c->image_height;
  r->num_components = c->num_components;
  r->jpeg_color_space = (int)c->jpeg_color_space;
  r->data_precision = c->data_precision;
  r->progressive_mode = c->progressive_mode;
  r->arith_code = c->arith_code;
  r->lossless = c->master != NULL ? c->master->lossless : 0;
  r->restart_interval = c->restart_interval;
  r->saw_jfif_marker = c->saw_JFIF_marker;
  r->jfif_major_version = c->JFIF_major_version;
  r->jfif_minor_version = c->JFIF_minor_version;
  r->density_unit = c->density_unit;
  r->x_density = c->X_density;
  r->y_density = c->Y_density;
  r->saw_adobe_marker = c->saw_Adobe_marker;
  r->adobe_transform = c->Adobe_transform;
  r->ccir601_sampling = c->CCIR601_sampling;
}

/* Valid only while the image pool is alive (after jpeg_read_header, before finish/abort). */
static void gather_header_tables(oj_state *st, oj_decode_result *r) {
  struct jpeg_decompress_struct *c = &st->cinfo;
  int i, n;
  r->max_h_samp_factor = c->max_h_samp_factor;
  r->max_v_samp_factor = c->max_v_samp_factor;
  r->total_imcu_rows = c->total_iMCU_rows;
  n = c->num_components;
  if (c->comp_info == NULL || n < 0) n = 0;
  if (n > OJ_MAX_COMPS) n = OJ_MAX_COMPS;
  r->n_comps = n;
  for (i = 0; i < n; i++) {
    const jpeg_component_info *p = &c->comp_info[i];
    oj_comp *o = &r->comps[i];
    o->component_id = p->component_id;
    o->component_index = p->component_index;
    o->h_samp_factor = p->h_samp_factor;
    o->v_samp_factor = p->v_samp_factor;
    o->quant_tbl_no = p->quant_tbl_no;
    o->dc_tbl_no_header = p->dc_tbl_no;
    o->ac_tbl_no_header = p->ac_tbl_no;
    o->dc_tbl_no_final = p->dc_tbl_no;
    o->ac_tbl_no_final = p->ac_tbl_no;
    o->width_in_blocks = p->width_in_blocks;
    o->height_in_blocks = p->height_in_blocks;
  }
  for (i = 0; i < 4; i++) {
    if (c->quant_tbl_ptrs[i] != NULL) {
      r->qtbl[i].present = 1;
      r->qtbl[i].sent_table = c->quant_tbl_ptrs[i]->sent_table;
      memcpy(r->qtbl[i].quantval, c->quant_tbl_ptrs[i]->quantval, sizeof(r->qtbl[i].quantval));
    }
    if (c->dc_huff_tbl_ptrs[i] != NULL) {
      r->dc_htbl[i].present = 1;
      memcpy(r->dc_htbl[i].bits, c->dc_huff_tbl_ptrs[i]->bits, 17);
      memcpy(r->dc_htbl[i].huffval, c->dc_huff_tbl_ptrs[i]->huffval, 256);
    }
    if (c->ac_huff_tbl_ptrs[i] != NULL) {
      r->ac_htbl[i].present = 1;
      memcpy(r->ac_htbl[i].bits, c->ac_huff_tbl_ptrs[i]->bits, 17);
      memcpy(r->ac_htbl[i].huffval, c->ac_huff_tbl_ptrs[i]->huffval, 256);
    }
  }
  memcpy(r->arith_dc_l, c->arith_dc_L, 16);
  memcpy(r->arith_dc_u, c->arith_dc_U, 16);
  memcpy(r->arith_ac_k, c->arith_ac_K, 16);
}

static void gather_output(oj_state *st, oj_decode_result *r) {
  struct jpeg_decompress_struct *c = &st->cinfo;
  int i;
  r->output_width = c->output_width;
  r->output_height = c->output_height;
  r->out_color_components = c->out_color_components;
  r->output_components = c->output_components;
  r->rec_outbuf_height = c->rec_outbuf_height;
  r->out_color_space = (int)c->out_color_space;
  r->scale_num = c->scale_num;
  r->scale_denom = c->scale_denom;
#if JPEG_LIB_VERSION >= 70
  r->min_dct_scaled_size = c->min_DCT_h_scaled_size;
#else
  r->min_dct_scaled_size = c->min_DCT_scaled_size;
#endif
  for (i = 0; i < r->n_comps; i++) {
    const jpeg_component_info *p = &c->comp_info[i];
    oj_comp *o = &r->comps[i];
#if JPEG_LIB_VERSION >= 70
    o->dct_scaled_size = p->DCT_h_scaled_size;
#else
    o->dct_scaled_size = p->DCT_scaled_size;
#endif
    o->downsampled_width = p->downsampled_width;
    o->downsampled_height = p->downsampled_height;
    o->component_needed = p->component_needed;
  }
}

/* Plain field reads; safe after finish/abort too (the cinfo itself is still alive). */
static void gather_end(oj_state *st, oj_decode_result *r) {
  struct jpeg_decompress_struct *c = &st->cinfo;
  r->num_warnings = st->jerr.pub.num_warnings;
  r->output_scanline = c->output_scanline;
  r->input_scan_number = c->input_scan_number;
  r->input_imcu_row = c->input_iMCU_row;
  r->output_scan_number = c->output_scan_number;
  r->output_imcu_row = c->output_iMCU_row;
  r->unread_marker = c->unread_marker;
  if (c->src != NULL) {
    uintptr_t nb = (uintptr_t)c->src->next_input_byte;
    uintptr_t lo = (uintptr_t)st->data, hi = lo + st->size;
    r->bytes_in_buffer = c->src->bytes_in_buffer;
    if (nb >= lo && nb <= hi) {
      r->bytes_consumed = (size_t)(nb - lo);
    } else {
      r->bytes_consumed = st->size; /* reading from the stock source's fake-EOI buffer */
      r->fake_eoi_inserted = 1;
    }
  }
}

static void collect_markers(oj_state *st, oj_decode_result *r) {
  jpeg_saved_marker_ptr m;
  size_t n = 0, i = 0;
  for (m = st->cinfo.marker_list; m != NULL; m = m->next) n++;
  if (n == 0) return;
  r->markers = (oj_saved_marker *)calloc(n, sizeof(oj_saved_marker));
  if (r->markers == NULL) {
    r->alloc_failed = 1;
    return;
  }
  for (m = st->cinfo.marker_list; m != NULL && i < n; m = m->next, i++) {
    oj_saved_marker *o = &r->markers[i];
    o->marker = m->marker;
    o->original_length = m->original_length;
    o->data_length = m->data_length;
    if (m->data_length > 0) {
      o->data = (uint8_t *)malloc(m->data_length);
      if (o->data == NULL) {
        r->alloc_failed = 1;
        o->data_length = 0;
      } else {
        memcpy(o->data, m->data, m->data_length);
      }
    }
  }
  r->n_markers = i;
}

/* Capture everything that lives in the image pool; errors inside jpeg_read_icc_profile are recorded, not fatal. */
static void snapshot(oj_state *st, oj_decode_result *r, const oj_decode_opts *o) {
  const int saved_phase = st->jerr.phase;
  if (st->snapshot_done) return;
  st->snapshot_done = 1;
  st->jerr.phase = 1;
  if (setjmp(st->jerr.jb_clean) == 0) {
    gather_scalars(st, r);
    if (r->header_done) gather_header_tables(st, r);
    if (r->start_done) gather_output(st, r);
    collect_markers(st, r);
    if (o->read_icc && r->header_done) {
      JOCTET *icc = NULL;
      unsigned int icc_len = 0;
      r->icc_attempted = 1;
      if (jpeg_read_icc_profile(&st->cinfo, &icc, &icc_len)) {
        r->icc_found = 1;
        r->icc = icc;
        r->icc_len = icc_len;
      }
    }
  }
  st->jerr.phase = saved_phase;
}

static int pick_api(const oj_decode_opts *o, int precision) {
  if (o->read_api == 1) return 8;
  if (precision > 12) return 16;
  if (precision > 8) return 12;
  return 8;
}

oj_decode_result *oj_decode(const uint8_t *data, size_t size, const oj_decode_opts *o) {
  oj_decode_result *r = (oj_decode_result *)calloc(1, sizeof(*r));
  oj_state *st;
  static const uint8_t empty = 0;

  if (r == NULL) return NULL;
  r->finish_result = -1;
  r->start_decompress_result = -1;
  r->read_header_result = -1;
  if (data == NULL) data = &empty;
  if (o->require_soi && (size < 2 || data[0] != 0xFF || data[1] != 0xD8)) {
    r->precheck_failed = 1;
    return r;
  }
  st = (oj_state *)calloc(1, sizeof(*st));
  if (st == NULL) {
    r->alloc_failed = 1;
    return r;
  }
  st->data = data;
  st->size = size;
  st->jerr.res = r;
  st->cinfo.err = jpeg_std_error(&st->jerr.pub);
  st->jerr.pub.error_exit = oj_error_exit;
  st->jerr.pub.emit_message = oj_emit_message;
  st->jerr.pub.output_message = oj_output_message;
  st->jerr.pub.trace_level = 0;
  /* All state that is read after a longjmp lives in heap objects reachable from `r` and `st`, whose pointers
   * never change after this point, so nothing needs `volatile`. */
  if (setjmp(st->jerr.jb_main)) goto finish;

  r->stage = 0;
  jpeg_create_decompress(&st->cinfo);
  if (o->eof_mode == 1) {
    jpeg_mem_src(&st->cinfo, data, (unsigned long)size);
  } else {
    st->cinfo.src = &st->src.pub;
    st->src.data = data;
    st->src.size = size;
    st->src.pub.init_source = ctx_init;
    st->src.pub.fill_input_buffer = ctx_fill;
    st->src.pub.skip_input_data = ctx_skip;
    st->src.pub.resync_to_restart = jpeg_resync_to_restart;
    st->src.pub.term_source = ctx_term;
    st->src.pub.bytes_in_buffer = 0;
    st->src.pub.next_input_byte = NULL;
  }
  {
    size_t i;
    for (i = 0; i < o->n_save_markers; i++) {
      jpeg_save_markers(&st->cinfo, o->save_markers[i].marker, o->save_markers[i].limit);
    }
  }
  r->read_header_result = jpeg_read_header(&st->cinfo, TRUE);
  r->header_done = 1;
  if (o->stop_after_header) {
    r->ok = 1;
    r->stage = 4;
    goto finish;
  }

  if (o->out_color_space >= 0) st->cinfo.out_color_space = (J_COLOR_SPACE)o->out_color_space;
  st->cinfo.dct_method = (J_DCT_METHOD)o->dct_method;
  st->cinfo.do_fancy_upsampling = o->do_fancy_upsampling ? TRUE : FALSE;
  st->cinfo.do_block_smoothing = o->do_block_smoothing ? TRUE : FALSE;
  st->cinfo.scale_num = o->scale_num;
  st->cinfo.scale_denom = o->scale_denom;

  r->stage = 1;
  r->start_decompress_result = jpeg_start_decompress(&st->cinfo);
  r->start_done = 1;

  r->stage = 2;
  {
    const int api = pick_api(o, st->cinfo.data_precision);
    const size_t ssz = api == 8 ? 1 : 2;
    const size_t stride = (size_t)st->cinfo.output_width * (size_t)st->cinfo.output_components * ssz;
    const unsigned int per = o->rows_per_call == 0 ? 1 : o->rows_per_call;
    size_t cap = 0;
    unsigned int i;
    r->read_api_used = api;
    r->sample_size = (int)ssz;
    st->rowbuf = (uint8_t *)malloc(stride * per + 1);
    st->rows = (void **)malloc(sizeof(void *) * per);
    if (st->rowbuf == NULL || st->rows == NULL) {
      r->alloc_failed = 1;
      goto finish;
    }
    for (i = 0; i < per; i++) st->rows[i] = st->rowbuf + (size_t)i * stride;
    while (st->cinfo.output_scanline < st->cinfo.output_height &&
           (o->max_rows < 0 || st->cinfo.output_scanline < (unsigned int)o->max_rows)) {
      JDIMENSION n;
      /* Zero the row buffers so bytes the decoder does not write (e.g. the tail of an RGB565 row) are defined. */
      memset(st->rowbuf, 0, stride * per + 1);
      if (api == 8) {
        n = jpeg_read_scanlines(&st->cinfo, (JSAMPARRAY)st->rows, per);
      } else if (api == 12) {
        n = jpeg12_read_scanlines(&st->cinfo, (J12SAMPARRAY)st->rows, per);
      } else {
        n = jpeg16_read_scanlines(&st->cinfo, (J16SAMPARRAY)st->rows, per);
      }
      if (n == 0) {
        r->zero_read = 1;
        break;
      }
      if (n > per) n = per; /* defensive; libjpeg never reports more than asked */
      {
        size_t add = (size_t)n * stride;
        if (r->pixels_len + add > o->pixel_limit_bytes) {
          r->pixel_limit_hit = 1;
          break;
        }
        if (r->pixels_len + add > cap) {
          size_t ncap = cap == 0 ? add : cap * 2;
          uint8_t *np;
          while (ncap < r->pixels_len + add) ncap *= 2;
          if (ncap > o->pixel_limit_bytes) ncap = o->pixel_limit_bytes;
          np = (uint8_t *)realloc(r->pixels, ncap > 0 ? ncap : 1);
          if (np == NULL) {
            r->alloc_failed = 1;
            break;
          }
          r->pixels = np;
          cap = ncap;
        }
        memcpy(r->pixels + r->pixels_len, st->rowbuf, add);
        r->pixels_len += add;
        r->rows_read = stride > 0 ? (unsigned int)(r->pixels_len / stride) : st->cinfo.output_scanline;
      }
    }
  }
  if (r->zero_read || r->pixel_limit_hit || r->alloc_failed) goto finish;

  snapshot(st, r, o); /* before finish/abort frees the image pool; see the header comment */
  if (st->cinfo.output_scanline < st->cinfo.output_height && o->early_stop_mode == 0) {
    /* stopped early on request (max_rows): abort instead of finishing */
    jpeg_abort_decompress(&st->cinfo);
    r->aborted = 1;
    r->ok = 1;
    r->stage = 4;
    goto finish;
  }
  /* A complete read, or an early stop with early_stop_mode 1 (jpeg_finish_decompress then raises
   * JERR_TOO_LITTLE_DATA, which is what the test wants to observe). */
  r->stage = 3;
  r->finish_result = jpeg_finish_decompress(&st->cinfo);
  r->ok = 1;
  r->stage = 4;

finish:
  snapshot(st, r, o);
  gather_end(st, r);
  st->jerr.phase = 2;
  if (setjmp(st->jerr.jb_clean) == 0) {
    jpeg_destroy_decompress(&st->cinfo);
  }
  free(st->rowbuf);
  free(st->rows);
  free(st);
  return r;
}

void oj_decode_result_free(oj_decode_result *r) {
  size_t i;
  if (r == NULL) return;
  free(r->warnings);
  free(r->pixels);
  for (i = 0; i < r->n_markers; i++) free(r->markers[i].data);
  free(r->markers);
  free(r->icc);
  free(r);
}

/* Layout self-checks used by the Rust side (src/ffi.rs asserts these against size_of of its mirrors). */
size_t oj_sizeof_decode_opts(void) { return sizeof(oj_decode_opts); }
size_t oj_sizeof_decode_result(void) { return sizeof(oj_decode_result); }
size_t oj_sizeof_comp(void) { return sizeof(oj_comp); }
