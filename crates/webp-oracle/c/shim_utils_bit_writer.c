// Flat shims over the ORIGINAL libwebp bit writers.
#include <stdint.h>
#include <stddef.h>
#include <string.h>
#include "src/utils/bit_writer_utils.h"
#include "src/utils/utils.h"

// VP8 boolean encoder. ops = (kind, a, b) triples:
//  0 PutBit(bit=a, prob=b)  1 PutBitUniform(a)  2 PutBits(value=a, nb_bits=b)  3 PutSignedBits(a, b)
//  4 Append(len=a bytes taken sequentially from `blob`)
// per op: result, VP8BitWriterPos, nb_bits, run, pos.  info: [init ok, error, size, finish ok]
// Writes up to out_cap output bytes into out.
int shim_vp8w_run(size_t expected, const int32_t* ops, int nops, const uint8_t* blob, int64_t* per_op,
                  int64_t* info, uint8_t* out, size_t out_cap) {
  VP8BitWriter bw;
  int i;
  size_t blob_pos = 0;
  info[0] = VP8BitWriterInit(&bw, expected);
  for (i = 0; i < nops; ++i) {
    int64_t r = 0;
    const int a = ops[3 * i + 1], b = ops[3 * i + 2];
    switch (ops[3 * i]) {
      case 0: r = VP8PutBit(&bw, a, b); break;
      case 1: r = VP8PutBitUniform(&bw, a); break;
      case 2: VP8PutBits(&bw, (uint32_t)a, b); break;
      case 3: VP8PutSignedBits(&bw, a, b); break;
      case 4: r = VP8BitWriterAppend(&bw, blob + blob_pos, (size_t)a); blob_pos += a; break;
    }
    per_op[5 * i + 0] = r;
    per_op[5 * i + 1] = (int64_t)VP8BitWriterPos(&bw);
    per_op[5 * i + 2] = bw.nb_bits;
    per_op[5 * i + 3] = bw.run;
    per_op[5 * i + 4] = (int64_t)bw.pos;
  }
  {
    uint8_t* p = VP8BitWriterFinish(&bw);
    size_t n = VP8BitWriterSize(&bw);
    info[1] = bw.error;
    info[2] = (int64_t)n;
    info[3] = p != NULL;
    if (p != NULL && n <= out_cap) memcpy(out, p, n);
  }
  VP8BitWriterWipeOut(&bw);
  return 0;
}

// VP8L writer. ops = (kind, a, b):
//  0 PutBits(bits=a, n_bits=b)  1 Clone current into snapshot  2 Reset current from snapshot
//  3 Swap current with a fresh spare writer (spare keeps the old content, finished at the end too)
// per op: NumBytes, used, error, bits (low 63 bits as int64), cur capacity.  info: [init ok, nb_main, nb_spare]
int shim_vp8lw_run(size_t expected, const int32_t* ops, int nops, int64_t* per_op, int64_t* info,
                   uint8_t* out, size_t out_cap, uint8_t* out2, size_t out2_cap) {
  VP8LBitWriter bw, snap, spare;
  int snap_valid = 0;  // snapshot allocated
  int snap_ok = 0;     // snapshot taken from the current writer lineage (cleared by Swap)
  int i;
  info[0] = VP8LBitWriterInit(&bw, expected);
  memset(&snap, 0, sizeof(snap));
  VP8LBitWriterInit(&spare, 16);
  for (i = 0; i < nops; ++i) {
    const int a = ops[3 * i + 1], b = ops[3 * i + 2];
    switch (ops[3 * i]) {
      case 0: VP8LPutBits(&bw, (uint32_t)a, b); break;
      case 1:
        if (!snap_valid) { VP8LBitWriterInit(&snap, 0); snap_valid = 1; }
        info[3] = VP8LBitWriterClone(&bw, &snap);
        snap_ok = 1;
        break;
      case 2:
        if (snap_ok && (snap.cur - snap.buf) <= (bw.end - bw.buf)) VP8LBitWriterReset(&snap, &bw);
        break;
      case 3: VP8LBitWriterSwap(&bw, &spare); snap_ok = 0; break;
    }
    per_op[5 * i + 0] = (int64_t)VP8LBitWriterNumBytes(&bw);
    per_op[5 * i + 1] = bw.used;
    per_op[5 * i + 2] = bw.error;
    per_op[5 * i + 3] = (int64_t)(bw.bits & 0x7fffffffffffffffULL);
    per_op[5 * i + 4] = (int64_t)(bw.end - bw.buf);
  }
  {
    uint8_t* p = VP8LBitWriterFinish(&bw);
    size_t n = VP8LBitWriterNumBytes(&bw);
    info[1] = (int64_t)n;
    if (p != NULL && n <= out_cap) memcpy(out, p, n);
    p = VP8LBitWriterFinish(&spare);
    n = VP8LBitWriterNumBytes(&spare);
    info[2] = (int64_t)n;
    if (p != NULL && n <= out2_cap) memcpy(out2, p, n);
  }
  VP8LBitWriterWipeOut(&bw);
  VP8LBitWriterWipeOut(&snap);
  VP8LBitWriterWipeOut(&spare);
  return 0;
}

// Init with a (possibly absurd) size: returns [ok, error, capacity].
int shim_vp8lw_init_only(size_t expected, int64_t* out) {
  VP8LBitWriter bw;
  out[0] = VP8LBitWriterInit(&bw, expected);
  out[1] = bw.error;
  out[2] = (int64_t)(bw.end - bw.buf);
  VP8LBitWriterWipeOut(&bw);
  return 0;
}
int shim_vp8w_init_only(size_t expected, int64_t* out) {
  VP8BitWriter bw;
  out[0] = VP8BitWriterInit(&bw, expected);
  out[1] = bw.error;
  out[2] = (int64_t)bw.max_pos;
  VP8BitWriterWipeOut(&bw);
  return 0;
}
