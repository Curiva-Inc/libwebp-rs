// Flat shims over the small ORIGINAL libwebp utils.c / utils.h / endian_inl_utils.h helpers (most are static
// inline in the headers and therefore not linkable symbols).
#include <stdint.h>
#include <stddef.h>
#include <string.h>
#include "src/utils/utils.h"
#include "src/utils/endian_inl_utils.h"
#include "src/webp/encode.h"

// ---- utils.h / endian_inl_utils.h inline helpers ----
int shim_bits_log2_floor(uint32_t n) { return BitsLog2Floor(n); }
int shim_bits_ctz(uint32_t n) { return BitsCtz(n); }
int shim_check_stride(int stride, int step, int width) { return CheckStride(stride, step, width); }
int shim_check_size_overflow(uint64_t size) { return CheckSizeOverflow(size); }
uint16_t shim_bswap16(uint16_t x) { return BSwap16(x); }
uint32_t shim_bswap32(uint32_t x) { return BSwap32(x); }
uint64_t shim_bswap64(uint64_t x) { return BSwap64(x); }
uint32_t shim_htole32(uint32_t x) { return HToLE32(x); }
uint16_t shim_htole16(uint16_t x) { return HToLE16(x); }
int shim_get_le16(const uint8_t* d) { return GetLE16(d); }
int shim_get_le24(const uint8_t* d) { return GetLE24(d); }
uint32_t shim_get_le32(const uint8_t* d) { return GetLE32(d); }
void shim_put_le16(uint8_t* d, int v) { PutLE16(d, v); }
void shim_put_le24(uint8_t* d, int v) { PutLE24(d, v); }
void shim_put_le32(uint8_t* d, uint32_t v) { PutLE32(d, v); }
uint32_t shim_mem_to_u32(const uint8_t* d) { return WebPMemToUint32(d); }
int32_t shim_mem_to_i32(const uint8_t* d) { return WebPMemToInt32(d); }
void shim_u32_to_mem(uint8_t* d, uint32_t v) { WebPUint32ToMem(d, v); }
void shim_i32_to_mem(uint8_t* d, int v) { WebPInt32ToMem(d, v); }
uintptr_t shim_align(uintptr_t p) { return WEBP_ALIGN(p); }
int shim_is_aligned_u16(uintptr_t p) { return WEBP_IS_ALIGNED(p, uint16_t); }
int shim_is_aligned_u32(uintptr_t p) { return WEBP_IS_ALIGNED(p, uint32_t); }
int shim_is_aligned_u64(uintptr_t p) { return WEBP_IS_ALIGNED(p, uint64_t); }
int shim_is_aligned_3(uintptr_t p) { struct S3 { char c[3]; }; return WEBP_IS_ALIGNED(p, struct S3); }
// Allocation size rules: 1 when WebPSafeMalloc/Calloc would return non-NULL (nothing is touched: malloc is
// lazy for big sizes, so only small and refused sizes are queried by the test).
int shim_safe_malloc_ok(uint64_t nmemb, size_t size) {
  void* p = WebPSafeMalloc(nmemb, size);
  int ok = p != NULL;
  WebPSafeFree(p);
  return ok;
}
int shim_safe_calloc_ok(uint64_t nmemb, size_t size) {
  void* p = WebPSafeCalloc(nmemb, size);
  int ok = p != NULL;
  WebPSafeFree(p);
  return ok;
}
// WebPCopyPlane with explicit offsets into byte buffers (so negative strides can be exercised).
void shim_copy_plane(const uint8_t* src, long src_off, int src_stride, uint8_t* dst, long dst_off, int dst_stride,
                     int width, int height) {
  WebPCopyPlane(src + src_off, src_stride, dst + dst_off, dst_stride, width, height);
}

static void MakePic(WebPPicture* pic, const uint32_t* argb, int stride, int w, int h) {
  memset(pic, 0, sizeof(*pic));
  pic->use_argb = 1;
  pic->argb = (uint32_t*)argb;
  pic->argb_stride = stride;
  pic->width = w;
  pic->height = h;
}

// WebPCopyPixels over two WebPPictures.
void shim_copy_pixels(const uint32_t* src, int src_stride, uint32_t* dst, int dst_stride, int w, int h) {
  WebPPicture a, b;
  MakePic(&a, src, src_stride, w, h);
  MakePic(&b, dst, dst_stride, w, h);
  WebPCopyPixels(&a, &b);
}
