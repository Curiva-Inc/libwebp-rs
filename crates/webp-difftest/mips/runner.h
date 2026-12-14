#ifndef MIPS_ORACLE_RUNNER_H_
#define MIPS_ORACLE_RUNNER_H_
#include <stdint.h>

// A case handler gets the case parameters and the case buffer; it calls the libwebp function under test (through the
// libwebp dispatch pointers, e.g. VP8Transform) on data inside `buf` and leaves every output in `buf` (the runner
// hashes the whole buffer afterwards). The Rust side lays out and interprets params/buf in the same way.
typedef void (*mips_case_fn)(const int32_t* params, int nparams, uint8_t* buf, uint32_t buf_len);

// Names are "<variant>/<name>" with variant one of mips32, dsp, msa (the build variant that provides the code).
void mips_register(const char* name, mips_case_fn fn);

// Calls the libwebp *Init functions so that the dispatch pointers point at this variant's code.
void mips_init_libwebp(void);

// One registration function per group file (src: g_<group>.c). Add a group by adding it here.
#define MIPS_GROUPS(X) \
  X(dec_mips32)        \
  X(dec_dsp)           \
  X(dec_msa)           \
  X(enc_mips32)        \
  X(cost_mips32)       \
  X(enc_dsp)           \
  X(cost_dsp)          \
  X(enc_msa)           \
  X(lossless_dsp)      \
  X(lossless_enc_mips32) \
  X(lossless_enc_dsp)  \
  X(pixel_mips32)      \
  X(pixel_dsp)         \
  X(pixel_msa)         \
  X(lossless_msa)      \
  X(msa_core)

#define MIPS_DECLARE_GROUP(g) void mips_reg_##g(void);
#define MIPS_CALL_GROUP(g) mips_reg_##g();

#endif
