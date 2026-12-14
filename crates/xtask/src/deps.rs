//! `build-upstream-test-deps` and `build-wasm-demo`.

use crate::fetch;
use crate::util::*;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Parses `[jobs]` (default 4).
pub fn parse_jobs(args: &[String]) -> Result<String> {
    match args {
        [] => Ok("4".to_string()),
        [j] if !j.is_empty() && j.chars().all(|c| c.is_ascii_digit()) => Ok(j.clone()),
        [j] => Err(format!(
            "build-upstream-test-deps: jobs must be a number, got {j:?}"
        )),
        _ => Err("usage: cargo xtask build-upstream-test-deps [jobs]".to_string()),
    }
}

pub fn upstream_test_deps(args: &[String]) -> Result<()> {
    let jobs = parse_jobs(args)?;
    build_upstream_test_deps(&jobs, fetch::test_data_env().as_deref())
}

/// Builds abseil-cpp, googletest (C++17), giflib 5.2.2, libpng, libjpeg-turbo and libtiff from the fetched sources
/// into `third_party/deps-install`. Idempotent.
pub fn build_upstream_test_deps(jobs: &str, test_data_clone: Option<&Path>) -> Result<()> {
    let here = root();
    let tp = here.join("third_party");
    let prefix = tp.join("deps-install");
    fetch::upstream_test_deps_with(test_data_clone, true)?;
    let work = tp.join("deps-build");
    fs::create_dir_all(&work).ctx("mkdir deps-build")?;
    fs::create_dir_all(&prefix).ctx("mkdir deps-install")?;

    let tarball = |name: &str, url: &str, sha: &str| -> Result<()> {
        if tp.join(name).is_dir() {
            return Ok(());
        }
        let tgz = work.join(format!("{name}.tgz"));
        curl(url, &tgz, Some(300))?;
        verify_sha256(&tgz, sha)?;
        fs::create_dir_all(tp.join(name)).ctx(format!("mkdir {name}"))?;
        run(Command::new("tar")
            .arg("xzf")
            .arg(&tgz)
            .arg("-C")
            .arg(tp.join(name))
            .arg("--strip-components=1"))
    };
    tarball(
        "giflib",
        "https://sourceforge.net/projects/giflib/files/giflib-5.2.2.tar.gz/download",
        "be7ffbd057cadebe2aa144542fd90c6838c6a083b5e8a9048b8ee3b66b29d5fb",
    )?;
    tarball(
        "libpng",
        "https://github.com/pnggroup/libpng/archive/refs/tags/v1.6.50.tar.gz",
        "71158e53cfdf2877bc99bcab33641d78df3f48e6e0daad030afe9cb8c031aa46",
    )?;
    tarball(
        "libjpeg-turbo",
        "https://github.com/libjpeg-turbo/libjpeg-turbo/archive/refs/tags/3.1.1.tar.gz",
        "304165ae11e64ab752e9cfc07c37bfdc87abd0bfe4bc699e59f34036d9c84f72",
    )?;
    tarball(
        "libtiff",
        "https://download.osgeo.org/libtiff/tiff-4.7.0.tar.gz",
        "67160e3457365ab96c5b3286a0903aa6e78bdc44c4bc737d2e486bcecb6ba976",
    )?;

    let cm = |name: &str, src: PathBuf, extra: &[&str]| -> Result<()> {
        let done = work.join(format!("{name}.done"));
        if done.is_file() {
            return Ok(());
        }
        let log = work.join(format!("{name}.log"));
        let bdir = work.join(name);
        let mut cfg = Command::new("cmake");
        cfg.arg("-S")
            .arg(&src)
            .arg("-B")
            .arg(&bdir)
            .arg("-DCMAKE_BUILD_TYPE=Release");
        cfg.arg(format!("-DCMAKE_INSTALL_PREFIX={}", prefix.display()));
        cfg.arg("-DCMAKE_POSITION_INDEPENDENT_CODE=ON").args(extra);
        run_logged(&mut cfg, &log, false)?;
        run_logged(
            Command::new("cmake")
                .arg("--build")
                .arg(&bdir)
                .arg(format!("-j{jobs}")),
            &log,
            true,
        )?;
        run_logged(
            Command::new("cmake").arg("--install").arg(&bdir),
            &log,
            true,
        )?;
        touch(&done)
    };
    cm(
        "abseil",
        tp.join("abseil-cpp"),
        &[
            "-DCMAKE_CXX_STANDARD=17",
            "-DABSL_PROPAGATE_CXX_STD=ON",
            "-DABSL_ENABLE_INSTALL=ON",
            "-DBUILD_TESTING=OFF",
        ],
    )?;
    cm(
        "googletest",
        tp.join("googletest"),
        &[
            "-DCMAKE_CXX_STANDARD=17",
            "-DINSTALL_GTEST=ON",
            "-DBUILD_GMOCK=ON",
        ],
    )?;
    cm(
        "libpng",
        tp.join("libpng"),
        &[
            "-DPNG_SHARED=OFF",
            "-DPNG_TESTS=OFF",
            "-DPNG_TOOLS=OFF",
            "-DPNG_FRAMEWORK=OFF",
        ],
    )?;
    cm(
        "libjpeg-turbo",
        tp.join("libjpeg-turbo"),
        &[
            "-DENABLE_SHARED=OFF",
            "-DWITH_TURBOJPEG=OFF",
            "-DWITH_JAVA=OFF",
        ],
    )?;
    cm(
        "libtiff",
        tp.join("libtiff"),
        &[
            "-DBUILD_SHARED_LIBS=OFF",
            "-Dtiff-tools=OFF",
            "-Dtiff-tests=OFF",
            "-Dtiff-contrib=OFF",
            "-Dtiff-docs=OFF",
            "-Djbig=OFF",
            "-Dlzma=OFF",
            "-Dzstd=OFF",
            "-Dwebp=OFF",
            "-Dlerc=OFF",
            "-Djpeg=OFF",
            "-Dold-jpeg=OFF",
            "-Dpixarlog=OFF",
        ],
    )?;

    let libgif = prefix.join("lib/libgif.a");
    if !libgif.is_file() {
        fs::create_dir_all(work.join("giflib")).ctx("mkdir giflib build dir")?;
        fs::create_dir_all(prefix.join("include")).ctx("mkdir include")?;
        fs::create_dir_all(prefix.join("lib")).ctx("mkdir lib")?;
        let mut objs = Vec::new();
        for f in [
            "dgif_lib",
            "egif_lib",
            "gifalloc",
            "gif_err",
            "gif_font",
            "gif_hash",
            "openbsd-reallocarray",
        ] {
            let obj = work.join("giflib").join(format!("{f}.o"));
            run(Command::new("cc")
                .args(["-O2", "-fPIC", "-c"])
                .arg(tp.join("giflib").join(format!("{f}.c")))
                .arg("-I")
                .arg(tp.join("giflib"))
                .arg("-o")
                .arg(&obj))?;
            objs.push(obj);
        }
        fs::copy(
            tp.join("giflib/gif_lib.h"),
            prefix.join("include/gif_lib.h"),
        )
        .ctx("copy gif_lib.h")?;
        let _ = fs::remove_file(&libgif);
        run(Command::new("ar").arg("rcs").arg(&libgif).args(&objs))?;
    }
    println!("deps installed in {}", prefix.display());
    Ok(())
}

