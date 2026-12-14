/* Flat C ABI of the libjpeg-oracle shims (mirrored by #[repr(C)] structs in src/ffi.rs). */
#ifndef LIBJPEG_ORACLE_H
#define LIBJPEG_ORACLE_H

#include <stddef.h>
#include <stdint.h>

#define OJ_MAX_COMPS 10
#define OJ_MAX_WARNINGS 4096
#define OJ_MSG_LEN 256

/* ------------------------------------------------------------------ decode */

typedef struct {
  int marker;         /* 0xE0..0xEF (APPn) or 0xFE (COM) */
  unsigned int limit; /* length limit given to jpeg_save_markers */
} oj_marker_spec;

typedef struct {
  int out_color_space; /* J_COLOR_SPACE value; < 0: leave what jpeg_read_header chose */
  int dct_method;
  int do_fancy_upsampling;
  int do_block_smoothing;
  unsigned int scale_num, scale_denom;
  const oj_marker_spec *save_markers;
  size_t n_save_markers;
  int eof_mode;         /* 0: fill_input_buffer raises JERR_FILE_READ, skip clamps (jpegdec.c);
                           1: stock jpeg_mem_src (JWRN_JPEG_EOF + fake EOI) */
  unsigned int rows_per_call;
  int stop_after_header;
  int max_rows;         /* < 0: no limit */
  int early_stop_mode;  /* when max_rows stops reading early: 0 jpeg_abort_decompress, 1 jpeg_finish_decompress */
  int read_icc;
  int read_api;         /* 0: pick jpeg_/jpeg12_/jpeg16_read_scanlines from data_precision, 1: always 8-bit API */
  int require_soi;      /* jpegdec.c pre-check: data_size >= 2 and FF D8, else precheck_failed */
  size_t pixel_limit_bytes;
} oj_decode_opts;

typedef struct {
  int msg_code;
  int parm[8];
} oj_msg;

typedef struct {
  int component_id, component_index;
  int h_samp_factor, v_samp_factor;
  int quant_tbl_no;
  int dc_tbl_no_header, ac_tbl_no_header; /* as set by the first SOS (after jpeg_read_header) */
  int dc_tbl_no_final, ac_tbl_no_final;   /* at the end of decoding */
  unsigned int width_in_blocks, height_in_blocks;
  /* valid only when start_done: */
  int dct_scaled_size;
  unsigned int downsampled_width, downsampled_height;
  int component_needed;
} oj_comp;

typedef struct {
  int present;
  int sent_table;
  uint16_t quantval[64];
} oj_qtbl;

typedef struct {
  int present;
  uint8_t bits[17];
  uint8_t huffval[256];
} oj_htbl;

typedef struct {
  int marker;
  unsigned int original_length;
  unsigned int data_length;
  uint8_t *data;
} oj_saved_marker;

typedef struct {
  int ok;
  int stage; /* 0 header, 1 start_decompress, 2 scanlines, 3 finish, 4 done */
  int precheck_failed;
  int alloc_failed;
  int has_error;
  int error_code;
  int error_parm[8];
  char error_message[OJ_MSG_LEN];

  oj_msg *warnings;
  size_t n_warnings; /* recorded (capped at OJ_MAX_WARNINGS) */
  long num_warnings; /* jerr.num_warnings */

  int header_done, start_done;
  int read_header_result;
  unsigned int image_width, image_height;
  int num_components, jpeg_color_space, data_precision;
  int progressive_mode, arith_code, lossless;
  unsigned int restart_interval;
  int saw_jfif_marker, jfif_major_version, jfif_minor_version, density_unit;
  unsigned int x_density, y_density;
  int saw_adobe_marker, adobe_transform, ccir601_sampling;
  int max_h_samp_factor, max_v_samp_factor;
  unsigned int total_imcu_rows;
  int n_comps; /* entries valid in comps[] (header_done only) */
  oj_comp comps[OJ_MAX_COMPS];
  oj_qtbl qtbl[4];
  oj_htbl dc_htbl[4], ac_htbl[4];
  uint8_t arith_dc_l[16], arith_dc_u[16], arith_ac_k[16];

  /* after start_decompress */
  unsigned int output_width, output_height;
  int out_color_components, output_components, rec_outbuf_height, out_color_space;
  unsigned int scale_num, scale_denom;
  int min_dct_scaled_size;
  int start_decompress_result;

  /* end state */
  int sample_size; /* bytes per output sample: 1 or 2 */
  unsigned int rows_read;
  unsigned int output_scanline;
  int input_scan_number;
  unsigned int input_imcu_row;
  int output_scan_number;
  unsigned int output_imcu_row;
  int unread_marker;
  size_t bytes_consumed;
  size_t bytes_in_buffer;
  int fake_eoi_inserted;
  int zero_read;          /* jpeg_read_scanlines returned 0 before the image was complete */
  int pixel_limit_hit;
  int finish_result;      /* jpeg_finish_decompress return value (-1: not called) */
  int aborted;            /* jpeg_abort_decompress used for an early stop */
  int read_api_used;      /* 8, 12 or 16 */

  uint8_t *pixels;
  size_t pixels_len;      /* bytes */

  oj_saved_marker *markers;
  size_t n_markers;

  int icc_attempted;
  int icc_found;
  uint8_t *icc;
  size_t icc_len;
  int icc_error_code;     /* error raised inside jpeg_read_icc_profile (0 none) */
} oj_decode_result;

