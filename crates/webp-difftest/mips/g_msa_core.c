// Case handlers that execute single MSA intrinsics (and the msa_macro.h macros) of the ORIGINAL C code on operands from
// the case buffer, so that the Rust model of the MSA (crates/webp/src/dsp/msa.rs, msa_macro.rs) can be checked against
// the real instructions (qemu-user, CPU P5600). Build variant MSA only. See runner.h for the handler contract.
//
// Case buffer layout for the intrinsic handlers ("msa/<intrinsic without __msa_ prefix>"):
//   bytes  0..16  operand 0 (a 128-bit register image, little-endian lane order)
//   bytes 16..32  operand 1
//   bytes 32..48  operand 2
//   bytes 48..64  result    (vector results: all 16 bytes; scalar results: the 4/8 byte value, rest untouched)
// params[0] is the immediate (or element index), params[1] (and params[2]) the GP-register operand where there is one.
#include "runner.h"

#if defined(MIPS_VARIANT_MSA)
#include <msa.h>
#include <stdint.h>
#include <string.h>

#include "src/dsp/msa_macro.h"

static inline v16u8 ld(const uint8_t* b, int i) {
  v16u8 r;
  memcpy(&r, b + 16 * i, 16);
  return r;
}
static inline void st(uint8_t* b, int i, v16u8 v) { memcpy(b + 16 * i, &v, 16); }

// Immediate lists: M(F, imm) for every legal value.
#define LOFF16(M, F, b)                                                                                         \
  M(F, (b) + 0) M(F, (b) + 1) M(F, (b) + 2) M(F, (b) + 3) M(F, (b) + 4) M(F, (b) + 5) M(F, (b) + 6)              \
      M(F, (b) + 7) M(F, (b) + 8) M(F, (b) + 9) M(F, (b) + 10) M(F, (b) + 11) M(F, (b) + 12) M(F, (b) + 13)     \
          M(F, (b) + 14) M(F, (b) + 15)
#define L2(M, F) M(F, 0) M(F, 1)
#define L8(M, F) M(F, 0) M(F, 1) M(F, 2) M(F, 3) M(F, 4) M(F, 5) M(F, 6) M(F, 7)
#define L16(M, F) LOFF16(M, F, 0)
#define L32(M, F) LOFF16(M, F, 0) LOFF16(M, F, 16)
#define L64(M, F) LOFF16(M, F, 0) LOFF16(M, F, 16) LOFF16(M, F, 32) LOFF16(M, F, 48)
#define LS16(M, F) LOFF16(M, F, -16) LOFF16(M, F, 0)
#define L4(M, F) M(F, 0) M(F, 1) M(F, 2) M(F, 3)
#define L256(M, F)                                                                                             \
  LOFF16(M, F, 0) LOFF16(M, F, 16) LOFF16(M, F, 32) LOFF16(M, F, 48) LOFF16(M, F, 64) LOFF16(M, F, 80)          \
      LOFF16(M, F, 96) LOFF16(M, F, 112) LOFF16(M, F, 128) LOFF16(M, F, 144) LOFF16(M, F, 160)                  \
          LOFF16(M, F, 176) LOFF16(M, F, 192) LOFF16(M, F, 208) LOFF16(M, F, 224) LOFF16(M, F, 240)
// ldi immediates: 10-bit signed for h/w, 8-bit for b (values around the interesting boundaries).
#define LDI_H(M, F)                                                                                        \
  M(F, 0) M(F, 1) M(F, -1) M(F, 255) M(F, 256) M(F, 127) M(F, 128) M(F, -128) M(F, -129) M(F, 511)          \
      M(F, -512) M(F, 341) M(F, -342) M(F, 100) M(F, -100) M(F, 3)
#define LDI_B(M, F)                                                                                        \
  M(F, 0) M(F, 1) M(F, -1) M(F, 255) M(F, 127) M(F, 128) M(F, -128) M(F, 85) M(F, -86) M(F, 100) M(F, -100)

#define CASE1(F, k) \
  case k:           \
    r = F(a, k);    \
    break;
#define CASE2(F, k) \
  case k:           \
    r = F(a, b, k); \
    break;
#define CASE_INS(F, k)   \
  case k:                \
    r = F(a, k, val);    \
    break;
#define CASE_CPY(F, k) \
  case k:              \
    r = F(a, k);       \
    break;
#define CASE_LDI(F, k) \
  case k:              \
    r = F(k);          \
    break;

#define HDR (const int32_t* p, int np, uint8_t* buf, uint32_t len)
#define UNUSED_ARGS (void)p, (void)np, (void)len

// a, b -> r
#define DEF_OP2(NAME, FN, IT, OT)           \
  static void h_##NAME HDR {                \
    UNUSED_ARGS;                            \
    const IT a = (IT)ld(buf, 0);            \
    const IT b = (IT)ld(buf, 1);            \
    const OT r = FN(a, b);                  \
    st(buf, 3, (v16u8)r);                   \
  }
// a, b, c -> r (three operand types)
#define DEF_OP3(NAME, FN, T0, T1, T2, OT)   \
  static void h_##NAME HDR {                \
    UNUSED_ARGS;                            \
    const T0 a = (T0)ld(buf, 0);            \
    const T1 b = (T1)ld(buf, 1);            \
    const T2 c = (T2)ld(buf, 2);            \
    const OT r = FN(a, b, c);               \
    st(buf, 3, (v16u8)r);                   \
  }
// a, imm -> r (immediate from params[0], must be one of LIST)
#define DEF_OP1I(NAME, FN, IT, OT, LIST)    \
  static void h_##NAME HDR {                \
    (void)np, (void)len;                    \
    const IT a = (IT)ld(buf, 0);            \
    OT r = (OT){0};                         \
    switch (p[0]) { LIST(CASE1, FN) }       \
    st(buf, 3, (v16u8)r);                   \
  }
// a, b, imm -> r
#define DEF_OP2I(NAME, FN, IT, OT, LIST)    \
  static void h_##NAME HDR {                \
    (void)np, (void)len;                    \
    const IT a = (IT)ld(buf, 0);            \
    const IT b = (IT)ld(buf, 1);            \
    OT r = (OT){0};                         \
    switch (p[0]) { LIST(CASE2, FN) }       \
    st(buf, 3, (v16u8)r);                   \
  }
// fill: GP value params[0] -> vector
#define DEF_FILL(NAME, FN, OT)              \
  static void h_##NAME HDR {                \
    (void)np, (void)len, (void)buf;         \
    const OT r = FN(p[0]);                  \
    st(buf, 3, (v16u8)r);                   \
  }
#define DEF_LDI(NAME, FN, OT, LIST)         \
  static void h_##NAME HDR {                \
    (void)np, (void)len;                    \
    OT r = (OT){0};                         \
    switch (p[0]) { LIST(CASE_LDI, FN) }    \
    st(buf, 3, (v16u8)r);                   \
  }
// copy: scalar result of type ST, element index params[0]
#define DEF_COPY(NAME, FN, IT, ST, LIST)    \
  static void h_##NAME HDR {                \
    (void)np, (void)len;                    \
    const IT a = (IT)ld(buf, 0);            \
    ST r = 0;                               \
    switch (p[0]) { LIST(CASE_CPY, FN) }    \
    memcpy(buf + 48, &r, sizeof(r));        \
  }
// insert: vector in slot 0, element index params[0], GP value params[1] (+ params[2] as high word for 64-bit)
#define DEF_INSERT(NAME, FN, IT, VT, LIST, VALEXPR) \
  static void h_##NAME HDR {                        \
    (void)np, (void)len;                            \
    const IT a = (IT)ld(buf, 0);                    \
    const VT val = (VALEXPR);                       \
    IT r = a;                                       \
    switch (p[0]) { LIST(CASE_INS, FN) }            \
    st(buf, 3, (v16u8)r);                           \
  }

