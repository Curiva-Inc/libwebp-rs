// Flat shims over the ORIGINAL libwebp bit readers (the hot paths are static inline in headers).
#include <stdint.h>
#include <stddef.h>
#include <stdlib.h>
#include <string.h>
#include "src/utils/bit_reader_inl_utils.h"
#include "src/utils/bit_reader_utils.h"

// VP8 boolean decoder. ops = (kind, arg) pairs:
//  0 GetBit(prob)  1 GetSigned(v)  2 GetValue(bits)  3 GetSignedValue(bits)  4 GetBitAlt(prob)
//  5 VP8RemapBitReader onto a fresh heap copy of the data (arg unused)
// out[0] = VP8InitBitReader result, out[1] = BITS, then per op 6 values:
//  result, range, bits, buf offset, eof, value
int shim_vp8_run(const uint8_t* d, size_t n, const int32_t* ops, int nops, int64_t* out) {
  VP8BitReader br;
  int i;
  const uint8_t* base = d;
  out[0] = VP8InitBitReader(&br, d, n);
  out[1] = BITS;
  for (i = 0; i < nops; ++i) {
    int64_t r = 0;
    const int arg = ops[2 * i + 1];
    switch (ops[2 * i]) {
      case 0: r = VP8GetBit(&br, arg, ""); break;
      case 1: r = VP8GetSigned(&br, arg, ""); break;
      case 2: r = VP8GetValue(&br, arg, ""); break;
      case 3: r = VP8GetSignedValue(&br, arg, ""); break;
      case 4: r = VP8GetBitAlt(&br, arg, ""); break;
      case 5: {
        uint8_t* copy = (uint8_t*)malloc(n > 0 ? n : 1);
        if (n > 0) memcpy(copy, base, n);
        VP8RemapBitReader(&br, copy - base);
        base = copy;  // leaked on purpose (tiny, test only)
        break;
      }
    }
    out[2 + 6 * i + 0] = r;
    out[2 + 6 * i + 1] = (int64_t)br.range;
    out[2 + 6 * i + 2] = br.bits;
    out[2 + 6 * i + 3] = (int64_t)(br.buf - base);
    out[2 + 6 * i + 4] = br.eof;
    out[2 + 6 * i + 5] = (int64_t)br.value;
  }
  return 0;
}

// VP8L bit reader over the first n0 of the ntotal bytes of d (the buffer may later grow). ops = (kind, arg):
//  0 ReadBits(arg)  1 FillBitWindow+PrefetchBits  2 SetBitPos(bit_pos + arg)  3 IsEndOfStream
//  4 SetBuffer(first max(arg, pos) bytes)  5 FillBitWindowFast on local copies + PrefetchBitsFast
// per op 5 values: result, val, pos, bit_pos, eos
int shim_vp8l_run(const uint8_t* d, size_t ntotal, size_t n0, const int32_t* ops, int nops, int64_t* out) {
  VP8LBitReader br;
  int i;
  VP8LInitBitReader(&br, d, n0);
  for (i = 0; i < nops; ++i) {
    int64_t r = 0;
    const int arg = ops[2 * i + 1];
    switch (ops[2 * i]) {
      case 0: r = VP8LReadBits(&br, arg); break;
      case 1: VP8LFillBitWindow(&br); r = VP8LPrefetchBits(&br); break;
      case 2: VP8LSetBitPos(&br, br.bit_pos + arg); break;
      case 3: r = VP8LIsEndOfStream(&br); break;
      case 4: {
        size_t len = (size_t)arg < br.pos ? br.pos : (size_t)arg;
        if (len < br.len) len = br.len;
        if (len > ntotal) len = ntotal;
        VP8LBitReaderSetBuffer(&br, d, len);
        break;
      }
      case 5: {
        vp8l_val_t val = br.val;
        int bp = br.bit_pos;
        VP8LFillBitWindowFast(&br, &val, &bp);
        br.val = val;
        br.bit_pos = bp;
        r = VP8LPrefetchBitsFast(val, bp);
        break;
      }
    }
    out[5 * i + 0] = r;
    out[5 * i + 1] = (int64_t)br.val;
    out[5 * i + 2] = (int64_t)br.pos;
    out[5 * i + 3] = br.bit_pos;
    out[5 * i + 4] = br.eos;
  }
  return 0;
}
