//! `gen-libtiff-tables`: crates/rs-libtiff/src/{consts,fieldtab,fax3sm}.rs from the pinned libtiff sources
//! (`third_party/libtiff`, see `cargo xtask fetch-libtiff`). Mechanical data only: the tag/value constants of
//! tiff.h, the field-info tables (tif_dirinfo.c, tif_fax3.c, tif_predict.c, tif_jpeg.c, tif_zip.c) and the CCITT
//! state tables of tif_fax3sm.c.

use crate::util::*;
use std::collections::HashMap;
use std::fs;
use std::path::Path;

/// Named integer values in definition order (a re-definition keeps the original position).
#[derive(Default)]
struct Vals {
    order: Vec<String>,
    map: HashMap<String, i128>,
}

impl Vals {
    fn set(&mut self, k: &str, v: i128) {
        if self.map.insert(k.to_string(), v).is_none() {
            self.order.push(k.to_string());
        }
    }
    fn get(&self, k: &str) -> Option<i128> {
        self.map.get(k).copied()
    }
    fn iter(&self) -> impl Iterator<Item = (&String, i128)> {
        self.order.iter().map(|k| (k, self.map[k]))
    }
}

// ---- C constant expressions ------------------------------------------------------------------------------------

/// Removes `(uint32_t)`, `(int)`, `(unsigned)` style casts.
fn remove_casts(s: &str) -> String {
    let mut out = String::new();
    let mut i = 0;
    while i < s.len() {
        if s[i..].starts_with('(') {
            if let Some(end) = cast_len(&s[i..]) {
                i += end;
                continue;
            }
        }
        let ch = s[i..].chars().next().expect("index is inside the string");
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// Length of a leading `(` ws* (uint<N>_t | int | unsigned) ws* `)`, if the string starts with one.
fn cast_len(s: &str) -> Option<usize> {
    let mut c = Cur::new(s, 0);
    if !c.lit("(") {
        return None;
    }
    c.ws();
    let save = c.pos;
    let mut ok = false;
    if c.lit("uint") && c.digits().is_some() && c.lit("_t") {
        ok = true;
    } else {
        c.pos = save;
        if c.lit("int") || c.lit("unsigned") {
            ok = true;
        }
    }
    if !ok {
        return None;
    }
    c.ws();
    if c.lit(")") {
        Some(c.pos)
    } else {
        None
    }
}

struct Parser<'a> {
    toks: Vec<Tok>,
    i: usize,
    vals: &'a Vals,
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Num(i128),
    Ident(String),
    Op(&'static str),
}

fn lex(s: &str) -> Result<Vec<Tok>> {
    let b: Vec<char> = s.chars().collect();
    let mut i = 0;
    let mut toks = Vec::new();
    while i < b.len() {
        let c = b[i];
        if c.is_whitespace() {
            i += 1;
        } else if c.is_ascii_digit() {
            let start = i;
            let hex = c == '0' && matches!(b.get(i + 1), Some('x'));
            let value: i128;
            if hex {
                i += 2;
                let ds = i;
                while i < b.len() && b[i].is_ascii_hexdigit() {
                    i += 1;
                }
                if i == ds {
                    return Err("bad hex literal".to_string());
                }
                value = i128::from_str_radix(&b[ds..i].iter().collect::<String>(), 16)
                    .map_err(|e| e.to_string())?;
            } else {
                while i < b.len() && b[i].is_ascii_digit() {
                    i += 1;
                }
                let text: String = b[start..i].iter().collect();
                // Python rejects leading zeros in decimal literals ("010").
                if text.len() > 1 && text.starts_with('0') && text.chars().any(|d| d != '0') {
                    return Err("leading zeros in decimal literal".to_string());
                }
                value = text.parse::<i128>().map_err(|e| e.to_string())?;
            }
            // C integer suffixes.
            while i < b.len() && matches!(b[i], 'u' | 'U' | 'l' | 'L') {
                i += 1;
            }
            if i < b.len() && is_word(b[i]) {
                return Err("bad numeric literal".to_string());
            }
            toks.push(Tok::Num(value));
        } else if is_word(c) {
            let start = i;
            while i < b.len() && is_word(b[i]) {
                i += 1;
            }
            toks.push(Tok::Ident(b[start..i].iter().collect()));
        } else {
            let two: String = b[i..(i + 2).min(b.len())].iter().collect();
            let op = match two.as_str() {
                "<<" => Some("<<"),
                ">>" => Some(">>"),
                _ => None,
            };
            if let Some(op) = op {
                toks.push(Tok::Op(op));
                i += 2;
                continue;
            }
            let op = match c {
                '(' => "(",
                ')' => ")",
                '|' => "|",
                '&' => "&",
                '^' => "^",
                '+' => "+",
                '-' => "-",
                '*' => "*",
                '~' => "~",
                _ => return Err(format!("unsupported character {c:?}")),
            };
            toks.push(Tok::Op(op));
            i += 1;
        }
    }
    Ok(toks)
}

impl Parser<'_> {
    fn peek_op(&self) -> Option<&'static str> {
        match self.toks.get(self.i) {
            Some(Tok::Op(o)) => Some(o),
            _ => None,
        }
    }

    fn level(&mut self, ops: &[&str], next: fn(&mut Self) -> Result<i128>) -> Result<i128> {
        let mut l = next(self)?;
        while let Some(op) = self.peek_op() {
            if !ops.contains(&op) {
                break;
            }
            self.i += 1;
            let r = next(self)?;
            l = match op {
                "|" => l | r,
                "^" => l ^ r,
                "&" => l & r,
                "<<" => {
                    if !(0..=120).contains(&r) {
                        return Err("bad shift count".to_string());
                    }
                    l.checked_shl(r as u32).ok_or("shift overflow")?
                }
                ">>" => {
                    if !(0..=127).contains(&r) {
                        return Err("bad shift count".to_string());
                    }
                    l >> r
                }
                "+" => l.checked_add(r).ok_or("overflow")?,
                "-" => l.checked_sub(r).ok_or("overflow")?,
                "*" => l.checked_mul(r).ok_or("overflow")?,
                _ => unreachable!("operator table"),
            };
        }
        Ok(l)
    }

    fn or(&mut self) -> Result<i128> {
        self.level(&["|"], Self::xor)
    }
    fn xor(&mut self) -> Result<i128> {
        self.level(&["^"], Self::and)
    }
    fn and(&mut self) -> Result<i128> {
        self.level(&["&"], Self::shift)
    }
    fn shift(&mut self) -> Result<i128> {
        self.level(&["<<", ">>"], Self::add)
    }
    fn add(&mut self) -> Result<i128> {
        self.level(&["+", "-"], Self::mul)
    }
    fn mul(&mut self) -> Result<i128> {
        self.level(&["*"], Self::unary)
    }
    fn unary(&mut self) -> Result<i128> {
        match self.peek_op() {
            Some("-") => {
                self.i += 1;
                Ok(-self.unary()?)
            }
            Some("+") => {
                self.i += 1;
                self.unary()
            }
            Some("~") => {
                self.i += 1;
                Ok(!self.unary()?)
            }
            _ => self.primary(),
        }
    }
    fn primary(&mut self) -> Result<i128> {
        let t = self
            .toks
            .get(self.i)
            .cloned()
            .ok_or("unexpected end of expression")?;
        self.i += 1;
        match t {
            Tok::Num(n) => Ok(n),
            Tok::Ident(name) => self
                .vals
                .get(&name)
                .ok_or_else(|| format!("name {name:?} is not defined")),
            Tok::Op("(") => {
                let v = self.or()?;
                if self.peek_op() == Some(")") {
                    self.i += 1;
                    Ok(v)
                } else {
                    Err("missing )".to_string())
                }
            }
            Tok::Op(o) => Err(format!("unexpected {o:?}")),
        }
    }
}

