//! Builds the original libjpeg-turbo C sources (fetched by `cargo xtask fetch-libjpeg` into
//! `third_party/libjpeg-turbo`) plus the two flat-ABI shims in `c/`.
//!
//! How libjpeg-turbo 3.x organises its precision-dependent code: the same `.c` file is compiled up to three
//! times with `BITS_IN_JSAMPLE` = 8, 12 and 16 through the tiny wrapper files in `src/wrapper/<name>-8.c`,
//! `-12.c`, `-16.c` (each one `#define BITS_IN_JSAMPLE n` then `#include "../<name>.c"`; `jsamplecomp.h` renames
//! every precision-dependent symbol). The CMake build lists those wrappers in `JPEG_SOURCES`; this script
//! compiles the same list (taken from CMakeLists.txt at build time, see `jpeg_sources`) so nothing is
//! hand-maintained, minus the SIMD objects (`WITH_SIMD` is not defined: every `jsimd_*` call site is guarded by
//! `#ifdef WITH_SIMD`, so no stub file is needed).
//!
//! `jconfig.h`, `jconfigint.h` and `jversion.h` are produced from the upstream `*.in` templates with a small
//! re-implementation of CMake's `configure_file` (`@VAR@` substitution and `#cmakedefine`).
//!
//! Floating point: the C is compiled with `-O2 -ffp-contract=off`. Without the second flag GCC (and clang in
//! GNU mode) may fuse multiply-adds in the float DCT/IDCT, which makes the result depend on the target's FMA
//! availability. With contraction off every float operation is a plain IEEE single/double operation, so a Rust
//! port using ordinary `f32`/`f64` arithmetic can match it exactly.

use std::collections::HashSet;
use std::env;
use std::fs;
use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let root = manifest.join("../../third_party/libjpeg-turbo");
    let src = root.join("src");
    let cmake = root.join("CMakeLists.txt");
    if !cmake.exists() || !src.join("jpeglib.h").exists() {
        panic!(
            "libjpeg-turbo sources not found at {}: run `cargo xtask fetch-libjpeg` first \
             (it clones the pinned tag into third_party/libjpeg-turbo)",
            root.display()
        );
    }
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    let cmake_text = fs::read_to_string(&cmake).unwrap();

    let version = cmake_var(&cmake_text, "VERSION");
    let copyright_year = cmake_var(&cmake_text, "COPYRIGHT_YEAR");
    let version_number = {
        let p: Vec<u32> = version.split('.').map(|s| s.parse().unwrap()).collect();
        // CMake: ${MAJOR}${MINOR padded to 3}${REVISION padded to 3}
        format!("{}{:03}{:03}", p[0], p[1], p[2])
    };
    let ptr_bytes: u32 = env::var("CARGO_CFG_TARGET_POINTER_WIDTH")
        .unwrap()
        .parse::<u32>()
        .unwrap()
        / 8;
    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap();

    // Config: default libjpeg-turbo build, API/ABI 6.2 (no 7/8 extensions), arithmetic coding both ways, no SIMD.
    let mut defined: HashSet<&str> = HashSet::new();
    defined.insert("C_ARITH_CODING_SUPPORTED");
    defined.insert("D_ARITH_CODING_SUPPORTED");
    // __builtin_ctzl is used only when sizeof(unsigned long) == sizeof(size_t) (true everywhere but LLP64 Windows).
    if target_os != "windows" {
        defined.insert("HAVE_BUILTIN_CTZL");
    }
    let vars: Vec<(&str, String)> = vec![
        ("JPEG_LIB_VERSION", "62".into()),
        ("VERSION", version.clone()),
        ("LIBJPEG_TURBO_VERSION_NUMBER", version_number),
        ("BUILD", "oracle".into()),
        ("HIDDEN", String::new()),
        ("INLINE", "inline __attribute__((always_inline))".into()),
        ("THREAD_LOCAL", "__thread".into()),
        ("CMAKE_PROJECT_NAME", "libjpeg-turbo".into()),
        ("SIZE_T", ptr_bytes.to_string()),
        ("SIMD_ARCHITECTURE", "NONE".into()),
        ("COPYRIGHT_YEAR", copyright_year),
    ];
    for (tmpl, dst) in [
        ("jconfig.h.in", "jconfig.h"),
        ("jconfigint.h.in", "jconfigint.h"),
        ("jversion.h.in", "jversion.h"),
    ] {
        let text = fs::read_to_string(src.join(tmpl)).unwrap();
        fs::write(out.join(dst), configure(&text, &defined, &vars)).unwrap();
    }

    let mut build = cc::Build::new();
    build
        .include(&out)
        .include(&src)
        .include(manifest.join("c"))
        .opt_level(2)
        .debug(false)
        .warnings(false)
        .extra_warnings(false);
    if !build.get_compiler().is_like_msvc() {
        // See the module comment: no fused multiply-add in the float IDCT/FDCT.
        build.flag("-ffp-contract=off");
    }
    for f in jpeg_sources(&cmake_text) {
        let p = root.join(&f);
        assert!(
            p.exists(),
            "libjpeg-turbo source list names a missing file: {}",
            p.display()
        );
        build.file(&p);
        println!("cargo:rerun-if-changed={}", p.display());
    }
    for f in ["oracle_decode.c", "oracle_compress.c", "oracle_tiff.c"] {
        build.file(manifest.join("c").join(f));
    }
    println!("cargo:rerun-if-changed=c");
    println!("cargo:rerun-if-changed={}", cmake.display());
    println!("cargo:rerun-if-changed=build.rs");
    // Message-code constants: let the C preprocessor evaluate jerror.h's #if blocks for our configuration.
    gen_message_codes(&build, &out);
    build.compile("jpeg_oracle_c");

    // DEP_JPEG_ORACLE_INCLUDE: the directories holding jpeglib.h / jmorecfg.h / jerror.h (upstream src) and the
    // generated jconfig.h (OUT_DIR); split with std::env::split_paths.
    let inc = env::join_paths([&out, &src]).unwrap();
    println!("cargo:include={}", inc.to_str().unwrap());
}

