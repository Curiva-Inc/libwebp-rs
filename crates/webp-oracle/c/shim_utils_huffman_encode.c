// Flat shim over the ORIGINAL libwebp huffman_encode_utils.
#include <stdint.h>
#include <stddef.h>
#include <stdlib.h>
#include <string.h>
#include "src/utils/huffman_encode_utils.h"

// histogram (in/out: modified by the RLE optimisation), code_lengths (in/out; the caller zeroes), codes (out).
int shim_huff_create_tree(uint32_t* histogram, int n, int depth_limit, uint8_t* code_lengths, uint16_t* codes) {
  uint8_t* buf_rle = (uint8_t*)calloc(n, 1);
  HuffmanTree* tree = (HuffmanTree*)calloc(3 * (size_t)n, sizeof(*tree));
  HuffmanTreeCode code;
  code.num_symbols = n;
  code.code_lengths = code_lengths;
  code.codes = codes;
  VP8LCreateHuffmanTree(histogram, depth_limit, buf_rle, tree, &code);
  free(buf_rle);
  free(tree);
  return 0;
}

// tokens_out: 2 bytes (code, extra_bits) per token, capacity max_tokens tokens. Returns the token count.
int shim_huff_compress(const uint8_t* code_lengths, int n, uint8_t* tokens_out, int max_tokens) {
  HuffmanTreeToken* tokens = (HuffmanTreeToken*)calloc(max_tokens, sizeof(*tokens));
  HuffmanTreeCode code;
  int i, cnt;
  uint16_t* codes = (uint16_t*)calloc(n, sizeof(*codes));
  code.num_symbols = n;
  code.code_lengths = (uint8_t*)code_lengths;
  code.codes = codes;
  cnt = VP8LCreateCompressedHuffmanTree(&code, tokens, max_tokens);
  for (i = 0; i < cnt; ++i) {
    tokens_out[2 * i] = tokens[i].code;
    tokens_out[2 * i + 1] = tokens[i].extra_bits;
  }
  free(tokens);
  free(codes);
  return cnt;
}
