/*
 * Compress wrapper over the original libjpeg API, used to generate test streams with the real C compressor.
 * Output goes to memory through the stock jpeg_mem_dest; errors longjmp back here and come out as a message.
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
  oc_result *res;
} oc_err;

static void oc_error_exit(j_common_ptr c) {
  oc_err *e = (oc_err *)c->err;
  e->pub.format_message(c, e->res->error);
  e->res->error[OJ_MSG_LEN - 1] = 0;
  longjmp(e->jb, 1);
}
static void oc_emit_message(j_common_ptr c, int level) {
  if (level < 0) c->err->num_warnings++;
}
static void oc_output_message(j_common_ptr c) { (void)c; }

static void fail(oc_result *r, const char *msg) {
  snprintf(r->error, OJ_MSG_LEN, "%s", msg);
  r->ok = 0;
}

typedef struct {
  struct jpeg_compress_struct cinfo;
  oc_err jerr;
  unsigned char *outbuf;
  unsigned long outsize;
  JSAMPROW *rows;
  jpeg_scan_info *script; /* ours (a caller-supplied scan script); jpeg_simple_progression's is pool-owned */
} oc_state;

oc_result *oc_compress(const oc_params *p) {
  oc_result *r = (oc_result *)calloc(1, sizeof(*r));
  oc_state *st;
  unsigned int per, y;
  size_t stride;
  int precision;
  int api;

  if (r == NULL) return NULL;
  st = (oc_state *)calloc(1, sizeof(*st));
  if (st == NULL) {
    fail(r, "out of memory");
    return r;
  }
  st->jerr.res = r;
  st->cinfo.err = jpeg_std_error(&st->jerr.pub);
  st->jerr.pub.error_exit = oc_error_exit;
  st->jerr.pub.emit_message = oc_emit_message;
  st->jerr.pub.output_message = oc_output_message;
  if (setjmp(st->jerr.jb)) {
    r->ok = 0;
    jpeg_destroy_compress(&st->cinfo);
    free(st->outbuf);
    free(st->rows);
    free(st->script);
    free(st);
    return r;
  }

  precision = p->precision;
  api = precision > 12 ? 16 : (precision > 8 ? 12 : 8);
  stride = (size_t)p->width * (size_t)p->in_components;
  per = p->rows_per_call == 0 ? 1 : p->rows_per_call;

  jpeg_create_compress(&st->cinfo);
  jpeg_mem_dest(&st->cinfo, &st->outbuf, &st->outsize);
  st->cinfo.image_width = p->width;
  st->cinfo.image_height = p->height;
  st->cinfo.input_components = p->in_components;
  st->cinfo.in_color_space = (J_COLOR_SPACE)p->in_color_space;
  st->cinfo.data_precision = precision;
  jpeg_set_defaults(&st->cinfo);

  if (p->jpeg_color_space >= 0) jpeg_set_colorspace(&st->cinfo, (J_COLOR_SPACE)p->jpeg_color_space);
  if (p->quality >= 0) jpeg_set_quality(&st->cinfo, p->quality, p->force_baseline ? TRUE : FALSE);
  if (p->sampling != NULL) {
    size_t i;
    if ((int)p->n_sampling != st->cinfo.num_components) ERREXIT(&st->cinfo, JERR_COMPONENT_COUNT);
    for (i = 0; i < p->n_sampling; i++) {
      st->cinfo.comp_info[i].h_samp_factor = p->sampling[2 * i];
      st->cinfo.comp_info[i].v_samp_factor = p->sampling[2 * i + 1];
    }
  }
  if (p->lossless_set) jpeg_enable_lossless(&st->cinfo, p->lossless_predictor, p->lossless_point_transform);
  if (p->scans != NULL) {
    size_t i;
    int k;
    jpeg_scan_info *script = (jpeg_scan_info *)calloc(p->n_scans, sizeof(jpeg_scan_info));
    if (script == NULL) ERREXIT(&st->cinfo, JERR_OUT_OF_MEMORY);
    for (i = 0; i < p->n_scans; i++) {
      script[i].comps_in_scan = p->scans[i].comps;
      for (k = 0; k < 4; k++) script[i].component_index[k] = p->scans[i].component_index[k];
      script[i].Ss = p->scans[i].ss;
      script[i].Se = p->scans[i].se;
      script[i].Ah = p->scans[i].ah;
      script[i].Al = p->scans[i].al;
    }
    st->script = script; /* libjpeg keeps the pointer for the whole compression; freed with the state */
    st->cinfo.scan_info = script;
    st->cinfo.num_scans = (int)p->n_scans;
  } else if (p->progressive) {
    jpeg_simple_progression(&st->cinfo);
  }
  if (p->arith_code) st->cinfo.arith_code = TRUE;
  if (p->optimize_coding) st->cinfo.optimize_coding = TRUE;
  if (p->restart_interval) st->cinfo.restart_interval = p->restart_interval;
  if (p->restart_in_rows) st->cinfo.restart_in_rows = p->restart_in_rows;
  st->cinfo.dct_method = (J_DCT_METHOD)p->dct_method;
  st->cinfo.smoothing_factor = p->smoothing_factor;
  if (p->write_jfif >= 0) st->cinfo.write_JFIF_header = p->write_jfif ? TRUE : FALSE;
  if (p->write_adobe >= 0) st->cinfo.write_Adobe_marker = p->write_adobe ? TRUE : FALSE;
  if (p->density_set) {
    st->cinfo.density_unit = (UINT8)p->density_unit;
    st->cinfo.X_density = (UINT16)p->x_density;
    st->cinfo.Y_density = (UINT16)p->y_density;
  }

  jpeg_start_compress(&st->cinfo, p->write_all_tables ? TRUE : FALSE);
  if (p->comment != NULL) jpeg_write_marker(&st->cinfo, JPEG_COM, p->comment, (unsigned int)p->comment_len);
  if (p->icc != NULL) jpeg_write_icc_profile(&st->cinfo, p->icc, (unsigned int)p->icc_len);
  {
    size_t i;
    for (i = 0; i < p->markers.n; i++) {
      jpeg_write_marker(&st->cinfo, p->markers.code[i], p->markers.data[i], p->markers.len[i]);
    }
  }

  st->rows = (JSAMPROW *)malloc(sizeof(JSAMPROW) * per);
  if (st->rows == NULL) ERREXIT(&st->cinfo, JERR_OUT_OF_MEMORY);
  y = 0;
  while (st->cinfo.next_scanline < st->cinfo.image_height) {
    unsigned int n = per, i;
    JDIMENSION done;
    if (n > st->cinfo.image_height - st->cinfo.next_scanline) n = st->cinfo.image_height - st->cinfo.next_scanline;
    y = st->cinfo.next_scanline;
    for (i = 0; i < n; i++) {
      if (api == 8) {
        st->rows[i] = (JSAMPROW)(p->pixels8 + (size_t)(y + i) * stride);
      } else {
        st->rows[i] = (JSAMPROW)(void *)(p->pixels16 + (size_t)(y + i) * stride);
      }
    }
    if (api == 8) {
      done = jpeg_write_scanlines(&st->cinfo, st->rows, n);
    } else if (api == 12) {
      done = jpeg12_write_scanlines(&st->cinfo, (J12SAMPARRAY)(void *)st->rows, n);
    } else {
      done = jpeg16_write_scanlines(&st->cinfo, (J16SAMPARRAY)(void *)st->rows, n);
    }
    if (done == 0) ERREXIT(&st->cinfo, JERR_BUFFER_SIZE);
  }
  jpeg_finish_compress(&st->cinfo);

  r->data = (uint8_t *)malloc(st->outsize > 0 ? st->outsize : 1);
  if (r->data == NULL) ERREXIT(&st->cinfo, JERR_OUT_OF_MEMORY);
  memcpy(r->data, st->outbuf, st->outsize);
  r->len = st->outsize;
  r->ok = 1;
  jpeg_destroy_compress(&st->cinfo);
  free(st->outbuf);
  free(st->rows);
  free(st->script);
  free(st);
  return r;
}

void oc_result_free(oc_result *r) {
  if (r == NULL) return;
  free(r->data);
  free(r);
}

size_t oc_sizeof_params(void) { return sizeof(oc_params); }
size_t oc_sizeof_result(void) { return sizeof(oc_result); }
size_t oc_sizeof_scan(void) { return sizeof(oc_scan); }
