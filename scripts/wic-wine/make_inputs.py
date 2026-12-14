#!/usr/bin/env python3
"""Writes the small image files used by the WIC differential run (stdlib only). Usage: make_inputs.py <out-dir>"""
import os, struct, sys, zlib

out = sys.argv[1]
os.makedirs(out, exist_ok=True)
W, H = 19, 11

def px(x, y):
    return ((x * 13) & 255, (y * 23) & 255, (x * 7 + y * 11) & 255, 255 - ((x * 9 + y * 5) & 127))

def chunk(t, d):
    c = struct.pack(">I", len(d)) + t + d
    return c + struct.pack(">I", zlib.crc32(t + d) & 0xFFFFFFFF)

def png(name, color, depth, rows, extra=b"", plte=None, trns=None, icc=None, interlace=0):
    d = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", W, H, depth, color, 0, 0, interlace))
    if icc is not None:
        d += chunk(b"iCCP", b"test\x00\x00" + zlib.compress(icc))
    if plte:
        d += chunk(b"PLTE", plte)
    if trns:
        d += chunk(b"tRNS", trns)
    raw = b"".join(b"\x00" + r for r in rows)
    d += chunk(b"IDAT", zlib.compress(raw)) + chunk(b"IEND", b"")
    open(os.path.join(out, name), "wb").write(d)

rgba = [bytes(v for x in range(W) for v in px(x, y)) for y in range(H)]
rgb = [bytes(v for x in range(W) for v in px(x, y)[:3]) for y in range(H)]
gray = [bytes(px(x, y)[0] for x in range(W)) for y in range(H)]
rgb16 = [b"".join(struct.pack(">HHH", *(c * 257 for c in px(x, y)[:3])) for x in range(W)) for y in range(H)]
idx = [bytes((x + y) % 4 for x in range(W)) for y in range(H)]
def icc_profile():
    """A minimal valid ICC v2 matrix/TRC-less RGB display profile (header + wtpt, cprt, desc tags)."""
    def s15(v):
        return struct.pack(">i", int(round(v * 65536)))
    wtpt = b"XYZ \0\0\0\0" + s15(0.9642) + s15(1.0) + s15(0.8249)
    cprt = b"text\0\0\0\0" + b"none\0"
    desc = b"desc\0\0\0\0" + struct.pack(">I", 5) + b"test\0" + struct.pack(">II", 0, 0) + b"\0\0" + b"\0" + bytes(67)
    def pad(b):
        return b + bytes(-len(b) % 4)
    tags = [(b"wtpt", pad(wtpt)), (b"cprt", pad(cprt)), (b"desc", pad(desc))]
    off = 128 + 4 + 12 * len(tags)
    table = struct.pack(">I", len(tags))
    body = b""
    for sig, data in tags:
        table += sig + struct.pack(">II", off + len(body), len(data))
        body += data
    size = off + len(body)
    hdr = struct.pack(">IIIIII", size, 0, 0x02100000, 0x6D6E7472, 0x52474220, 0x58595A20)  # size cmm ver mntr RGB XYZ
    hdr += struct.pack(">HHHHHH", 2024, 1, 1, 0, 0, 0) + b"acsp" + bytes(4 + 4 + 4 + 4 + 8) + bytes(4)
    hdr += s15(0.9642) + s15(1.0) + s15(0.8249) + bytes(4) + bytes(16) + bytes(28)
    assert len(hdr) == 128, len(hdr)
    return hdr + table + body

fake_icc = icc_profile()
png("rgba.png", 6, 8, rgba)
png("rgb.png", 2, 8, rgb)
png("gray.png", 0, 8, gray)
png("rgb16.png", 2, 16, rgb16)
png("palette-trns.png", 3, 8, idx, plte=bytes([255, 0, 0, 0, 255, 0, 0, 0, 255, 9, 9, 9]), trns=bytes([255, 128, 0, 255]))
png("palette-opaque.png", 3, 8, idx, plte=bytes([255, 0, 0, 0, 255, 0, 0, 0, 255, 9, 9, 9]))
png("rgba-icc.png", 6, 8, rgba, icc=fake_icc)

