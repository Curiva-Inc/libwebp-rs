// Shims used by the real-corpus differential tests (crates/webp-difftest/tests/real_corpus_*.rs).
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include "src/webp/decode.h"
#include "src/webp/demux.h"

static int real_bpp_of(int mode) {
  switch (mode) {
    case MODE_RGB: case MODE_BGR: return 3;
    case MODE_RGBA: case MODE_BGRA: case MODE_ARGB:
    case MODE_rgbA: case MODE_bgrA: case MODE_Argb: return 4;
    case MODE_RGBA_4444: case MODE_RGB_565: case MODE_rgbA_4444: return 2;
    default: return 0;
  }
}

// Same as facade_decode() (see facade_dec.c for the params) plus params[15] = options.flip.
int shim_real_decode(const uint8_t* d, size_t n, int mode, const int32_t* p, int np,
                  uint8_t* out, size_t cap, int32_t* wh, size_t* written) {
#define P(i, def) ((i) < np ? p[i] : (def))
  WebPDecoderConfig c;
  *written = 0; wh[0] = wh[1] = 0;
  if (!WebPInitDecoderConfig(&c)) return -1;
  VP8StatusCode st = WebPGetFeatures(d, n, &c.input);
  if (st != VP8_STATUS_OK) return (int)st;
  c.options.use_cropping = P(0, 0);
  c.options.crop_left = P(1, 0); c.options.crop_top = P(2, 0);
  c.options.crop_width = P(3, 0); c.options.crop_height = P(4, 0);
  c.options.use_scaling = P(5, 0);
  c.options.scaled_width = P(6, 0); c.options.scaled_height = P(7, 0);
  c.options.bypass_filtering = P(8, 0);
  c.options.no_fancy_upsampling = P(9, 0);
  c.options.dithering_strength = P(10, 0);
  c.options.alpha_dithering_strength = P(11, 0);
  c.options.use_threads = P(14, 0);
  c.options.flip = P(15, 0);
  int external = P(12, 0), extra = P(13, 0);
  c.output.colorspace = (WEBP_CSP_MODE)mode;
  int w = c.input.width, h = c.input.height;
  if (c.options.use_cropping) {
    // libwebp crops at even offsets for lossy; the decoder reports the real size
    w = c.options.crop_width; h = c.options.crop_height;
  }
  if (c.options.use_scaling) { w = c.options.scaled_width; h = c.options.scaled_height; }
  uint8_t* ext = NULL;
  size_t total = 0;
  int yuv = (mode == MODE_YUV || mode == MODE_YUVA);
  if (external) {
    if (w <= 0 || h <= 0 || w > 16384 || h > 16384) return (int)VP8_STATUS_INVALID_PARAM;
    c.output.is_external_memory = 1;
    if (!yuv) {
      int stride = w * real_bpp_of(mode) + extra;
      total = (size_t)stride * h;
      ext = (uint8_t*)calloc(total + 1, 1);
      c.output.u.RGBA.rgba = ext; c.output.u.RGBA.stride = stride; c.output.u.RGBA.size = total;
    } else {
      int uvw = (w + 1) / 2, uvh = (h + 1) / 2;
      int ys = w + extra, uvs = uvw + extra, as = w + extra;
      size_t ysz = (size_t)ys * h, usz = (size_t)uvs * uvh, asz = mode == MODE_YUVA ? (size_t)as * h : 0;
      total = ysz + usz * 2 + asz;
      ext = (uint8_t*)calloc(total + 1, 1);
      c.output.u.YUVA.y = ext; c.output.u.YUVA.y_stride = ys; c.output.u.YUVA.y_size = ysz;
      c.output.u.YUVA.u = ext + ysz; c.output.u.YUVA.u_stride = uvs; c.output.u.YUVA.u_size = usz;
      c.output.u.YUVA.v = ext + ysz + usz; c.output.u.YUVA.v_stride = uvs; c.output.u.YUVA.v_size = usz;
      if (mode == MODE_YUVA) {
        c.output.u.YUVA.a = ext + ysz + 2 * usz; c.output.u.YUVA.a_stride = as; c.output.u.YUVA.a_size = asz;
      }
    }
  }
  st = WebPDecode(d, n, &c);
  if (st == VP8_STATUS_OK) {
    int ow = c.output.width, oh = c.output.height;
    wh[0] = ow; wh[1] = oh;
    size_t o = 0;
#define COPY_PLANE(ptr, stride, rowbytes, rows) do { \
      for (int y = 0; y < (rows); ++y) { \
        if (o + (rowbytes) > cap) { st = VP8_STATUS_NOT_ENOUGH_DATA; goto done; } \
        memcpy(out + o, (ptr) + (size_t)y * (stride), (rowbytes)); o += (rowbytes); } } while (0)
    if (!yuv) {
      COPY_PLANE(c.output.u.RGBA.rgba, c.output.u.RGBA.stride, (size_t)ow * real_bpp_of(mode), oh);
    } else {
      int uvw = (ow + 1) / 2, uvh = (oh + 1) / 2;
      COPY_PLANE(c.output.u.YUVA.y, c.output.u.YUVA.y_stride, (size_t)ow, oh);
      COPY_PLANE(c.output.u.YUVA.u, c.output.u.YUVA.u_stride, (size_t)uvw, uvh);
      COPY_PLANE(c.output.u.YUVA.v, c.output.u.YUVA.v_stride, (size_t)uvw, uvh);
      if (mode == MODE_YUVA && c.output.u.YUVA.a != NULL)
        COPY_PLANE(c.output.u.YUVA.a, c.output.u.YUVA.a_stride, (size_t)ow, oh);
    }
    *written = o;
  }
