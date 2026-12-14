#!/usr/bin/env python3
"""Generates crates/rs-libtiff/src/consts.rs and fieldtab.rs from the pinned libtiff sources
(third_party/libtiff, see scripts/fetch-libtiff.sh). Mechanical data only: tag/value constants from tiff.h and
the field-info tables (tif_dirinfo.c, tif_fax3.c, tif_predict.c, tif_jpeg.c, tif_zip.c).
Usage: python3 -I scripts/gen-libtiff-tables.py"""
import re, sys, os

root = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..")
lt = os.path.join(root, "third_party/libtiff/libtiff")
out = os.path.join(root, "crates/rs-libtiff/src")

def rd(n): return open(os.path.join(lt, n), encoding="utf-8").read()

# ---- numeric defines from tiff.h
vals = {}
def evalc(expr):
    expr = re.sub(r'/\*.*?\*/', '', expr).strip()
    expr = re.sub(r'\b(0x[0-9a-fA-F]+)[uUlL]*\b', r'\1', expr)
    expr = re.sub(r'\b(\d+)[uUlL]+\b', r'\1', expr)
    expr = re.sub(r'\(\s*(?:uint\d+_t|int|unsigned)\s*\)', '', expr)
    for k in sorted(vals, key=len, reverse=True):
        expr = re.sub(r'\b%s\b' % k, str(vals[k]), expr)
    return eval(expr, {}, {})

lines = []
for src in ("tiff.h",):
    for l in rd(src).split("\n"):
        m = re.match(r'#define\s+([A-Za-z_][A-Za-z0-9_]*)\s+(.*)$', l)
        if m:
            name, rest = m.group(1), m.group(2)
            rest = re.sub(r'/\*.*', '', rest).strip()
            if not rest or name.startswith("GPSTAG_") or name.startswith("EXIFTAG_") and False: continue
            try:
                vals[name] = evalc(rest)
                lines.append((name, vals[name]))
            except Exception:
                pass
# pre-defined by tiffio.h / tif_dir.h
extra = {}
for src in ("tif_dir.h", "tiffio.h"):
    for l in rd(src).split("\n"):
        m = re.match(r'#define\s+(FIELD_[A-Z0-9_]+|TIFF_ANY|TIFF_VARIABLE2|TIFF_VARIABLE|TIFF_SPP)\s+([-0-9]+|TIFF_NOTYPE)\b', l)
        if m:
            v = m.group(2)
            vals[m.group(1)] = 0 if v == "TIFF_NOTYPE" else int(v)
vals.update({"TIFF_NOTYPE": 0, "TIFF_BYTE": 1, "TIFF_ASCII": 2, "TIFF_SHORT": 3, "TIFF_LONG": 4, "TIFF_RATIONAL": 5,
             "TIFF_SBYTE": 6, "TIFF_UNDEFINED": 7, "TIFF_SSHORT": 8, "TIFF_SLONG": 9, "TIFF_SRATIONAL": 10,
             "TIFF_FLOAT": 11, "TIFF_DOUBLE": 12, "TIFF_IFD": 13, "TIFF_LONG8": 16, "TIFF_SLONG8": 17, "TIFF_IFD8": 18,
             "TRUE": 1, "FALSE": 0, "TIFF_ANY": 0})
sg = ["UNDEFINED", "ASCII", "UINT8", "SINT8", "UINT16", "SINT16", "UINT32", "SINT32", "UINT64", "SINT64", "FLOAT",
      "DOUBLE", "IFD8", "INT", "UINT16_PAIR"]
n = 15
for c in ("C0", "C16", "C32"):
    for t in ("ASCII", "UINT8", "SINT8", "UINT16", "SINT16", "UINT32", "SINT32", "UINT64", "SINT64", "FLOAT", "DOUBLE", "IFD8"):
        sg.append(c + "_" + t)
sg.append("OTHER")
for i, s in enumerate(sg): vals["TIFF_SETGET_" + s] = i
# codec field bits
for src in ("tif_fax3.c", "tif_jpeg.c", "tif_predict.c"):
    for l in rd(src).split("\n"):
        m = re.match(r'#define\s+(FIELD_[A-Z0-9_]+)\s+\(FIELD_CODEC \+ (\d+)\)', l)
        if m: vals[m.group(1)] = 66 + int(m.group(2))
# Names that exist both as a tiff.h define and as a codec field are fine: FIELD_ names only live in tables.

def strip_if0(txt):
    out = []; depth = 0; skipping = []
    for l in txt.split("\n"):
        s = l.strip()
        if s.startswith("#if"):
            skipping.append(s.startswith("#if 0") and not False)
            if skipping[-1]: continue
            if any(skipping[:-1]): continue
            continue
        if s.startswith("#else") and skipping:
            skipping[-1] = False if skipping[-1] else False
            continue
        if s.startswith("#endif") and skipping:
            skipping.pop(); continue
        if any(skipping): continue
        out.append(l)
    return "\n".join(out)

