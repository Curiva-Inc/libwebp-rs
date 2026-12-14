#!/usr/bin/env python3
"""Checks crates/webp-imageio/src/wic_win32.rs against the mingw-w64 wincodec.h.

  * every GUID constant is compared with the header's DEFINE_GUID of the same name (the header is the reference);
  * every COM vtable struct is turned into C `_Static_assert(offsetof(IFooVtbl, Method) == slot * sizeof(void*))`,
    compiled with `zig cc -c -target x86_64-windows-gnu` (and x86-windows-gnu) (or any clang/gcc that targets Windows), so a
    wrong method order or slot number fails the C compilation.

Usage: scripts/check-wic-bindings.py <path to mingw-w64 include dir containing wincodec.h> [zig|compiler...]
       (zig ships those headers in lib/libc/include/any-windows-any; compiler defaults to `zig cc`)
"""
import re, subprocess, sys, tempfile, os

inc = sys.argv[1]
cc = sys.argv[2:] or ["zig", "cc"]
src = open(os.path.join(os.path.dirname(__file__), "..", "crates/webp-imageio/src/wic_win32.rs")).read()
hdr = open(os.path.join(inc, "wincodec.h")).read()

def parse_hex_args(s):
    return [int(x, 16) for x in re.findall(r"0x[0-9a-fA-F]+", s)]

# ---- GUIDs ----
bad = 0
n_guid = 0
for m in re.finditer(r"pub const (\w+): GUID = guid\((.*?)\);", src):
    name, args = m.group(1), parse_hex_args(m.group(2))
    if name == "GUID_NULL":
        continue
    h = re.search(r"DEFINE_GUID\(\s*%s\s*,([^)]*)\)" % re.escape(name), hdr)
    n_guid += 1
    if not h:
        print("GUID not found in header:", name); bad += 1; continue
    want = parse_hex_args(h.group(1))
    if want != args:
        print("GUID MISMATCH", name, [hex(x) for x in args], [hex(x) for x in want]); bad += 1
print(f"{n_guid} GUIDs compared with wincodec.h, {bad} mismatches")

# ---- vtables ----
def camel(s):
    return "".join(p.capitalize() for p in s.split("_"))

checks = []
for m in re.finditer(r"interface!\((\w+), (\w+) \{(.*?)\n\}\);", src, re.S):
    iface, vtbl, body = m.groups()
    fields = re.findall(r"^\s*(\w+)\s*:", body, re.M)
    for i, f in enumerate(fields):
        checks.append((iface, vtbl, camel(f), 3 + i))
code = ["#define CINTERFACE", "#define COBJMACROS", "#include <stddef.h>", "#include <windows.h>", "#include <wincodec.h>"]
for iface, vtbl, meth, slot in checks:
    code.append(f"_Static_assert(offsetof({vtbl}, {meth}) == {slot} * sizeof(void*), \"{iface}::{meth}\");")
with tempfile.TemporaryDirectory() as d:
    f = os.path.join(d, "slots.c")
    open(f, "w").write("\n".join(code) + "\n")
    # one target with 8-byte pointers, one with 4-byte pointers
    for target in ("x86_64-windows-gnu", "x86-windows-gnu"):
        env = dict(os.environ, ZIG_GLOBAL_CACHE_DIR=d, ZIG_LOCAL_CACHE_DIR=d)  # keep zig's cache out of $HOME
        r = subprocess.run(cc + ["-target", target, "-c", "-o", os.path.join(d, "slots.o"), "-I" + inc, f],
                           capture_output=True, text=True, env=env)
        if r.returncode != 0:
            print(r.stderr[:3000]); bad += 1
        print(f"{len(checks)} vtable slots checked by the C compiler ({target}): {'OK' if r.returncode == 0 else 'FAILED'}")
sys.exit(1 if bad else 0)
