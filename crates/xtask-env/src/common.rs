//! Small helpers shared by the subcommands: repository root, process running, fetch-script bridge.

use std::fs;
use std::io::Read;
use std::os::fd::AsFd;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

/// Result type of the subcommands; the error is a message for stderr.
pub type Res<T> = Result<T, String>;

/// The repository root (two levels above this crate).
pub fn repo_root() -> PathBuf {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    p.canonicalize().unwrap_or(p)
}

/// `CARGO_TARGET_DIR`, or `<root>/target`.
pub fn cargo_target_dir(root: &Path) -> PathBuf {
    std::env::var_os("CARGO_TARGET_DIR").map(PathBuf::from).unwrap_or_else(|| root.join("target"))
}

/// Prepends `$HOME/.cargo/bin` to PATH, like the old scripts did, and returns the new value.
pub fn path_with_cargo_bin() -> std::ffi::OsString {
    let mut paths: Vec<PathBuf> = Vec::new();
    if let Some(h) = std::env::var_os("HOME") {
        paths.push(Path::new(&h).join(".cargo/bin"));
    }
    if let Some(p) = std::env::var_os("PATH") {
        paths.extend(std::env::split_paths(&p));
    }
    std::env::join_paths(paths).unwrap_or_default()
}

/// True if `name` is found on PATH as an executable file.
pub fn on_path(name: &str) -> bool {
    let Some(p) = std::env::var_os("PATH") else { return false };
    std::env::split_paths(&p).any(|d| is_executable(&d.join(name)))
}

pub fn is_executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(p).map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0).unwrap_or(false)
}

/// Runs `cmd` to completion with inherited stdio; Err with a message on spawn failure or non-zero exit.
pub fn run_ok(cmd: &mut Command) -> Res<()> {
    let st = cmd.status().map_err(|e| format!("cannot run {:?}: {e}", cmd.get_program()))?;
    if st.success() {
        Ok(())
    } else {
        Err(format!("{:?} failed: {st}", cmd.get_program()))
    }
}

/// Like [`run_ok`] but stdout goes to stderr (the old scripts used `>&2` for build steps whose stdout is not an
/// answer).
pub fn run_ok_to_stderr(cmd: &mut Command) -> Res<()> {
    let st = cmd
        .stdout(Stdio::from(std::io::stderr().as_fd().try_clone_to_owned().map_err(|e| e.to_string())?))
        .status()
        .map_err(|e| format!("cannot run {:?}: {e}", cmd.get_program()))?;
    if st.success() {
        Ok(())
    } else {
        Err(format!("{:?} failed: {st}", cmd.get_program()))
    }
}

/// The exit code of a status as the shell would report it (128 + signal when killed).
pub fn exit_code(st: ExitStatus) -> i32 {
    use std::os::unix::process::ExitStatusExt;
    st.code().unwrap_or_else(|| 128 + st.signal().unwrap_or(0))
}

/// Waits for `child` for at most `timeout`; `None` on timeout (the child is still running).
pub fn wait_timeout(child: &mut Child, timeout: Duration) -> Option<ExitStatus> {
    let end = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(st)) => return Some(st),
            Ok(None) => {}
            Err(_) => return None,
        }
        if Instant::now() >= end {
            return None;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// The captured result of [`run_capture`].
pub struct Captured {
    pub status: Option<ExitStatus>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// Runs `cmd` with piped output; kills it after `timeout` (then `status` is `None`).
pub fn run_capture(cmd: &mut Command, timeout: Duration) -> std::io::Result<Captured> {
    let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    let mut so = child.stdout.take().unwrap();
    let mut se = child.stderr.take().unwrap();
    let t1 = std::thread::spawn(move || {
        let mut v = Vec::new();
        let _ = so.read_to_end(&mut v);
        v
    });
    let t2 = std::thread::spawn(move || {
        let mut v = Vec::new();
        let _ = se.read_to_end(&mut v);
        v
    });
    let status = wait_timeout(&mut child, timeout);
    if status.is_none() {
        let _ = child.kill();
        let _ = child.wait();
    }
    Ok(Captured { status, stdout: t1.join().unwrap_or_default(), stderr: t2.join().unwrap_or_default() })
}

/// The command that runs the fetch/generate step `name` (for example `fetch-mips-tools`).
///
/// The fetch scripts are being replaced by `cargo xtask <name>` subcommands (a separate change); until that lands
/// in this tree the `scripts/<name>.sh` / `scripts/<name>.py` file is used when it exists, afterwards
/// `cargo xtask <name>`. REFERENCE: `cargo xtask fetch-mips-tools` is the way to install the MIPS tools.
pub fn fetch_command(root: &Path, name: &str) -> Command {
    let sh = root.join("scripts").join(format!("{name}.sh"));
    let py = root.join("scripts").join(format!("{name}.py"));
    let mut cmd = if sh.exists() {
        Command::new(sh)
    } else if py.exists() {
        let mut c = Command::new("python3");
        c.arg(py);
        c
    } else {
        let mut c = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
        c.args(["xtask", name]);
        c
    };
    cmd.current_dir(root);
    cmd
}

/// Runs the fetch step `name`; its stdout goes to stderr (`>&2`).
pub fn run_fetch_step(root: &Path, name: &str) -> Res<()> {
    run_ok_to_stderr(&mut fetch_command(root, name))
}

/// Runs the fetch step `name` with stdout discarded (`>/dev/null`) and, when `quiet_errors`, stderr too (`2>&1`).
pub fn run_fetch_step_silent(root: &Path, name: &str, quiet_errors: bool) -> Res<()> {
    let mut cmd = fetch_command(root, name);
    cmd.stdout(Stdio::null());
    if quiet_errors {
        cmd.stderr(Stdio::null());
    }
    run_ok(&mut cmd)
}

/// Newest modification time below `dir` (recursively) among files accepted by `pick`, if any.
pub fn newest_mtime(dir: &Path, pick: &dyn Fn(&Path) -> bool) -> Option<std::time::SystemTime> {
    let mut best: Option<std::time::SystemTime> = None;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            let Ok(md) = e.metadata() else { continue };
            if md.is_dir() {
                stack.push(p);
            } else if pick(&p) {
                if let Ok(m) = md.modified() {
                    best = Some(best.map_or(m, |b| b.max(m)));
                }
            }
        }
    }
    best
}
