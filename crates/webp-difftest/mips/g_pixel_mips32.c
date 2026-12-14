// Case handlers for the original libwebp pixel_mips32 code (build variant MIPS32): rescaler_mips32.c and yuv_mips32.c.
// See runner.h for the handler contract; the buffer/param layouts are mirrored by tests/mips_pixel.rs.
#include "runner.h"

#if defined(MIPS_VARIANT_MIPS32)

#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#include "src/dsp/dsp.h"
#include "src/dsp/yuv.h"
#include "src/utils/rescaler_utils.h"
#include "src/webp/decode.h"

// ---------------------------------------------------------------------------------------------------------------
// Rescaler row import / export, called through WebPRescalerImportRowExpand/Shrink, WebPRescalerExportRowExpand.

// params: [num_channels, dst_width, x_add, x_sub, src_width, fx_scale]
// buf:    frow[n] (n = dst_width * num_channels, u32 LE) | source row bytes
static void import_setup(WebPRescaler* w, const int32_t* p, uint8_t* buf, int expand) {
  memset(w, 0, sizeof(*w));
  w->x_expand = expand;
  w->num_channels = p[0];
  w->dst_width = p[1];
  w->x_add = p[2];
  w->x_sub = p[3];
  w->src_width = p[4];
  w->fx_scale = (uint32_t)p[5];
  w->src_height = 1;
  w->frow = (rescaler_t*)buf;
}

static void h_import_expand(const int32_t* p, int np, uint8_t* buf, uint32_t len) {
  WebPRescaler w;
  (void)np; (void)len;
  import_setup(&w, p, buf, 1);
  WebPRescalerImportRowExpand(&w, buf + 4u * (uint32_t)(p[1] * p[0]));
}

static void h_import_shrink(const int32_t* p, int np, uint8_t* buf, uint32_t len) {
  WebPRescaler w;
  (void)np; (void)len;
  import_setup(&w, p, buf, 0);
  WebPRescalerImportRowShrink(&w, buf + 4u * (uint32_t)(p[1] * p[0]));
}

// ---------------------------------------------------------------------------------------------------------------
// ImportRowShrink_MIPS32 with ONE change: `loop_c` is declared "+r" (read-write) instead of "r". The original asm
// decrements `loop_c`, but declares it as a read-only input operand, so the compiler may assume it is unchanged and
// reuse the register for the next channel (clang -O2 does: for num_channels > 1 every channel after the first then
// writes a single value). This copy is the asm exactly as written, with the operand constraint fixed, so the Rust
// port can be verified instruction for instruction for any channel count. Registered as "mips32/*Fixed".
static void ImportRowShrinkFixed(WebPRescaler* WEBP_RESTRICT const wrk, const uint8_t* WEBP_RESTRICT src) {
  const int x_stride = wrk->num_channels;
  const int x_out_max = wrk->dst_width * wrk->num_channels;
  const int fx_scale = wrk->fx_scale;
  const int x_add = wrk->x_add;
  const int x_sub = wrk->x_sub;
  const int x_stride1 = x_stride << 2;
  int channel;

  for (channel = 0; channel < x_stride; ++channel) {
    const uint8_t* src1 = src + channel;
    rescaler_t* frow = wrk->frow + channel;
    int temp1, temp2, temp3;
    int base, frac, sum;
    int accum, accum1;
    int loop_c = x_out_max - channel;

    __asm__ volatile(
        "li     %[temp1],   0x8000                    \n\t"
        "li     %[temp2],   0x10000                   \n\t"
        "li     %[sum],     0                         \n\t"
        "li     %[accum],   0                         \n\t"
        "1:                                             \n\t"
        "addu   %[accum],   %[accum],   %[x_add]      \n\t"
        "li     %[base],    0                         \n\t"
        "blez   %[accum],   3f                        \n\t"
        "2:                                             \n\t"
        "lbu    %[base],    0(%[src1])                \n\t"
        "subu   %[accum],   %[accum],   %[x_sub]      \n\t"
        "addu   %[src1],    %[src1],    %[x_stride]   \n\t"
        "addu   %[sum],     %[sum],     %[base]       \n\t"
        "bgtz   %[accum],   2b                        \n\t"
        "3:                                             \n\t"
        "negu   %[accum1],  %[accum]                  \n\t"
        "mul    %[frac],    %[base],    %[accum1]     \n\t"
        "mul    %[temp3],   %[sum],     %[x_sub]      \n\t"
        "subu   %[loop_c],  %[loop_c],  %[x_stride]   \n\t"
        "mult   %[temp1],   %[temp2]                  \n\t"
        "maddu  %[frac],    %[fx_scale]               \n\t"
        "mfhi   %[sum]                                \n\t"
        "subu   %[temp3],   %[temp3],   %[frac]       \n\t"
        "sw     %[temp3],   0(%[frow])                \n\t"
        "addu   %[frow],    %[frow],    %[x_stride1]  \n\t"
        "bgtz   %[loop_c],  1b                        \n\t"
        : [accum] "=&r"(accum), [src1] "+r"(src1), [temp3] "=&r"(temp3),
          [sum] "=&r"(sum), [base] "=&r"(base), [frac] "=&r"(frac),
          [frow] "+r"(frow), [accum1] "=&r"(accum1), [temp2] "=&r"(temp2),
          [temp1] "=&r"(temp1), [loop_c] "+r"(loop_c)
        : [x_stride] "r"(x_stride), [fx_scale] "r"(fx_scale),
          [x_sub] "r"(x_sub), [x_add] "r"(x_add),
          [x_stride1] "r"(x_stride1)
        : "memory", "hi", "lo");
  }
}

