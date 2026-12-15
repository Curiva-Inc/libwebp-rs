//! Shared helpers: repository root, running external tools, downloads with checksum verification, file copying.

use crate::sha256;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub type Result<T> = std::result::Result<T, String>;

/// Adds context to an I/O error.
pub trait Ctx<T> {
    fn ctx(self, what: impl std::fmt::Display) -> Result<T>;
}

impl<T> Ctx<T> for std::io::Result<T> {
    fn ctx(self, what: impl std::fmt::Display) -> Result<T> {
        self.map_err(|e| format!("{what}: {e}"))
    }
}

/// The repository root (the workspace directory), or `$XTASK_ROOT` when set (used by the tests and to fetch into a
/// scratch tree).
pub fn root() -> PathBuf {
    if let Some(r) = std::env::var_os("XTASK_ROOT") {
        return PathBuf::from(r);
    }
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("crates/xtask has a grandparent directory")
        .to_path_buf()
}

/// `$HOME/.cargo/bin` prepended to `$PATH`, for child processes that call cargo.
pub fn path_with_cargo() -> std::ffi::OsString {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(h) = std::env::var_os("HOME") {
        dirs.push(Path::new(&h).join(".cargo/bin"));
    }
    if let Some(p) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&p));
    }
    std::env::join_paths(dirs).unwrap_or_default()
}

/// Runs a command with inherited stdio; an error if it cannot be started or exits non-zero.
pub fn run(cmd: &mut Command) -> Result<()> {
    let status = cmd
        .status()
        .map_err(|e| format!("cannot run {cmd:?}: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{cmd:?} failed: {status}"))
    }
}

/// Like [`run`], but the command's stdout is discarded (stderr stays visible).
pub fn run_quiet(cmd: &mut Command) -> Result<()> {
    run(cmd.stdout(Stdio::null()))
}

/// True if the command ran and exited zero (`cmd || fallback`).
pub fn succeeds(cmd: &mut Command) -> bool {
    cmd.status().map(|s| s.success()).unwrap_or(false)
}

/// Runs a command with stdout and stderr appended to / written to a log file; an error if it exits non-zero.
pub fn run_logged(cmd: &mut Command, log: &Path, append: bool) -> Result<()> {
    let status = log_status(cmd, log, append)?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{cmd:?} failed: {status} (see {})", log.display()))
    }
}

/// Like [`run_logged`], but returns the exit status instead of failing on non-zero (`cmd >log 2>&1 || true`).
pub fn log_status(cmd: &mut Command, log: &Path, append: bool) -> Result<std::process::ExitStatus> {
    let f = fs::OpenOptions::new()
        .create(true)
        .write(true)
        .append(append)
        .truncate(!append)
        .open(log)
        .ctx(format!("open {}", log.display()))?;
    let f2 = f.try_clone().ctx("duplicate log handle")?;
    cmd.stdout(Stdio::from(f)).stderr(Stdio::from(f2));
    cmd.status().map_err(|e| format!("cannot run {cmd:?}: {e}"))
}

