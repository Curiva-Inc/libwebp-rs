// Port of examples/example_util.c and example_util.h (libwebp).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! Helpers shared by the CLI tools: C-style number parsing (`strtoul`/`strtod` semantics), comma-separated
//! integer lists, file reading and `@file` style command-line expansion.
use crate::imageio_util::img_io_util_read_file;

// strtoul-like parse: leading whitespace, optional sign, base prefix, digits. Returns (value, bytes consumed);
// consumed == 0 when no conversion could be performed ("end == v").
fn strtoul(s: &[u8], base: i32) -> (u64, usize) {
    let mut p = 0;
    while p < s.len() && matches!(s[p], b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r') {
        p += 1;
    }
    let mut neg = false;
    if p < s.len() && (s[p] == b'+' || s[p] == b'-') {
        neg = s[p] == b'-';
        p += 1;
    }
    let mut base = base as u32;
    let has_hex_prefix = p + 2 < s.len() + 0
        && s[p] == b'0'
        && (s[p + 1] | 0x20) == b'x'
        && s[p + 2].is_ascii_hexdigit();
    if (base == 0 || base == 16) && has_hex_prefix {
        p += 2;
        base = 16;
    } else if base == 0 {
        base = if p < s.len() && s[p] == b'0' { 8 } else { 10 };
    }
    let start = p;
    let mut v: u64 = 0;
    let mut overflow = false;
    while p < s.len() {
        let d = match s[p] {
            c @ b'0'..=b'9' => (c - b'0') as u32,
            c @ b'a'..=b'z' => (c - b'a') as u32 + 10,
            c @ b'A'..=b'Z' => (c - b'A') as u32 + 10,
            _ => break,
        };
        if d >= base {
            break;
        }
        match v
            .checked_mul(base as u64)
            .and_then(|x| x.checked_add(d as u64))
        {
            Some(x) => v = x,
            None => overflow = true,
        }
        p += 1;
    }
    if p == start {
        // no digits: C returns 0 with end == nptr (a lone "0x" parses the "0")
        return (0, 0);
    }
    if overflow {
        return (u64::MAX, p);
    }
    (if neg { v.wrapping_neg() } else { v }, p)
}

// C: example_util.c:ExUtilGetUInt
pub fn ex_util_get_uint(v: Option<&str>, base: i32, error: Option<&mut i32>) -> u32 {
    let (n, consumed) = match v {
        Some(s) => {
            // C strings stop at an embedded NUL.
            let b = s.as_bytes();
            let b = &b[..b.iter().position(|&c| c == 0).unwrap_or(b.len())];
            let (n, c) = strtoul(b, base);
            (n as u32, c)
        }
        None => (0, 0),
    };
    // `end == v`: with `v == NULL`, `end` stays NULL so the comparison is true as well.
    if consumed == 0 {
        if let Some(e) = error {
            if *e == 0 {
                *e = 1;
                eprintln!("Error! '{}' is not an integer.", v.unwrap_or("(null)"));
            }
        }
    }
    n
}

// C: example_util.c:ExUtilGetInt
pub fn ex_util_get_int(v: Option<&str>, base: i32, error: Option<&mut i32>) -> i32 {
    ex_util_get_uint(v, base, error) as i32
}

// C: example_util.c:ExUtilGetInts. Returns the number of parsed values, or -1 on error.
pub fn ex_util_get_ints(v: Option<&str>, base: i32, max_output: i32, output: &mut [i32]) -> i32 {
    let mut error = 0;
    let mut v = v;
    let mut n = 0;
    while v.is_some() && n < max_output {
        let value = ex_util_get_int(v, base, Some(&mut error));
        if error != 0 {
            return -1;
        }
        output[n as usize] = value;
        v = v.and_then(|s| s.find(',').map(|i| &s[i + 1..])); // skip over the trailing ','
        n += 1;
    }
    n
}