/// Evaluates a C constant expression over the known names (integer literals with C suffixes, `<<`, `|`, ...).
fn evalc(expr: &str, vals: &Vals) -> Result<i128> {
    let e = remove_delimited(expr, "/*", "*/");
    let e = remove_casts(e.trim());
    let toks = lex(&e)?;
    let mut p = Parser { toks, i: 0, vals };
    let v = p.or()?;
    if p.i != p.toks.len() {
        return Err("trailing tokens".to_string());
    }
    Ok(v)
}

/// `^#define\s+NAME\s+REST` with NAME = `[A-Za-z_][A-Za-z0-9_]*`: `(name, rest)`.
fn parse_define(line: &str) -> Option<(&str, &str)> {
    let mut c = Cur::new(line, 0);
    if !c.lit("#define") {
        return None;
    }
    c.take_while(char::is_whitespace)?;
    let first = c.peek()?;
    if !(first.is_ascii_alphabetic() || first == '_') {
        return None;
    }
    let name = c.take_while(|ch| ch.is_ascii_alphanumeric() || ch == '_')?;
    c.take_while(char::is_whitespace)?;
    Some((name, c.rest()))
}

/// The `#define`s of tif_dir.h / tiffio.h that matter: `FIELD_*`, `TIFF_ANY`, `TIFF_VARIABLE2`, `TIFF_VARIABLE`,
/// `TIFF_SPP`, with a value of `[-0-9]+` or `TIFF_NOTYPE`.
fn parse_field_define(line: &str) -> Option<(&str, i128)> {
    let mut c = Cur::new(line, 0);
    if !c.lit("#define") {
        return None;
    }
    c.take_while(char::is_whitespace)?;
    let name = c.take_while(is_word)?;
    let field = name.strip_prefix("FIELD_").is_some_and(|t| {
        !t.is_empty()
            && t.chars()
                .all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == '_')
    });
    if !(field
        || matches!(
            name,
            "TIFF_ANY" | "TIFF_VARIABLE2" | "TIFF_VARIABLE" | "TIFF_SPP"
        ))
    {
        return None;
    }
    c.take_while(char::is_whitespace)?;
    let rest = c.rest();
    // `([-0-9]+|TIFF_NOTYPE)\b`
    let run: usize = rest
        .chars()
        .take_while(|ch| *ch == '-' || ch.is_ascii_digit())
        .count();
    let boundary = |n: usize| {
        let before = rest[..n].chars().next_back().is_some_and(is_word);
        let after = rest[n..].chars().next().is_some_and(is_word);
        before != after
    };
    for n in (1..=run).rev() {
        if boundary(n) {
            return rest[..n].parse::<i128>().ok().map(|v| (name, v));
        }
    }
    if rest.starts_with("TIFF_NOTYPE") && boundary("TIFF_NOTYPE".len()) {
        return Some((name, 0));
    }
    None
}

