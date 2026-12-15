# Builds upstream libwebp's own test suite (oracle/libwebp/tests) against the Rust port's C ABI (libwebp_rs.a)
# instead of the C libwebp, and registers the tests with the same names, environment and sharding as upstream's
# tests/CMakeLists.txt so `ctest` output of this build and of the control (upstream CMake on the C library) can be
# compared test by test.
#
# What is compiled here:
#   * the upstream test sources, unmodified, from oracle/libwebp/tests;
#   * the upstream imageio / examples helper libraries (C), unmodified, which only call the public API;
#   * port_shim/port_internals.cc: definitions of the few non-public libwebp symbols the shared test helpers
#     (test_utils.cc, file_utils.cc) reference, see that file;
#   * googletest, abseil, libyuv, libpng, libjpeg-turbo, libtiff, giflib from third_party/ (test-only).
#
# Usage (driven by cargo xtask run-upstream-tests):
#   cmake -S upstream-tests -B build -DUP=<oracle/libwebp> -DRS_LIB=<libwebp_rs.a> -DDEPS=<third_party/deps-install>
#         -DTEST_DATA=<dir> -DLIBYUV_SRC=<dir> -DWEBP_BINDIR=<dir with the CLI tools to test>
cmake_minimum_required(VERSION 3.20)
project(libwebp_rs_upstream_tests C CXX)

set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
if(NOT CMAKE_BUILD_TYPE)
  set(CMAKE_BUILD_TYPE Release)
endif()
set(THREADS_PREFER_PTHREAD_FLAG ON)
find_package(Threads REQUIRED)

foreach(v UP RS_LIB DEPS TEST_DATA LIBYUV_SRC WEBP_BINDIR)
  if(NOT DEFINED ${v})
    message(FATAL_ERROR "-D${v}=... is required")
  endif()
endforeach()
list(APPEND CMAKE_PREFIX_PATH ${DEPS})