done:
  WebPFreeDecBuffer(&c.output);
  free(ext);
  return (int)st;
}


// Decodes a whole animation twice (Reset in between) with WebPAnimDecoder, honouring use_threads.
// hdr = canvas_w, canvas_h, loop_count, bgcolor, frame_count. Returns 0 on success, -1 when the decoder could not be
// created, -2 on output overflow. counts[pass] = frames returned; a pass stops at the first GetNext failure.
int shim_real_anim_decode(const uint8_t* data, size_t size, int mode, int use_threads, uint32_t* hdr,
                          uint8_t* canvas_out, size_t cap, int32_t* ts, size_t ts_cap, int32_t* counts) {
  WebPData wd;
  WebPAnimDecoderOptions opt;
  WebPAnimDecoder* dec;
  WebPAnimInfo info;
  size_t off = 0, nts = 0;
  int pass;
  wd.bytes = data; wd.size = size;
  if (!WebPAnimDecoderOptionsInit(&opt)) return -1;
  opt.color_mode = (WEBP_CSP_MODE)mode;
  opt.use_threads = use_threads;
  dec = WebPAnimDecoderNew(&wd, &opt);
  if (dec == NULL) return -1;
  WebPAnimDecoderGetInfo(dec, &info);
  hdr[0] = info.canvas_width; hdr[1] = info.canvas_height; hdr[2] = info.loop_count; hdr[3] = info.bgcolor;
  hdr[4] = info.frame_count;
  for (pass = 0; pass < 2; ++pass) {
    int n = 0;
    uint8_t* buf;
    int t;
    while (WebPAnimDecoderHasMoreFrames(dec) && WebPAnimDecoderGetNext(dec, &buf, &t)) {
      size_t sz = (size_t)info.canvas_width * info.canvas_height * 4;
      if (off + sz > cap || nts >= ts_cap) { WebPAnimDecoderDelete(dec); return -2; }
      memcpy(canvas_out + off, buf, sz);
      off += sz;
      ts[nts++] = t;
      ++n;
    }
    counts[pass] = n;
    WebPAnimDecoderReset(dec);
  }
  WebPAnimDecoderDelete(dec);
  return 0;
}

// ---------------------------------------------------------------------------------------------------------
// Encoder: WebPConfigPreset / WebPConfigLosslessPreset + facade params + crop + rescale, with the aux stats.
#include "src/webp/encode.h"