/// `^#define\s+(FIELD_[A-Z0-9_]+)\s+\(FIELD_CODEC \+ (\d+)\)`.
fn parse_codec_define(line: &str) -> Option<(&str, i128)> {
    let mut c = Cur::new(line, 0);
    if !c.lit("#define") {
        return None;
    }
    c.take_while(char::is_whitespace)?;
    let start = c.pos;
    if !c.lit("FIELD_") {
        return None;
    }
    c.take_while(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == '_')?;
    let name = &line[start..c.pos];
    c.take_while(char::is_whitespace)?;
    if !c.lit("(FIELD_CODEC + ") {
        return None;
    }
    let n = c.digits()?;
    if !c.lit(")") {
        return None;
    }
    Some((name, n.parse().ok()?))
}

// ---- field tables ----------------------------------------------------------------------------------------------

struct Entry {
    tag: String,
    rc: String,
    wc: String,
    ty: String,
    setget: String,
    bit: String,
    ok: String,
    pc: String,
    name: String,
}

/// The body of `static const TIFFField <name>[] = { ... };`.
fn table_body<'a>(txt: &'a str, name: &str) -> Option<&'a str> {
    const HEAD: &str = "static const TIFFField";
    let mut pos = 0;
    while let Some(i) = txt[pos..].find(HEAD) {
        let start = pos + i;
        let mut c = Cur::new(txt, start + HEAD.len());
        let ok = (|| {
            c.take_while(char::is_whitespace)?;
            if !c.lit(name) || !c.lit("[]") {
                return None;
            }
            c.ws();
            if !c.lit("=") {
                return None;
            }
            c.ws();
            c.lit("{").then_some(())
        })();
        if ok.is_some() {
            let b = c.pos;
            // Prefer the end marker `\n};`, fall back to the first `};`.
            let end = txt[b..].find("\n};").or_else(|| txt[b..].find("};"))?;
            return Some(&txt[b..b + end]);
        }
        pos = start + 1;
    }
    None
}