def bmp(name, bpp, rows_fn, palette=b""):
    stride = (W * bpp + 31) // 32 * 4
    body = b"".join(rows_fn(y).ljust(stride, b"\0") for y in reversed(range(H)))
    off = 14 + 40 + len(palette)
    hdr = b"BM" + struct.pack("<IHHI", off + len(body), 0, 0, off)
    dib = struct.pack("<IiiHHIIiiII", 40, W, H, 1, bpp, 0, len(body), 2835, 2835, len(palette) // 4, 0)
    open(os.path.join(out, name), "wb").write(hdr + dib + palette + body)

bmp("rgb24.bmp", 24, lambda y: bytes(v for x in range(W) for v in px(x, y)[2::-1]))
pal = b"".join(bytes([i * 15, 255 - i * 15, i * 7, 0]) for i in range(16))
bmp("pal8.bmp", 8, lambda y: bytes((x + y) % 16 for x in range(W)), pal + bytes(256 * 4 - len(pal)))

def tiff(name, channels):
    rows = b"".join(bytes(v for x in range(W) for v in px(x, y)[:channels]) for y in range(H))
    n = 9 if channels == 4 else 8
    entries = []
    def e(tag, typ, cnt, val):
        entries.append(struct.pack("<HHII", tag, typ, cnt, val))
    data_off = 8 + 2 + n * 12 + 4
    bps_off = data_off
    bps = struct.pack("<" + "H" * channels, *([8] * channels))
    strip_off = bps_off + len(bps)
    e(256, 3, 1, W); e(257, 3, 1, H); e(258, 3, channels, bps_off if channels > 2 else 8)
    e(259, 3, 1, 1); e(262, 3, 1, 2); e(273, 4, 1, strip_off); e(277, 3, 1, channels); e(278, 3, 1, H)
    e(279, 4, 1, len(rows))
    if channels == 4:
        e(338, 3, 1, 2)  # unassociated alpha
    entries.sort(key=lambda b: struct.unpack("<H", b[:2])[0])
    ifd = struct.pack("<H", len(entries)) + b"".join(entries) + struct.pack("<I", 0)
    open(os.path.join(out, name), "wb").write(b"II*\0" + struct.pack("<I", 8) + ifd + bps + rows)

tiff("rgb.tiff", 3)
tiff("rgba.tiff", 4)

# GIF89a, 2 colours + transparent index
gif = b"GIF89a" + struct.pack("<HHBBB", W, H, 0x80, 0, 0) + bytes([255, 0, 0, 0, 0, 255])
gif += b"\x21\xf9\x04\x01\x00\x00\x01\x00" + b"\x2c" + struct.pack("<HHHHB", 0, 0, W, H, 0) + b"\x02"
def lzw_literal(pixels):  # uncompressed-style LZW: clear code before every few symbols (3-bit codes)
    bits, nb, out_ = 0, 0, bytearray()
    def put(code, size):
        nonlocal bits, nb
        bits |= code << nb; nb += size
        while nb >= 8:
            out_.append(bits & 255); bits >>= 8; nb -= 8
    put(4, 3)
    for i, p in enumerate(pixels):
        put(p, 3)
        if i % 2 == 1:
            put(4, 3)
    put(5, 3)
    if nb: out_.append(bits & 255)
    return bytes(out_)
lz = lzw_literal([(x + y) % 3 if (x + y) % 3 < 2 else 1 for y in range(H) for x in range(W)])
sub = b"".join(bytes([len(lz[i:i + 255])]) + lz[i:i + 255] for i in range(0, len(lz), 255))
open(os.path.join(out, "frame.gif"), "wb").write(gif + sub + b"\x00" + b"\x3b")

open(os.path.join(out, "garbage.png"), "wb").write(b"\x89PNG\r\n\x1a\nthis is not really a png file")
open(os.path.join(out, "text.txt"), "wb").write(b"plain text, not an image\n")
