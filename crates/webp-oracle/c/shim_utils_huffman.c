// Flat shim over the ORIGINAL libwebp huffman_utils (VP8LBuildHuffmanTable and the segment chain).
#include <stdint.h>
#include <stddef.h>
#include <string.h>
#include <stdlib.h>
#include "src/utils/huffman_utils.h"

// Builds `nlists` tables, one after another into the same HuffmanTables (initially `alloc_size` entries), the
// way VP8L's ReadHuffmanCodes does (curr_table advances by the returned size).
//  lens: concatenated code lengths, sizes[i] entries for list i, root_bits[i]; use_null[i] != 0 -> only
//  compute the size (root_table == NULL).
//  ret[i] = return value; seg[i] = index of the segment used; off[i] = offset in that segment;
//  table_out: the `ret` entries (bits | value << 8) of each successful non-NULL build, concatenated.
//  info[0] = Allocate result, info[1] = number of segments, info[2..] = size of each segment (up to 64).
int shim_huffman_run(int alloc_size, int nlists, const int32_t* lens, const int32_t* sizes,
                     const int32_t* root_bits, const int32_t* use_null, int32_t* ret, int32_t* seg,
                     int32_t* off, uint32_t* table_out, int64_t* info) {
  HuffmanTables tables;
  int i, nseg = 0;
  size_t lpos = 0, opos = 0;
  info[0] = VP8LHuffmanTablesAllocate(alloc_size, &tables);
  if (!info[0]) { info[1] = 0; return 0; }
  for (i = 0; i < nlists; ++i) {
    int r;
    r = VP8LBuildHuffmanTable(use_null[i] ? NULL : &tables, root_bits[i], lens + lpos, sizes[i]);
    ret[i] = r;
    seg[i] = 0; off[i] = 0;
    if (!use_null[i] && r > 0) {
      HuffmanTablesSegment* s = &tables.root;
      int idx = 0, k;
      while (s != tables.curr_segment) { s = s->next; ++idx; }
      seg[i] = idx;
      off[i] = (int32_t)(tables.curr_segment->curr_table - tables.curr_segment->start);
      for (k = 0; k < r; ++k) {
        const HuffmanCode c = tables.curr_segment->curr_table[k];
        table_out[opos++] = (uint32_t)c.bits | ((uint32_t)c.value << 8);
      }
      tables.curr_segment->curr_table += r;
    }
    lpos += sizes[i];
  }
  {
    HuffmanTablesSegment* s = &tables.root;
    while (s != NULL) {
      if (nseg < 62) info[2 + nseg] = s->size;
      ++nseg;
      s = s->next;
    }
    info[1] = nseg;
  }
  VP8LHuffmanTablesDeallocate(&tables);
  return 1;
}

// VP8LHtreeGroupsNew success flag (NULL for 0 / absurd counts).
int shim_htree_groups_new(int n) {
  HTreeGroup* g = VP8LHtreeGroupsNew(n);
  int ok = g != NULL;
  VP8LHtreeGroupsFree(g);
  return ok;
}