fn parse_entries(body: &str) -> Result<Vec<Entry>> {
    let mut ents = Vec::new();
    let mut pos = 0;
    while let Some(i) = body[pos..].find('{') {
        let p = pos + i;
        match try_entry(body, p) {
            Some((end, e)) => {
                ents.push(e?);
                pos = end;
            }
            None => pos = p + 1,
        }
    }
    Ok(ents)
}

/// One entry `{ TAG, rest..., NULL }` / `{ TAG, rest..., (TIFFFieldArray *)&name }` starting at the `{` at `p`.
fn try_entry(body: &str, p: usize) -> Option<(usize, Result<Entry>)> {
    let mut c = Cur::new(body, p + 1);
    c.ws();
    let tag = c.take_while(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == '_')?;
    c.ws();
    if !c.lit(",") {
        return None;
    }
    let rest_start = c.pos;
    let brace = body[rest_start..].find(['{', '}'])? + rest_start;
    if !body[brace..].starts_with('}') {
        return None;
    }
    let seg = &body[rest_start..brace];
    let comma = seg.rfind(',')?;
    let mut t = Cur::new(seg, comma + 1);
    t.ws();
    if !t.lit("NULL") {
        if !t.lit("(TIFFFieldArray *)&") || t.word().is_none() {
            return None;
        }
    }
    t.ws();
    if t.pos != seg.len() {
        return None;
    }
    let rest = &seg[..comma];
    Some((brace + 1, build_entry(tag, rest)))
}

fn build_entry(tag: &str, rest: &str) -> Result<Entry> {
    let trimmed = rest.trim();
    // The name is the last quoted string.
    let inner = trimmed
        .strip_suffix('"')
        .ok_or_else(|| format!("{tag}: no quoted field name"))?;
    let q = inner
        .rfind('"')
        .ok_or_else(|| format!("{tag}: no quoted field name"))?;
    let name = &inner[q + 1..];
    let quoted = format!("\"{name}\"");
    let cut = rest
        .rfind(&quoted)
        .ok_or_else(|| format!("{tag}: field name not found"))?;
    let mut rest2 = String::new();
    let mut s = &rest[..cut];
    while let Some(a) = s.find('"') {
        match s[a + 1..].find('"') {
            Some(b) => {
                rest2.push_str(&s[..a]);
                s = &s[a + 1 + b + 1..];
            }
            None => break,
        }
    }
    rest2.push_str(s);
    let f: Vec<String> = rest2
        .replace('\n', " ")
        .split(',')
        .map(|x| x.trim().to_string())
        .filter(|x| !x.is_empty())
        .collect();
    if f.len() < 8 {
        return Err(format!("{tag}: expected 8 fields, found {}", f.len()));
    }
    Ok(Entry {
        tag: tag.to_string(),
        rc: f[0].clone(),
        wc: f[1].clone(),
        ty: f[2].clone(),
        setget: f[4].clone(),
        bit: f[5].clone(),
        ok: f[6].clone(),
        pc: f[7].clone(),
        name: name.to_string(),
    })
}