#define OPS(OP2, OP3, OP1I, OP2I, FILL, LDI, COPY, INSERT)                                                       \
  OP2(adds_s_b, __msa_adds_s_b, v16i8, v16i8)                                                                      \
  OP2(adds_s_h, __msa_adds_s_h, v8i16, v8i16)                                                                      \
  OP2(adds_u_b, __msa_adds_u_b, v16u8, v16u8)                                                                      \
  OP2(adds_u_h, __msa_adds_u_h, v8u16, v8u16)                                                                      \
  OP2(subs_s_b, __msa_subs_s_b, v16i8, v16i8)                                                                      \
  OP2(subs_s_h, __msa_subs_s_h, v8i16, v8i16)                                                                      \
  OP2(subs_u_b, __msa_subs_u_b, v16u8, v16u8)                                                                      \
  OP2(subs_u_h, __msa_subs_u_h, v8u16, v8u16)                                                                      \
  OP2(addv_h, __msa_addv_h, v8i16, v8i16)                                                                          \
  OP2(subv_h, __msa_subv_h, v8i16, v8i16)                                                                          \
  OP2(add_a_h, __msa_add_a_h, v8i16, v8i16)                                                                        \
  OP2(ave_u_b, __msa_ave_u_b, v16u8, v16u8)                                                                        \
  OP2(aver_u_b, __msa_aver_u_b, v16u8, v16u8)                                                                      \
  OP2(asub_u_b, __msa_asub_u_b, v16u8, v16u8)                                                                      \
  OP2(max_u_b, __msa_max_u_b, v16u8, v16u8)                                                                        \
  OP2(min_s_h, __msa_min_s_h, v8i16, v8i16)                                                                        \
  OP2(min_s_w, __msa_min_s_w, v4i32, v4i32)                                                                        \
  OP2(min_u_h, __msa_min_u_h, v8u16, v8u16)                                                                        \
  OP2(and_v, __msa_and_v, v16u8, v16u8)                                                                            \
  OP2(nor_v, __msa_nor_v, v16u8, v16u8)                                                                            \
  OP2(hadd_u_h, __msa_hadd_u_h, v16u8, v8u16)                                                                      \
  OP2(hadd_u_w, __msa_hadd_u_w, v8u16, v4u32)                                                                      \
  OP2(hadd_u_d, __msa_hadd_u_d, v4u32, v2u64)                                                                      \
  OP2(hadd_s_w, __msa_hadd_s_w, v8i16, v4i32)                                                                      \
  OP2(hadd_s_d, __msa_hadd_s_d, v4i32, v2i64)                                                                      \
  OP2(hsub_u_h, __msa_hsub_u_h, v16u8, v8i16)                                                                      \
  OP2(hsub_s_w, __msa_hsub_s_w, v8i16, v4i32)                                                                      \
  OP2(dotp_s_h, __msa_dotp_s_h, v16i8, v8i16)                                                                      \
  OP2(dotp_s_w, __msa_dotp_s_w, v8i16, v4i32)                                                                      \
  OP2(dotp_u_d, __msa_dotp_u_d, v4u32, v2u64)                                                                      \
  OP2(srar_d, __msa_srar_d, v2i64, v2i64)                                                                          \
  OP2(ilvr_b, __msa_ilvr_b, v16i8, v16i8)                                                                          \
  OP2(ilvr_h, __msa_ilvr_h, v8i16, v8i16)                                                                          \
  OP2(ilvr_w, __msa_ilvr_w, v4i32, v4i32)                                                                          \
  OP2(ilvr_d, __msa_ilvr_d, v2i64, v2i64)                                                                          \
  OP2(ilvl_b, __msa_ilvl_b, v16i8, v16i8)                                                                          \
  OP2(ilvl_h, __msa_ilvl_h, v8i16, v8i16)                                                                          \
  OP2(ilvl_w, __msa_ilvl_w, v4i32, v4i32)                                                                          \
  OP2(ilvl_d, __msa_ilvl_d, v2i64, v2i64)                                                                          \
  OP2(ilvev_b, __msa_ilvev_b, v16i8, v16i8)                                                                        \
  OP2(ilvev_h, __msa_ilvev_h, v8i16, v8i16)                                                                        \
  OP2(ilvev_w, __msa_ilvev_w, v4i32, v4i32)                                                                        \
  OP2(ilvev_d, __msa_ilvev_d, v2i64, v2i64)                                                                        \
  OP2(ilvod_b, __msa_ilvod_b, v16i8, v16i8)                                                                        \
  OP2(ilvod_h, __msa_ilvod_h, v8i16, v8i16)                                                                        \
  OP2(ilvod_w, __msa_ilvod_w, v4i32, v4i32)                                                                        \
  OP2(ilvod_d, __msa_ilvod_d, v2i64, v2i64)                                                                        \
  OP2(pckev_b, __msa_pckev_b, v16i8, v16i8)                                                                        \
  OP2(pckev_h, __msa_pckev_h, v8i16, v8i16)                                                                        \
  OP2(pckev_w, __msa_pckev_w, v4i32, v4i32)                                                                        \
  OP2(pckev_d, __msa_pckev_d, v2i64, v2i64)                                                                        \
  OP2(pckod_b, __msa_pckod_b, v16i8, v16i8)                                                                        \
  OP2(pckod_h, __msa_pckod_h, v8i16, v8i16)                                                                        \
  OP2(pckod_w, __msa_pckod_w, v4i32, v4i32)                                                                        \
  OP2(pckod_d, __msa_pckod_d, v2i64, v2i64)                                                                        \
  OP3(bmnz_v, __msa_bmnz_v, v16u8, v16u8, v16u8, v16u8)                                                            \
  OP3(dpadd_s_w, __msa_dpadd_s_w, v4i32, v8i16, v8i16, v4i32)                                                      \
  OP3(vshf_b, __msa_vshf_b, v16i8, v16i8, v16i8, v16i8)                                                            \
  OP3(vshf_h, __msa_vshf_h, v8i16, v8i16, v8i16, v8i16)                                                            \
  OP3(vshf_w, __msa_vshf_w, v4i32, v4i32, v4i32, v4i32)                                                            \
  OP1I(addvi_h, __msa_addvi_h, v8i16, v8i16, L32)                                                                  \
  OP1I(addvi_w, __msa_addvi_w, v4i32, v4i32, L32)                                                                  \
  OP1I(andi_b, __msa_andi_b, v16u8, v16u8, L256)                                                                   \
  OP1I(ori_b, __msa_ori_b, v16u8, v16u8, L256)                                                                     \
  OP1I(xori_b, __msa_xori_b, v16u8, v16u8, L256)                                                                   \
  OP1I(maxi_s_h, __msa_maxi_s_h, v8i16, v8i16, LS16)                                                               \
  OP1I(maxi_s_w, __msa_maxi_s_w, v4i32, v4i32, LS16)                                                               \
  OP1I(maxi_u_h, __msa_maxi_u_h, v8u16, v8u16, L32)                                                                \
  OP1I(clti_s_b, __msa_clti_s_b, v16i8, v16i8, LS16)                                                               \
  OP1I(clti_s_h, __msa_clti_s_h, v8i16, v8i16, LS16)                                                               \
  OP1I(ceqi_w, __msa_ceqi_w, v4i32, v4i32, LS16)                                                                   \
  OP1I(slli_b, __msa_slli_b, v16i8, v16i8, L8)                                                                     \
  OP1I(slli_h, __msa_slli_h, v8i16, v8i16, L16)                                                                    \
  OP1I(srai_b, __msa_srai_b, v16i8, v16i8, L8)                                                                     \
  OP1I(srai_h, __msa_srai_h, v8i16, v8i16, L16)                                                                    \
  OP1I(srai_w, __msa_srai_w, v4i32, v4i32, L32)                                                                    \
  OP1I(srli_b, __msa_srli_b, v16i8, v16i8, L8)                                                                     \
  OP1I(srli_w, __msa_srli_w, v4i32, v4i32, L32)                                                                    \
  OP1I(srari_b, __msa_srari_b, v16i8, v16i8, L8)                                                                   \
  OP1I(srari_w, __msa_srari_w, v4i32, v4i32, L32)                                                                  \
  OP1I(srari_d, __msa_srari_d, v2i64, v2i64, L64)                                                                  \
  OP1I(sat_s_h, __msa_sat_s_h, v8i16, v8i16, L16)                                                                  \
  OP1I(splati_b, __msa_splati_b, v16i8, v16i8, L16)                                                                \
  OP1I(splati_d, __msa_splati_d, v2i64, v2i64, L2)                                                                 \
  OP2I(sldi_b, __msa_sldi_b, v16i8, v16i8, L16)                                                                    \
  FILL(fill_b, __msa_fill_b, v16i8)                                                                                \
  FILL(fill_h, __msa_fill_h, v8i16)                                                                                \
  FILL(fill_w, __msa_fill_w, v4i32)                                                                                \
  LDI(ldi_b, __msa_ldi_b, v16i8, LDI_B)                                                                            \
  LDI(ldi_h, __msa_ldi_h, v8i16, LDI_H)                                                                            \
  LDI(ldi_w, __msa_ldi_w, v4i32, LDI_H)                                                                            \
  COPY(copy_s_b, __msa_copy_s_b, v16i8, int32_t, L16)                                                              \
  COPY(copy_s_h, __msa_copy_s_h, v8i16, int32_t, L8)                                                               \
  COPY(copy_s_w, __msa_copy_s_w, v4i32, int32_t, L4)                                                               \
  COPY(copy_s_d, __msa_copy_s_d, v2i64, int64_t, L2)                                                               \
  COPY(copy_u_b, __msa_copy_u_b, v16i8, uint32_t, L16)                                                             \
  COPY(copy_u_h, __msa_copy_u_h, v8i16, uint32_t, L8)                                                              \
  COPY(copy_u_w, __msa_copy_u_w, v4i32, uint32_t, L4)                                                              \
  INSERT(insert_b, __msa_insert_b, v16i8, int, L16, p[1])                                                          \
  INSERT(insert_h, __msa_insert_h, v8i16, int, L8, p[1])                                                           \
  INSERT(insert_w, __msa_insert_w, v4i32, int, L4, p[1])                                                           \
  INSERT(insert_d, __msa_insert_d, v2i64, long long, L2, (long long)(((uint64_t)(uint32_t)p[2] << 32) | (uint32_t)p[1]))

OPS(DEF_OP2, DEF_OP3, DEF_OP1I, DEF_OP2I, DEF_FILL, DEF_LDI, DEF_COPY, DEF_INSERT)

#define REG_ENTRY(NAME, ...) mips_register("msa/" #NAME, h_##NAME);
#define REG_OP2(NAME, ...) REG_ENTRY(NAME)
#define REG_OP3(NAME, ...) REG_ENTRY(NAME)
#define REG_OP1I(NAME, ...) REG_ENTRY(NAME)
#define REG_OP2I(NAME, ...) REG_ENTRY(NAME)
#define REG_FILL(NAME, ...) REG_ENTRY(NAME)
#define REG_LDI(NAME, ...) REG_ENTRY(NAME)
#define REG_COPY(NAME, ...) REG_ENTRY(NAME)
#define REG_INSERT(NAME, ...) REG_ENTRY(NAME)

// ---------------------------------------------------------------------------------------------------------------
// msa_macro.h macros. Handlers "msa/m_<MACRO>" (generated section below, see the Rust test for the Rust side).
// Register-level macros: inputs are the 16-byte slots 0..15 of the case buffer, outputs are slots 16.. (scalars: the
// first bytes of slot 16). params carry immediates (shift / slide counts) and GP-register operands.
#define OUT_SLOT0 16
#define IN(i) ld(buf, (i))
#define OUT(i, v) st(buf, OUT_SLOT0 + (i), (v16u8)(v))
#define CASEM_E2I(F, k) \
  case k:               \
    r = (v16u8)F(IN(0), IN(1), k); \
    break;
#define CASEM_E1I(F, k) \
  case k:               \
    r = (v16u8)F(IN(0), k); \
    break;
#define CASEM_INP2(F, k) \
  case k:                \
    F(a, b, k);          \
    break;
#define CASEM_INP4(F, k) \
  case k:                \
    F(a, b, c, e, k);    \
    break;
#define CASEM_ADDVI2(F, k)                              \
  case k:                                               \
    F(IN(0), k, IN(1), ((k) ^ 21) & 31, o0, o1);        \
    break;

