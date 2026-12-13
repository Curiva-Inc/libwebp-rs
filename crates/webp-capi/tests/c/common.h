// common.h: C test program exercising the libwebp C ABI (headers from the original libwebp); output is compared between libs.
// Uses the ORIGINAL libwebp headers; BSD-3-Clause (libwebp).
#ifndef CAPI_TEST_COMMON_H_
#define CAPI_TEST_COMMON_H_
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static uint64_t fnv(const void* p, size_t n, uint64_t h) {
  const uint8_t* b = (const uint8_t*)p;
  size_t i;
  for (i = 0; i < n; ++i) { h ^= b[i]; h *= 0x100000001b3ULL; }
  return h;
}
#define FNV0 0xcbf29ce484222325ULL

static uint8_t* read_file(const char* path, size_t* size) {
  FILE* f = fopen(path, "rb");
  uint8_t* buf;
  long n;
  if (f == NULL) { fprintf(stderr, "cannot open %s\n", path); exit(2); }
  fseek(f, 0, SEEK_END);
  n = ftell(f);
  fseek(f, 0, SEEK_SET);
  buf = (uint8_t*)malloc(n > 0 ? (size_t)n : 1);
  if (n > 0 && fread(buf, 1, (size_t)n, f) != (size_t)n) { fprintf(stderr, "short read\n"); exit(2); }
  fclose(f);
  *size = (size_t)n;
  return buf;
}
#endif