/// Captures stdout (stderr stays visible); an error if the command fails.
pub fn capture(cmd: &mut Command) -> Result<String> {
    let out = cmd
        .stderr(Stdio::inherit())
        .output()
        .map_err(|e| format!("cannot run {cmd:?}: {e}"))?;
    if !out.status.success() {
        return Err(format!("{cmd:?} failed: {}", out.status));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// `git -C <dir>`.
pub fn git(dir: &Path) -> Command {
    let mut c = Command::new("git");
    c.arg("-C").arg(dir);
    c
}

/// `git -C <dir> rev-parse HEAD`.
pub fn rev_parse(dir: &Path) -> Result<String> {
    Ok(capture(git(dir).args(["rev-parse", "HEAD"]))?
        .trim()
        .to_string())
}

/// Downloads `url` to `out` with curl (`-sSLf`, optional `-m <timeout>`).
pub fn curl(url: &str, out: &Path, timeout_secs: Option<u32>) -> Result<()> {
    let mut c = Command::new("curl");
    c.arg("-sSLf");
    if let Some(t) = timeout_secs {
        c.arg("-m").arg(t.to_string());
    }
    c.arg("-o").arg(out).arg(url);
    run(&mut c)
}

/// Checks the SHA-256 of a file against a lower-case hex sum; a mismatch is an error.
pub fn verify_sha256(path: &Path, expected: &str) -> Result<()> {
    let got = sha256::hex_of_file(path).ctx(format!("read {}", path.display()))?;
    if got.eq_ignore_ascii_case(expected) {
        Ok(())
    } else {
        Err(format!(
            "SHA-256 mismatch for {}: expected {expected}, got {got}",
            path.display()
        ))
    }
}

/// True if `p` is an existing regular file or directory that has an execute bit.
pub fn is_executable(p: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(p)
            .map(|m| !m.is_dir() && m.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        p.is_file()
    }
}

#[cfg(unix)]
pub fn symlink(target: &Path, link: &Path) -> Result<()> {
    std::os::unix::fs::symlink(target, link).ctx(format!("symlink {}", link.display()))
}

#[cfg(not(unix))]
pub fn symlink(_target: &Path, _link: &Path) -> Result<()> {
    Err("symbolic links are only supported on Unix hosts".to_string())
}

/// `cp -r src dst` for one path: files are copied, directories recursively, symlinks are recreated as symlinks.
pub fn copy_recursive(src: &Path, dst: &Path) -> Result<()> {
    let md = fs::symlink_metadata(src).ctx(format!("stat {}", src.display()))?;
    if md.file_type().is_symlink() {
        let target = fs::read_link(src).ctx(format!("readlink {}", src.display()))?;
        if fs::symlink_metadata(dst).is_ok() {
            fs::remove_file(dst).ctx(format!("remove {}", dst.display()))?;
        }
        symlink(&target, dst)
    } else if md.is_dir() {
        fs::create_dir_all(dst).ctx(format!("mkdir {}", dst.display()))?;
        for e in sorted_entries(src)? {
            copy_recursive(
                &e,
                &dst.join(e.file_name().expect("directory entry has a name")),
            )?;
        }
        Ok(())
    } else {
        fs::copy(src, dst).ctx(format!("copy {} -> {}", src.display(), dst.display()))?;
        Ok(())
    }
}

/// `cp -r src/* dst/`: the non-hidden entries of `src`, copied into `dst`; `ext` restricts to files named `*.ext`.
pub fn copy_glob(src: &Path, dst: &Path, ext: Option<&str>) -> Result<()> {
    fs::create_dir_all(dst).ctx(format!("mkdir {}", dst.display()))?;
    for e in sorted_entries(src)? {
        let name = e
            .file_name()
            .expect("directory entry has a name")
            .to_string_lossy()
            .into_owned();
        if name.starts_with('.') {
            continue;
        }
        if let Some(x) = ext {
            if !name.ends_with(&format!(".{x}")) {
                continue;
            }
        }
        copy_recursive(&e, &dst.join(&name))?;
    }
    Ok(())
}

/// Directory entries, sorted by name (the order a shell glob gives).
pub fn sorted_entries(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut v: Vec<PathBuf> = fs::read_dir(dir)
        .ctx(format!("read {}", dir.display()))?
        .map(|e| e.map(|e| e.path()))
        .collect::<std::io::Result<_>>()
        .ctx(format!("read {}", dir.display()))?;
    v.sort();
    Ok(v)
}

/// Files in `dir` whose name starts with `prefix` and ends with `.c`, sorted.
pub fn c_files(dir: &Path, prefix: &str) -> Result<Vec<PathBuf>> {
    Ok(sorted_entries(dir)?
        .into_iter()
        .filter(|p| {
            let n = p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            n.starts_with(prefix) && n.ends_with(".c") && p.is_file()
        })
        .collect())
}

/// Creates (or truncates) a file, creating nothing else: `touch`.
pub fn touch(p: &Path) -> Result<()> {
    File::create(p).ctx(format!("touch {}", p.display()))?;
    Ok(())
}

/// A minimal forward scanner over a string, for the hand-written parsers of the generators.
pub struct Cur<'a> {
    pub s: &'a str,
    pub pos: usize,
}

impl<'a> Cur<'a> {
    pub fn new(s: &'a str, pos: usize) -> Self {
        Cur { s, pos }
    }

    pub fn rest(&self) -> &'a str {
        &self.s[self.pos..]
    }

    pub fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    /// Consumes `t` if the input continues with it.
    pub fn lit(&mut self, t: &str) -> bool {
        if self.rest().starts_with(t) {
            self.pos += t.len();
            true
        } else {
            false
        }
    }

    /// Consumes whitespace (including newlines).
    pub fn ws(&mut self) {
        while let Some(c) = self.peek() {
            if c.is_whitespace() {
                self.pos += c.len_utf8();
            } else {
                break;
            }
        }
    }

    /// Consumes a non-empty run of characters satisfying `f`.
    pub fn take_while(&mut self, f: impl Fn(char) -> bool) -> Option<&'a str> {
        let start = self.pos;
        while let Some(c) = self.peek() {
            if f(c) {
                self.pos += c.len_utf8();
            } else {
                break;
            }
        }
        if self.pos > start {
            Some(&self.s[start..self.pos])
        } else {
            None
        }
    }

    pub fn digits(&mut self) -> Option<&'a str> {
        self.take_while(|c| c.is_ascii_digit())
    }

    /// `\w+`.
    pub fn word(&mut self) -> Option<&'a str> {
        self.take_while(is_word)
    }
}

/// `\w` for identifiers in the sources the generators read.
pub fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Removes every `open ... close` span (shortest match, like a non-greedy regex); an unterminated opener stays.
pub fn remove_delimited(s: &str, open: &str, close: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut pos = 0;
    while let Some(i) = s[pos..].find(open) {
        let start = pos + i;
        match s[start + open.len()..].find(close) {
            Some(j) => {
                out.push_str(&s[pos..start]);
                pos = start + open.len() + j + close.len();
            }
            None => break,
        }
    }
    out.push_str(&s[pos..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remove_delimited_shortest_match() {
        assert_eq!(remove_delimited("a/* x */b/* y */c", "/*", "*/"), "abc");
        assert_eq!(remove_delimited("a/* x", "/*", "*/"), "a/* x");
        assert_eq!(remove_delimited("a/*/b*/c", "/*", "*/"), "ac");
    }

    #[test]
    fn verify_sha256_checks_the_sum() {
        let dir = std::env::temp_dir().join(format!("xtask-test-sha-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let f = dir.join("f.txt");
        fs::write(&f, b"abc").unwrap();
        let good = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert!(verify_sha256(&f, good).is_ok());
        let bad = format!("{}0", &good[..63]);
        let err = verify_sha256(&f, &bad).unwrap_err();
        assert!(err.contains("mismatch"), "{err}");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn cursor_scans() {
        let mut c = Cur::new("  foo_1 : 42", 0);
        c.ws();
        assert_eq!(c.word(), Some("foo_1"));
        c.ws();
        assert!(c.lit(":"));
        c.ws();
        assert_eq!(c.digits(), Some("42"));
        assert_eq!(c.peek(), None);
    }
}