// strtod-like prefix parse: returns (value, bytes consumed), 0 consumed when nothing parsed.
fn strtod(s: &[u8]) -> (f64, usize) {
    let mut p = 0;
    while p < s.len() && matches!(s[p], b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r') {
        p += 1;
    }
    let start = p;
    if p < s.len() && (s[p] == b'+' || s[p] == b'-') {
        p += 1;
    }
    let lower: Vec<u8> = s[p..].iter().map(|c| c.to_ascii_lowercase()).collect();
    for word in [&b"infinity"[..], b"inf", b"nan"] {
        if lower.starts_with(word) {
            let end = p + word.len();
            let txt = std::str::from_utf8(&s[start..end]).unwrap_or("");
            return (txt.parse::<f64>().unwrap_or(f64::NAN), end);
        }
    }
    let digits_start = p;
    let mut nd = 0;
    while p < s.len() && s[p].is_ascii_digit() {
        p += 1;
        nd += 1;
    }
    if p < s.len() && s[p] == b'.' {
        p += 1;
        while p < s.len() && s[p].is_ascii_digit() {
            p += 1;
            nd += 1;
        }
    }
    if nd == 0 {
        let _ = digits_start;
        return (0.0, 0);
    }
    if p < s.len() && (s[p] | 0x20) == b'e' {
        let mut q = p + 1;
        if q < s.len() && (s[q] == b'+' || s[q] == b'-') {
            q += 1;
        }
        if q < s.len() && s[q].is_ascii_digit() {
            while q < s.len() && s[q].is_ascii_digit() {
                q += 1;
            }
            p = q;
        }
    }
    let txt = std::str::from_utf8(&s[start..p]).unwrap_or("0");
    (txt.parse::<f64>().unwrap_or(0.0), p)
}

// C: example_util.c:ExUtilGetFloat
pub fn ex_util_get_float(v: Option<&str>, error: Option<&mut i32>) -> f32 {
    let (f, consumed) = match v {
        Some(s) => {
            let b = s.as_bytes();
            let b = &b[..b.iter().position(|&c| c == 0).unwrap_or(b.len())];
            let (f, c) = strtod(b);
            (f as f32, c)
        }
        None => (0.0, 0),
    };
    if consumed == 0 {
        if let Some(e) = error {
            if *e == 0 {
                *e = 1;
                eprintln!(
                    "Error! '{}' is not a floating point number.",
                    v.unwrap_or("(null)")
                );
            }
        }
    }
    f
}

// C: example_util.c:ExUtilReadFileToWebPData (`WebPData` is an owned byte vector here)
pub fn ex_util_read_file_to_webp_data(filename: &str) -> Option<Vec<u8>> {
    img_io_util_read_file(Some(filename))
}

/// C: `CommandLineArguments`. `argv` owns its strings; `own_argv` records that they came from a file.
#[derive(Clone, Debug, Default)]
pub struct CommandLineArguments {
    pub argv: Vec<String>,
    pub own_argv: bool,
}

impl CommandLineArguments {
    /// C: `args->argc`.
    pub fn argc(&self) -> usize {
        self.argv.len()
    }
}

const MAX_ARGC: usize = 16384;

// C: example_util.c:ExUtilInitCommandLineArguments. A lone argument that does not start with '-' is read as a
// file of whitespace-separated arguments.
pub fn ex_util_init_command_line_arguments(argv: &[String]) -> Option<CommandLineArguments> {
    let mut args = CommandLineArguments {
        argv: argv.to_vec(),
        own_argv: false,
    };
    if argv.len() == 1 && !argv[0].starts_with('-') {
        let data = ex_util_read_file_to_webp_data(&argv[0])?;
        args.own_argv = true;
        args.argv.clear();
        // strtok(sep = " \t\r\n\f\v"): runs of separators collapse; the buffer ends at the first NUL.
        let end = data.iter().position(|&c| c == 0).unwrap_or(data.len());
        for tok in data[..end]
            .split(|c| matches!(c, b' ' | b'\t' | b'\r' | b'\n' | 0x0c | 0x0b))
            .filter(|t| !t.is_empty())
        {
            if args.argv.len() == MAX_ARGC {
                eprintln!("ERROR: Arguments limit {MAX_ARGC} reached");
                return None;
            }
            args.argv.push(String::from_utf8_lossy(tok).into_owned());
        }
    }
    Some(args)
}

// C: example_util.c:ExUtilDeleteCommandLineArguments (ownership makes this a reset)
pub fn ex_util_delete_command_line_arguments(args: &mut CommandLineArguments) {
    *args = CommandLineArguments::default();
}