def table(src, name):
    txt = rd(src)
    m = re.search(r'static const TIFFField\s+%s\[\]\s*=\s*\{(.*?)\n\};' % name, txt, re.S)
    if not m:
        m = re.search(r'static const TIFFField\s+%s\[\]\s*=\s*\{(.*?)\};' % name, txt, re.S)
    body = m.group(1)
    body = re.sub(r'/\*.*?\*/', '', body, flags=re.S)
    body = re.sub(r'//[^\n]*', '', body)
    # drop "#if 0 ... #endif" blocks
    body = re.sub(r'#if 0.*?#endif', '', body, flags=re.S)
    ents = []
    for em in re.finditer(r'\{\s*([A-Z0-9_]+)\s*,([^{}]*?),\s*(?:NULL|\(TIFFFieldArray \*\)&\w+)\s*\}', body, re.S):
        tag = em.group(1)
        rest = em.group(2)
        # name is the last quoted string
        nm = re.search(r'"([^"]*)"\s*$', rest.strip())
        name_ = nm.group(1)
        rest2 = rest[:rest.rindex('"' + name_ + '"')]
        rest2 = re.sub(r'"[^"]*"', '', rest2)
        f = [x.strip() for x in rest2.replace("\n", " ").split(",") if x.strip()]
        # readcount, writecount, type, passcount_unused(0), setget, bit, oktochange, passcount
        rc, wc, ty, _z, setget, bit, ok, pc = f[:8]
        ents.append((tag, rc, wc, ty, setget, bit, ok, pc, name_))
    return ents

def ev(x): return evalc(x) if not re.fullmatch(r'-?\d+', x) else int(x)

def emit(ents):
    s = ""
    for (tag, rc, wc, ty, setget, bit, ok, pc, name_) in ents:
        s += '    FieldDef { tag: %d, readcount: %d, writecount: %d, ftype: %d, sg: %d, bit: %d, oktochange: %s, passcount: %s, name: "%s" },\n' % (
            ev(tag), ev(rc), ev(wc), ev(ty), ev(setget), ev(bit), "true" if ev(ok) else "false", "true" if ev(pc) else "false", name_)
    return s

# ---- consts.rs
with open(os.path.join(out, "consts.rs"), "w") as f:
    f.write("// @generated by scripts/gen-libtiff-tables.py from libtiff v4.7.2 tiff.h: constants only.\n")
    f.write("// libtiff is under its own permissive licence, see LICENSE.libtiff.\n#![allow(dead_code)]\n\n")
    seen = set()
    for name, v in lines:
        if name in seen or name.startswith("GPSTAG_") or name.startswith("EXIFTAG_"): continue
        if not isinstance(v, int): continue
        seen.add(name)
        ty = "u32" if 0 <= v < 2**32 else "i64"
        f.write("pub const %s: %s = %d;\n" % (name, ty, v))
    for k, v in vals.items():
        if k.startswith("FIELD_") or k in ("TIFF_VARIABLE", "TIFF_VARIABLE2", "TIFF_SPP"):
            f.write("pub const %s: i32 = %d;\n" % (k, v))
    for i, s in enumerate(sg):
        f.write("pub const TIFF_SETGET_%s: u8 = %d;\n" % (s, i))

# ---- fieldtab.rs
with open(os.path.join(out, "fieldtab.rs"), "w") as f:
    f.write("// @generated by scripts/gen-libtiff-tables.py from libtiff v4.7.2 (tif_dirinfo.c, tif_fax3.c, tif_predict.c,\n// tif_jpeg.c, tif_zip.c): the field-info tables, transcribed mechanically.\n")
    f.write("use crate::fieldinfo::FieldDef;\n\n")
    for (src, name, rn) in (("tif_dirinfo.c", "tiffFields", "TIFF_FIELDS"), ("tif_fax3.c", "faxFields", "FAX_FIELDS"),
                            ("tif_fax3.c", "fax3Fields", "FAX3_FIELDS"), ("tif_fax3.c", "fax4Fields", "FAX4_FIELDS"),
                            ("tif_predict.c", "predictFields", "PREDICT_FIELDS"), ("tif_jpeg.c", "jpegFields", "JPEG_FIELDS"),
                            ("tif_zip.c", "zipFields", "ZIP_FIELDS")):
        ents = table(src, name)
        f.write("pub static %s: [FieldDef; %d] = [\n%s];\n\n" % (rn, len(ents), emit(ents)))

# ---- fax3sm.rs
sm = open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "third_party", "libtiff", "libtiff", "tif_fax3sm.c")).read()
with open(os.path.join(out, "fax3sm.rs"), "w") as f:
    f.write("// @generated by scripts/gen-libtiff-tables.py from libtiff v4.7.2 tif_fax3sm.c: the CCITT state tables.\n")
    f.write("// Each entry is (State, Width, Param).\n\n")
    for cname, rname in (("TIFFFaxMainTable", "MAIN_TABLE"), ("TIFFFaxWhiteTable", "WHITE_TABLE"), ("TIFFFaxBlackTable", "BLACK_TABLE")):
        m = re.search(cname + r"\[(\d+)\] = \{(.*?)\n\};", sm, re.S)
        n = int(m.group(1))
        ents = re.findall(r"\{(\d+),(\d+),(\d+)\}", m.group(2))
        assert len(ents) == n, (cname, len(ents), n)
        f.write("pub static %s: [(u8, u8, u32); %d] = [\n" % (rname, n))
        row = []
        for i, (a, b, c) in enumerate(ents):
            row.append("(%s,%s,%s)," % (a, b, c))
            if len(row) == 8:
                f.write("    " + "".join(row) + "\n"); row = []
        if row: f.write("    " + "".join(row) + "\n")
        f.write("];\n\n")
print("ok")