/// `set(NAME value)` at the top level of CMakeLists.txt (value may be quoted).
fn cmake_var(text: &str, name: &str) -> String {
    let key = format!("set({} ", name);
    for line in text.lines() {
        if let Some(rest) = line.trim().strip_prefix(&key) {
            return rest
                .trim_end_matches(')')
                .trim()
                .trim_matches('"')
                .to_string();
        }
    }
    panic!("CMakeLists.txt has no `set({} ...)`", name);
}

/// The `set(JPEG_SOURCES ...)` block of CMakeLists.txt plus jaricom/jcarith/jdarith (arithmetic coding on).
fn jpeg_sources(text: &str) -> Vec<String> {
    let start = text
        .find("set(JPEG_SOURCES src/")
        .expect("JPEG_SOURCES block not found in CMakeLists.txt");
    let body = &text[start + "set(JPEG_SOURCES".len()..];
    let end = body.find(')').unwrap();
    let mut v: Vec<String> = body[..end]
        .split_whitespace()
        .filter(|t| t.ends_with(".c"))
        .map(|t| t.to_string())
        .collect();
    for extra in ["src/jaricom.c", "src/jcarith.c", "src/jdarith.c"] {
        v.push(extra.to_string());
    }
    assert!(
        v.len() > 100,
        "unexpectedly short libjpeg-turbo source list ({})",
        v.len()
    );
    v
}

/// Minimal CMake `configure_file`: `#cmakedefine NAME [value]` and `@VAR@`.
fn configure(text: &str, defined: &HashSet<&str>, vars: &[(&str, String)]) -> String {
    let mut out = String::new();
    for line in text.lines() {
        let l = if let Some(rest) = line.strip_prefix("#cmakedefine ") {
            let mut it = rest.splitn(2, char::is_whitespace);
            let name = it.next().unwrap();
            let val = it.next().unwrap_or("").trim();
            if defined.contains(name) {
                if val.is_empty() {
                    format!("#define {}", name)
                } else {
                    format!("#define {} {}", name, val)
                }
            } else {
                format!("/* #undef {} */", name)
            }
        } else {
            line.to_string()
        };
        out.push_str(&l);
        out.push('\n');
    }
    for (k, v) in vars {
        out = out.replace(&format!("@{}@", k), v);
    }
    for l in out.lines() {
        let at: Vec<&str> = l.split('@').collect();
        assert!(
            at.len() < 3 || !at[1].chars().all(|c| c.is_ascii_uppercase() || c == '_'),
            "unsubstituted @VAR@ in generated header: {}",
            l
        );
    }
    out
}

/// Writes `$OUT_DIR/codes.rs` with one `pub const NAME: i32` per `JMESSAGE(...)` entry of jerror.h, numbered in
/// order (`JMSG_NOMESSAGE` = 0) exactly as the C `J_MESSAGE_CODE` enum is, plus `MESSAGE_NAMES`.
fn gen_message_codes(build: &cc::Build, out: &std::path::Path) {
    let probe = out.join("codes_probe.c");
    fs::write(
        &probe,
        "#include \"jpeglib.h\"\n#define JMESSAGE(code, string) @@ code\n#include \"jerror.h\"\n",
    )
    .unwrap();
    let mut cmd = build.get_compiler().to_command();
    cmd.arg("-E").arg("-P").arg(&probe);
    let o = cmd.output().expect("failed to run the C preprocessor");
    assert!(
        o.status.success(),
        "C preprocessor failed: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    let text = String::from_utf8(o.stdout).unwrap();
    let names: Vec<&str> = text
        .split("@@")
        .skip(1)
        .map(|chunk| {
            chunk
                .split_whitespace()
                .next()
                .expect("empty JMESSAGE entry")
        })
        .collect();
    assert!(
        names.first() == Some(&"JMSG_NOMESSAGE") && names.len() > 100,
        "unexpected jerror.h expansion"
    );
    let mut code = String::from("// @generated by build.rs from jerror.h\n");
    for (i, n) in names.iter().enumerate() {
        code.push_str(&format!("pub const {}: i32 = {};\n", n, i));
    }
    code.push_str(
        "/// Every message code name, indexed by code.\npub const MESSAGE_NAMES: &[&str] = &[\n",
    );
    for n in &names {
        code.push_str(&format!("    \"{}\",\n", n));
    }
    code.push_str("];\n");
    fs::write(out.join("codes.rs"), code).unwrap();
}
