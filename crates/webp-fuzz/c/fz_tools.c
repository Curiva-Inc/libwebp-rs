// Reference side for webp_info_fuzzer and anim_util_fuzzer: upstream's examples/webpinfo.c is included
// unmodified (main renamed, as upstream's own fuzzer does) and examples/anim_util.c is compiled separately
// (WEBP_HAVE_GIF off: GIF input is rejected by the C side).
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

typedef struct FzObs FzObs;

#define main exec_main
#include "examples/webpinfo.c"
#undef main

#include "examples/anim_util.h"

#include "webp/mux_types.h"

// Defined in fz_ref.c through the P() helper; re-exported with a stable name for this file.
void fz_obs_push(FzObs* o, int64_t v);
void fz_obs_push_bytes(FzObs* o, const uint8_t* d, size_t n);

void fz_c_webpinfo(const uint8_t* d, size_t n, FzObs* o) {
  WebPInfo info;
  WebPData wd;
  WebPInfoStatus st;
  int i;
  WebPInfoInit(&info);
  info.quiet = 1;
  info.show_summary = 0;
  info.show_diagnosis = 0;
  info.parse_bitstream = 1;
  wd.bytes = d;
  wd.size = n;
  st = AnalyzeWebP(&info, &wd);
  fz_obs_push(o, st);
  fz_obs_push(o, info.canvas_width);
  fz_obs_push(o, info.canvas_height);
  fz_obs_push(o, info.loop_count);
  fz_obs_push(o, info.num_frames);
  for (i = 0; i < CHUNK_TYPES; ++i) fz_obs_push(o, info.chunk_counts[i]);
  for (i = 0; i < 3; ++i) fz_obs_push(o, info.anmf_subchunk_counts[i]);
  fz_obs_push(o, info.bgcolor);
  fz_obs_push(o, info.feature_flags);
  fz_obs_push(o, info.has_alpha);
  fz_obs_push(o, info.frame_width);
  fz_obs_push(o, info.frame_height);
  fz_obs_push(o, (int64_t)info.anim_frame_data_size);
  fz_obs_push(o, info.num_warnings);
}

void fz_c_anim_util(const uint8_t* d, size_t n, FzObs* o) {
  AnimatedImage image;
  uint32_t i;
  memset(&image, 0, sizeof(image));
  if (!ReadAnimatedImageFromMemory("random_file", d, n, &image, 0, NULL)) {
    fz_obs_push(o, 0);
    return;
  }
  fz_obs_push(o, 1);
  fz_obs_push(o, image.format);
  fz_obs_push(o, image.canvas_width);
  fz_obs_push(o, image.canvas_height);
  fz_obs_push(o, image.bgcolor);
  fz_obs_push(o, image.loop_count);
  fz_obs_push(o, image.num_frames);
  for (i = 0; i < image.num_frames; ++i) {
    fz_obs_push(o, image.frames[i].duration);
    fz_obs_push(o, image.frames[i].is_key_frame);
    fz_obs_push_bytes(o, image.frames[i].rgba, (size_t)image.canvas_width * 4 * image.canvas_height);
  }
  ClearAnimatedImage(&image);
}