static void h_import_shrink_fixed(const int32_t* p, int np, uint8_t* buf, uint32_t len) {
  WebPRescaler w;
  (void)np; (void)len;
  import_setup(&w, p, buf, 0);
  ImportRowShrinkFixed(&w, buf + 4u * (uint32_t)(p[1] * p[0]));
}

// params: [dst_width, num_channels, y_accum, y_sub, fy_scale]
// buf:    frow[n] | irow[n] | dst bytes (n = dst_width * num_channels)
static void h_export_expand(const int32_t* p, int np, uint8_t* buf, uint32_t len) {
  WebPRescaler w;
  const uint32_t n = (uint32_t)(p[0] * p[1]);
  (void)np; (void)len;
  memset(&w, 0, sizeof(w));
  w.y_expand = 1;
  w.dst_width = p[0];
  w.num_channels = p[1];
  w.y_accum = p[2];
  w.y_sub = p[3];
  w.fy_scale = (uint32_t)p[4];
  w.dst_height = 1;
  w.frow = (rescaler_t*)buf;
  w.irow = (rescaler_t*)(buf + 4u * n);
  w.dst = buf + 8u * n;
  WebPRescalerExportRowExpand(&w);
}

// params: [src_width, src_height, dst_width, dst_height, num_channels, dst_stride, src_stride]
// buf:    src (src_stride * src_height + 8 bytes) | dst (dst_stride * dst_height + 8 bytes)
static void run_pipeline(const int32_t* p, uint8_t* buf) {
  WebPRescaler w;
  const int sw = p[0], sh = p[1], dw = p[2], dh = p[3], nch = p[4], dst_stride = p[5], src_stride = p[6];
  const uint32_t src_len = (uint32_t)(src_stride * sh + 8);
  uint8_t* const dst = buf + src_len;
  const uint64_t work_size = WebPRescalerWorkSize(sw, sh, dw, dh, nch);
  rescaler_t* const work = (rescaler_t*)malloc((size_t)work_size + 64);
  int y = 0, iters = 0;
  if (work == NULL) return;
  if (!WebPRescalerInit(&w, sw, sh, dst, dw, dh, dst_stride, nch, work)) {
    free(work);
    return;
  }
  while (!WebPRescalerOutputDone(&w) && iters++ < 100000) {
    const int n = WebPRescalerImport(&w, sh - y, buf + (uint32_t)(y * src_stride), src_stride);
    int e;
    y += n;
    e = WebPRescalerExport(&w);
    if (n == 0 && e == 0) break;
  }
  free(work);
}

static void h_pipeline(const int32_t* p, int np, uint8_t* buf, uint32_t len) {
  (void)np; (void)len;
  run_pipeline(p, buf);
}

// Same pipeline with the corrected ImportRowShrink installed (pointer restored afterwards).
static void h_pipeline_fixed(const int32_t* p, int np, uint8_t* buf, uint32_t len) {
  WebPRescalerImportRowFunc saved;
  (void)np; (void)len;
  WebPRescalerDspInit();
  saved = WebPRescalerImportRowShrink;
  WebPRescalerImportRowShrink = ImportRowShrinkFixed;
  run_pipeline(p, buf);
  WebPRescalerImportRowShrink = saved;
}

// ---------------------------------------------------------------------------------------------------------------
// Point-sampling row converters, called through WebPSamplers[mode].
// params: [mode, len]; buf: y[len] | u[(len+1)/2] | v[(len+1)/2] | dst bytes
static void h_sampler(const int32_t* p, int np, uint8_t* buf, uint32_t len) {
  const int mode = p[0], n = p[1], h = (n + 1) / 2;
  (void)np; (void)len;
  WebPSamplers[mode](buf, buf + n, buf + n + h, buf + n + 2 * h, n);
}

void mips_reg_pixel_mips32(void) {
  mips_register("mips32/ImportRowExpand", h_import_expand);
  mips_register("mips32/ImportRowShrink", h_import_shrink);
  mips_register("mips32/ExportRowExpand", h_export_expand);
  mips_register("mips32/RescalerPipeline", h_pipeline);
  mips_register("mips32/ImportRowShrinkFixed", h_import_shrink_fixed);
  mips_register("mips32/RescalerPipelineFixed", h_pipeline_fixed);
  mips_register("mips32/Sampler", h_sampler);
}
#else
void mips_reg_pixel_mips32(void) {}
#endif