fn table(lt: &Path, src: &str, name: &str) -> Result<Vec<Entry>> {
    let txt = fs::read_to_string(lt.join(src)).ctx(format!("read {src}"))?;
    let body = table_body(&txt, name).ok_or_else(|| format!("{src}: table {name} not found"))?;
    let body = remove_delimited(body, "/*", "*/");
    let body = body
        .split('\n')
        .map(|l| l.find("//").map_or(l, |i| &l[..i]))
        .collect::<Vec<_>>()
        .join("\n");
    let body = remove_delimited(&body, "#if 0", "#endif");
    parse_entries(&body)
}

fn ev(x: &str, vals: &Vals) -> Result<i128> {
    let digits = x.strip_prefix('-').unwrap_or(x);
    if !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()) {
        x.parse::<i128>().map_err(|e| e.to_string())
    } else {
        evalc(x, vals).map_err(|e| format!("{x}: {e}"))
    }
}

fn emit(ents: &[Entry], vals: &Vals) -> Result<String> {
    let mut s = String::new();
    for e in ents {
        s.push_str(&format!(
            "    FieldDef {{ tag: {}, readcount: {}, writecount: {}, ftype: {}, sg: {}, bit: {}, oktochange: {}, passcount: {}, name: \"{}\" }},\n",
            ev(&e.tag, vals)?,
            ev(&e.rc, vals)?,
            ev(&e.wc, vals)?,
            ev(&e.ty, vals)?,
            ev(&e.setget, vals)?,
            ev(&e.bit, vals)?,
            if ev(&e.ok, vals)? != 0 { "true" } else { "false" },
            if ev(&e.pc, vals)? != 0 { "true" } else { "false" },
            e.name
        ));
    }
    Ok(s)
}

const SETGET: [&str; 15] = [
    "UNDEFINED",
    "ASCII",
    "UINT8",
    "SINT8",
    "UINT16",
    "SINT16",
    "UINT32",
    "SINT32",
    "UINT64",
    "SINT64",
    "FLOAT",
    "DOUBLE",
    "IFD8",
    "INT",
    "UINT16_PAIR",
];

