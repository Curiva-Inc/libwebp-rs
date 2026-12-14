// Pre-included (`-include`) when the ORIGINAL sharpyuv/sharpyuv_avx2.c is compiled for the x86-64 oracle run: replaces
// the `vpgatherdd` instruction (`_mm256_i32gather_epi32`) by eight ordinary loads with the same semantics
// (lane k = *(int*)((char*)base + (long)index[k] * scale)). qemu-user 8.2.2 computes the hardware gather wrongly in
// that file's UpdateW/UpdateChroma code (see README, "x86 SIMD"), so the C gather could not be used as a reference.
#ifndef WEBP_X86_CHECK_GATHER_EMU_H_
#define WEBP_X86_CHECK_GATHER_EMU_H_
#include <immintrin.h>
#include <string.h>

#undef _mm256_i32gather_epi32
static __inline__ __m256i __attribute__((target("avx2"), always_inline))
webp_x86_check_gather_epi32(const void* base, __m256i index, const int scale) {
  int idx[8], out[8], k;
  _mm256_storeu_si256((__m256i*)idx, index);
  for (k = 0; k < 8; ++k) memcpy(&out[k], (const char*)base + (long)idx[k] * scale, sizeof(int));
  return _mm256_loadu_si256((const __m256i*)out);
}
#define _mm256_i32gather_epi32(base, index, scale) webp_x86_check_gather_epi32((base), (index), (scale))
#endif  // WEBP_X86_CHECK_GATHER_EMU_H_
