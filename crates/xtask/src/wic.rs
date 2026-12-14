//! `check-wic-bindings`: checks crates/webp-imageio/src/wic_win32.rs against the mingw-w64 `wincodec.h`.
//!
//!  * every GUID constant is compared with the header's `DEFINE_GUID` of the same name (the header is the reference);
//!  * every COM vtable struct is turned into C `_Static_assert(offsetof(IFooVtbl, Method) == slot * sizeof(void*))`,
//!    compiled with `zig cc -c -target x86_64-windows-gnu` (and x86-windows-gnu) (or any clang/gcc that targets
//!    Windows), so a wrong method order or slot number fails the C compilation.
//!
//! Usage: cargo xtask check-wic-bindings <path to mingw-w64 include dir containing wincodec.h> [zig|compiler...]
//!        (zig ships those headers in lib/libc/include/any-windows-any; the compiler defaults to `zig cc`)

use crate::util::*;
use std::fs;
use std::process::Command;

/// All `0x...` literals of a string, as numbers.
pub fn parse_hex_args(s: &str) -> Vec<u128> {
    let mut out = Vec::new();
    let b = s.as_bytes();
    let mut i = 0;
    while i + 2 < b.len() + 0 && i < b.len() {
        if b[i] == b'0' && i + 1 < b.len() && b[i + 1] == b'x' {
            let mut j = i + 2;
            while j < b.len() && b[j].is_ascii_hexdigit() {
                j += 1;
            }
            if j > i + 2 {
                if let Ok(v) = u128::from_str_radix(&s[i + 2..j], 16) {
                    out.push(v);
                }
                i = j;
                continue;
            }
        }
        i += 1;
    }
    out
}

/// `pub const NAME: GUID = guid(ARGS);` (on one line) -> `(name, args)`.
pub fn guid_consts(src: &str) -> Vec<(String, String)> {
    const HEAD: &str = "pub const ";
    let mut out = Vec::new();
    let mut pos = 0;
    while let Some(i) = src[pos..].find(HEAD) {
        let start = pos + i;
        let mut c = Cur::new(src, start + HEAD.len());
        let parsed = (|| {
            let name = c.word()?;
            if !c.lit(": GUID = guid(") {
                return None;
            }
            let args_start = c.pos;
            let line_end = src[args_start..]
                .find('\n')
                .map_or(src.len(), |n| args_start + n);
            let close = src[args_start..line_end].find(");")? + args_start;
            c.pos = close + 2;
            Some((name.to_string(), src[args_start..close].to_string()))
        })();
        match parsed {
            Some(t) => {
                out.push(t);
                pos = c.pos;
            }
            None => pos = start + 1,
        }
    }
    out
}

/// The numbers of the header's `DEFINE_GUID(name, ...)`, if there is one.
pub fn header_guid(hdr: &str, name: &str) -> Option<Vec<u128>> {
    const HEAD: &str = "DEFINE_GUID(";
    let mut pos = 0;
    while let Some(i) = hdr[pos..].find(HEAD) {
        let start = pos + i;
        let mut c = Cur::new(hdr, start + HEAD.len());
        c.ws();
        if c.lit(name) {
            c.ws();
            if c.lit(",") {
                let close = hdr[c.pos..].find(')')? + c.pos;
                return Some(parse_hex_args(&hdr[c.pos..close]));
            }
        }
        pos = start + 1;
    }
    None
}

/// `interface!(IFoo, IFooVtbl {...\n});` -> `(iface, vtbl, body)`.
pub fn interfaces(src: &str) -> Vec<(String, String, String)> {
    const HEAD: &str = "interface!(";
    let mut out = Vec::new();
    let mut pos = 0;
    while let Some(i) = src[pos..].find(HEAD) {
        let start = pos + i;
        let mut c = Cur::new(src, start + HEAD.len());
        let parsed = (|| {
            let iface = c.word()?;
            if !c.lit(", ") {
                return None;
            }
            let vtbl = c.word()?;
            if !c.lit(" {") {
                return None;
            }
            let body_start = c.pos;
            let end = src[body_start..].find("\n});")? + body_start;
            c.pos = end + 4;
            Some((
                iface.to_string(),
                vtbl.to_string(),
                src[body_start..end].to_string(),
            ))
        })();
        match parsed {
            Some(t) => {
                out.push(t);
                pos = c.pos;
            }
            None => pos = start + 1,
        }
    }
    out
}

/// Field names of a vtable body: `^\s*(\w+)\s*:` at every line start (`\s*` may span lines).
pub fn field_names(body: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut pos = 0;
    loop {
        let mut c = Cur::new(body, pos);
        c.ws();
        let m = (|| {
            let w = c.word()?;
            c.ws();
            c.lit(":").then_some(())?;
            Some(w.to_string())
        })();
        if let Some(w) = m {
            out.push(w);
            pos = c.pos;
            // The next candidate is the following line start, as `^` requires.
            match body[pos..].find('\n') {
                Some(n) => pos += n + 1,
                None => break,
            }
        } else {
            match body[pos..].find('\n') {
                Some(n) => pos += n + 1,
                None => break,
            }
        }
    }
    out
}

/// `query_interface` -> `Queryinterface`-style: each `_`-separated part capitalised (first letter upper, rest lower).
pub fn camel(s: &str) -> String {
    s.split('_')
        .map(|p| {
            let mut cs = p.chars();
            match cs.next() {
                Some(f) => f.to_uppercase().collect::<String>() + &cs.as_str().to_lowercase(),
                None => String::new(),
            }
        })
        .collect()
}