/// The three generated files as `(consts.rs, fieldtab.rs, fax3sm.rs)`.
pub fn generate(lt: &Path) -> Result<(String, String, String)> {
    let rd = |n: &str| fs::read_to_string(lt.join(n)).ctx(format!("read {n}"));
    let mut vals = Vals::default();
    let mut lines: Vec<(String, i128)> = Vec::new();

    // numeric defines of tiff.h
    for l in rd("tiff.h")?.split('\n') {
        if let Some((name, rest)) = parse_define(l) {
            let rest = rest.find("/*").map_or(rest, |i| &rest[..i]).trim();
            if rest.is_empty() || name.starts_with("GPSTAG_") {
                continue;
            }
            if let Ok(v) = evalc(rest, &vals) {
                vals.set(name, v);
                lines.push((name.to_string(), v));
            }
        }
    }
    // pre-defined by tiffio.h / tif_dir.h
    for src in ["tif_dir.h", "tiffio.h"] {
        for l in rd(src)?.split('\n') {
            if let Some((name, v)) = parse_field_define(l) {
                vals.set(name, v);
            }
        }
    }
    for (k, v) in [
        ("TIFF_NOTYPE", 0),
        ("TIFF_BYTE", 1),
        ("TIFF_ASCII", 2),
        ("TIFF_SHORT", 3),
        ("TIFF_LONG", 4),
        ("TIFF_RATIONAL", 5),
        ("TIFF_SBYTE", 6),
        ("TIFF_UNDEFINED", 7),
        ("TIFF_SSHORT", 8),
        ("TIFF_SLONG", 9),
        ("TIFF_SRATIONAL", 10),
        ("TIFF_FLOAT", 11),
        ("TIFF_DOUBLE", 12),
        ("TIFF_IFD", 13),
        ("TIFF_LONG8", 16),
        ("TIFF_SLONG8", 17),
        ("TIFF_IFD8", 18),
        ("TRUE", 1),
        ("FALSE", 0),
        ("TIFF_ANY", 0),
    ] {
        vals.set(k, v);
    }
    let mut sg: Vec<String> = SETGET.iter().map(|s| s.to_string()).collect();
    for c in ["C0", "C16", "C32"] {
        for t in [
            "ASCII", "UINT8", "SINT8", "UINT16", "SINT16", "UINT32", "SINT32", "UINT64", "SINT64",
            "FLOAT", "DOUBLE", "IFD8",
        ] {
            sg.push(format!("{c}_{t}"));
        }
    }
    sg.push("OTHER".to_string());
    for (i, s) in sg.iter().enumerate() {
        vals.set(&format!("TIFF_SETGET_{s}"), i as i128);
    }
    // codec field bits
    for src in ["tif_fax3.c", "tif_jpeg.c", "tif_predict.c"] {
        for l in rd(src)?.split('\n') {
            if let Some((name, n)) = parse_codec_define(l) {
                vals.set(name, 66 + n);
            }
        }
    }

    // ---- consts.rs
    let mut consts = String::new();
    consts.push_str("// @generated by `cargo xtask gen-libtiff-tables` from libtiff v4.7.2 tiff.h: constants only.\n");
    consts.push_str("// libtiff is under its own permissive licence, see LICENSE.libtiff.\n#![allow(dead_code)]\n\n");
    let mut seen = std::collections::HashSet::new();
    for (name, v) in &lines {
        if seen.contains(name) || name.starts_with("GPSTAG_") || name.starts_with("EXIFTAG_") {
            continue;
        }
        seen.insert(name.clone());
        let ty = if (0..1i128 << 32).contains(v) {
            "u32"
        } else {
            "i64"
        };
        consts.push_str(&format!("pub const {name}: {ty} = {v};\n"));
    }
    for (k, v) in vals.iter() {
        if k.starts_with("FIELD_")
            || matches!(k.as_str(), "TIFF_VARIABLE" | "TIFF_VARIABLE2" | "TIFF_SPP")
        {
            consts.push_str(&format!("pub const {k}: i32 = {v};\n"));
        }
    }
    for (i, s) in sg.iter().enumerate() {
        consts.push_str(&format!("pub const TIFF_SETGET_{s}: u8 = {i};\n"));
    }

    // ---- fieldtab.rs
    let mut ft = String::new();
    ft.push_str("// @generated by `cargo xtask gen-libtiff-tables` from libtiff v4.7.2 (tif_dirinfo.c, tif_fax3.c, tif_predict.c,\n// tif_jpeg.c, tif_zip.c): the field-info tables, transcribed mechanically.\n");
    ft.push_str("use crate::fieldinfo::FieldDef;\n\n");
    for (src, name, rn) in [
        ("tif_dirinfo.c", "tiffFields", "TIFF_FIELDS"),
        ("tif_fax3.c", "faxFields", "FAX_FIELDS"),
        ("tif_fax3.c", "fax3Fields", "FAX3_FIELDS"),
        ("tif_fax3.c", "fax4Fields", "FAX4_FIELDS"),
        ("tif_predict.c", "predictFields", "PREDICT_FIELDS"),
        ("tif_jpeg.c", "jpegFields", "JPEG_FIELDS"),
        ("tif_zip.c", "zipFields", "ZIP_FIELDS"),
    ] {
        let ents = table(lt, src, name)?;
        ft.push_str(&format!(
            "pub static {rn}: [FieldDef; {}] = [\n{}];\n\n",
            ents.len(),
            emit(&ents, &vals)?
        ));
    }

    // ---- fax3sm.rs
    let sm = rd("tif_fax3sm.c")?;
    let mut fx = String::new();
    fx.push_str("// @generated by `cargo xtask gen-libtiff-tables` from libtiff v4.7.2 tif_fax3sm.c: the CCITT state tables.\n");
    fx.push_str("// Each entry is (State, Width, Param).\n\n");
    for (cname, rname) in [
        ("TIFFFaxMainTable", "MAIN_TABLE"),
        ("TIFFFaxWhiteTable", "WHITE_TABLE"),
        ("TIFFFaxBlackTable", "BLACK_TABLE"),
    ] {
        let (n, body) =
            fax_table(&sm, cname).ok_or_else(|| format!("tif_fax3sm.c: {cname} not found"))?;
        let ents = triples(body);
        if ents.len() != n {
            return Err(format!("{cname}: {} entries, declared {n}", ents.len()));
        }
        fx.push_str(&format!("pub static {rname}: [(u8, u8, u32); {n}] = [\n"));
        for row in ents.chunks(8) {
            fx.push_str("    ");
            for (a, b, c) in row {
                fx.push_str(&format!("({a},{b},{c}),"));
            }
            fx.push('\n');
        }
        fx.push_str("];\n\n");
    }
    Ok((consts, ft, fx))
}

