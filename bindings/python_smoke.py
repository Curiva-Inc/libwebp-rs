"""Smoke test of the upstream SWIG Python module (swig/libwebp_python_wrap.c), run against whichever libwebp it was
built against. Prints one line per call: a SHA-256 of the result, so the output of a build against the C library
and a build against libwebp_rs can be diffed.  Usage: python3 python_smoke.py <sample.webp>"""
import hashlib
import sys

from com.google.webp import libwebp


def h(b):
    return hashlib.sha256(b).hexdigest()[:16]


def pixels(w, hgt, channels, seed):
    out = bytearray()
    s = seed
    for y in range(hgt):
        for x in range(w):
            s = (s * 1103515245 + 12345) & 0x7FFFFFFF
            px = [(x * 255 // w) ^ ((s >> 16) & 7), (y * 255 // hgt), ((x + y) * 3) & 255, 255 - (x * 2 & 127)]
            out += bytes(px[:channels])
    return bytes(out)


print("decoder version %x" % libwebp.WebPGetDecoderVersion())
print("encoder version %x" % libwebp.WebPGetEncoderVersion())

data = open(sys.argv[1], "rb").read()
print("WebPGetInfo", libwebp.WebPGetInfo(data))
for name in ("RGB", "RGBA", "ARGB", "BGR", "BGRA"):
    out, w, hgt = getattr(libwebp, "WebPDecode" + name)(data)
    print("WebPDecode%s %dx%d %d bytes sha %s" % (name, w, hgt, len(out), h(out)))
print("WebPGetInfo(garbage)", libwebp.WebPGetInfo(b"not a webp file"))
print("WebPDecodeRGB(garbage)", libwebp.WebPDecodeRGB(b"not a webp file"))

w, hgt = 61, 37
for name, ch in (("RGB", 3), ("BGR", 3), ("RGBA", 4), ("BGRA", 4)):
    px = pixels(w, hgt, ch, 7 + ch)
    lossy = getattr(libwebp, "WebPEncode" + name)(px, w, hgt, w * ch, 80.0)
    lossless = getattr(libwebp, "WebPEncodeLossless" + name)(px, w, hgt, w * ch)
    print("WebPEncode%s lossy %d bytes sha %s" % (name, len(lossy), h(lossy)))
    print("WebPEncodeLossless%s %d bytes sha %s" % (name, len(lossless), h(lossless)))
    back, bw, bh = getattr(libwebp, "WebPDecode" + name)(lossless)
    print("lossless roundtrip %s: %s" % (name, "exact" if back == px else "DIFFERENT"))
