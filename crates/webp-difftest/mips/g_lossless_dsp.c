// Case handlers for the original libwebp lossless_dsp code (build variant DSP). See runner.h for the handler contract.
#include "runner.h"

#if defined(MIPS_VARIANT_DSP)
void mips_reg_lossless_dsp(void) {}
#else
void mips_reg_lossless_dsp(void) {}
#endif
