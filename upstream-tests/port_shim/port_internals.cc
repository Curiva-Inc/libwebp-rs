// Definitions of the non-public libwebp symbols that upstream's shared test helpers (tests/test_utils.cc and
// tests/file_utils.cc) reference, so that they link unmodified against libwebp_rs (the Rust port's C ABI).
//
// The Rust port has no function-pointer tables, so:
//   * the DSP function-pointer variables are defined here only so that `ResetDSPFunctionPointers()` can assign to
//     them; nothing dispatches through them. Tests that CALL them (test_dsp_speed, test_filters, ...) are not
//     built against the port; their Rust counterparts live in crates/webp/tests/upstream_*.rs;
//   * `VP8GetCPUInfo` is a real variable: the `*DspInit()` stubs below read it and forward "any SIMD feature
//     reported?" to the library through `webp_rs_set_simd()` (capi/src/internal.rs). On aarch64 this maps the
//     test suite's {OnlyC, all} CPU variants onto {scalar port code, NEON port code} exactly; on x86 the finer
//     variants (NoSSE41, NoAVX, ...) collapse to {scalar, detected}.
// BSD-3-Clause (libwebp); see LICENSE.libwebp.
#include <cstring>

#include "src/webp/encode.h"
#include "src/utils/thread_utils.h"
#include <pthread.h>
#include <stdlib.h>

#include "src/dec/webpi_dec.h"
#include "src/dsp/cpu.h"
#include "src/dsp/dsp.h"
#include "src/dsp/lossless.h"

extern "C" void webp_rs_set_simd(int mode);
extern "C" VP8CPUInfo VP8GetCPUInfo;

namespace {

int HardwareCPUInfo(CPUFeature feature) {
#if defined(__aarch64__)
  return feature == kNEON;
#elif defined(__x86_64__) || defined(__i386__)
  switch (feature) {
    case kSSE2: return __builtin_cpu_supports("sse2");
    case kSSE3: return __builtin_cpu_supports("sse3");
    case kSlowSSSE3: return 0;
    case kSSE4_1: return __builtin_cpu_supports("sse4.1");
    case kAVX: return __builtin_cpu_supports("avx");
    case kAVX2: return __builtin_cpu_supports("avx2");
    default: return 0;
  }
#else
  (void)feature;
  return 0;
#endif
}

// Tell the library whether `info` allows SIMD at all.
void SyncSimdFrom(VP8CPUInfo info) {
  const CPUFeature kAll[] = {kSSE2, kSSE3, kSlowSSSE3, kSSE4_1, kAVX, kAVX2, kNEON};
  bool any = false;
  for (CPUFeature f : kAll) any = any || info(f) != 0;
  webp_rs_set_simd(any ? 0 : 1);
}

// Called by every Init stub.
void SyncSimd() { SyncSimdFrom(VP8GetCPUInfo); }

}  // namespace

