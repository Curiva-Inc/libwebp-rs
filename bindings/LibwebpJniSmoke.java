import com.google.webp.libwebp;

import java.io.ByteArrayOutputStream;
import java.io.FileInputStream;
import java.security.MessageDigest;

/**
 * Smoke test of the upstream SWIG JNI wrapper (swig/libwebp_java_wrap.c). Prints a SHA-256 prefix of every result so
 * the output of a build against the C library and a build against libwebp_rs can be diffed.
 *
 *   java -Djava.library.path=. -cp libwebp.jar:. LibwebpJniSmoke sample.webp
 */
public class LibwebpJniSmoke {
  static {
    System.loadLibrary("webp_jni");
  }

  static String sha(byte[] b) throws Exception {
    byte[] d = MessageDigest.getInstance("SHA-256").digest(b);
    StringBuilder s = new StringBuilder();
    for (int i = 0; i < 8; i++) s.append(String.format("%02x", d[i]));
    return s.toString();
  }

  static byte[] pixels(int w, int h, int ch, int seed) {
    byte[] out = new byte[w * h * ch];
    int s = seed, o = 0;
    for (int y = 0; y < h; y++) {
      for (int x = 0; x < w; x++) {
        s = (s * 1103515245 + 12345) & 0x7FFFFFFF;
        int[] px = {(x * 255 / w) ^ ((s >> 16) & 7), y * 255 / h, ((x + y) * 3) & 255, 255 - ((x * 2) & 127)};
        for (int c = 0; c < ch; c++) out[o++] = (byte) px[c];
      }
    }
    return out;
  }

  public static void main(String[] argv) throws Exception {
    System.out.println("decoder version " + Integer.toHexString(libwebp.WebPGetDecoderVersion()));
    System.out.println("encoder version " + Integer.toHexString(libwebp.WebPGetEncoderVersion()));
    ByteArrayOutputStream bos = new ByteArrayOutputStream();
    try (FileInputStream in = new FileInputStream(argv[0])) {
      byte[] buf = new byte[65536];
      int n;
      while ((n = in.read(buf)) > 0) bos.write(buf, 0, n);
    }
    byte[] data = bos.toByteArray();
    int[] w = new int[1], h = new int[1];
    System.out.println("WebPGetInfo " + libwebp.WebPGetInfo(data, data.length, w, h) + " " + w[0] + "x" + h[0]);
    String[] modes = {"RGB", "RGBA", "ARGB", "BGR", "BGRA"};
    for (String m : modes) {
      byte[] out;
      switch (m) {
        case "RGB": out = libwebp.WebPDecodeRGB(data, data.length, w, h); break;
        case "RGBA": out = libwebp.WebPDecodeRGBA(data, data.length, w, h); break;
        case "ARGB": out = libwebp.WebPDecodeARGB(data, data.length, w, h); break;
        case "BGR": out = libwebp.WebPDecodeBGR(data, data.length, w, h); break;
        default: out = libwebp.WebPDecodeBGRA(data, data.length, w, h); break;
      }
      System.out.println("WebPDecode" + m + " " + w[0] + "x" + h[0] + " " + out.length + " bytes sha " + sha(out));
    }
    byte[] garbage = "not a webp file".getBytes("US-ASCII");
    System.out.println("WebPGetInfo(garbage) " + libwebp.WebPGetInfo(garbage, garbage.length, w, h));
    int W = 61, H = 37;
    byte[] rgb = pixels(W, H, 3, 10), rgba = pixels(W, H, 4, 11);
    byte[][] enc = {
      libwebp.WebPEncodeRGB(rgb, W, H, W * 3, 80f), libwebp.WebPEncodeBGR(rgb, W, H, W * 3, 80f),
      libwebp.WebPEncodeRGBA(rgba, W, H, W * 4, 80f), libwebp.WebPEncodeBGRA(rgba, W, H, W * 4, 80f),
      libwebp.WebPEncodeLosslessRGB(rgb, W, H, W * 3), libwebp.WebPEncodeLosslessBGR(rgb, W, H, W * 3),
      libwebp.WebPEncodeLosslessRGBA(rgba, W, H, W * 4), libwebp.WebPEncodeLosslessBGRA(rgba, W, H, W * 4),
    };
    String[] names = {"EncodeRGB", "EncodeBGR", "EncodeRGBA", "EncodeBGRA", "EncodeLosslessRGB", "EncodeLosslessBGR",
                      "EncodeLosslessRGBA", "EncodeLosslessBGRA"};
    for (int i = 0; i < enc.length; i++) System.out.println("WebP" + names[i] + " " + enc[i].length + " bytes sha " + sha(enc[i]));
    byte[] back = libwebp.WebPDecodeRGBA(enc[6], enc[6].length, w, h);
    System.out.println("lossless RGBA roundtrip " + (java.util.Arrays.equals(back, rgba) ? "exact" : "DIFFERENT"));
  }
}