/// `NAME[<n>] = {<body>\n};` -> `(n, body)`.
fn fax_table<'a>(sm: &'a str, cname: &str) -> Option<(usize, &'a str)> {
    let mut pos = 0;
    while let Some(i) = sm[pos..].find(cname) {
        let start = pos + i;
        let mut c = Cur::new(sm, start + cname.len());
        let n = (|| {
            if !c.lit("[") {
                return None;
            }
            let n: usize = c.digits()?.parse().ok()?;
            if !c.lit("] = {") {
                return None;
            }
            Some(n)
        })();
        if let Some(n) = n {
            let b = c.pos;
            let end = sm[b..].find("\n};")?;
            return Some((n, &sm[b..b + end]));
        }
        pos = start + 1;
    }
    None
}

/// All `{<digits>,<digits>,<digits>}` groups.
fn triples(body: &str) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    let mut pos = 0;
    while let Some(i) = body[pos..].find('{') {
        let p = pos + i;
        let mut c = Cur::new(body, p + 1);
        let t = (|| {
            let a = c.digits()?;
            c.lit(",").then_some(())?;
            let b = c.digits()?;
            c.lit(",").then_some(())?;
            let d = c.digits()?;
            c.lit("}").then_some(())?;
            Some((a.to_string(), b.to_string(), d.to_string()))
        })();
        match t {
            Some(t) => {
                out.push(t);
                pos = c.pos;
            }
            None => pos = p + 1,
        }
    }
    out
}

