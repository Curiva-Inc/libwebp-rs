// Case handlers for the original libwebp pixel_mips32 code (build variant MIPS32). See runner.h for the handler contract.
#include "runner.h"

#if defined(MIPS_VARIANT_MIPS32)
void mips_reg_pixel_mips32(void) {}
#else
void mips_reg_pixel_mips32(void) {}
#endif