pub fn run_cmd(args: &[String]) -> Result<i32> {
    let Some(inc) = args.first() else {
        return Err("usage: cargo xtask check-wic-bindings <include dir containing wincodec.h> [compiler...]".to_string());
    };
    let inc = std::path::PathBuf::from(inc);
    let cc: Vec<String> = if args.len() > 1 {
        args[1..].to_vec()
    } else {
        vec!["zig".into(), "cc".into()]
    };
    let here = root();
    let src = fs::read_to_string(here.join("crates/webp-imageio/src/wic_win32.rs"))
        .ctx("read wic_win32.rs")?;
    let hdr = fs::read_to_string(inc.join("wincodec.h")).ctx("read wincodec.h")?;

    // ---- GUIDs
    let mut bad = 0;
    let mut n_guid = 0;
    for (name, args) in guid_consts(&src) {
        let got = parse_hex_args(&args);
        if name == "GUID_NULL" {
            continue;
        }
        n_guid += 1;
        match header_guid(&hdr, &name) {
            None => {
                println!("GUID not found in header: {name}");
                bad += 1;
            }
            Some(want) if want != got => {
                let fmt = |v: &[u128]| {
                    format!(
                        "[{}]",
                        v.iter()
                            .map(|x| format!("'{x:#x}'"))
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                };
                println!("GUID MISMATCH {name} {} {}", fmt(&got), fmt(&want));
                bad += 1;
            }
            Some(_) => {}
        }
    }
    println!("{n_guid} GUIDs compared with wincodec.h, {bad} mismatches");

    // ---- vtables
    let mut checks = Vec::new();
    for (iface, vtbl, body) in interfaces(&src) {
        for (i, f) in field_names(&body).iter().enumerate() {
            checks.push((iface.clone(), vtbl.clone(), camel(f), 3 + i));
        }
    }
    let mut code = vec![
        "#define CINTERFACE".to_string(),
        "#define COBJMACROS".to_string(),
        "#include <stddef.h>".to_string(),
        "#include <windows.h>".to_string(),
        "#include <wincodec.h>".to_string(),
    ];
    for (iface, vtbl, meth, slot) in &checks {
        code.push(format!("_Static_assert(offsetof({vtbl}, {meth}) == {slot} * sizeof(void*), \"{iface}::{meth}\");"));
    }
    let d = std::env::temp_dir().join(format!(
        "xtask-wic-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |t| t.as_nanos())
    ));
    fs::create_dir_all(&d).ctx("mkdir temp dir")?;
    let result = (|| -> Result<()> {
        let f = d.join("slots.c");
        fs::write(&f, code.join("\n") + "\n").ctx("write slots.c")?;
        // one target with 8-byte pointers, one with 4-byte pointers
        for target in ["x86_64-windows-gnu", "x86-windows-gnu"] {
            let out = Command::new(&cc[0])
                .args(&cc[1..])
                .args(["-target", target, "-c", "-o"])
                .arg(d.join("slots.o"))
                .arg(format!("-I{}", inc.display()))
                .arg(&f)
                .env("ZIG_GLOBAL_CACHE_DIR", &d) // keep zig's cache out of $HOME
                .env("ZIG_LOCAL_CACHE_DIR", &d)
                .output()
                .map_err(|e| format!("cannot run {}: {e}", cc[0]))?;
            if !out.status.success() {
                let err = String::from_utf8_lossy(&out.stderr);
                println!("{}", err.chars().take(3000).collect::<String>());
                bad += 1;
            }
            println!(
                "{} vtable slots checked by the C compiler ({target}): {}",
                checks.len(),
                if out.status.success() { "OK" } else { "FAILED" }
            );
        }
        Ok(())
    })();
    let _ = fs::remove_dir_all(&d);
    result?;
    Ok(if bad > 0 { 1 } else { 0 })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_literals() {
        assert_eq!(
            parse_hex_args("0xcacaf262, 0x9370, [0xa1, 0x3b]"),
            vec![0xcacaf262, 0x9370, 0xa1, 0x3b]
        );
        assert_eq!(parse_hex_args("none"), Vec::<u128>::new());
    }

    #[test]
    fn guid_constants_and_header() {
        let src = "pub const IID_A: GUID = guid(0x1, 0x2, 0x3, [0x4, 0x5]);\nlet x = 1;\npub const GUID_NULL: GUID = guid(0, 0, 0, [0; 8]);\n";
        let g = guid_consts(src);
        assert_eq!(g.len(), 2);
        assert_eq!(g[0].0, "IID_A");
        assert_eq!(parse_hex_args(&g[0].1), vec![1, 2, 3, 4, 5]);
        let hdr =
            "DEFINE_GUID(IID_B, 0x9, 0x9);\nDEFINE_GUID( IID_A ,\n 0x1, 0x2, 0x3,\n 0x4, 0x5);";
        assert_eq!(header_guid(hdr, "IID_A"), Some(vec![1, 2, 3, 4, 5]));
        assert_eq!(header_guid(hdr, "IID_C"), None);
    }

    #[test]
    fn vtables() {
        let src = "interface!(IFoo, IFooVtbl {\n    query_interface: unsafe extern \"system\" fn(),\n    add_ref: fn(),\n    get_thing: fn(\n        a: i32,\n    ),\n});\n";
        let i = interfaces(src);
        assert_eq!(i.len(), 1);
        assert_eq!((i[0].0.as_str(), i[0].1.as_str()), ("IFoo", "IFooVtbl"));
        // As the original regex did, a parameter name at the start of a continuation line counts as a field.
        assert_eq!(
            field_names(&i[0].2),
            vec!["query_interface", "add_ref", "get_thing", "a"]
        );
        assert_eq!(camel("get_container_format"), "GetContainerFormat");
        assert_eq!(camel("query_interface"), "QueryInterface");
    }
}
