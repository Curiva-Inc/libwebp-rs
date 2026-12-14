// Compares the libwebp_rs staticlib's exported symbols with the WEBP_EXTERN functions of the ORIGINAL headers
// (src/webp/{decode,encode,mux,demux,types}.h). Mirrors the libwebp public C API; BSD-3-Clause (libwebp).
mod common;

use std::collections::BTreeSet;
use std::process::Command;

/// Header functions that are intentionally not exported by libwebp_rs (none at present).
const INTENTIONALLY_MISSING: &[&str] = &[];

/// Names present in the staticlib that are not WEBP_EXTERN header functions but are part of this crate's
/// own implementation of the C ABI: internal (non-public) libwebp symbols that upstream's own test suite links
/// against (see `internal.rs` and `upstream-tests/`); they are not part of the public ABI.
const EXTRA_ALLOWED: &[&str] = &[
    "WebPAllocateDecBuffer",
    "WebPAnimEncoderRefineRect",
    "WebPEncodingSetError",
    "WebPISetIOHooks",
    "WebPPictureAllocARGB",
    "WebPReplaceTransparentPixels",
    "WebPRescalerGetScaledDimensions",
    "WebPSafeCalloc",
    "WebPSafeMalloc",
    "WebPValidateAllocatedPicture",
    "WebPValidatePicture",
];

fn header_functions() -> BTreeSet<String> {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../oracle/libwebp/src/webp");
    let mut out = BTreeSet::new();
    for h in ["decode.h", "encode.h", "mux.h", "demux.h", "types.h"] {
        let text = std::fs::read_to_string(format!("{root}/{h}")).unwrap();
        // Strip comments and preprocessor lines, then flatten whitespace so multi-line declarations match.
        let mut flat = String::new();
        let mut in_block = false;
        for line in text.lines() {
            let mut l = line.to_string();
            if in_block {
                match l.find("*/") {
                    Some(i) => {
                        l = l[i + 2..].to_string();
                        in_block = false;
                    }
                    None => continue,
                }
            }
            // A `//` comment that starts before any `/*` hides it (encode.h has "*y/*u/*v" in one).
            if let (Some(a), Some(b)) = (l.find("//"), l.find("/*")) {
                if a < b {
                    l.truncate(a);
                }
            }
            while let Some(i) = l.find("/*") {
                match l[i..].find("*/") {
                    Some(j) => l.replace_range(i..i + j + 2, " "),
                    None => {
                        l.truncate(i);
                        in_block = true;
                    }
                }
            }
            if let Some(i) = l.find("//") {
                l.truncate(i);
            }
            if l.trim_start().starts_with('#') {
                continue;
            }
            flat.push_str(&l);
            flat.push(' ');
        }
        let mut rest = flat.as_str();
        while let Some(i) = rest.find("WEBP_EXTERN") {
            rest = &rest[i + "WEBP_EXTERN".len()..];
            // The declaration runs to the first '(' ; the function name is the identifier just before it.
            let Some(p) = rest.find('(') else { break };
            let head = rest[..p].trim_end();
            let name: String = head
                .chars()
                .rev()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            // `WEBP_EXTERN(type)` style macros would show up with an empty head; none exist in these headers.
            if name.starts_with("WebP") {
                out.insert(name);
            }
        }
    }
    out
}

fn staticlib_symbols() -> BTreeSet<String> {
    let rs = &common::libs().rs_lib;
    let out = Command::new("nm")
        .args(["-g", "--defined-only"])
        .arg(rs)
        .output()
        .expect("run nm");
    assert!(out.status.success(), "nm failed");
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| {
            let mut it = l.split_whitespace();
            let (_, kind, name) = (it.next()?, it.next()?, it.next()?);
            (kind == "T" || kind == "t" || kind == "W").then(|| name.to_string())
        })
        .collect()
}

#[test]
fn staticlib_exports_every_header_function() {
    let wanted = header_functions();
    // Sanity: the parser found the API (guards against a silently empty header scan).
    assert!(
        wanted.len() >= 100,
        "only {} WEBP_EXTERN functions parsed: {wanted:?}",
        wanted.len()
    );
    for must in [
        "WebPMalloc",
        "WebPFree",
        "WebPGetFeaturesInternal",
        "WebPMuxSetAnimationParams",
        "WebPDecode",
        "WebPEncode",
    ] {
        assert!(wanted.contains(must), "header scan missed {must}");
    }
    let have = staticlib_symbols();
    let missing: Vec<&String> = wanted
        .iter()
        .filter(|n| !have.contains(*n) && !INTENTIONALLY_MISSING.contains(&n.as_str()))
        .collect();
    println!(
        "symbols: {} header functions, {} exported by libwebp_rs, {} intentionally missing",
        wanted.len(),
        wanted.iter().filter(|n| have.contains(*n)).count(),
        INTENTIONALLY_MISSING.len()
    );
    assert!(
        missing.is_empty(),
        "header functions missing from libwebp_rs: {missing:?}"
    );
    for n in INTENTIONALLY_MISSING {
        assert!(
            wanted.contains(*n),
            "INTENTIONALLY_MISSING lists {n}, which is not a header function"
        );
    }
    // Everything the crate exports under a libwebp-looking name must be a header function (no stray `WebP*`).
    let stray: Vec<&String> = have
        .iter()
        .filter(|n| {
            n.starts_with("WebP") && !wanted.contains(*n) && !EXTRA_ALLOWED.contains(&n.as_str())
        })
        .collect();
    assert!(
        stray.is_empty(),
        "libwebp_rs exports WebP* names that are not in the public headers: {stray:?}"
    );
}