oj_decode_result *oj_decode(const uint8_t *data, size_t size, const oj_decode_opts *opts);
void oj_decode_result_free(oj_decode_result *r);

/* ---------------------------------------------------------------- compress */

typedef struct {
  int comps;
  int component_index[4];
  int ss, se, ah, al;
} oc_scan;

typedef struct {
  const uint8_t *code; /* marker codes */
  const uint8_t *const *data;
  const unsigned int *len;
  size_t n;
} oc_marker_list;

typedef struct {
  unsigned int width, height;
  int precision;
  int in_components;
  int in_color_space;
  const uint8_t *pixels8;
  const uint16_t *pixels16;
  int jpeg_color_space;  /* < 0: not set */
  int quality;           /* < 0: not set */
  int force_baseline;
  const int *sampling;   /* 2 ints per component, or NULL */
  size_t n_sampling;     /* number of components given */
  int progressive;
  int arith_code;
  int optimize_coding;   /* 1: set TRUE; 0: leave the library default */
  unsigned int restart_interval;
  int restart_in_rows;
  int dct_method;
  int smoothing_factor;
  int write_jfif;        /* -1 leave default, 0, 1 */
  int write_adobe;       /* -1 leave default, 0, 1 */
  int density_set;
  int density_unit;
  int x_density, y_density;
  oc_marker_list markers;
  const uint8_t *comment; /* NULL: none */
  size_t comment_len;
  const uint8_t *icc;     /* NULL: none */
  size_t icc_len;
  int lossless_set;
  int lossless_predictor, lossless_point_transform;
  const oc_scan *scans;   /* NULL: none */
  size_t n_scans;
  unsigned int rows_per_call;
  int write_all_tables;
} oc_params;

typedef struct {
  int ok;
  uint8_t *data;
  size_t len;
  char error[OJ_MSG_LEN];
} oc_result;

oc_result *oc_compress(const oc_params *p);
void oc_result_free(oc_result *r);

/* ----------------------------------------------------- libtiff-style decode */

#define OT_MAX_WARNINGS 64

typedef struct {
  int mode;      /* 0: JCS_UNKNOWN both ways, scanlines; 1: YCbCr -> RGB, scanlines; 2: raw data */
  int max_scan;  /* progress monitor limit on input_scan_number; < 0: no monitor */
  const uint8_t *tables; /* JPEGTables stream or NULL */
  size_t tables_len;
} ot_opts;

typedef struct {
  int ok;
  int stage;            /* 0 tables, 1 header, 2 start, 3 read, 4 finish, 5 done */
  int has_error;
  int error_code;
  char error_message[OJ_MSG_LEN];
  int progress_abort;
  int bogus_tables;
  int tables_result;
  int header_result;
  size_t n_warnings;    /* every warning, in order */
  int warn_code[OT_MAX_WARNINGS];
  int warn_parm[OT_MAX_WARNINGS];
  long num_warnings;
  int n_printed;        /* warnings that reached output_message (the first one only) */
  char printed[8][OJ_MSG_LEN];
  unsigned int image_width, image_height;
  int ncomp, prec, progressive, multiscan, max_h, max_v;
  int h[4], v[4];
  unsigned int wib[4], hib[4];
  unsigned int out_w, out_h;
  int out_comps;
  unsigned int rows_read;
  int finish_result;
  size_t consumed, bytes_left;
  uint8_t *data;
  size_t data_len;
} ot_result;

ot_result *ot_decode(const uint8_t *data, size_t size, const ot_opts *o);
void ot_result_free(ot_result *r);
size_t ot_sizeof_opts(void);
size_t ot_sizeof_result(void);

#endif
