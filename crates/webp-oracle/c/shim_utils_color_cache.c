// Flat shim over the ORIGINAL libwebp VP8LColorCache (most of it is static inline in the header).
#include <stdint.h>
#include <stddef.h>
#include <string.h>
#include "src/utils/color_cache_utils.h"

int shim_hash_pix(uint32_t argb, int shift) { return VP8LHashPix(argb, shift); }

// ops = (kind, a, b): 0 Insert(pix[a .. a+b])  1 Contains(pix[a])  2 GetIndex(pix[a])  3 Lookup(a & mask)
//  4 Set(a & mask, pix[b])  5 Copy current into a fresh cache and continue on the copy
// out_ret[i] = result; final table dumped into table (1 << hash_bits entries). Returns Init result.
int shim_color_cache_run(int hash_bits, const uint32_t* pix, const int32_t* ops, int nops, int64_t* out_ret,
                         uint32_t* table) {
  VP8LColorCache cc, cc2;
  VP8LColorCache* cur = &cc;
  int i;
  const uint32_t mask = (1u << hash_bits) - 1;
  if (!VP8LColorCacheInit(&cc, hash_bits)) return 0;
  for (i = 0; i < nops; ++i) {
    const int a = ops[3 * i + 1], b = ops[3 * i + 2];
    int64_t r = 0;
    switch (ops[3 * i]) {
      case 0: VP8LColorCacheInsert(cur, pix + a, pix + a + b); break;
      case 1: r = VP8LColorCacheContains(cur, pix[a]); break;
      case 2: r = VP8LColorCacheGetIndex(cur, pix[a]); break;
      case 3: r = VP8LColorCacheLookup(cur, (uint32_t)a & mask); break;
      case 4: VP8LColorCacheSet(cur, (uint32_t)a & mask, pix[b]); break;
      case 5:
        if (cur == &cc) {
          if (VP8LColorCacheInit(&cc2, hash_bits)) {
            VP8LColorCacheCopy(&cc, &cc2);
            VP8LColorCacheClear(&cc);
            cur = &cc2;
          }
        }
        break;
    }
    out_ret[i] = r;
  }
  memcpy(table, cur->colors, ((size_t)1 << hash_bits) * sizeof(uint32_t));
  VP8LColorCacheClear(cur);
  return 1;
}