extern "C" {

VP8CPUInfo VP8GetCPUInfo = &HardwareCPUInfo;

#define PORT_DEFINE(name) decltype(name) name
PORT_DEFINE(VP8AccumulateSSE);
PORT_DEFINE(VP8CollectHistogram);
PORT_DEFINE(VP8Copy16x8);
PORT_DEFINE(VP8Copy4x4);
PORT_DEFINE(VP8DitherCombine8x8);
PORT_DEFINE(VP8EncPredChroma8);
PORT_DEFINE(VP8EncPredLuma16);
PORT_DEFINE(VP8EncPredLuma4);
PORT_DEFINE(VP8EncQuantize2Blocks);
PORT_DEFINE(VP8EncQuantizeBlock);
PORT_DEFINE(VP8EncQuantizeBlockWHT);
PORT_DEFINE(VP8FTransform);
PORT_DEFINE(VP8FTransform2);
PORT_DEFINE(VP8FTransformWHT);
PORT_DEFINE(VP8GetResidualCost);
PORT_DEFINE(VP8HFilter16);
PORT_DEFINE(VP8HFilter16i);
PORT_DEFINE(VP8HFilter8);
PORT_DEFINE(VP8HFilter8i);
PORT_DEFINE(VP8ITransform);
PORT_DEFINE(VP8LBundleColorMap);
PORT_DEFINE(VP8LPredictors);
PORT_DEFINE(VP8LPredictorsAdd);
PORT_DEFINE(VP8LPredictorsAdd_C);
PORT_DEFINE(VP8Mean16x4);
PORT_DEFINE(VP8PredChroma8);
PORT_DEFINE(VP8PredLuma16);
PORT_DEFINE(VP8PredLuma4);
PORT_DEFINE(VP8SetResidualCoeffs);
PORT_DEFINE(VP8SimpleHFilter16);
PORT_DEFINE(VP8SimpleHFilter16i);
PORT_DEFINE(VP8SimpleVFilter16);
PORT_DEFINE(VP8SimpleVFilter16i);
PORT_DEFINE(VP8SSE16x16);
PORT_DEFINE(VP8SSE16x8);
PORT_DEFINE(VP8SSE4x4);
PORT_DEFINE(VP8SSE8x8);
PORT_DEFINE(VP8SSIMGet);
PORT_DEFINE(VP8SSIMGetClipped);
PORT_DEFINE(VP8TDisto16x16);
PORT_DEFINE(VP8TDisto4x4);
PORT_DEFINE(VP8Transform);
PORT_DEFINE(VP8TransformAC3);
PORT_DEFINE(VP8TransformDC);
PORT_DEFINE(VP8TransformDCUV);
PORT_DEFINE(VP8TransformUV);
PORT_DEFINE(VP8TransformWHT);
PORT_DEFINE(VP8VFilter16);
PORT_DEFINE(VP8VFilter16i);
PORT_DEFINE(VP8VFilter8);
PORT_DEFINE(VP8VFilter8i);
PORT_DEFINE(WebPAlphaReplace);
PORT_DEFINE(WebPApplyAlphaMultiply);
PORT_DEFINE(WebPApplyAlphaMultiply4444);
PORT_DEFINE(WebPConvertARGBToUV);
PORT_DEFINE(WebPConvertARGBToY);
PORT_DEFINE(WebPConvertBGRToY);
PORT_DEFINE(WebPConvertRGBA32ToUV);
PORT_DEFINE(WebPConvertRGBToY);
PORT_DEFINE(WebPDispatchAlpha);
PORT_DEFINE(WebPDispatchAlphaToGreen);
PORT_DEFINE(WebPExtractAlpha);
PORT_DEFINE(WebPExtractGreen);
PORT_DEFINE(WebPHasAlpha32b);
PORT_DEFINE(WebPHasAlpha8b);
PORT_DEFINE(WebPMultARGBRow);
PORT_DEFINE(WebPMultRow);
PORT_DEFINE(WebPPackRGB);
PORT_DEFINE(WebPRescalerExportRowExpand);
PORT_DEFINE(WebPRescalerExportRowShrink);
PORT_DEFINE(WebPRescalerImportRowExpand);
PORT_DEFINE(WebPRescalerImportRowShrink);
PORT_DEFINE(WebPSamplers);
PORT_DEFINE(WebPUpsamplers);
PORT_DEFINE(WebPYUV444Converters);
#undef PORT_DEFINE

void VP8DspInit(void) { SyncSimd(); }
void VP8EncDspCostInit(void) { SyncSimd(); }
void VP8EncDspInit(void) { SyncSimd(); }
void VP8FiltersInit(void) { SyncSimd(); }
void VP8LDspInit(void) { SyncSimd(); }
void VP8LEncDspInit(void) { SyncSimd(); }
void VP8SSIMDspInit(void) { SyncSimd(); }
void WebPInitAlphaProcessing(void) { SyncSimd(); }
void WebPInitConvertARGBToYUV(void) { SyncSimd(); }
void WebPInitSamplers(void) { SyncSimd(); }
void WebPInitUpsamplers(void) { SyncSimd(); }
void WebPInitYUV444Converters(void) { SyncSimd(); }
void WebPRescalerDspInit(void) { SyncSimd(); }

// sharpyuv/sharpyuv.c:SharpYuvInit(cpu_info_func): selects the SIMD or scalar code.
void SharpYuvInit(VP8CPUInfo cpu_info_func) { SyncSimdFrom(cpu_info_func); }

// Struct copy of src/dec/buffer_dec.c (no codec logic): dst shares src's planes and does not own them.
void WebPCopyDecBuffer(const WebPDecBuffer* const src, WebPDecBuffer* const dst) {
  if (src != NULL && dst != NULL) {
    *dst = *src;
    if (src->private_memory != NULL) {
      dst->is_external_memory = 1;
      dst->private_memory = NULL;
    }
  }
}

// Struct move of src/dec/buffer_dec.c: dst takes src's planes and ownership.
void WebPGrabDecBuffer(WebPDecBuffer* const src, WebPDecBuffer* const dst) {
  if (src != NULL && dst != NULL) {
    *dst = *src;
    if (src->private_memory != NULL) {
      src->is_external_memory = 1;
      src->private_memory = NULL;
    }
  }
}

// src/utils/utils.c:WebPCopyPlane / WebPCopyPixels (row-by-row memcpy; no codec logic).
void WebPCopyPlane(const uint8_t* src, int src_stride, uint8_t* dst, int dst_stride,
                   int width, int height) {
  while (height-- > 0) {
    memcpy(dst, src, width);
    src += src_stride;
    dst += dst_stride;
  }
}

void WebPCopyPixels(const WebPPicture* const src, WebPPicture* const dst) {
  WebPCopyPlane((const uint8_t*)src->argb, 4 * src->argb_stride, (uint8_t*)dst->argb,
                4 * dst->argb_stride, 4 * src->width, src->height);
}

// src/dec/webp_dec.c:WebPResetDecParams.
void WebPResetDecParams(WebPDecParams* const params) {
  if (params != NULL) memset(params, 0, sizeof(*params));
}

// ---- WebPGetWorkerInterface, for tests/multi_instance.cc only -------------------------------------------------------
// multi_instance.cc uses the C worker interface purely as a "run this function on N threads" launcher around the
// library calls it stress-tests. This is a minimal pthread implementation of that launcher (test infrastructure; the
// Rust library does not use it, it has its own worker in utils/thread.rs). It is NOT a substitute for
// test_worker_interface / test_thread, which test the C worker implementation itself and are therefore not built
// against the port.
namespace {
struct WorkerImpl {
  pthread_t thread;
  bool started;
};

void* WorkerMain(void* arg) {
  WebPWorker* const w = static_cast<WebPWorker*>(arg);
  w->had_error = !w->hook(w->data1, w->data2);
  return nullptr;
}

void ShimInit(WebPWorker* const w) { memset(w, 0, sizeof(*w)); }

int ShimSync(WebPWorker* const w) {
  WorkerImpl* const impl = static_cast<WorkerImpl*>(w->impl);
  if (impl != nullptr && impl->started) {
    pthread_join(impl->thread, nullptr);
    impl->started = false;
  }
  if (w->status == WORK) w->status = OK;
  return !w->had_error;
}

int ShimReset(WebPWorker* const w) {
  if (w->impl == nullptr) w->impl = calloc(1, sizeof(WorkerImpl));
  if (w->impl == nullptr) return 0;
  w->status = OK;
  w->had_error = 0;
  return 1;
}

void ShimLaunch(WebPWorker* const w) {
  WorkerImpl* const impl = static_cast<WorkerImpl*>(w->impl);
  w->status = WORK;
  w->had_error = 0;
  if (pthread_create(&impl->thread, nullptr, WorkerMain, w) == 0) {
    impl->started = true;
  } else {
    w->had_error = 1;
  }
}

void ShimExecute(WebPWorker* const w) {
  w->had_error = !w->hook(w->data1, w->data2);
}

void ShimEnd(WebPWorker* const w) {
  ShimSync(w);
  free(w->impl);
  w->impl = nullptr;
  w->status = NOT_OK;
}

const WebPWorkerInterface kShimWorkerInterface = {ShimInit,   ShimReset,   ShimSync,
                                                  ShimLaunch, ShimExecute, ShimEnd};
}  // namespace

const WebPWorkerInterface* WebPGetWorkerInterface(void) { return &kShimWorkerInterface; }

}  // extern "C"