# Generated config.h (what upstream's CMake writes for this host; SIMD macros are not needed by the public
# headers and the Rust library does its own CPU dispatch).
file(
  WRITE ${CMAKE_BINARY_DIR}/gen/src/webp/config.h
  "#define HAVE_BUILTIN_BSWAP16 1
#define HAVE_BUILTIN_BSWAP32 1
#define HAVE_BUILTIN_BSWAP64 1
#define HAVE_UNISTD_H 1
#define PACKAGE_VERSION \"1.6.0\"
#define VERSION \"1.6.0\"
#define WEBP_HAVE_GIF 1
#define WEBP_HAVE_JPEG 1
#define WEBP_HAVE_PNG 1
#define WEBP_HAVE_TIFF 1
#define WEBP_NEAR_LOSSLESS 1
#define WEBP_USE_THREAD 1
")
set(GEN ${CMAKE_BINARY_DIR}/gen)
add_definitions(-DHAVE_CONFIG_H)
include_directories(${UP} ${UP}/src ${GEN} ${GEN}/src)

find_package(absl REQUIRED)
find_package(GTest REQUIRED)
find_package(PNG REQUIRED)
find_package(JPEG REQUIRED)
find_package(TIFF REQUIRED)
find_library(GIF_LIB gif PATHS ${DEPS}/lib NO_DEFAULT_PATH REQUIRED)

# -- libyuv (test_sharpyuv) -------------------------------------------------------------------------------------
set(LIBYUV_DISABLE_JPEG ON CACHE BOOL "" FORCE)
add_subdirectory(${LIBYUV_SRC} ${CMAKE_BINARY_DIR}/libyuv EXCLUDE_FROM_ALL)
target_include_directories(yuv INTERFACE ${LIBYUV_SRC}/include)

# -- The port, as every upstream library name ------------------------------------------------------------------
add_library(webp_rs STATIC IMPORTED)
set_target_properties(webp_rs PROPERTIES IMPORTED_LOCATION ${RS_LIB})
target_link_libraries(webp_rs INTERFACE Threads::Threads ${CMAKE_DL_LIBS} m)
foreach(n webp webpdecode webpdspdecode webpdsp webpencode webputils webputilsdecode webpdemux libwebpmux sharpyuv)
  add_library(${n} INTERFACE)
  target_link_libraries(${n} INTERFACE webp_rs)
endforeach()

# -- Upstream's helper libraries (C), compiled unmodified ------------------------------------------------------
add_library(imageioutil STATIC ${UP}/imageio/imageio_util.c)
add_library(exampleutil STATIC ${UP}/examples/example_util.c)
target_link_libraries(exampleutil PUBLIC imageioutil webp)
target_link_libraries(imageioutil PUBLIC webp)
add_library(
  imagedec STATIC
  ${UP}/imageio/image_dec.c ${UP}/imageio/jpegdec.c ${UP}/imageio/metadata.c ${UP}/imageio/pngdec.c
  ${UP}/imageio/pnmdec.c ${UP}/imageio/tiffdec.c ${UP}/imageio/webpdec.c)
target_link_libraries(imagedec PUBLIC imageioutil webpdemux webp PNG::PNG JPEG::JPEG TIFF::TIFF)
add_library(imageenc STATIC ${UP}/imageio/image_enc.c)
target_link_libraries(imageenc PUBLIC imageioutil webp PNG::PNG JPEG::JPEG TIFF::TIFF)
add_library(anim_util STATIC ${UP}/examples/anim_util.c ${UP}/examples/gifdec.c)
target_link_libraries(anim_util PUBLIC exampleutil imagedec imageioutil webpdemux webp ${GIF_LIB})

# -- Shared test helpers ---------------------------------------------------------------------------------------
add_library(port_shim STATIC port_shim/port_internals.cc)
target_link_libraries(port_shim PUBLIC webp)

set(WEBP_TEST_ENV
    "WEBP_BINDIR=${WEBP_BINDIR}" "TEST_ROOT_DIR=${UP}" "TEST_DATA_DIR=${TEST_DATA}"
    "TEST_DATA_LOSSLESS_DIR=${TEST_DATA}" "WEBP_HAVE_JPEG=1" "WEBP_HAVE_PNG=1" "WEBP_HAVE_TIFF=1")

add_library(file_utils STATIC ${UP}/tests/file_utils.cc)
target_compile_definitions(
  file_utils PRIVATE WEBP_ROOT_DIR="${UP}" WEBP_TEST_DATA_DIR="${TEST_DATA}"
                     WEBP_TEST_DATA_LOSSLESS_DIR="${TEST_DATA}")
target_link_libraries(file_utils PUBLIC imagedec imageenc port_shim webp absl::check absl::strings)

add_library(test_utils STATIC ${UP}/tests/test_utils.cc)
target_link_libraries(
  test_utils
  PUBLIC file_utils imageenc port_shim webp absl::check absl::crc32c absl::log absl::random_random
         absl::str_format absl::strings)

# -- Test registration: same names / environment / sharding as upstream's tests/CMakeLists.txt -----------------
file(WRITE ${CMAKE_BINARY_DIR}/port-test-status.tsv "")
function(port_record NAME STATUS WHY)
  file(APPEND ${CMAKE_BINARY_DIR}/port-test-status.tsv "${NAME}\t${STATUS}\t${WHY}\n")
endfunction()

# Tests that cannot be built against the C ABI of the port (they need libwebp internals), with the reason.
# They are covered by Rust ports instead (crates/webp/tests/upstream_*.rs); see upstream-tests/README.md.
set(PORT_UNSUPPORTED "" CACHE STRING "name=reason;name=reason;... (added to the built-in list below)")
# Built-in list. "ported" = replaced by a Rust test of the same assertions in crates/webp/tests/.
list(
  APPEND PORT_UNSUPPORTED
  "bit_test=C program using internal bit_writer_utils.h, ported: crates/webp/tests/upstream_bit_test.rs"
  "dsp_test=C program using internal DSP function pointers, ported: crates/webp/tests/upstream_dsp_test.rs"
  "test_huffman=internal huffman_utils.h, ported: crates/webp/tests/upstream_huffman.rs"
  "test_lossless_transforms=internal VP8LInverseTransform, ported: crates/webp/tests/upstream_dsp_misc.rs"
  "test_lossless_enc_dsp=internal VP8LAddVector*, ported: crates/webp/tests/upstream_dsp_misc.rs"
  "test_filters=internal WebPFilters/Unfilters, QuantizeLevels, ported: crates/webp/tests/upstream_dsp_misc.rs"
  "test_bits=internal bit reader/writer/utils, NOT ported"
  "test_vp8=internal VP8 decoder object (VP8New/VP8GetHeaders...), NOT ported"
  "test_rescaling=internal WebPRescaler/dsp function pointers, NOT ported"
  "test_rescaler_speed=internal WebPRescaler benchmark, NOT ported"
  "test_dsp_speed=internal DSP function-pointer consistency/benchmark  NOT ported (the C-vs-Rust DSP differential tests in crates/webp-difftest cover the same functions)"
  "test_thread=tests the C WebPWorker implementation (thread_utils.h), NOT ported"
  "test_worker_interface=tests the C WebPWorker implementation (thread_utils.h), NOT ported"
  "test_lossless_malloc=compiles the C decoder sources with WEBP_MAX_ALLOCABLE_MEMORY (oracle-only), NOT ported"
  "test_extras_api=needs the C extras library (internal sources), NOT ported")
# Tests that build against the port but contain a few TESTs that use internal symbols: those are removed with a
# gtest filter (and the link ignores their unresolved references); each is replaced by a Rust test.
set(PORT_GTEST_EXCLUDE
    "test_mux=MuxDemuxApi.RiffSizeAdditionBounds:MuxDemuxApi.ChunkListRiffSizeBounds:MuxDemuxApi.ImageRiffSizeBounds:MuxDemuxApi.ImageListRiffSizeBounds:MuxDemuxApi.CrossListRiffSizeBounds:MuxDemuxApi.RiffSizeIncludesHeaderAndPadding:MuxDemuxApi.SynthesizedBitstreamRiffSizeBounds:MuxDemuxApi.AssembleMultipleChunksAndFrames"
    "test_lossless=WebPLossless.TestAPIError:WebPLossless.TestBadHeaders:WebPLossless.TestGoodImageInfo")
function(port_unsupported NAME OUT)
  set(${OUT} "" PARENT_SCOPE)
  foreach(e ${PORT_UNSUPPORTED})
    string(REGEX MATCH "^([^=]*)=(.*)$" _m "${e}")
    if("${CMAKE_MATCH_1}" STREQUAL "${NAME}")
      set(${OUT} "${CMAKE_MATCH_2}" PARENT_SCOPE)
    endif()
  endforeach()
endfunction()

function(port_gtest_exclude NAME OUT)
  set(${OUT} "" PARENT_SCOPE)
  foreach(e ${PORT_GTEST_EXCLUDE})
    string(REGEX MATCH "^([^=]*)=(.*)$" _m "${e}")
    if("${CMAKE_MATCH_1}" STREQUAL "${NAME}")
      set(${OUT} "${CMAKE_MATCH_2}" PARENT_SCOPE)
    endif()
  endforeach()
endfunction()

function(add_webp_cc_test TEST_NAME)
  cmake_parse_arguments(ARG "" "SHARD_COUNT" "" ${ARGN})
  port_unsupported(${TEST_NAME} why)
  if(why)
    port_record(${TEST_NAME} UNSUPPORTED "${why}")
    return()
  endif()
  add_executable(${TEST_NAME} ${UP}/tests/${TEST_NAME}.cc)
  target_link_libraries(
    ${TEST_NAME} PRIVATE test_utils webp webpdecode webpdsp webpencode webputils GTest::gtest
                         ${ARG_UNPARSED_ARGUMENTS})
  set(_cmd ${TEST_NAME})
  port_gtest_exclude(${TEST_NAME} _excl)
  if(_excl)
    set(_cmd ${TEST_NAME} "--gtest_filter=-${_excl}")
    target_link_options(${TEST_NAME} PRIVATE -Wl,--unresolved-symbols=ignore-in-object-files)
  endif()
  if(ARG_SHARD_COUNT AND ARG_SHARD_COUNT GREATER 1)
    math(EXPR _last_shard "${ARG_SHARD_COUNT} - 1")
    foreach(_shard RANGE 0 ${_last_shard})
      set(_shard_name "${TEST_NAME}_shard_${_shard}")
      add_test(NAME ${_shard_name} COMMAND ${_cmd})
      set(_shard_env ${WEBP_TEST_ENV} "GTEST_TOTAL_SHARDS=${ARG_SHARD_COUNT}" "GTEST_SHARD_INDEX=${_shard}")
      set_tests_properties(${_shard_name} PROPERTIES ENVIRONMENT "${_shard_env}")
    endforeach()
  else()
    add_test(NAME ${TEST_NAME} COMMAND ${_cmd})
    set_tests_properties(${TEST_NAME} PROPERTIES ENVIRONMENT "${WEBP_TEST_ENV}")
  endif()
  if(_excl)
    port_record(${TEST_NAME} BUILT "with internal-symbol TESTs excluded: ${_excl}")
  else()
    port_record(${TEST_NAME} BUILT "")
  endif()
endfunction()

function(add_webp_gtest TEST_NAME)
  add_webp_cc_test(${TEST_NAME} GTest::gtest_main ${ARGN})
endfunction()

function(add_webp_sh_test TEST_NAME)
  cmake_parse_arguments(ARG "" "SHARD_COUNT" "" ${ARGN})
  if(ARG_SHARD_COUNT AND ARG_SHARD_COUNT GREATER 1)
    math(EXPR _last_shard "${ARG_SHARD_COUNT} - 1")
    foreach(_shard RANGE 0 ${_last_shard})
      set(_shard_name "${TEST_NAME}_shard_${_shard}")
      add_test(NAME ${_shard_name} COMMAND bash ${UP}/tests/${TEST_NAME}.sh)
      set(_shard_env ${WEBP_TEST_ENV} "TEST_TOTAL_SHARDS=${ARG_SHARD_COUNT}" "TEST_SHARD_INDEX=${_shard}")
      set_tests_properties(${_shard_name} PROPERTIES ENVIRONMENT "${_shard_env}")
    endforeach()
  else()
    add_test(NAME ${TEST_NAME} COMMAND bash ${UP}/tests/${TEST_NAME}.sh)
    set_tests_properties(${TEST_NAME} PROPERTIES ENVIRONMENT "${WEBP_TEST_ENV}")
  endif()
  port_record(${TEST_NAME} BUILT "")
endfunction()

# multi_instance_enc / multi_instance_dec (tests/multi_instance.cc includes examples/cwebp.c / dwebp.c and runs
# them on N threads; the shell tests test_multi_instance_* call them as ${WEBP_BINDIR}/tests/multi_instance_*).
file(MAKE_DIRECTORY ${WEBP_BINDIR}/tests)
add_executable(multi_instance_enc ${UP}/tests/multi_instance.cc)
target_compile_definitions(multi_instance_enc PRIVATE BUILD_ENC)
target_link_libraries(multi_instance_enc PRIVATE exampleutil imagedec port_shim webp absl::check absl::flags absl::flags_parse)
set_target_properties(multi_instance_enc PROPERTIES RUNTIME_OUTPUT_DIRECTORY ${WEBP_BINDIR}/tests)
add_executable(multi_instance_dec ${UP}/tests/multi_instance.cc)
target_compile_definitions(multi_instance_dec PRIVATE BUILD_DEC)
target_link_libraries(multi_instance_dec PRIVATE exampleutil imagedec imageenc port_shim webp absl::check absl::flags absl::flags_parse)
set_target_properties(multi_instance_dec PROPERTIES RUNTIME_OUTPUT_DIRECTORY ${WEBP_BINDIR}/tests)

enable_testing()

# The list below mirrors the order and arguments of oracle/libwebp/tests/CMakeLists.txt.
add_webp_cc_test(test_anim_dec_speed webpdemux absl::flags absl::flags_parse absl::time)
add_webp_cc_test(test_rescaler_speed absl::flags absl::flags_parse absl::time)
add_webp_cc_test(test_rgb_yuv_speed imagedec absl::flags absl::flags_parse absl::time)

add_webp_gtest(test_adv_dec absl::flags SHARD_COUNT 4)
add_webp_gtest(test_alpha_dithering absl::cleanup)
add_webp_gtest(test_bits absl::flags absl::time)
add_webp_gtest(test_dec_api)
add_webp_gtest(test_dec_sse2 absl::flags)
add_webp_gtest(test_decode_stride)
add_webp_gtest(test_demux webpdemux absl::cleanup)
add_webp_gtest(test_dsp_speed absl::flags absl::time SHARD_COUNT 32)
add_webp_gtest(test_enc imagedec absl::flags absl::str_format)
add_webp_gtest(test_enc_all imagedec absl::flags absl::str_format SHARD_COUNT 4)
add_webp_gtest(test_enc_api imagedec)
add_webp_gtest(test_file_utils imagedec absl::str_format)
add_webp_gtest(test_filters absl::flags absl::time)
add_webp_gtest(test_huffman)
add_webp_gtest(test_idec absl::flags SHARD_COUNT 4)
add_webp_gtest(test_imagedec_api imagedec imageioutil absl::str_format)
add_webp_gtest(test_jpegdec imagedec)
add_webp_gtest(test_lossless absl::flags)
add_webp_gtest(test_lossless_cruncher imagedec SHARD_COUNT 5)
add_webp_gtest(test_lossless_enc_dec imagedec)
add_webp_gtest(test_lossless_enc_dsp)
add_webp_gtest(test_lossless_transforms)
add_webp_gtest(test_near_lossless_enc_dec imagedec SHARD_COUNT 4)
add_webp_gtest(test_lossless_alpha_cleanup imagedec)
add_webp_gtest(test_pngdec imagedec imageioutil)
add_webp_gtest(test_progress_hook imagedec)
add_webp_gtest(test_rescaling imagedec absl::flags absl::str_format SHARD_COUNT 5)
add_webp_gtest(test_sharpyuv sharpyuv yuv absl::str_format)
add_webp_gtest(test_stdin exampleutil)
add_webp_gtest(test_thread absl::cleanup absl::synchronization)
add_webp_gtest(test_tiffdec imagedec)
add_webp_gtest(test_vp8 absl::flags)
add_webp_gtest(test_worker_interface absl::synchronization)
add_webp_gtest(test_extras_api extras sharpyuv absl::flat_hash_set)
add_webp_gtest(test_animcarryover imagedec libwebpmux webpdemux)
add_webp_gtest(test_mux webpdemux)
add_webp_gtest(test_animencoder webpdemux)
add_webp_gtest(test_animdecoder anim_util webpdemux)

# Not built at all against the port (see PORT_UNSUPPORTED): record them so the status table is complete.
foreach(_n bit_test dsp_test test_lossless_malloc)
  port_unsupported(${_n} _why)
  port_record(${_n} UNSUPPORTED "${_why}")
endforeach()

# Shell tests (run against $WEBP_BINDIR, which holds the Rust CLI tools for the port).
add_webp_sh_test(test_alpha)
add_webp_sh_test(test_encode_all SHARD_COUNT 7)
add_webp_sh_test(test_encode_webp)
add_webp_sh_test(test_multi_instance_encode SHARD_COUNT 7)
add_webp_sh_test(test_pnmdec SHARD_COUNT 5)
add_webp_sh_test(test_sse2)
add_webp_sh_test(test_encode_jpg)
add_webp_sh_test(test_encode_png)
add_webp_sh_test(test_encode_tiff)
add_webp_sh_test(test_decode_lossless)
add_webp_sh_test(test_decode_webp)
add_webp_sh_test(test_multi_instance_decode)
add_webp_sh_test(test_cruncher SHARD_COUNT 8)
add_webp_sh_test(test_encode SHARD_COUNT 16)
add_webp_sh_test(test_encode_near_lossless SHARD_COUNT 5)
add_webp_sh_test(test_extras)
add_webp_sh_test(test_decode_output_modes SHARD_COUNT 6)
add_webp_sh_test(test_webpinfo SHARD_COUNT 10)
add_webp_sh_test(test_webpmux)
add_webp_sh_test(test_img2webp)
add_webp_sh_test(test_anim_dump)
add_webp_sh_test(test_anim_diff)
add_webp_sh_test(test_gif2webp_options)
add_webp_sh_test(test_unicode)
