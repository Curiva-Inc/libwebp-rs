// Case handlers for the original libwebp pixel_msa code (build variant MSA). See runner.h for the handler contract.
#include "runner.h"

#if defined(MIPS_VARIANT_MSA)
void mips_reg_pixel_msa(void) {}
#else
void mips_reg_pixel_msa(void) {}
#endif
