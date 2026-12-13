// Flat, byte-oriented facade over the ORIGINAL libwebp encoder.
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include "src/webp/encode.h"

// input_fmt: 0 RGBA, 1 BGRA, 2 RGB, 3 BGR
// params (index: field; -1 = keep libwebp default):
//  0 lossless 1 quality*100 2 method 3 image_hint 4 target_size 5 target_PSNR*100
//  6 segments 7 sns_strength 8 filter_strength 9 filter_sharpness 10 filter_type
// 11 autofilter 12 alpha_compression 13 alpha_filtering 14 alpha_quality 15 pass
// 16 preprocessing 17 partitions 18 partition_limit 19 emulate_jpeg_size
// 20 thread_level 21 low_memory 22 near_lossless 23 exact 24 use_delta_palette
// 25 use_sharp_yuv 26 qmin 27 qmax 28 use_argb_input(1 = import via ARGB path, 0 = YUV)
// Returns encoded size (0 on failure) and writes the bitstream to out (<= cap).
// *err = WebPEncodingError.
size_t facade_encode(const uint8_t* px, int w, int h, int stride, int input_fmt,
                     const int32_t* p, int np, uint8_t* out, size_t cap, int32_t* err) {
#define HAS(i) ((i) < np && p[i] != -1)
  WebPConfig c;
  WebPPicture pic;
  WebPMemoryWriter wr;
  *err = 0;
  if (!WebPConfigInit(&c)) { *err = -1; return 0; }
  if (HAS(0)) c.lossless = p[0];
  if (HAS(1)) c.quality = (float)p[1] / 100.f;
  if (HAS(2)) c.method = p[2];
  if (HAS(3)) c.image_hint = (WebPImageHint)p[3];
  if (HAS(4)) c.target_size = p[4];
  if (HAS(5)) c.target_PSNR = (float)p[5] / 100.f;
  if (HAS(6)) c.segments = p[6];
  if (HAS(7)) c.sns_strength = p[7];
  if (HAS(8)) c.filter_strength = p[8];
  if (HAS(9)) c.filter_sharpness = p[9];
  if (HAS(10)) c.filter_type = p[10];
  if (HAS(11)) c.autofilter = p[11];
  if (HAS(12)) c.alpha_compression = p[12];
  if (HAS(13)) c.alpha_filtering = p[13];
  if (HAS(14)) c.alpha_quality = p[14];
  if (HAS(15)) c.pass = p[15];
  if (HAS(16)) c.preprocessing = p[16];
  if (HAS(17)) c.partitions = p[17];
  if (HAS(18)) c.partition_limit = p[18];
  if (HAS(19)) c.emulate_jpeg_size = p[19];
  if (HAS(20)) c.thread_level = p[20];
  if (HAS(21)) c.low_memory = p[21];
  if (HAS(22)) c.near_lossless = p[22];
  if (HAS(23)) c.exact = p[23];
  if (HAS(24)) c.use_delta_palette = p[24];
  if (HAS(25)) c.use_sharp_yuv = p[25];
  if (HAS(26)) c.qmin = p[26];
  if (HAS(27)) c.qmax = p[27];
  if (!WebPValidateConfig(&c)) { *err = -2; return 0; }
  if (!WebPPictureInit(&pic)) { *err = -1; return 0; }
  pic.width = w; pic.height = h;
  pic.use_argb = (np > 28 && p[28] == 1) || c.lossless;
  int ok;
  switch (input_fmt) {
    case 0: ok = WebPPictureImportRGBA(&pic, px, stride); break;
    case 1: ok = WebPPictureImportBGRA(&pic, px, stride); break;
    case 2: ok = WebPPictureImportRGB(&pic, px, stride); break;
    default: ok = WebPPictureImportBGR(&pic, px, stride); break;
  }
  if (!ok) { *err = pic.error_code ? (int32_t)pic.error_code : -3; WebPPictureFree(&pic); return 0; }
  WebPMemoryWriterInit(&wr);
  pic.writer = WebPMemoryWrite;
  pic.custom_ptr = &wr;
  ok = WebPEncode(&c, &pic);
  size_t n = 0;
  if (!ok) *err = (int32_t)pic.error_code;
  else if (wr.size > cap) *err = -4;
  else { memcpy(out, wr.mem, wr.size); n = wr.size; }
  WebPMemoryWriterClear(&wr);
  WebPPictureFree(&pic);
  return n;
}

// Distortion between two RGBA pictures: type 0 PSNR 1 SSIM 2 LSIM; result[0..5] = B,G,R,A,All.
int facade_distortion(const uint8_t* a, const uint8_t* b, int w, int h, int type, float* res) {
  WebPPicture pa, pb;
  if (!WebPPictureInit(&pa) || !WebPPictureInit(&pb)) return 0;
  pa.width = pb.width = w; pa.height = pb.height = h; pa.use_argb = pb.use_argb = 1;
  int ok = WebPPictureImportRGBA(&pa, a, w * 4) && WebPPictureImportRGBA(&pb, b, w * 4) &&
           WebPPictureDistortion(&pa, &pb, type, res);
  WebPPictureFree(&pa); WebPPictureFree(&pb);
  return ok;
}