pub fn run_cmd(args: &[String]) -> Result<()> {
    if !args.is_empty() {
        return Err(format!(
            "gen-libtiff-tables: takes no arguments (got {args:?})"
        ));
    }
    let here = root();
    let lt = here.join("third_party/libtiff/libtiff");
    if !lt.is_dir() {
        return Err(format!(
            "{} not found: run `cargo xtask fetch-libtiff` first",
            lt.display()
        ));
    }
    let (consts, fieldtab, fax3sm) = generate(&lt)?;
    let out = here.join("crates/rs-libtiff/src");
    fs::write(out.join("consts.rs"), consts).ctx("write consts.rs")?;
    fs::write(out.join("fieldtab.rs"), fieldtab).ctx("write fieldtab.rs")?;
    fs::write(out.join("fax3sm.rs"), fax3sm).ctx("write fax3sm.rs")?;
    println!("ok");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vals() -> Vals {
        let mut v = Vals::default();
        v.set("A", 4);
        v.set("B", 0x10);
        v
    }

    #[test]
    fn evaluates_c_constants() {
        let v = vals();
        assert_eq!(evalc("0x4d4d", &v), Ok(0x4d4d));
        assert_eq!(evalc("(1 << 3)", &v), Ok(8));
        assert_eq!(evalc("A | B", &v), Ok(0x14));
        assert_eq!(evalc("(uint32_t)0xFFFFFFFFU", &v), Ok(0xFFFF_FFFF));
        assert_eq!(evalc("(1UL<<31) /* c */", &v), Ok(1 << 31));
        assert_eq!(evalc("A + 2 * 3 - 1", &v), Ok(9));
    }

    #[test]
    fn rejects_what_python_rejected() {
        let v = vals();
        assert!(evalc("__attribute__((deprecated))", &v).is_err());
        assert!(evalc("\\", &v).is_err());
        assert!(evalc("010", &v).is_err());
        assert!(evalc("", &v).is_err());
        assert!(evalc("UNKNOWN", &v).is_err());
        assert!(evalc("\"str\"", &v).is_err());
    }

    #[test]
    fn define_lines() {
        assert_eq!(
            parse_define("#define TIFFTAG_X\t254 /* c */"),
            Some(("TIFFTAG_X", "254 /* c */"))
        );
        assert_eq!(parse_define("#define F(x) x"), None);
        assert_eq!(parse_define("# define X 1"), None);
        assert_eq!(
            parse_field_define("#define FIELD_BAR 12"),
            Some(("FIELD_BAR", 12))
        );
        assert_eq!(
            parse_field_define("#define TIFF_VARIABLE -1"),
            Some(("TIFF_VARIABLE", -1))
        );
        assert_eq!(
            parse_field_define("#define TIFF_ANY TIFF_NOTYPE"),
            Some(("TIFF_ANY", 0))
        );
        assert_eq!(parse_field_define("#define FIELD_Bar 12"), None);
        assert_eq!(parse_field_define("#define TIFF_ANYTHING 1"), None);
        assert_eq!(
            parse_codec_define("#define FIELD_FAXMODE (FIELD_CODEC + 0)"),
            Some(("FIELD_FAXMODE", 0))
        );
        assert_eq!(
            parse_codec_define("#define FIELD_X (FIELD_CODEC + 12)"),
            Some(("FIELD_X", 12))
        );
    }

    #[test]
    fn field_table_entries() {
        let txt = "static const TIFFField tiffFields[] = {\n    /* c */\n    { TAG_A, 1, 1, TIFF_SHORT, 0, TIFF_SETGET_UINT16, TIFF_SETGET_UINT16, FIELD_A, 1, 0, 0, \"Name A\", NULL },\n    { TAG_B, -1, -1, TIFF_ASCII, 0,\n      TIFF_SETGET_ASCII, TIFF_SETGET_UNDEFINED, FIELD_B, 1, 0, 0, \"B\", (TIFFFieldArray *)&other },\n};\nrest";
        let body = table_body(txt, "tiffFields").unwrap();
        let ents = parse_entries(body).unwrap();
        assert_eq!(ents.len(), 2);
        assert_eq!(ents[0].tag, "TAG_A");
        assert_eq!(ents[0].name, "Name A");
        assert_eq!(ents[0].setget, "TIFF_SETGET_UINT16");
        // Slots as the original generator named them: [rc, wc, type, 0, setget, bit, ok, pc].
        assert_eq!(ents[0].bit, "TIFF_SETGET_UINT16");
        assert_eq!(ents[0].ok, "FIELD_A");
        assert_eq!(ents[0].pc, "1");
        assert_eq!(ents[1].rc, "-1");
        assert_eq!(ents[1].ok, "FIELD_B");
        assert_eq!(ents[1].name, "B");
    }

    #[test]
    fn fax_state_tables() {
        let sm = "const TIFFFaxTabEnt TIFFFaxMainTable[2] = {\n{1,2,3}, {4,5,6}\n};\n";
        let (n, body) = fax_table(sm, "TIFFFaxMainTable").unwrap();
        assert_eq!(n, 2);
        assert_eq!(
            triples(body),
            vec![
                ("1".into(), "2".into(), "3".into()),
                ("4".into(), "5".into(), "6".into())
            ]
        );
    }
}