// GENERATED-BEGIN (gen_tests.py)
static void hm_ILVEV_B2_UB HDR {
  UNUSED_ARGS;
  v16u8 o0, o1;
  ILVEV_B2_UB(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ILVEV_B2_SB HDR {
  UNUSED_ARGS;
  v16i8 o0, o1;
  ILVEV_B2_SB(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ILVEV_B2_UH HDR {
  UNUSED_ARGS;
  v8u16 o0, o1;
  ILVEV_B2_UH(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ILVEV_B2_SH HDR {
  UNUSED_ARGS;
  v8i16 o0, o1;
  ILVEV_B2_SH(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ILVEV_B2_SD HDR {
  UNUSED_ARGS;
  v2i64 o0, o1;
  ILVEV_B2_SD(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ILVOD_B2_UB HDR {
  UNUSED_ARGS;
  v16u8 o0, o1;
  ILVOD_B2_UB(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ILVOD_B2_SB HDR {
  UNUSED_ARGS;
  v16i8 o0, o1;
  ILVOD_B2_SB(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ILVOD_B2_UH HDR {
  UNUSED_ARGS;
  v8u16 o0, o1;
  ILVOD_B2_UH(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ILVOD_B2_SH HDR {
  UNUSED_ARGS;
  v8i16 o0, o1;
  ILVOD_B2_SH(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ILVOD_B2_SD HDR {
  UNUSED_ARGS;
  v2i64 o0, o1;
  ILVOD_B2_SD(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ILVEV_H2_UB HDR {
  UNUSED_ARGS;
  v16u8 o0, o1;
  ILVEV_H2_UB(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ILVEV_H2_UH HDR {
  UNUSED_ARGS;
  v8u16 o0, o1;
  ILVEV_H2_UH(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ILVEV_H2_SH HDR {
  UNUSED_ARGS;
  v8i16 o0, o1;
  ILVEV_H2_SH(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ILVEV_H2_SW HDR {
  UNUSED_ARGS;
  v4i32 o0, o1;
  ILVEV_H2_SW(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ILVOD_H2_UB HDR {
  UNUSED_ARGS;
  v16u8 o0, o1;
  ILVOD_H2_UB(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ILVOD_H2_UH HDR {
  UNUSED_ARGS;
  v8u16 o0, o1;
  ILVOD_H2_UH(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ILVOD_H2_SH HDR {
  UNUSED_ARGS;
  v8i16 o0, o1;
  ILVOD_H2_SH(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ILVOD_H2_SW HDR {
  UNUSED_ARGS;
  v4i32 o0, o1;
  ILVOD_H2_SW(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ILVEV_W2_UB HDR {
  UNUSED_ARGS;
  v16u8 o0, o1;
  ILVEV_W2_UB(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ILVEV_W2_SB HDR {
  UNUSED_ARGS;
  v16i8 o0, o1;
  ILVEV_W2_SB(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ILVEV_W2_UH HDR {
  UNUSED_ARGS;
  v8u16 o0, o1;
  ILVEV_W2_UH(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ILVEV_W2_SD HDR {
  UNUSED_ARGS;
  v2i64 o0, o1;
  ILVEV_W2_SD(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ILVEVOD_W2_UB HDR {
  UNUSED_ARGS;
  v16u8 o0, o1;
  ILVEVOD_W2_UB(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ILVEVOD_W2_UH HDR {
  UNUSED_ARGS;
  v8u16 o0, o1;
  ILVEVOD_W2_UH(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ILVEVOD_W2_SH HDR {
  UNUSED_ARGS;
  v8i16 o0, o1;
  ILVEVOD_W2_SH(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ILVEVOD_W2_SW HDR {
  UNUSED_ARGS;
  v4i32 o0, o1;
  ILVEVOD_W2_SW(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ILVEVOD_H2_UB HDR {
  UNUSED_ARGS;
  v16u8 o0, o1;
  ILVEVOD_H2_UB(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ILVEVOD_H2_UH HDR {
  UNUSED_ARGS;
  v8u16 o0, o1;
  ILVEVOD_H2_UH(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ILVEVOD_H2_SH HDR {
  UNUSED_ARGS;
  v8i16 o0, o1;
  ILVEVOD_H2_SH(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ILVEVOD_H2_SW HDR {
  UNUSED_ARGS;
  v4i32 o0, o1;
  ILVEVOD_H2_SW(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ILVEV_D2_UB HDR {
  UNUSED_ARGS;
  v16u8 o0, o1;
  ILVEV_D2_UB(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ILVEV_D2_SB HDR {
  UNUSED_ARGS;
  v16i8 o0, o1;
  ILVEV_D2_SB(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ILVEV_D2_SW HDR {
  UNUSED_ARGS;
  v4i32 o0, o1;
  ILVEV_D2_SW(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ILVEV_D2_SD HDR {
  UNUSED_ARGS;
  v2i64 o0, o1;
  ILVEV_D2_SD(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ILVL_B2_UB HDR {
  UNUSED_ARGS;
  v16u8 o0, o1;
  ILVL_B2_UB(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ILVL_B2_SB HDR {
  UNUSED_ARGS;
  v16i8 o0, o1;
  ILVL_B2_SB(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ILVL_B2_UH HDR {
  UNUSED_ARGS;
  v8u16 o0, o1;
  ILVL_B2_UH(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ILVL_B2_SH HDR {
  UNUSED_ARGS;
  v8i16 o0, o1;
  ILVL_B2_SH(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ILVL_B2_SW HDR {
  UNUSED_ARGS;
  v4i32 o0, o1;
  ILVL_B2_SW(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ILVR_B2_UB HDR {
  UNUSED_ARGS;
  v16u8 o0, o1;
  ILVR_B2_UB(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ILVR_B2_SB HDR {
  UNUSED_ARGS;
  v16i8 o0, o1;
  ILVR_B2_SB(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ILVR_B2_UH HDR {
  UNUSED_ARGS;
  v8u16 o0, o1;
  ILVR_B2_UH(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ILVR_B2_SH HDR {
  UNUSED_ARGS;
  v8i16 o0, o1;
  ILVR_B2_SH(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ILVR_B2_SW HDR {
  UNUSED_ARGS;
  v4i32 o0, o1;
  ILVR_B2_SW(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ILVR_H2_UB HDR {
  UNUSED_ARGS;
  v16u8 o0, o1;
  ILVR_H2_UB(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ILVR_H2_SH HDR {
  UNUSED_ARGS;
  v8i16 o0, o1;
  ILVR_H2_SH(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ILVR_H2_SW HDR {
  UNUSED_ARGS;
  v4i32 o0, o1;
  ILVR_H2_SW(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ILVR_D2_UB HDR {
  UNUSED_ARGS;
  v16u8 o0, o1;
  ILVR_D2_UB(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ILVR_D2_SB HDR {
  UNUSED_ARGS;
  v16i8 o0, o1;
  ILVR_D2_SB(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ILVR_D2_SH HDR {
  UNUSED_ARGS;
  v8i16 o0, o1;
  ILVR_D2_SH(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_PCKEV_B2_SB HDR {
  UNUSED_ARGS;
  v16i8 o0, o1;
  PCKEV_B2_SB(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_PCKEV_B2_UB HDR {
  UNUSED_ARGS;
  v16u8 o0, o1;
  PCKEV_B2_UB(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_PCKEV_B2_SH HDR {
  UNUSED_ARGS;
  v8i16 o0, o1;
  PCKEV_B2_SH(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_PCKEV_B2_SW HDR {
  UNUSED_ARGS;
  v4i32 o0, o1;
  PCKEV_B2_SW(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_PCKEV_H2_UH HDR {
  UNUSED_ARGS;
  v8u16 o0, o1;
  PCKEV_H2_UH(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_PCKEV_H2_SH HDR {
  UNUSED_ARGS;
  v8i16 o0, o1;
  PCKEV_H2_SH(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_PCKEV_H2_SW HDR {
  UNUSED_ARGS;
  v4i32 o0, o1;
  PCKEV_H2_SW(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_PCKEV_H2_UW HDR {
  UNUSED_ARGS;
  v4u32 o0, o1;
  PCKEV_H2_UW(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_PCKEV_W2_UH HDR {
  UNUSED_ARGS;
  v8u16 o0, o1;
  PCKEV_W2_UH(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_PCKEV_W2_SH HDR {
  UNUSED_ARGS;
  v8i16 o0, o1;
  PCKEV_W2_SH(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_PCKEV_W2_SW HDR {
  UNUSED_ARGS;
  v4i32 o0, o1;
  PCKEV_W2_SW(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_PCKEV_W2_UW HDR {
  UNUSED_ARGS;
  v4u32 o0, o1;
  PCKEV_W2_UW(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_PCKOD_H2_UH HDR {
  UNUSED_ARGS;
  v8u16 o0, o1;
  PCKOD_H2_UH(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_PCKOD_H2_SH HDR {
  UNUSED_ARGS;
  v8i16 o0, o1;
  PCKOD_H2_SH(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_PCKOD_H2_SW HDR {
  UNUSED_ARGS;
  v4i32 o0, o1;
  PCKOD_H2_SW(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_PCKOD_H2_UW HDR {
  UNUSED_ARGS;
  v4u32 o0, o1;
  PCKOD_H2_UW(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ILVR_B4_UB HDR {
  UNUSED_ARGS;
  v16u8 o0, o1, o2, o3;
  ILVR_B4_UB(IN(0), IN(1), IN(2), IN(3), IN(4), IN(5), IN(6), IN(7), o0, o1, o2, o3);
  OUT(0, o0);
  OUT(1, o1);
  OUT(2, o2);
  OUT(3, o3);
}

static void hm_ILVR_B4_SB HDR {
  UNUSED_ARGS;
  v16i8 o0, o1, o2, o3;
  ILVR_B4_SB(IN(0), IN(1), IN(2), IN(3), IN(4), IN(5), IN(6), IN(7), o0, o1, o2, o3);
  OUT(0, o0);
  OUT(1, o1);
  OUT(2, o2);
  OUT(3, o3);
}

static void hm_ILVR_B4_UH HDR {
  UNUSED_ARGS;
  v8u16 o0, o1, o2, o3;
  ILVR_B4_UH(IN(0), IN(1), IN(2), IN(3), IN(4), IN(5), IN(6), IN(7), o0, o1, o2, o3);
  OUT(0, o0);
  OUT(1, o1);
  OUT(2, o2);
  OUT(3, o3);
}

static void hm_ILVR_B4_SH HDR {
  UNUSED_ARGS;
  v8i16 o0, o1, o2, o3;
  ILVR_B4_SH(IN(0), IN(1), IN(2), IN(3), IN(4), IN(5), IN(6), IN(7), o0, o1, o2, o3);
  OUT(0, o0);
  OUT(1, o1);
  OUT(2, o2);
  OUT(3, o3);
}

static void hm_ILVR_B4_SW HDR {
  UNUSED_ARGS;
  v4i32 o0, o1, o2, o3;
  ILVR_B4_SW(IN(0), IN(1), IN(2), IN(3), IN(4), IN(5), IN(6), IN(7), o0, o1, o2, o3);
  OUT(0, o0);
  OUT(1, o1);
  OUT(2, o2);
  OUT(3, o3);
}

static void hm_ILVR_H4_UB HDR {
  UNUSED_ARGS;
  v16u8 o0, o1, o2, o3;
  ILVR_H4_UB(IN(0), IN(1), IN(2), IN(3), IN(4), IN(5), IN(6), IN(7), o0, o1, o2, o3);
  OUT(0, o0);
  OUT(1, o1);
  OUT(2, o2);
  OUT(3, o3);
}

static void hm_ILVR_H4_SH HDR {
  UNUSED_ARGS;
  v8i16 o0, o1, o2, o3;
  ILVR_H4_SH(IN(0), IN(1), IN(2), IN(3), IN(4), IN(5), IN(6), IN(7), o0, o1, o2, o3);
  OUT(0, o0);
  OUT(1, o1);
  OUT(2, o2);
  OUT(3, o3);
}

static void hm_ILVR_H4_SW HDR {
  UNUSED_ARGS;
  v4i32 o0, o1, o2, o3;
  ILVR_H4_SW(IN(0), IN(1), IN(2), IN(3), IN(4), IN(5), IN(6), IN(7), o0, o1, o2, o3);
  OUT(0, o0);
  OUT(1, o1);
  OUT(2, o2);
  OUT(3, o3);
}

static void hm_ILVR_D4_SB HDR {
  UNUSED_ARGS;
  v16i8 o0, o1, o2, o3;
  ILVR_D4_SB(IN(0), IN(1), IN(2), IN(3), IN(4), IN(5), IN(6), IN(7), o0, o1, o2, o3);
  OUT(0, o0);
  OUT(1, o1);
  OUT(2, o2);
  OUT(3, o3);
}

static void hm_ILVR_D4_UB HDR {
  UNUSED_ARGS;
  v16u8 o0, o1, o2, o3;
  ILVR_D4_UB(IN(0), IN(1), IN(2), IN(3), IN(4), IN(5), IN(6), IN(7), o0, o1, o2, o3);
  OUT(0, o0);
  OUT(1, o1);
  OUT(2, o2);
  OUT(3, o3);
}

static void hm_PCKEV_B4_SB HDR {
  UNUSED_ARGS;
  v16i8 o0, o1, o2, o3;
  PCKEV_B4_SB(IN(0), IN(1), IN(2), IN(3), IN(4), IN(5), IN(6), IN(7), o0, o1, o2, o3);
  OUT(0, o0);
  OUT(1, o1);
  OUT(2, o2);
  OUT(3, o3);
}

static void hm_PCKEV_B4_UB HDR {
  UNUSED_ARGS;
  v16u8 o0, o1, o2, o3;
  PCKEV_B4_UB(IN(0), IN(1), IN(2), IN(3), IN(4), IN(5), IN(6), IN(7), o0, o1, o2, o3);
  OUT(0, o0);
  OUT(1, o1);
  OUT(2, o2);
  OUT(3, o3);
}

static void hm_PCKEV_B4_SH HDR {
  UNUSED_ARGS;
  v8i16 o0, o1, o2, o3;
  PCKEV_B4_SH(IN(0), IN(1), IN(2), IN(3), IN(4), IN(5), IN(6), IN(7), o0, o1, o2, o3);
  OUT(0, o0);
  OUT(1, o1);
  OUT(2, o2);
  OUT(3, o3);
}

static void hm_PCKEV_B4_SW HDR {
  UNUSED_ARGS;
  v4i32 o0, o1, o2, o3;
  PCKEV_B4_SW(IN(0), IN(1), IN(2), IN(3), IN(4), IN(5), IN(6), IN(7), o0, o1, o2, o3);
  OUT(0, o0);
  OUT(1, o1);
  OUT(2, o2);
  OUT(3, o3);
}

static void hm_ILVRL_B2_UB HDR {
  UNUSED_ARGS;
  v16u8 o0, o1;
  ILVRL_B2_UB(IN(0), IN(1), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ILVRL_B2_SB HDR {
  UNUSED_ARGS;
  v16i8 o0, o1;
  ILVRL_B2_SB(IN(0), IN(1), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ILVRL_B2_UH HDR {
  UNUSED_ARGS;
  v8u16 o0, o1;
  ILVRL_B2_UH(IN(0), IN(1), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ILVRL_B2_SH HDR {
  UNUSED_ARGS;
  v8i16 o0, o1;
  ILVRL_B2_SH(IN(0), IN(1), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ILVRL_B2_SW HDR {
  UNUSED_ARGS;
  v4i32 o0, o1;
  ILVRL_B2_SW(IN(0), IN(1), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ILVRL_H2_UB HDR {
  UNUSED_ARGS;
  v16u8 o0, o1;
  ILVRL_H2_UB(IN(0), IN(1), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ILVRL_H2_SB HDR {
  UNUSED_ARGS;
  v16i8 o0, o1;
  ILVRL_H2_SB(IN(0), IN(1), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ILVRL_H2_SH HDR {
  UNUSED_ARGS;
  v8i16 o0, o1;
  ILVRL_H2_SH(IN(0), IN(1), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ILVRL_H2_SW HDR {
  UNUSED_ARGS;
  v4i32 o0, o1;
  ILVRL_H2_SW(IN(0), IN(1), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ILVRL_H2_UW HDR {
  UNUSED_ARGS;
  v4u32 o0, o1;
  ILVRL_H2_UW(IN(0), IN(1), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ILVRL_W2_UB HDR {
  UNUSED_ARGS;
  v16u8 o0, o1;
  ILVRL_W2_UB(IN(0), IN(1), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ILVRL_W2_SH HDR {
  UNUSED_ARGS;
  v8i16 o0, o1;
  ILVRL_W2_SH(IN(0), IN(1), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ILVRL_W2_SW HDR {
  UNUSED_ARGS;
  v4i32 o0, o1;
  ILVRL_W2_SW(IN(0), IN(1), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ILVRL_W2_UW HDR {
  UNUSED_ARGS;
  v4u32 o0, o1;
  ILVRL_W2_UW(IN(0), IN(1), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_VSHF_B2_UB HDR {
  UNUSED_ARGS;
  v16u8 o0, o1;
  VSHF_B2_UB(IN(0), IN(1), IN(2), IN(3), IN(4), IN(5), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_VSHF_B2_SB HDR {
  UNUSED_ARGS;
  v16i8 o0, o1;
  VSHF_B2_SB(IN(0), IN(1), IN(2), IN(3), IN(4), IN(5), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_VSHF_B2_UH HDR {
  UNUSED_ARGS;
  v8u16 o0, o1;
  VSHF_B2_UH(IN(0), IN(1), IN(2), IN(3), IN(4), IN(5), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_VSHF_B2_SH HDR {
  UNUSED_ARGS;
  v8i16 o0, o1;
  VSHF_B2_SH(IN(0), IN(1), IN(2), IN(3), IN(4), IN(5), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_VSHF_H2_UH HDR {
  UNUSED_ARGS;
  v8u16 o0, o1;
  VSHF_H2_UH(IN(0), IN(1), IN(2), IN(3), IN(4), IN(5), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_VSHF_H2_SH HDR {
  UNUSED_ARGS;
  v8i16 o0, o1;
  VSHF_H2_SH(IN(0), IN(1), IN(2), IN(3), IN(4), IN(5), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_VSHF_UB HDR {
  UNUSED_ARGS;
  OUT(0, VSHF_UB(IN(0), IN(1), IN(2)));
}

static void hm_VSHF_SB HDR {
  UNUSED_ARGS;
  OUT(0, VSHF_SB(IN(0), IN(1), IN(2)));
}

static void hm_VSHF_UH HDR {
  UNUSED_ARGS;
  OUT(0, VSHF_UH(IN(0), IN(1), IN(2)));
}

static void hm_VSHF_SH HDR {
  UNUSED_ARGS;
  OUT(0, VSHF_SH(IN(0), IN(1), IN(2)));
}

static void hm_SLDI_UB HDR {
  (void)np, (void)len;
  v16u8 r = (v16u8){0};
  switch (p[0]) { L16(CASEM_E2I, SLDI_UB) }
  OUT(0, r);
}

static void hm_SLDI_SB HDR {
  (void)np, (void)len;
  v16u8 r = (v16u8){0};
  switch (p[0]) { L16(CASEM_E2I, SLDI_SB) }
  OUT(0, r);
}

static void hm_SLDI_SH HDR {
  (void)np, (void)len;
  v16u8 r = (v16u8){0};
  switch (p[0]) { L16(CASEM_E2I, SLDI_SH) }
  OUT(0, r);
}

static void hm_ADDVI_H HDR {
  (void)np, (void)len;
  v16u8 r = (v16u8){0};
  switch (p[0]) { L32(CASEM_E1I, ADDVI_H) }
  OUT(0, r);
}

static void hm_ADDVI_W HDR {
  (void)np, (void)len;
  v16u8 r = (v16u8){0};
  switch (p[0]) { L32(CASEM_E1I, ADDVI_W) }
  OUT(0, r);
}

static void hm_SRAI_B HDR {
  (void)np, (void)len;
  v16u8 r = (v16u8){0};
  switch (p[0]) { L8(CASEM_E1I, SRAI_B) }
  OUT(0, r);
}

static void hm_SRAI_H HDR {
  (void)np, (void)len;
  v16u8 r = (v16u8){0};
  switch (p[0]) { L16(CASEM_E1I, SRAI_H) }
  OUT(0, r);
}

static void hm_SRAI_W HDR {
  (void)np, (void)len;
  v16u8 r = (v16u8){0};
  switch (p[0]) { L32(CASEM_E1I, SRAI_W) }
  OUT(0, r);
}

static void hm_SRLI_B HDR {
  (void)np, (void)len;
  v16u8 r = (v16u8){0};
  switch (p[0]) { L8(CASEM_E1I, SRLI_B) }
  OUT(0, r);
}

static void hm_SLLI_H HDR {
  (void)np, (void)len;
  v16u8 r = (v16u8){0};
  switch (p[0]) { L16(CASEM_E1I, SLLI_H) }
  OUT(0, r);
}

static void hm_SLLI_B HDR {
  (void)np, (void)len;
  v16u8 r = (v16u8){0};
  switch (p[0]) { L8(CASEM_E1I, SLLI_B) }
  OUT(0, r);
}

static void hm_ANDI_B HDR {
  (void)np, (void)len;
  v16u8 r = (v16u8){0};
  switch (p[0]) { L256(CASEM_E1I, ANDI_B) }
  OUT(0, r);
}

static void hm_ORI_B HDR {
  (void)np, (void)len;
  v16u8 r = (v16u8){0};
  switch (p[0]) { L256(CASEM_E1I, ORI_B) }
  OUT(0, r);
}

static void hm_SRAI_W2_SW HDR {
  (void)np, (void)len;
  v4i32 a = (v4i32)IN(0), b = (v4i32)IN(1);
  switch (p[0]) { L32(CASEM_INP2, SRAI_W2_SW) }
  OUT(0, a);
  OUT(1, b);
}

static void hm_SRAI_W2_UW HDR {
  (void)np, (void)len;
  v4u32 a = (v4u32)IN(0), b = (v4u32)IN(1);
  switch (p[0]) { L32(CASEM_INP2, SRAI_W2_UW) }
  OUT(0, a);
  OUT(1, b);
}

static void hm_SRAI_H2_SH HDR {
  (void)np, (void)len;
  v8i16 a = (v8i16)IN(0), b = (v8i16)IN(1);
  switch (p[0]) { L16(CASEM_INP2, SRAI_H2_SH) }
  OUT(0, a);
  OUT(1, b);
}

static void hm_SRAI_H2_UH HDR {
  (void)np, (void)len;
  v8u16 a = (v8u16)IN(0), b = (v8u16)IN(1);
  switch (p[0]) { L16(CASEM_INP2, SRAI_H2_UH) }
  OUT(0, a);
  OUT(1, b);
}

static void hm_SRARI_W2_SW HDR {
  (void)np, (void)len;
  v4i32 a = (v4i32)IN(0), b = (v4i32)IN(1);
  switch (p[0]) { L32(CASEM_INP2, SRARI_W2_SW) }
  OUT(0, a);
  OUT(1, b);
}

static void hm_SRAI_W4_SW HDR {
  (void)np, (void)len;
  v4i32 a = (v4i32)IN(0), b = (v4i32)IN(1), c = (v4i32)IN(2), e = (v4i32)IN(3);
  switch (p[0]) { L32(CASEM_INP4, SRAI_W4_SW) }
  OUT(0, a);
  OUT(1, b);
  OUT(2, c);
  OUT(3, e);
}

static void hm_SRAI_W4_UW HDR {
  (void)np, (void)len;
  v4u32 a = (v4u32)IN(0), b = (v4u32)IN(1), c = (v4u32)IN(2), e = (v4u32)IN(3);
  switch (p[0]) { L32(CASEM_INP4, SRAI_W4_UW) }
  OUT(0, a);
  OUT(1, b);
  OUT(2, c);
  OUT(3, e);
}

static void hm_SRARI_W4_SH HDR {
  (void)np, (void)len;
  v8i16 a = (v8i16)IN(0), b = (v8i16)IN(1), c = (v8i16)IN(2), e = (v8i16)IN(3);
  switch (p[0]) { L32(CASEM_INP4, SRARI_W4_SH) }
  OUT(0, a);
  OUT(1, b);
  OUT(2, c);
  OUT(3, e);
}

static void hm_SRARI_W4_UW HDR {
  (void)np, (void)len;
  v4u32 a = (v4u32)IN(0), b = (v4u32)IN(1), c = (v4u32)IN(2), e = (v4u32)IN(3);
  switch (p[0]) { L32(CASEM_INP4, SRARI_W4_UW) }
  OUT(0, a);
  OUT(1, b);
  OUT(2, c);
  OUT(3, e);
}

static void hm_SRARI_W4_SW HDR {
  (void)np, (void)len;
  v4i32 a = (v4i32)IN(0), b = (v4i32)IN(1), c = (v4i32)IN(2), e = (v4i32)IN(3);
  switch (p[0]) { L32(CASEM_INP4, SRARI_W4_SW) }
  OUT(0, a);
  OUT(1, b);
  OUT(2, c);
  OUT(3, e);
}

static void hm_SRAR_D2_SW HDR {
  UNUSED_ARGS;
  v4i32 a = (v4i32)IN(0), b = (v4i32)IN(1);
  SRAR_D2_SW(a, b, IN(2));
  OUT(0, a);
  OUT(1, b);
}

static void hm_SRAR_D2_SD HDR {
  UNUSED_ARGS;
  v2i64 a = (v2i64)IN(0), b = (v2i64)IN(1);
  SRAR_D2_SD(a, b, IN(2));
  OUT(0, a);
  OUT(1, b);
}

static void hm_SRAR_D2_UD HDR {
  UNUSED_ARGS;
  v2u64 a = (v2u64)IN(0), b = (v2u64)IN(1);
  SRAR_D2_UD(a, b, IN(2));
  OUT(0, a);
  OUT(1, b);
}

static void hm_SRAR_D4_SD HDR {
  UNUSED_ARGS;
  v2i64 a = (v2i64)IN(0), b = (v2i64)IN(1), c = (v2i64)IN(2), e = (v2i64)IN(3);
  SRAR_D4_SD(a, b, c, e, IN(4));
  OUT(0, a);
  OUT(1, b);
  OUT(2, c);
  OUT(3, e);
}

static void hm_SRAR_D4_UD HDR {
  UNUSED_ARGS;
  v2u64 a = (v2u64)IN(0), b = (v2u64)IN(1), c = (v2u64)IN(2), e = (v2u64)IN(3);
  SRAR_D4_UD(a, b, c, e, IN(4));
  OUT(0, a);
  OUT(1, b);
  OUT(2, c);
  OUT(3, e);
}

static void hm_ADDVI_H2_SH HDR {
  (void)np, (void)len;
  v8i16 o0 = (v8i16){0}, o1 = (v8i16){0};
  switch (p[0]) { L32(CASEM_ADDVI2, ADDVI_H2_SH) }
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ADDVI_H2_UH HDR {
  (void)np, (void)len;
  v8u16 o0 = (v8u16){0}, o1 = (v8u16){0};
  switch (p[0]) { L32(CASEM_ADDVI2, ADDVI_H2_UH) }
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ADDVI_W2_SW HDR {
  (void)np, (void)len;
  v4i32 o0 = (v4i32){0}, o1 = (v4i32){0};
  switch (p[0]) { L32(CASEM_ADDVI2, ADDVI_W2_SW) }
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_DOTP_SB2_SH HDR {
  UNUSED_ARGS;
  v8i16 o0, o1;
  DOTP_SB2_SH(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_DOTP_SH2_SW HDR {
  UNUSED_ARGS;
  v4i32 o0, o1;
  DOTP_SH2_SW(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_DOTP_UW2_UD HDR {
  UNUSED_ARGS;
  v2u64 o0, o1;
  DOTP_UW2_UD(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_DPADD_SH2_SW HDR {
  UNUSED_ARGS;
  v4i32 o0 = (v4i32)IN(4), o1 = (v4i32)IN(5);
  DPADD_SH2_SW(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_AVER_UB2_UB HDR {
  UNUSED_ARGS;
  v16u8 o0, o1;
  AVER_UB2_UB(IN(0), IN(1), IN(2), IN(3), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_CLIP_SH_0_255 HDR {
  UNUSED_ARGS;
  v8i16 a = (v8i16)IN(0);
  CLIP_SH_0_255(a);
  OUT(0, a);
}

static void hm_CLIP_UH_0_255 HDR {
  UNUSED_ARGS;
  v8u16 a = (v8u16)IN(0);
  CLIP_UH_0_255(a);
  OUT(0, a);
}

static void hm_CLIP_SW_0_255 HDR {
  UNUSED_ARGS;
  v4i32 a = (v4i32)IN(0);
  CLIP_SW_0_255(a);
  OUT(0, a);
}

static void hm_CLIP_SH2_0_255 HDR {
  UNUSED_ARGS;
  v8i16 a = (v8i16)IN(0), b = (v8i16)IN(1);
  CLIP_SH2_0_255(a, b);
  OUT(0, a);
  OUT(1, b);
}

static void hm_CLIP_UH2_0_255 HDR {
  UNUSED_ARGS;
  v8u16 a = (v8u16)IN(0), b = (v8u16)IN(1);
  CLIP_UH2_0_255(a, b);
  OUT(0, a);
  OUT(1, b);
}

static void hm_CLIP_SH4_0_255 HDR {
  UNUSED_ARGS;
  v8i16 a = (v8i16)IN(0), b = (v8i16)IN(1), c = (v8i16)IN(2), e = (v8i16)IN(3);
  CLIP_SH4_0_255(a, b, c, e);
  OUT(0, a);
  OUT(1, b);
  OUT(2, c);
  OUT(3, e);
}

static void hm_CLIP_SW4_0_255 HDR {
  UNUSED_ARGS;
  v4i32 a = (v4i32)IN(0), b = (v4i32)IN(1), c = (v4i32)IN(2), e = (v4i32)IN(3);
  CLIP_SW4_0_255(a, b, c, e);
  OUT(0, a);
  OUT(1, b);
  OUT(2, c);
  OUT(3, e);
}

static void hm_HADD_SW_S32 HDR {
  UNUSED_ARGS;
  const int32_t r = HADD_SW_S32((v4i32)IN(0));
  memcpy(buf + 16 * OUT_SLOT0, &r, sizeof(r));
}

static void hm_HADD_SH_S32 HDR {
  UNUSED_ARGS;
  const int32_t r = HADD_SH_S32((v8i16)IN(0));
  memcpy(buf + 16 * OUT_SLOT0, &r, sizeof(r));
}

static void hm_HADD_UH_U32 HDR {
  UNUSED_ARGS;
  const uint32_t r = HADD_UH_U32((v8u16)IN(0));
  memcpy(buf + 16 * OUT_SLOT0, &r, sizeof(r));
}

static void hm_HADD_SH2_SW HDR {
  UNUSED_ARGS;
  v4i32 o0, o1;
  HADD_SH2_SW(IN(0), IN(1), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_HADD_SH4_SW HDR {
  UNUSED_ARGS;
  v4i32 o0, o1, o2, o3;
  HADD_SH4_SW(IN(0), IN(1), IN(2), IN(3), o0, o1, o2, o3);
  OUT(0, o0);
  OUT(1, o1);
  OUT(2, o2);
  OUT(3, o3);
}

static void hm_HSUB_UB2_UH HDR {
  UNUSED_ARGS;
  v8u16 o0, o1;
  HSUB_UB2_UH(IN(0), IN(1), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_HSUB_UB2_SH HDR {
  UNUSED_ARGS;
  v8i16 o0, o1;
  HSUB_UB2_SH(IN(0), IN(1), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_HSUB_UB2_SW HDR {
  UNUSED_ARGS;
  v4i32 o0, o1;
  HSUB_UB2_SW(IN(0), IN(1), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_INSERT_W2_UB HDR {
  UNUSED_ARGS;
  v16u8 o = (v16u8)IN(0);
  INSERT_W2_UB((uint32_t)p[0], (uint32_t)p[1], o);
  OUT(0, o);
}

static void hm_INSERT_W2_SB HDR {
  UNUSED_ARGS;
  v16i8 o = (v16i8)IN(0);
  INSERT_W2_SB((uint32_t)p[0], (uint32_t)p[1], o);
  OUT(0, o);
}

static void hm_INSERT_W4_UB HDR {
  UNUSED_ARGS;
  v16u8 o = (v16u8)IN(0);
  INSERT_W4_UB((uint32_t)p[0], (uint32_t)p[1], (uint32_t)p[2], (uint32_t)p[3], o);
  OUT(0, o);
}

static void hm_INSERT_W4_SB HDR {
  UNUSED_ARGS;
  v16i8 o = (v16i8)IN(0);
  INSERT_W4_SB((uint32_t)p[0], (uint32_t)p[1], (uint32_t)p[2], (uint32_t)p[3], o);
  OUT(0, o);
}

static void hm_INSERT_W4_SW HDR {
  UNUSED_ARGS;
  v4i32 o = (v4i32)IN(0);
  INSERT_W4_SW((uint32_t)p[0], (uint32_t)p[1], (uint32_t)p[2], (uint32_t)p[3], o);
  OUT(0, o);
}

static void hm_INSERT_D2_UB HDR {
  UNUSED_ARGS;
  v16u8 o = (v16u8)IN(0);
  INSERT_D2_UB(((uint64_t)(uint32_t)p[1] << 32) | (uint32_t)p[0], ((uint64_t)(uint32_t)p[3] << 32) | (uint32_t)p[2], o);
  OUT(0, o);
}

static void hm_INSERT_D2_SB HDR {
  UNUSED_ARGS;
  v16i8 o = (v16i8)IN(0);
  INSERT_D2_SB(((uint64_t)(uint32_t)p[1] << 32) | (uint32_t)p[0], ((uint64_t)(uint32_t)p[3] << 32) | (uint32_t)p[2], o);
  OUT(0, o);
}

static void hm_FILL_W2_SW HDR {
  UNUSED_ARGS;
  v4i32 o0, o1;
  FILL_W2_SW(p[0], p[1], o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_UNPCK_R_SH_SW HDR {
  UNUSED_ARGS;
  v4i32 o;
  UNPCK_R_SH_SW(IN(0), o);
  OUT(0, o);
}

static void hm_UNPCK_SH_SW HDR {
  UNUSED_ARGS;
  v4i32 o0, o1;
  UNPCK_SH_SW(IN(0), o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_TRANSPOSE4x4_SW_SW HDR {
  UNUSED_ARGS;
  v4i32 o0, o1, o2, o3;
  TRANSPOSE4x4_SW_SW(IN(0), IN(1), IN(2), IN(3), o0, o1, o2, o3);
  OUT(0, o0);
  OUT(1, o1);
  OUT(2, o2);
  OUT(3, o3);
}

static void hm_TRANSPOSE16x4_UB_UB HDR {
  UNUSED_ARGS;
  v16u8 o0, o1, o2, o3;
  TRANSPOSE16x4_UB_UB(IN(0), IN(1), IN(2), IN(3), IN(4), IN(5), IN(6), IN(7), IN(8), IN(9), IN(10), IN(11), IN(12), IN(13), IN(14), IN(15), o0, o1, o2, o3);
  OUT(0, o0);
  OUT(1, o1);
  OUT(2, o2);
  OUT(3, o3);
}

static void hm_TRANSPOSE16x8_UB_UB HDR {
  UNUSED_ARGS;
  v16u8 o0, o1, o2, o3, o4, o5, o6, o7;
  TRANSPOSE16x8_UB_UB(IN(0), IN(1), IN(2), IN(3), IN(4), IN(5), IN(6), IN(7), IN(8), IN(9), IN(10), IN(11), IN(12), IN(13), IN(14), IN(15), o0, o1, o2, o3, o4, o5, o6, o7);
  OUT(0, o0);
  OUT(1, o1);
  OUT(2, o2);
  OUT(3, o3);
  OUT(4, o4);
  OUT(5, o5);
  OUT(6, o6);
  OUT(7, o7);
}

static void hm_ADD2_sw HDR {
  UNUSED_ARGS;
  v4i32 a = (v4i32)IN(0), b = (v4i32)IN(1), c = (v4i32)IN(2), e = (v4i32)IN(3), o0, o1;
  ADD2(a, b, c, e, o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ADD4_sw HDR {
  UNUSED_ARGS;
  v4i32 i0 = (v4i32)IN(0), i1 = (v4i32)IN(1), i2 = (v4i32)IN(2), i3 = (v4i32)IN(3), i4 = (v4i32)IN(4), i5 = (v4i32)IN(5), i6 = (v4i32)IN(6), i7 = (v4i32)IN(7), o0, o1, o2, o3;
  ADD4(i0, i1, i2, i3, i4, i5, i6, i7, o0, o1, o2, o3);
  OUT(0, o0);
  OUT(1, o1);
  OUT(2, o2);
  OUT(3, o3);
}

static void hm_SUB2_sw HDR {
  UNUSED_ARGS;
  v4i32 a = (v4i32)IN(0), b = (v4i32)IN(1), c = (v4i32)IN(2), e = (v4i32)IN(3), o0, o1;
  SUB2(a, b, c, e, o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_SUB3_sw HDR {
  UNUSED_ARGS;
  v4i32 i0 = (v4i32)IN(0), i1 = (v4i32)IN(1), i2 = (v4i32)IN(2), i3 = (v4i32)IN(3), i4 = (v4i32)IN(4), i5 = (v4i32)IN(5), o0, o1, o2;
  SUB3(i0, i1, i2, i3, i4, i5, o0, o1, o2);
  OUT(0, o0);
  OUT(1, o1);
  OUT(2, o2);
}

static void hm_SUB4_sw HDR {
  UNUSED_ARGS;
  v4i32 i0 = (v4i32)IN(0), i1 = (v4i32)IN(1), i2 = (v4i32)IN(2), i3 = (v4i32)IN(3), i4 = (v4i32)IN(4), i5 = (v4i32)IN(5), i6 = (v4i32)IN(6), i7 = (v4i32)IN(7), o0, o1, o2, o3;
  SUB4(i0, i1, i2, i3, i4, i5, i6, i7, o0, o1, o2, o3);
  OUT(0, o0);
  OUT(1, o1);
  OUT(2, o2);
  OUT(3, o3);
}

static void hm_ADDSUB2_sw HDR {
  UNUSED_ARGS;
  v4i32 a = (v4i32)IN(0), b = (v4i32)IN(1), o0, o1;
  ADDSUB2(a, b, o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_MUL2_sw HDR {
  UNUSED_ARGS;
  v4i32 a = (v4i32)IN(0), b = (v4i32)IN(1), c = (v4i32)IN(2), e = (v4i32)IN(3), o0, o1;
  MUL2(a, b, c, e, o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_MUL4_sw HDR {
  UNUSED_ARGS;
  v4i32 i0 = (v4i32)IN(0), i1 = (v4i32)IN(1), i2 = (v4i32)IN(2), i3 = (v4i32)IN(3), i4 = (v4i32)IN(4), i5 = (v4i32)IN(5), i6 = (v4i32)IN(6), i7 = (v4i32)IN(7), o0, o1, o2, o3;
  MUL4(i0, i1, i2, i3, i4, i5, i6, i7, o0, o1, o2, o3);
  OUT(0, o0);
  OUT(1, o1);
  OUT(2, o2);
  OUT(3, o3);
}

static void hm_BUTTERFLY_4_sw HDR {
  UNUSED_ARGS;
  v4i32 i0 = (v4i32)IN(0), i1 = (v4i32)IN(1), i2 = (v4i32)IN(2), i3 = (v4i32)IN(3), o0, o1, o2, o3;
  BUTTERFLY_4(i0, i1, i2, i3, o0, o1, o2, o3);
  OUT(0, o0);
  OUT(1, o1);
  OUT(2, o2);
  OUT(3, o3);
}

static void hm_ADD2_sh HDR {
  UNUSED_ARGS;
  v8i16 a = (v8i16)IN(0), b = (v8i16)IN(1), c = (v8i16)IN(2), e = (v8i16)IN(3), o0, o1;
  ADD2(a, b, c, e, o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ADD4_sh HDR {
  UNUSED_ARGS;
  v8i16 i0 = (v8i16)IN(0), i1 = (v8i16)IN(1), i2 = (v8i16)IN(2), i3 = (v8i16)IN(3), i4 = (v8i16)IN(4), i5 = (v8i16)IN(5), i6 = (v8i16)IN(6), i7 = (v8i16)IN(7), o0, o1, o2, o3;
  ADD4(i0, i1, i2, i3, i4, i5, i6, i7, o0, o1, o2, o3);
  OUT(0, o0);
  OUT(1, o1);
  OUT(2, o2);
  OUT(3, o3);
}

static void hm_SUB2_sh HDR {
  UNUSED_ARGS;
  v8i16 a = (v8i16)IN(0), b = (v8i16)IN(1), c = (v8i16)IN(2), e = (v8i16)IN(3), o0, o1;
  SUB2(a, b, c, e, o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_SUB3_sh HDR {
  UNUSED_ARGS;
  v8i16 i0 = (v8i16)IN(0), i1 = (v8i16)IN(1), i2 = (v8i16)IN(2), i3 = (v8i16)IN(3), i4 = (v8i16)IN(4), i5 = (v8i16)IN(5), o0, o1, o2;
  SUB3(i0, i1, i2, i3, i4, i5, o0, o1, o2);
  OUT(0, o0);
  OUT(1, o1);
  OUT(2, o2);
}

static void hm_SUB4_sh HDR {
  UNUSED_ARGS;
  v8i16 i0 = (v8i16)IN(0), i1 = (v8i16)IN(1), i2 = (v8i16)IN(2), i3 = (v8i16)IN(3), i4 = (v8i16)IN(4), i5 = (v8i16)IN(5), i6 = (v8i16)IN(6), i7 = (v8i16)IN(7), o0, o1, o2, o3;
  SUB4(i0, i1, i2, i3, i4, i5, i6, i7, o0, o1, o2, o3);
  OUT(0, o0);
  OUT(1, o1);
  OUT(2, o2);
  OUT(3, o3);
}

static void hm_ADDSUB2_sh HDR {
  UNUSED_ARGS;
  v8i16 a = (v8i16)IN(0), b = (v8i16)IN(1), o0, o1;
  ADDSUB2(a, b, o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_MUL2_sh HDR {
  UNUSED_ARGS;
  v8i16 a = (v8i16)IN(0), b = (v8i16)IN(1), c = (v8i16)IN(2), e = (v8i16)IN(3), o0, o1;
  MUL2(a, b, c, e, o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_MUL4_sh HDR {
  UNUSED_ARGS;
  v8i16 i0 = (v8i16)IN(0), i1 = (v8i16)IN(1), i2 = (v8i16)IN(2), i3 = (v8i16)IN(3), i4 = (v8i16)IN(4), i5 = (v8i16)IN(5), i6 = (v8i16)IN(6), i7 = (v8i16)IN(7), o0, o1, o2, o3;
  MUL4(i0, i1, i2, i3, i4, i5, i6, i7, o0, o1, o2, o3);
  OUT(0, o0);
  OUT(1, o1);
  OUT(2, o2);
  OUT(3, o3);
}

static void hm_BUTTERFLY_4_sh HDR {
  UNUSED_ARGS;
  v8i16 i0 = (v8i16)IN(0), i1 = (v8i16)IN(1), i2 = (v8i16)IN(2), i3 = (v8i16)IN(3), o0, o1, o2, o3;
  BUTTERFLY_4(i0, i1, i2, i3, o0, o1, o2, o3);
  OUT(0, o0);
  OUT(1, o1);
  OUT(2, o2);
  OUT(3, o3);
}

static void hm_ADD2_ub HDR {
  UNUSED_ARGS;
  v16u8 a = (v16u8)IN(0), b = (v16u8)IN(1), c = (v16u8)IN(2), e = (v16u8)IN(3), o0, o1;
  ADD2(a, b, c, e, o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ADD4_ub HDR {
  UNUSED_ARGS;
  v16u8 i0 = (v16u8)IN(0), i1 = (v16u8)IN(1), i2 = (v16u8)IN(2), i3 = (v16u8)IN(3), i4 = (v16u8)IN(4), i5 = (v16u8)IN(5), i6 = (v16u8)IN(6), i7 = (v16u8)IN(7), o0, o1, o2, o3;
  ADD4(i0, i1, i2, i3, i4, i5, i6, i7, o0, o1, o2, o3);
  OUT(0, o0);
  OUT(1, o1);
  OUT(2, o2);
  OUT(3, o3);
}

static void hm_SUB2_ub HDR {
  UNUSED_ARGS;
  v16u8 a = (v16u8)IN(0), b = (v16u8)IN(1), c = (v16u8)IN(2), e = (v16u8)IN(3), o0, o1;
  SUB2(a, b, c, e, o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_SUB3_ub HDR {
  UNUSED_ARGS;
  v16u8 i0 = (v16u8)IN(0), i1 = (v16u8)IN(1), i2 = (v16u8)IN(2), i3 = (v16u8)IN(3), i4 = (v16u8)IN(4), i5 = (v16u8)IN(5), o0, o1, o2;
  SUB3(i0, i1, i2, i3, i4, i5, o0, o1, o2);
  OUT(0, o0);
  OUT(1, o1);
  OUT(2, o2);
}

static void hm_SUB4_ub HDR {
  UNUSED_ARGS;
  v16u8 i0 = (v16u8)IN(0), i1 = (v16u8)IN(1), i2 = (v16u8)IN(2), i3 = (v16u8)IN(3), i4 = (v16u8)IN(4), i5 = (v16u8)IN(5), i6 = (v16u8)IN(6), i7 = (v16u8)IN(7), o0, o1, o2, o3;
  SUB4(i0, i1, i2, i3, i4, i5, i6, i7, o0, o1, o2, o3);
  OUT(0, o0);
  OUT(1, o1);
  OUT(2, o2);
  OUT(3, o3);
}

static void hm_ADDSUB2_ub HDR {
  UNUSED_ARGS;
  v16u8 a = (v16u8)IN(0), b = (v16u8)IN(1), o0, o1;
  ADDSUB2(a, b, o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_MUL2_ub HDR {
  UNUSED_ARGS;
  v16u8 a = (v16u8)IN(0), b = (v16u8)IN(1), c = (v16u8)IN(2), e = (v16u8)IN(3), o0, o1;
  MUL2(a, b, c, e, o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_MUL4_ub HDR {
  UNUSED_ARGS;
  v16u8 i0 = (v16u8)IN(0), i1 = (v16u8)IN(1), i2 = (v16u8)IN(2), i3 = (v16u8)IN(3), i4 = (v16u8)IN(4), i5 = (v16u8)IN(5), i6 = (v16u8)IN(6), i7 = (v16u8)IN(7), o0, o1, o2, o3;
  MUL4(i0, i1, i2, i3, i4, i5, i6, i7, o0, o1, o2, o3);
  OUT(0, o0);
  OUT(1, o1);
  OUT(2, o2);
  OUT(3, o3);
}

static void hm_BUTTERFLY_4_ub HDR {
  UNUSED_ARGS;
  v16u8 i0 = (v16u8)IN(0), i1 = (v16u8)IN(1), i2 = (v16u8)IN(2), i3 = (v16u8)IN(3), o0, o1, o2, o3;
  BUTTERFLY_4(i0, i1, i2, i3, o0, o1, o2, o3);
  OUT(0, o0);
  OUT(1, o1);
  OUT(2, o2);
  OUT(3, o3);
}

static void hm_ADD2_sd HDR {
  UNUSED_ARGS;
  v2i64 a = (v2i64)IN(0), b = (v2i64)IN(1), c = (v2i64)IN(2), e = (v2i64)IN(3), o0, o1;
  ADD2(a, b, c, e, o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_ADD4_sd HDR {
  UNUSED_ARGS;
  v2i64 i0 = (v2i64)IN(0), i1 = (v2i64)IN(1), i2 = (v2i64)IN(2), i3 = (v2i64)IN(3), i4 = (v2i64)IN(4), i5 = (v2i64)IN(5), i6 = (v2i64)IN(6), i7 = (v2i64)IN(7), o0, o1, o2, o3;
  ADD4(i0, i1, i2, i3, i4, i5, i6, i7, o0, o1, o2, o3);
  OUT(0, o0);
  OUT(1, o1);
  OUT(2, o2);
  OUT(3, o3);
}

static void hm_SUB2_sd HDR {
  UNUSED_ARGS;
  v2i64 a = (v2i64)IN(0), b = (v2i64)IN(1), c = (v2i64)IN(2), e = (v2i64)IN(3), o0, o1;
  SUB2(a, b, c, e, o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_SUB3_sd HDR {
  UNUSED_ARGS;
  v2i64 i0 = (v2i64)IN(0), i1 = (v2i64)IN(1), i2 = (v2i64)IN(2), i3 = (v2i64)IN(3), i4 = (v2i64)IN(4), i5 = (v2i64)IN(5), o0, o1, o2;
  SUB3(i0, i1, i2, i3, i4, i5, o0, o1, o2);
  OUT(0, o0);
  OUT(1, o1);
  OUT(2, o2);
}

static void hm_SUB4_sd HDR {
  UNUSED_ARGS;
  v2i64 i0 = (v2i64)IN(0), i1 = (v2i64)IN(1), i2 = (v2i64)IN(2), i3 = (v2i64)IN(3), i4 = (v2i64)IN(4), i5 = (v2i64)IN(5), i6 = (v2i64)IN(6), i7 = (v2i64)IN(7), o0, o1, o2, o3;
  SUB4(i0, i1, i2, i3, i4, i5, i6, i7, o0, o1, o2, o3);
  OUT(0, o0);
  OUT(1, o1);
  OUT(2, o2);
  OUT(3, o3);
}

static void hm_ADDSUB2_sd HDR {
  UNUSED_ARGS;
  v2i64 a = (v2i64)IN(0), b = (v2i64)IN(1), o0, o1;
  ADDSUB2(a, b, o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_MUL2_sd HDR {
  UNUSED_ARGS;
  v2i64 a = (v2i64)IN(0), b = (v2i64)IN(1), c = (v2i64)IN(2), e = (v2i64)IN(3), o0, o1;
  MUL2(a, b, c, e, o0, o1);
  OUT(0, o0);
  OUT(1, o1);
}

static void hm_MUL4_sd HDR {
  UNUSED_ARGS;
  v2i64 i0 = (v2i64)IN(0), i1 = (v2i64)IN(1), i2 = (v2i64)IN(2), i3 = (v2i64)IN(3), i4 = (v2i64)IN(4), i5 = (v2i64)IN(5), i6 = (v2i64)IN(6), i7 = (v2i64)IN(7), o0, o1, o2, o3;
  MUL4(i0, i1, i2, i3, i4, i5, i6, i7, o0, o1, o2, o3);
  OUT(0, o0);
  OUT(1, o1);
  OUT(2, o2);
  OUT(3, o3);
}

static void hm_BUTTERFLY_4_sd HDR {
  UNUSED_ARGS;
  v2i64 i0 = (v2i64)IN(0), i1 = (v2i64)IN(1), i2 = (v2i64)IN(2), i3 = (v2i64)IN(3), o0, o1, o2, o3;
  BUTTERFLY_4(i0, i1, i2, i3, o0, o1, o2, o3);
  OUT(0, o0);
  OUT(1, o1);
  OUT(2, o2);
  OUT(3, o3);
}

static void register_macro_handlers(void) {
  mips_register("msa/m_ILVEV_B2_UB", hm_ILVEV_B2_UB);
  mips_register("msa/m_ILVEV_B2_SB", hm_ILVEV_B2_SB);
  mips_register("msa/m_ILVEV_B2_UH", hm_ILVEV_B2_UH);
  mips_register("msa/m_ILVEV_B2_SH", hm_ILVEV_B2_SH);
  mips_register("msa/m_ILVEV_B2_SD", hm_ILVEV_B2_SD);
  mips_register("msa/m_ILVOD_B2_UB", hm_ILVOD_B2_UB);
  mips_register("msa/m_ILVOD_B2_SB", hm_ILVOD_B2_SB);
  mips_register("msa/m_ILVOD_B2_UH", hm_ILVOD_B2_UH);
  mips_register("msa/m_ILVOD_B2_SH", hm_ILVOD_B2_SH);
  mips_register("msa/m_ILVOD_B2_SD", hm_ILVOD_B2_SD);
  mips_register("msa/m_ILVEV_H2_UB", hm_ILVEV_H2_UB);
  mips_register("msa/m_ILVEV_H2_UH", hm_ILVEV_H2_UH);
  mips_register("msa/m_ILVEV_H2_SH", hm_ILVEV_H2_SH);
  mips_register("msa/m_ILVEV_H2_SW", hm_ILVEV_H2_SW);
  mips_register("msa/m_ILVOD_H2_UB", hm_ILVOD_H2_UB);
  mips_register("msa/m_ILVOD_H2_UH", hm_ILVOD_H2_UH);
  mips_register("msa/m_ILVOD_H2_SH", hm_ILVOD_H2_SH);
  mips_register("msa/m_ILVOD_H2_SW", hm_ILVOD_H2_SW);
  mips_register("msa/m_ILVEV_W2_UB", hm_ILVEV_W2_UB);
  mips_register("msa/m_ILVEV_W2_SB", hm_ILVEV_W2_SB);
  mips_register("msa/m_ILVEV_W2_UH", hm_ILVEV_W2_UH);
  mips_register("msa/m_ILVEV_W2_SD", hm_ILVEV_W2_SD);
  mips_register("msa/m_ILVEVOD_W2_UB", hm_ILVEVOD_W2_UB);
  mips_register("msa/m_ILVEVOD_W2_UH", hm_ILVEVOD_W2_UH);
  mips_register("msa/m_ILVEVOD_W2_SH", hm_ILVEVOD_W2_SH);
  mips_register("msa/m_ILVEVOD_W2_SW", hm_ILVEVOD_W2_SW);
  mips_register("msa/m_ILVEVOD_H2_UB", hm_ILVEVOD_H2_UB);
  mips_register("msa/m_ILVEVOD_H2_UH", hm_ILVEVOD_H2_UH);
  mips_register("msa/m_ILVEVOD_H2_SH", hm_ILVEVOD_H2_SH);
  mips_register("msa/m_ILVEVOD_H2_SW", hm_ILVEVOD_H2_SW);
  mips_register("msa/m_ILVEV_D2_UB", hm_ILVEV_D2_UB);
  mips_register("msa/m_ILVEV_D2_SB", hm_ILVEV_D2_SB);
  mips_register("msa/m_ILVEV_D2_SW", hm_ILVEV_D2_SW);
  mips_register("msa/m_ILVEV_D2_SD", hm_ILVEV_D2_SD);
  mips_register("msa/m_ILVL_B2_UB", hm_ILVL_B2_UB);
  mips_register("msa/m_ILVL_B2_SB", hm_ILVL_B2_SB);
  mips_register("msa/m_ILVL_B2_UH", hm_ILVL_B2_UH);
  mips_register("msa/m_ILVL_B2_SH", hm_ILVL_B2_SH);
  mips_register("msa/m_ILVL_B2_SW", hm_ILVL_B2_SW);
  mips_register("msa/m_ILVR_B2_UB", hm_ILVR_B2_UB);
  mips_register("msa/m_ILVR_B2_SB", hm_ILVR_B2_SB);
  mips_register("msa/m_ILVR_B2_UH", hm_ILVR_B2_UH);
  mips_register("msa/m_ILVR_B2_SH", hm_ILVR_B2_SH);
  mips_register("msa/m_ILVR_B2_SW", hm_ILVR_B2_SW);
  mips_register("msa/m_ILVR_H2_UB", hm_ILVR_H2_UB);
  mips_register("msa/m_ILVR_H2_SH", hm_ILVR_H2_SH);
  mips_register("msa/m_ILVR_H2_SW", hm_ILVR_H2_SW);
  mips_register("msa/m_ILVR_D2_UB", hm_ILVR_D2_UB);
  mips_register("msa/m_ILVR_D2_SB", hm_ILVR_D2_SB);
  mips_register("msa/m_ILVR_D2_SH", hm_ILVR_D2_SH);
  mips_register("msa/m_PCKEV_B2_SB", hm_PCKEV_B2_SB);
  mips_register("msa/m_PCKEV_B2_UB", hm_PCKEV_B2_UB);
  mips_register("msa/m_PCKEV_B2_SH", hm_PCKEV_B2_SH);
  mips_register("msa/m_PCKEV_B2_SW", hm_PCKEV_B2_SW);
  mips_register("msa/m_PCKEV_H2_UH", hm_PCKEV_H2_UH);
  mips_register("msa/m_PCKEV_H2_SH", hm_PCKEV_H2_SH);
  mips_register("msa/m_PCKEV_H2_SW", hm_PCKEV_H2_SW);
  mips_register("msa/m_PCKEV_H2_UW", hm_PCKEV_H2_UW);
  mips_register("msa/m_PCKEV_W2_UH", hm_PCKEV_W2_UH);
  mips_register("msa/m_PCKEV_W2_SH", hm_PCKEV_W2_SH);
  mips_register("msa/m_PCKEV_W2_SW", hm_PCKEV_W2_SW);
  mips_register("msa/m_PCKEV_W2_UW", hm_PCKEV_W2_UW);
  mips_register("msa/m_PCKOD_H2_UH", hm_PCKOD_H2_UH);
  mips_register("msa/m_PCKOD_H2_SH", hm_PCKOD_H2_SH);
  mips_register("msa/m_PCKOD_H2_SW", hm_PCKOD_H2_SW);
  mips_register("msa/m_PCKOD_H2_UW", hm_PCKOD_H2_UW);
  mips_register("msa/m_ILVR_B4_UB", hm_ILVR_B4_UB);
  mips_register("msa/m_ILVR_B4_SB", hm_ILVR_B4_SB);
  mips_register("msa/m_ILVR_B4_UH", hm_ILVR_B4_UH);
  mips_register("msa/m_ILVR_B4_SH", hm_ILVR_B4_SH);
  mips_register("msa/m_ILVR_B4_SW", hm_ILVR_B4_SW);
  mips_register("msa/m_ILVR_H4_UB", hm_ILVR_H4_UB);
  mips_register("msa/m_ILVR_H4_SH", hm_ILVR_H4_SH);
  mips_register("msa/m_ILVR_H4_SW", hm_ILVR_H4_SW);
  mips_register("msa/m_ILVR_D4_SB", hm_ILVR_D4_SB);
  mips_register("msa/m_ILVR_D4_UB", hm_ILVR_D4_UB);
  mips_register("msa/m_PCKEV_B4_SB", hm_PCKEV_B4_SB);
  mips_register("msa/m_PCKEV_B4_UB", hm_PCKEV_B4_UB);
  mips_register("msa/m_PCKEV_B4_SH", hm_PCKEV_B4_SH);
  mips_register("msa/m_PCKEV_B4_SW", hm_PCKEV_B4_SW);
  mips_register("msa/m_ILVRL_B2_UB", hm_ILVRL_B2_UB);
  mips_register("msa/m_ILVRL_B2_SB", hm_ILVRL_B2_SB);
  mips_register("msa/m_ILVRL_B2_UH", hm_ILVRL_B2_UH);
  mips_register("msa/m_ILVRL_B2_SH", hm_ILVRL_B2_SH);
  mips_register("msa/m_ILVRL_B2_SW", hm_ILVRL_B2_SW);
  mips_register("msa/m_ILVRL_H2_UB", hm_ILVRL_H2_UB);
  mips_register("msa/m_ILVRL_H2_SB", hm_ILVRL_H2_SB);
  mips_register("msa/m_ILVRL_H2_SH", hm_ILVRL_H2_SH);
  mips_register("msa/m_ILVRL_H2_SW", hm_ILVRL_H2_SW);
  mips_register("msa/m_ILVRL_H2_UW", hm_ILVRL_H2_UW);
  mips_register("msa/m_ILVRL_W2_UB", hm_ILVRL_W2_UB);
  mips_register("msa/m_ILVRL_W2_SH", hm_ILVRL_W2_SH);
  mips_register("msa/m_ILVRL_W2_SW", hm_ILVRL_W2_SW);
  mips_register("msa/m_ILVRL_W2_UW", hm_ILVRL_W2_UW);
  mips_register("msa/m_VSHF_B2_UB", hm_VSHF_B2_UB);
  mips_register("msa/m_VSHF_B2_SB", hm_VSHF_B2_SB);
  mips_register("msa/m_VSHF_B2_UH", hm_VSHF_B2_UH);
  mips_register("msa/m_VSHF_B2_SH", hm_VSHF_B2_SH);
  mips_register("msa/m_VSHF_H2_UH", hm_VSHF_H2_UH);
  mips_register("msa/m_VSHF_H2_SH", hm_VSHF_H2_SH);
  mips_register("msa/m_VSHF_UB", hm_VSHF_UB);
  mips_register("msa/m_VSHF_SB", hm_VSHF_SB);
  mips_register("msa/m_VSHF_UH", hm_VSHF_UH);
  mips_register("msa/m_VSHF_SH", hm_VSHF_SH);
  mips_register("msa/m_SLDI_UB", hm_SLDI_UB);
  mips_register("msa/m_SLDI_SB", hm_SLDI_SB);
  mips_register("msa/m_SLDI_SH", hm_SLDI_SH);
  mips_register("msa/m_ADDVI_H", hm_ADDVI_H);
  mips_register("msa/m_ADDVI_W", hm_ADDVI_W);
  mips_register("msa/m_SRAI_B", hm_SRAI_B);
  mips_register("msa/m_SRAI_H", hm_SRAI_H);
  mips_register("msa/m_SRAI_W", hm_SRAI_W);
  mips_register("msa/m_SRLI_B", hm_SRLI_B);
  mips_register("msa/m_SLLI_H", hm_SLLI_H);
  mips_register("msa/m_SLLI_B", hm_SLLI_B);
  mips_register("msa/m_ANDI_B", hm_ANDI_B);
  mips_register("msa/m_ORI_B", hm_ORI_B);
  mips_register("msa/m_SRAI_W2_SW", hm_SRAI_W2_SW);
  mips_register("msa/m_SRAI_W2_UW", hm_SRAI_W2_UW);
  mips_register("msa/m_SRAI_H2_SH", hm_SRAI_H2_SH);
  mips_register("msa/m_SRAI_H2_UH", hm_SRAI_H2_UH);
  mips_register("msa/m_SRARI_W2_SW", hm_SRARI_W2_SW);
  mips_register("msa/m_SRAI_W4_SW", hm_SRAI_W4_SW);
  mips_register("msa/m_SRAI_W4_UW", hm_SRAI_W4_UW);
  mips_register("msa/m_SRARI_W4_SH", hm_SRARI_W4_SH);
  mips_register("msa/m_SRARI_W4_UW", hm_SRARI_W4_UW);
  mips_register("msa/m_SRARI_W4_SW", hm_SRARI_W4_SW);
  mips_register("msa/m_SRAR_D2_SW", hm_SRAR_D2_SW);
  mips_register("msa/m_SRAR_D2_SD", hm_SRAR_D2_SD);
  mips_register("msa/m_SRAR_D2_UD", hm_SRAR_D2_UD);
  mips_register("msa/m_SRAR_D4_SD", hm_SRAR_D4_SD);
  mips_register("msa/m_SRAR_D4_UD", hm_SRAR_D4_UD);
  mips_register("msa/m_ADDVI_H2_SH", hm_ADDVI_H2_SH);
  mips_register("msa/m_ADDVI_H2_UH", hm_ADDVI_H2_UH);
  mips_register("msa/m_ADDVI_W2_SW", hm_ADDVI_W2_SW);
  mips_register("msa/m_DOTP_SB2_SH", hm_DOTP_SB2_SH);
  mips_register("msa/m_DOTP_SH2_SW", hm_DOTP_SH2_SW);
  mips_register("msa/m_DOTP_UW2_UD", hm_DOTP_UW2_UD);
  mips_register("msa/m_DPADD_SH2_SW", hm_DPADD_SH2_SW);
  mips_register("msa/m_AVER_UB2_UB", hm_AVER_UB2_UB);
  mips_register("msa/m_CLIP_SH_0_255", hm_CLIP_SH_0_255);
  mips_register("msa/m_CLIP_UH_0_255", hm_CLIP_UH_0_255);
  mips_register("msa/m_CLIP_SW_0_255", hm_CLIP_SW_0_255);
  mips_register("msa/m_CLIP_SH2_0_255", hm_CLIP_SH2_0_255);
  mips_register("msa/m_CLIP_UH2_0_255", hm_CLIP_UH2_0_255);
  mips_register("msa/m_CLIP_SH4_0_255", hm_CLIP_SH4_0_255);
  mips_register("msa/m_CLIP_SW4_0_255", hm_CLIP_SW4_0_255);
  mips_register("msa/m_HADD_SW_S32", hm_HADD_SW_S32);
  mips_register("msa/m_HADD_SH_S32", hm_HADD_SH_S32);
  mips_register("msa/m_HADD_UH_U32", hm_HADD_UH_U32);
  mips_register("msa/m_HADD_SH2_SW", hm_HADD_SH2_SW);
  mips_register("msa/m_HADD_SH4_SW", hm_HADD_SH4_SW);
  mips_register("msa/m_HSUB_UB2_UH", hm_HSUB_UB2_UH);
  mips_register("msa/m_HSUB_UB2_SH", hm_HSUB_UB2_SH);
  mips_register("msa/m_HSUB_UB2_SW", hm_HSUB_UB2_SW);
  mips_register("msa/m_INSERT_W2_UB", hm_INSERT_W2_UB);
  mips_register("msa/m_INSERT_W2_SB", hm_INSERT_W2_SB);
  mips_register("msa/m_INSERT_W4_UB", hm_INSERT_W4_UB);
  mips_register("msa/m_INSERT_W4_SB", hm_INSERT_W4_SB);
  mips_register("msa/m_INSERT_W4_SW", hm_INSERT_W4_SW);
  mips_register("msa/m_INSERT_D2_UB", hm_INSERT_D2_UB);
  mips_register("msa/m_INSERT_D2_SB", hm_INSERT_D2_SB);
  mips_register("msa/m_FILL_W2_SW", hm_FILL_W2_SW);
  mips_register("msa/m_UNPCK_R_SH_SW", hm_UNPCK_R_SH_SW);
  mips_register("msa/m_UNPCK_SH_SW", hm_UNPCK_SH_SW);
  mips_register("msa/m_TRANSPOSE4x4_SW_SW", hm_TRANSPOSE4x4_SW_SW);
  mips_register("msa/m_TRANSPOSE16x4_UB_UB", hm_TRANSPOSE16x4_UB_UB);
  mips_register("msa/m_TRANSPOSE16x8_UB_UB", hm_TRANSPOSE16x8_UB_UB);
  mips_register("msa/m_ADD2_sw", hm_ADD2_sw);
  mips_register("msa/m_ADD4_sw", hm_ADD4_sw);
  mips_register("msa/m_SUB2_sw", hm_SUB2_sw);
  mips_register("msa/m_SUB3_sw", hm_SUB3_sw);
  mips_register("msa/m_SUB4_sw", hm_SUB4_sw);
  mips_register("msa/m_ADDSUB2_sw", hm_ADDSUB2_sw);
  mips_register("msa/m_MUL2_sw", hm_MUL2_sw);
  mips_register("msa/m_MUL4_sw", hm_MUL4_sw);
  mips_register("msa/m_BUTTERFLY_4_sw", hm_BUTTERFLY_4_sw);
  mips_register("msa/m_ADD2_sh", hm_ADD2_sh);
  mips_register("msa/m_ADD4_sh", hm_ADD4_sh);
  mips_register("msa/m_SUB2_sh", hm_SUB2_sh);
  mips_register("msa/m_SUB3_sh", hm_SUB3_sh);
  mips_register("msa/m_SUB4_sh", hm_SUB4_sh);
  mips_register("msa/m_ADDSUB2_sh", hm_ADDSUB2_sh);
  mips_register("msa/m_MUL2_sh", hm_MUL2_sh);
  mips_register("msa/m_MUL4_sh", hm_MUL4_sh);
  mips_register("msa/m_BUTTERFLY_4_sh", hm_BUTTERFLY_4_sh);
  mips_register("msa/m_ADD2_ub", hm_ADD2_ub);
  mips_register("msa/m_ADD4_ub", hm_ADD4_ub);
  mips_register("msa/m_SUB2_ub", hm_SUB2_ub);
  mips_register("msa/m_SUB3_ub", hm_SUB3_ub);
  mips_register("msa/m_SUB4_ub", hm_SUB4_ub);
  mips_register("msa/m_ADDSUB2_ub", hm_ADDSUB2_ub);
  mips_register("msa/m_MUL2_ub", hm_MUL2_ub);
  mips_register("msa/m_MUL4_ub", hm_MUL4_ub);
  mips_register("msa/m_BUTTERFLY_4_ub", hm_BUTTERFLY_4_ub);
  mips_register("msa/m_ADD2_sd", hm_ADD2_sd);
  mips_register("msa/m_ADD4_sd", hm_ADD4_sd);
  mips_register("msa/m_SUB2_sd", hm_SUB2_sd);
  mips_register("msa/m_SUB3_sd", hm_SUB3_sd);
  mips_register("msa/m_SUB4_sd", hm_SUB4_sd);
  mips_register("msa/m_ADDSUB2_sd", hm_ADDSUB2_sd);
  mips_register("msa/m_MUL2_sd", hm_MUL2_sd);
  mips_register("msa/m_MUL4_sd", hm_MUL4_sd);
  mips_register("msa/m_BUTTERFLY_4_sd", hm_BUTTERFLY_4_sd);
}
// GENERATED-END

// Memory macros (LD_*, ST_*, LW, SW4, ST4x4_UB, ADDBLK_ST4x4_UB, ...): see the second half of this file.
// MEMORY-HANDLERS

void mips_reg_msa_core(void) {
  OPS(REG_OP2, REG_OP3, REG_OP1I, REG_OP2I, REG_FILL, REG_LDI, REG_COPY, REG_INSERT)
  register_macro_handlers();
}
#else
void mips_reg_msa_core(void) {}
#endif