/// Builds `crates/webp-wasm` for wasm32-unknown-unknown and copies `webp_wasm.wasm` next to the demo page.
pub fn wasm_demo(args: &[String]) -> Result<()> {
    if !args.is_empty() {
        return Err(format!(
            "build-wasm-demo: takes no arguments (got {args:?})"
        ));
    }
    let here = root();
    run(Command::new("rustup")
        .args(["target", "add", "wasm32-unknown-unknown"])
        .current_dir(&here))?;
    run(Command::new("cargo")
        .args([
            "build",
            "--release",
            "-p",
            "webp-wasm",
            "--target",
            "wasm32-unknown-unknown",
        ])
        .current_dir(&here))?;
    let tgt = match std::env::var_os("CARGO_TARGET_DIR").filter(|v| !v.is_empty()) {
        Some(t) => here.join(t),
        None => here.join("target"),
    };
    fs::copy(
        tgt.join("wasm32-unknown-unknown/release/webp_wasm.wasm"),
        here.join("crates/webp-wasm/www/webp_wasm.wasm"),
    )
    .ctx("copy webp_wasm.wasm")?;
    println!("now: cd crates/webp-wasm/www && python3 -m http.server 8080");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn jobs_default_and_explicit() {
        assert_eq!(parse_jobs(&v(&[])).unwrap(), "4");
        assert_eq!(parse_jobs(&v(&["8"])).unwrap(), "8");
        assert!(parse_jobs(&v(&["x"])).is_err());
        assert!(parse_jobs(&v(&["1", "2"])).is_err());
    }
}
