// Port of examples/example_util.c and imageio/imageio_util.c.
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! String parsing with C `strtoul`/`strtod` semantics, and file helpers.

use crate::{err, Ctx};

/// Parses like C `strtoul(v, &end, base)`; returns `(value as unsigned long, consumed_any_digit)`.
fn strtoul(v: &str, base: u32) -> (u64, bool) {
    let b = v.as_bytes();
    let mut i = 0;
    while i < b.len() && matches!(b[i], b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r') {
        i += 1;
    }
    let mut neg = false;
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        neg = b[i] == b'-';
        i += 1;
    }
    let mut base = base;
    let has_hex_prefix = i + 2 < b.len()
        && b[i] == b'0'
        && (b[i + 1] == b'x' || b[i + 1] == b'X')
        && b[i + 2].is_ascii_hexdigit();
    if (base == 0 || base == 16) && has_hex_prefix {
        i += 2;
        base = 16;
    } else if base == 0 {
        base = if i < b.len() && b[i] == b'0' { 8 } else { 10 };
    }
    let start = i;
    let mut val: u64 = 0;
    let mut overflow = false;
    while i < b.len() {
        let d = match (b[i] as char).to_digit(36) {
            Some(d) if d < base => d as u64,
            _ => break,
        };
        match val.checked_mul(base as u64).and_then(|x| x.checked_add(d)) {
            Some(x) => val = x,
            None => overflow = true,
        }
        i += 1;
    }
    if i == start {
        return (0, false);
    }
    if overflow {
        return (u64::MAX, true); // ULONG_MAX (also for negative overflow)
    }
    (if neg { val.wrapping_neg() } else { val }, true)
}

/// C: example_util.c:ExUtilGetUInt.
pub fn get_uint(ctx: &mut Ctx, v: Option<&str>, base: u32, error: &mut bool) -> u32 {
    let (n, ok) = match v {
        Some(s) => strtoul(s, base),
        None => (0, false),
    };
    if !ok && !*error {
        *error = true;
        err!(
            ctx,
            "Error! '{}' is not an integer.\n",
            v.unwrap_or("(null)")
        );
    }
    n as u32
}

/// C: example_util.c:ExUtilGetInt.
pub fn get_int(ctx: &mut Ctx, v: &str, base: u32, error: &mut bool) -> i32 {
    get_uint(ctx, Some(v), base, error) as i32
}

/// C: example_util.c:ExUtilGetInts. Returns the number of parsed integers or -1.
pub fn get_ints(ctx: &mut Ctx, v: &str, base: u32, max_output: usize, output: &mut [i32]) -> i32 {
    let mut error = false;
    let mut cur = Some(v);
    let mut n = 0usize;
    while let Some(s) = cur {
        if n >= max_output {
            break;
        }
        let value = get_int(ctx, s, base, &mut error);
        if error {
            return -1;
        }
        output[n] = value;
        n += 1;
        cur = s.find(',').map(|p| &s[p + 1..]);
    }
    n as i32
}

/// Longest prefix of `s` that C `strtod` would accept, with its value.
fn strtod(s: &str) -> Option<f64> {
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() && matches!(b[i], b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r') {
        i += 1;
    }
    let start = i;
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        i += 1;
    }
    let rest = s[i..].to_ascii_lowercase();
    let neg = b.get(start) == Some(&b'-');
    if rest.starts_with("infinity") || rest.starts_with("inf") {
        return Some(if neg {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        });
    }
    if rest.starts_with("nan") {
        return Some(f64::NAN);
    }
    let digits_start = i;
    let mut nd = 0;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
        nd += 1;
    }
    if i < b.len() && b[i] == b'.' {
        i += 1;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
            nd += 1;
        }
    }
    if nd == 0 {
        return None;
    }
    let mut end = i;
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        let mut j = i + 1;
        if j < b.len() && (b[j] == b'+' || b[j] == b'-') {
            j += 1;
        }
        let es = j;
        while j < b.len() && b[j].is_ascii_digit() {
            j += 1;
        }
        if j > es {
            end = j;
        }
    }
    let _ = digits_start;
    s[start..end].parse::<f64>().ok()
}

/// C: example_util.c:ExUtilGetFloat.
pub fn get_float(ctx: &mut Ctx, v: &str, error: &mut bool) -> f32 {
    match strtod(v) {
        Some(f) => f as f32,
        None => {
            if !*error {
                *error = true;
                err!(ctx, "Error! '{}' is not a floating point number.\n", v);
            }
            0.0
        }
    }
}

/// C: imageio_util.c:ImgIoUtilReadFile (reads stdin for "-").
pub fn read_file(ctx: &mut Ctx, name: &str) -> Option<Vec<u8>> {
    if name == "-" {
        // ImgIoUtilReadFromStdin: a second read sees EOF.
        if ctx.stdin_used {
            return Some(Vec::new());
        }
        ctx.stdin_used = true;
        return Some(std::mem::take(&mut ctx.stdin));
    }
    match std::fs::read(name) {
        // fread(buf, 0, 1, f) == 1 is false in C: an empty file is reported as a read failure.
        Ok(d) if d.is_empty() => {
            err!(ctx, "Could not read 0 bytes of data from file {}\n", name);
            None
        }
        Ok(d) => Some(d),
        Err(e)
            if e.kind() == std::io::ErrorKind::NotFound
                || e.kind() == std::io::ErrorKind::PermissionDenied =>
        {
            err!(ctx, "cannot open input file '{}'\n", name);
            None
        }
        Err(_) => {
            err!(ctx, "Could not read 0 bytes of data from file {}\n", name);
            None
        }
    }
}

/// C: example_util.c:ExUtilInitCommandLineArguments. A single argument not starting with '-' names a file that is
/// tokenised into the arguments. Returns `None` on failure.
pub fn init_command_line_arguments(ctx: &mut Ctx, args: &[String]) -> Option<Vec<String>> {
    const MAX_ARGC: usize = 16384;
    if args.len() == 1 && !args[0].starts_with('-') {
        let data = read_file(ctx, &args[0])?;
        let mut out = Vec::new();
        // strtok on " \t\r\n\f\v", stops at the first NUL byte (C string).
        let end = data.iter().position(|&c| c == 0).unwrap_or(data.len());
        for tok in data[..end].split(|c| matches!(c, b' ' | b'\t' | b'\r' | b'\n' | 0x0c | 0x0b)) {
            if tok.is_empty() {
                continue;
            }
            if out.len() == MAX_ARGC {
                err!(ctx, "ERROR: Arguments limit {} reached\n", MAX_ARGC);
                return None;
            }
            out.push(String::from_utf8_lossy(tok).into_owned());
        }
        return Some(out);
    }
    Some(args.to_vec())
}

/// C: imageio_util.c:ImgIoUtilWriteFile. Writes `data` to the file `name` ("-" = stdout).
/// Returns false when the file cannot be created or written.
pub fn write_file(ctx: &mut Ctx, name: &str, data: &[u8]) -> bool {
    if name == "-" {
        ctx.stdout.extend_from_slice(data);
        return true;
    }
    match std::fs::File::create(name) {
        Ok(mut f) => std::io::Write::write_all(&mut f, data).is_ok(),
        Err(_) => {
            err!(ctx, "Error! Cannot open output file '{}'\n", name);
            false
        }
    }
}