// stats_i layout (41 ints used, 45 slots): coded_size, block_count[3], header_bytes[2], residual_bytes[3][4], segment_size[4],
// segment_quant[4], segment_level[4], alpha_data_size, layer_data_size, lossless_features, histogram_bits,
// transform_bits, cache_bits, palette_size, lossless_size, lossless_hdr_size, lossless_data_size,
// cross_color_transform_bits; stats_f: psnr[5].
// preset < 0: WebPConfigInit; z < 0: no lossless preset. params: see facade_enc.c. crop = {x, y, w, h} (w <= 0: none);
// resize = {w, h} (w <= 0 && h <= 0: none). Returns the encoded size, 0 on failure (*err = WebPEncodingError or a
// negative facade code).
size_t shim_real_encode(const uint8_t* px, int w, int h, int stride, int fmt, int preset, int preset_q100, int z,
                        const int32_t* p, int np, const int32_t* crop, const int32_t* resize, uint8_t* out,
                        size_t cap, int32_t* err, int32_t* stats_i, float* stats_f) {
#define HAS(i) ((i) < np && p[i] != -1)
  WebPConfig c;
  WebPPicture pic;
  WebPMemoryWriter wr;
  WebPAuxStats stats;
  size_t n = 0;
  int ok;
  *err = 0;
  memset(&stats, 0, sizeof(stats));
  if (preset >= 0) {
    if (!WebPConfigPreset(&c, (WebPPreset)preset, (float)preset_q100 / 100.f)) { *err = -1; return 0; }
  } else if (!WebPConfigInit(&c)) { *err = -1; return 0; }
  if (z >= 0 && !WebPConfigLosslessPreset(&c, z)) { *err = -2; return 0; }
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
  switch (fmt) {
    case 0: ok = WebPPictureImportRGBA(&pic, px, stride); break;
    case 1: ok = WebPPictureImportBGRA(&pic, px, stride); break;
    case 2: ok = WebPPictureImportRGB(&pic, px, stride); break;
    default: ok = WebPPictureImportBGR(&pic, px, stride); break;
  }
  if (!ok) { *err = pic.error_code ? (int32_t)pic.error_code : -3; WebPPictureFree(&pic); return 0; }
  if (crop[2] > 0 && !WebPPictureCrop(&pic, crop[0], crop[1], crop[2], crop[3])) {
    *err = pic.error_code ? (int32_t)pic.error_code : -5; WebPPictureFree(&pic); return 0;
  }
  if ((resize[0] > 0 || resize[1] > 0) && !WebPPictureRescale(&pic, resize[0], resize[1])) {
    *err = pic.error_code ? (int32_t)pic.error_code : -6; WebPPictureFree(&pic); return 0;
  }
  WebPMemoryWriterInit(&wr);
  pic.writer = WebPMemoryWrite;
  pic.custom_ptr = &wr;
  pic.stats = &stats;
  ok = WebPEncode(&c, &pic);
  if (!ok) *err = (int32_t)pic.error_code;
  else if (wr.size > cap) *err = -4;
  else { memcpy(out, wr.mem, wr.size); n = wr.size; }
  {
    int k = 0, i, j;
    stats_i[k++] = stats.coded_size;
    for (i = 0; i < 3; ++i) stats_i[k++] = stats.block_count[i];
    for (i = 0; i < 2; ++i) stats_i[k++] = stats.header_bytes[i];
    for (i = 0; i < 3; ++i) for (j = 0; j < 4; ++j) stats_i[k++] = stats.residual_bytes[i][j];
    for (i = 0; i < 4; ++i) stats_i[k++] = stats.segment_size[i];
    for (i = 0; i < 4; ++i) stats_i[k++] = stats.segment_quant[i];
    for (i = 0; i < 4; ++i) stats_i[k++] = stats.segment_level[i];
    stats_i[k++] = stats.alpha_data_size;
    stats_i[k++] = stats.layer_data_size;
    stats_i[k++] = (int32_t)stats.lossless_features;
    stats_i[k++] = stats.histogram_bits;
    stats_i[k++] = stats.transform_bits;
    stats_i[k++] = stats.cache_bits;
    stats_i[k++] = stats.palette_size;
    stats_i[k++] = stats.lossless_size;
    stats_i[k++] = stats.lossless_hdr_size;
    stats_i[k++] = stats.lossless_data_size;
    stats_i[k++] = stats.cross_color_transform_bits;
    for (i = 0; i < 5; ++i) stats_f[i] = stats.PSNR[i];
  }
  WebPMemoryWriterClear(&wr);
  WebPPictureFree(&pic);
  return n;
}
