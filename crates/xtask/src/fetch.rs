//! The `fetch-*` commands: pinned third-party sources into the git-ignored `third_party/` (and `oracle/`).

use crate::util::*;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn expect_no_args(cmd: &str, args: &[String]) -> Result<()> {
    if args.is_empty() {
        Ok(())
    } else {
        Err(format!("{cmd}: takes no arguments (got {args:?})"))
    }
}

/// The original C libwebp at the pinned commit, into `oracle/libwebp`.
pub fn oracle(args: &[String]) -> Result<()> {
    expect_no_args("fetch-oracle", args)?;
    // webmproject/libwebp main, 2026-12-11 (post v1.6.0)
    const PIN: &str = "ad9b751336569443faf5ce8a8307d4b17a176af8";
    let here = root();
    let dest = here.join("oracle/libwebp");
    if dest.join(".git").is_dir() {
        run(git(&dest).args(["fetch", "-q", "origin"]))?;
    } else {
        fs::create_dir_all(here.join("oracle")).ctx("mkdir oracle")?;
        run(Command::new("git")
            .args(["clone", "-q", "https://github.com/webmproject/libwebp.git"])
            .arg(&dest))?;
    }
    run(git(&dest).args(["checkout", "-q", PIN]))?;
    println!("oracle at {}", rev_parse(&dest)?);
    Ok(())
}

/// The original C libjpeg-turbo at tag 3.2.1, into `third_party/libjpeg-turbo`.
pub fn libjpeg(args: &[String]) -> Result<()> {
    expect_no_args("fetch-libjpeg", args)?;
    const TAG: &str = "3.2.1";
    const PIN: &str = "7b4993786d856cbccabfc0ed2f923ba000e326cc";
    let here = root();
    let dest = here.join("third_party/libjpeg-turbo");
    if dest.join(".git").is_dir() {
        if !succeeds(git(&dest).args(["fetch", "-q", "origin", "tag", TAG, "--no-tags"])) {
            run(git(&dest).args(["fetch", "-q", "origin"]))?;
        }
    } else {
        fs::create_dir_all(here.join("third_party")).ctx("mkdir third_party")?;
        run(Command::new("git")
            .args([
                "clone",
                "-q",
                "https://github.com/libjpeg-turbo/libjpeg-turbo.git",
            ])
            .arg(&dest))?;
    }
    run(git(&dest).args(["checkout", "-q", PIN]))?;
    println!("libjpeg-turbo at {}", rev_parse(&dest)?);
    Ok(())
}

/// The original C libtiff at v4.7.2, into `third_party/libtiff`.
pub fn libtiff(args: &[String]) -> Result<()> {
    expect_no_args("fetch-libtiff", args)?;
    const TAG: &str = "v4.7.2";
    const PIN: &str = "d01a94be176f5f6a87f7ee1c0b32e65416aa2b4d";
    let here = root();
    let dest = here.join("third_party/libtiff");
    if dest.join(".git").is_dir() {
        let _ = succeeds(git(&dest).args(["fetch", "-q", "origin", "tag", TAG]));
    } else {
        fs::create_dir_all(here.join("third_party")).ctx("mkdir third_party")?;
        let clone = |url: &str| {
            succeeds(
                Command::new("git")
                    .args(["clone", "-q", "--depth", "1", "--branch", TAG, url])
                    .arg(&dest),
            )
        };
        if !clone("https://gitlab.com/libtiff/libtiff.git")
            && !clone("https://github.com/libtiff/libtiff.git")
        {
            return Err(format!(
                "cannot clone libtiff {TAG} from gitlab.com or github.com"
            ));
        }
    }
    run(git(&dest).args(["checkout", "-q", PIN]))?;
    println!("libtiff at {}", rev_parse(&dest)?);
    Ok(())
}

/// The original C zlib (v1.3.1) and libpng (v1.6.59), into `third_party/`.
pub fn zlib_png(args: &[String]) -> Result<()> {
    expect_no_args("fetch-zlib-png", args)?;
    const ZLIB_TAG: &str = "v1.3.1";
    const ZLIB_COMMIT: &str = "51b7f2abdade71cd9bb0e7a373ef2610ec6f9daf";
    const PNG_TAG: &str = "v1.6.59";
    let here = root();
    let fetch = |name: &str, url: &str, tag: &str| -> Result<()> {
        let dest = here.join("third_party").join(name);
        if !dest.join(".git").is_dir() {
            fs::create_dir_all(here.join("third_party")).ctx("mkdir third_party")?;
            run(Command::new("git")
                .args(["clone", "-q", "--branch", tag, "--depth", "1", url])
                .arg(&dest))?;
        }
        let refspec = format!("refs/tags/{tag}:refs/tags/{tag}");
        let _ = succeeds(
            git(&dest)
                .args(["fetch", "-q", "--depth", "1", "origin", &refspec])
                .stderr(std::process::Stdio::null()),
        );
        run(git(&dest).args(["checkout", "-q", tag]))?;
        println!("{name} at {} ({tag})", rev_parse(&dest)?);
        Ok(())
    };
    fetch("zlib", "https://github.com/madler/zlib.git", ZLIB_TAG)?;
    fetch("libpng", "https://github.com/pnggroup/libpng.git", PNG_TAG)?;
    if rev_parse(&here.join("third_party/zlib"))? != ZLIB_COMMIT {
        return Err("zlib commit mismatch".to_string());
    }
    Ok(())
}

/// Google's libwebp-test-data at the pinned commit, into `third_party/libwebp-test-data`.
pub fn test_data(args: &[String]) -> Result<()> {
    expect_no_args("fetch-test-data", args)?;
    const PIN: &str = "06ddd96e276c2c638a72d39d3c0f340afd61978c"; // "update pgm files"; 153 files
    let here = root();
    let dest = here.join("third_party/libwebp-test-data");
    if dest.join(".git").is_dir() {
        run(git(&dest).args(["fetch", "-q", "origin"]))?;
    } else {
        fs::create_dir_all(here.join("third_party")).ctx("mkdir third_party")?;
        run(Command::new("git")
            .args([
                "clone",
                "-q",
                "https://chromium.googlesource.com/webm/libwebp-test-data",
            ])
            .arg(&dest))?;
    }
    run(git(&dest).args(["checkout", "-q", PIN]))?;
    println!("test data at {}", rev_parse(&dest)?);
    Ok(())
}

/// googletest, abseil-cpp, libyuv and the upstream test data (plus the sha256-checked extra files), into
/// `third_party/`. `test_data_clone` is an existing read-only clone of libwebp-test-data to copy instead of cloning.
pub fn upstream_test_deps_with(test_data_clone: Option<&Path>, quiet: bool) -> Result<()> {
    let here = root();
    let tp = here.join("third_party");
    fs::create_dir_all(&tp).ctx("mkdir third_party")?;

    let clone_pinned = |name: &str, url: &str, sha: &str| -> Result<()> {
        let dest = tp.join(name);
        if dest.join(".git").is_dir() && rev_parse(&dest).ok().as_deref() == Some(sha) {
            return Ok(());
        }
        let _ = fs::remove_dir_all(&dest);
        run(Command::new("git").args(["init", "-q"]).arg(&dest))?;
        run(git(&dest).args(["remote", "add", "origin", url]))?;
        run(git(&dest).args(["fetch", "-q", "--depth", "1", "origin", sha]))?;
        run(git(&dest).args(["checkout", "-q", "FETCH_HEAD"]))?;
        if !quiet {
            println!("{name} at {}", rev_parse(&dest)?);
        }
        Ok(())
    };
    // Pins copied from oracle/libwebp/tests/CMakeLists.txt.
    clone_pinned(
        "googletest",
        "https://github.com/google/googletest.git",
        "063de7e9578f82b369302001269680b4b1553359",
    )?;
    clone_pinned(
        "abseil-cpp",
        "https://github.com/abseil/abseil-cpp.git",
        "2065f4ded0558c6f89fee67c8e5228feb4eb960e",
    )?;
    clone_pinned(
        "libyuv",
        "https://chromium.googlesource.com/libyuv/libyuv",
        "6c353fe691509afe8501424e8ac6845712eb6d83",
    )?;

    const TD_SHA: &str = "06ddd96e276c2c638a72d39d3c0f340afd61978c";
    let td = tp.join("upstream-test-data");
    if !td.join(".complete").is_file() {
        let _ = fs::remove_dir_all(&td);
        match test_data_clone {
            Some(src) if src.is_dir() => {
                fs::create_dir_all(&td).ctx("mkdir upstream-test-data")?;
                copy_tree_without_git(src, &td)?;
            }
            _ => {
                run(Command::new("git")
                    .args([
                        "clone",
                        "-q",
                        "https://chromium.googlesource.com/webm/libwebp-test-data",
                    ])
                    .arg(&td))?;
                run(git(&td).args(["checkout", "-q", TD_SHA]))?;
                fs::remove_dir_all(td.join(".git")).ctx("remove upstream-test-data/.git")?;
            }
        }
        let avif = "https://raw.githubusercontent.com/AOMediaCodec/libavif/78ac30a4e94b45f5389b9c701fc8fa6ec1ac7a98/tests/data";
        let sjpeg = "https://raw.githubusercontent.com/webmproject/sjpeg/dd4d9857c58a25713711a46d37385ad23ca2177e/tests/testdata";
        let ps = "https://raw.githubusercontent.com/apache/incubator-pagespeed-mod/2ce278dbbbeeeb6543cf1e970ba47d99726f893a/test/pagespeed/kernel/image/testdata";
        let bl = "https://raw.githubusercontent.com/chromium/chromium/23be990cc3f35120728ab5a85a7bcc914a0a253d/third_party/blink/web_tests/images/resources";
        let list: [(&str, String, &str); 13] = [
            (
                "circle-trns-before-plte.png",
                format!("{avif}/circle-trns-before-plte.png"),
                "0fb0a963f4552959650079499ac1b4c4081d463892f04b9644f3f1a05dfa508f",
            ),
            (
                "circle-trns-after-plte.png",
                format!("{avif}/circle-trns-after-plte.png"),
                "ce764335248751e965239365227608a27a93cea49bfd248794c241ae9f4a67b2",
            ),
            (
                "test_exif_xmp.png",
                format!("{sjpeg}/test_exif_xmp.png"),
                "fa4e4934d767039348b58c1642a2e58c4caf795b573934af618df73932187f95",
            ),
            (
                "icc_xmp_ex.webp",
                format!("{ps}/webp/icc_xmp_ex.webp"),
                "659fc0b3c2cded3514206166a1c00a7d925362c242bd9ddf30bd626a40acdc23",
            ),
            (
                "square3loop.GIF",
                format!("{ps}/gif/square2loop.gif"),
                "f6ee02ec9ae17b5c5f51b73f39b11ea99e4efa3b58eda63d86b07bdd71b42856",
            ),
            (
                "invalid_truncated_riff.webp",
                format!("{bl}/truncated2.webp"),
                "8b8c2c40cebf5fa0aa8f759a01f858c4ab7750e183683d1a0b30b490f1726a0c",
            ),
            (
                "error_vp8_vp8x.webp",
                format!("{bl}/invalid_vp8_vp8x.webp"),
                "e24942aa7281c77d94f0ded4ad3ac529b3bac2b3483833774c823ba65d2ad18e",
            ),
            (
                "false_positive_vp8x_alpha_flag.webp",
                format!("{bl}/webp-animated.webp"),
                "292753f066add623af1e30bbeeca58f15b3d6d1052e12b13e30f21f8d3c14505",
            ),
            (
                "invalid_anmf_chunk_size.webp",
                format!("{bl}/invalid-animated-webp.webp"),
                "a3d901b319e17977495306809f1c6042cadd5f5ec5789f2377fb601739eda16a",
            ),
            (
                "crbug-310257-x_offset_overflow.webp",
                format!("{bl}/invalid-animated-webp3.webp"),
                "d76d659fbe1d32084d3ce8b7ddcf9adc66901a970c6f32855600be31b7fce889",
            ),
            (
                "anim_blend_test2.webp",
                format!("{bl}/webp-animated-semitransparent1.webp"),
                "6a6fc8eebff3ed2bc5850b077842a4f73cd6518a68ebb424b6ae151c451f9bdc",
            ),
            (
                "anim_blend_test3.webp",
                format!("{bl}/webp-animated-semitransparent3.webp"),
                "dedbed5df053e58590b04cf523bf785c3590213ab901899a1de8e5142af071e3",
            ),
            (
                "anim_blend_test4.webp",
                format!("{bl}/webp-animated-semitransparent4.webp"),
                "51d62d303fee685645420a0213eb3238bfd7599807d262532b0227cbdf7e20e1",
            ),
        ];
        for (name, url, sha) in &list {
            let out = td.join(name);
            curl(url, &out, Some(120))?;
            verify_sha256(&out, sha)?;
        }
        touch(&td.join(".complete"))?;
    }
    if !quiet {
        println!("test data at {}", td.display());
    }
    Ok(())
}

/// `(cd src && tar cf - --exclude=.git .) | (cd dst && tar xf -)`.
fn copy_tree_without_git(src: &Path, dst: &Path) -> Result<()> {
    use std::process::Stdio;
    let mut a = Command::new("tar")
        .args(["cf", "-", "--exclude=.git", "."])
        .current_dir(src)
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot run tar: {e}"))?;
    let out = a.stdout.take().expect("piped stdout");
    let b = Command::new("tar")
        .args(["xf", "-"])
        .current_dir(dst)
        .stdin(out)
        .status();
    let a_status = a.wait().map_err(|e| format!("tar: {e}"))?;
    let b_status = b.map_err(|e| format!("cannot run tar: {e}"))?;
    if a_status.success() && b_status.success() {
        Ok(())
    } else {
        Err(format!(
            "copying {} failed (tar: {a_status}, {b_status})",
            src.display()
        ))
    }
}

pub fn upstream_test_deps(args: &[String]) -> Result<()> {
    expect_no_args("fetch-upstream-test-deps", args)?;
    let td = test_data_env();
    upstream_test_deps_with(td.as_deref(), false)
}

/// `$WEBP_TEST_DATA`, when set and non-empty.
pub fn test_data_env() -> Option<PathBuf> {
    std::env::var_os("WEBP_TEST_DATA")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// freeglut v3.8.0 into `third_party/freeglut`.
pub fn freeglut_with(quiet: bool) -> Result<()> {
    const TAG: &str = "v3.8.0";
    const PIN: &str = "3db1649ce1f5e42f1338b51e3fa14849be547d5d";
    let here = root();
    let dest = here.join("third_party/freeglut");
    if !dest.join(".git").is_dir() {
        fs::create_dir_all(here.join("third_party")).ctx("mkdir third_party")?;
        run(Command::new("git")
            .args([
                "clone",
                "-q",
                "--depth",
                "1",
                "--branch",
                TAG,
                "https://github.com/freeglut/freeglut.git",
            ])
            .arg(&dest))?;
    }
    let got = rev_parse(&dest)?;
    if got != PIN {
        return Err(format!("freeglut commit {got} != pinned {PIN}"));
    }
    if !quiet {
        println!("freeglut {TAG} ({got}) in {}", dest.display());
    }
    Ok(())
}

pub fn freeglut(args: &[String]) -> Result<()> {
    expect_no_args("fetch-freeglut", args)?;
    freeglut_with(false)
}

/// Builds freeglut (static, X11/GLX) with the headers it needs fetched into `third_party/glut-sw`.
pub fn glut_sw(args: &[String]) -> Result<()> {
    expect_no_args("fetch-glut-sw", args)?;
    let here = root();
    freeglut_with(true)?;
    let d = here.join("third_party/glut-sw");
    let f = here.join("third_party/freeglut");
    for sub in ["dl/mesa/GL", "dl/mesa/KHR", "inc/X11", "obj"] {
        fs::create_dir_all(d.join(sub)).ctx(format!("mkdir {sub}"))?;
    }
    let dl = d.join("dl");
    let fetch = |url: &str, file: &str, sha: &str| -> Result<()> {
        let p = dl.join(file);
        if !p.is_file() {
            curl(url, &p, None)?;
        }
        verify_sha256(&p, sha)
    };
    let x = "https://www.x.org/archive/individual";
    let m = "https://gitlab.freedesktop.org/mesa/mesa/-/raw/mesa-25.0.7/include";
    fetch(
        &format!("{x}/proto/xorgproto-2026.1.tar.xz"),
        "xorgproto-2026.1.tar.xz",
        "f9bfe4a9ed8c8ab9d2a3b0d49797f046052dadd06b7a8b45dbffaffb137e8290",
    )?;
    fetch(
        &format!("{x}/lib/libX11-1.8.14.tar.xz"),
        "libX11-1.8.14.tar.xz",
        "bbc78c46217174655c2b32b138ad119f3ac15f50808b4d0b3a2677a4b1afc950",
    )?;
    fetch(
        &format!("{m}/GL/gl.h"),
        "mesa/GL/gl.h",
        "f09313b53505928802f07d1b7fa9d40e7abe7728db389ec8fab348778073e4f1",
    )?;
    fetch(
        &format!("{m}/GL/glext.h"),
        "mesa/GL/glext.h",
        "9fa7eb34b3a2c05fe6dfbe444260eed2aaa1d099dd13df2673316a26759e7078",
    )?;
    fetch(
        &format!("{m}/GL/glx.h"),
        "mesa/GL/glx.h",
        "253068af8ea6c3a8f1043d174457d003a48ecf40bed6663f4d21eb0e0d566de0",
    )?;
    fetch(
        &format!("{m}/GL/glxext.h"),
        "mesa/GL/glxext.h",
        "591bcb262ec8e9f81c69b4dcaa84e13172ae52f18d6e5e0a0ff3e7f1519a90b9",
    )?;
    fetch(
        &format!("{m}/KHR/khrplatform.h"),
        "mesa/KHR/khrplatform.h",
        "7b1e01aaa7ad8f6fc34b5c7bdf79ebf5189bb09e2c4d2e79fc5d350623d11e83",
    )?;
    fetch(
        "https://gitlab.freedesktop.org/mesa/glu/-/raw/glu-9.0.3/include/GL/glu.h",
        "mesa/GL/glu.h",
        "3a9992ccc9d672cfdd07ea862431d943a992d04836570c638a733bf15ec62c54",
    )?;
    for (dir, tarball) in [
        ("xorgproto-2026.1", "xorgproto-2026.1.tar.xz"),
        ("libX11-1.8.14", "libX11-1.8.14.tar.xz"),
    ] {
        if !dl.join(dir).is_dir() {
            run(Command::new("tar").args(["-xf", tarball]).current_dir(&dl))?;
        }
    }
    let inc = d.join("inc");
    fs::create_dir_all(inc.join("X11/extensions")).ctx("mkdir inc/X11/extensions")?;
    copy_glob(
        &dl.join("xorgproto-2026.1/include/X11"),
        &inc.join("X11"),
        None,
    )?;
    copy_glob(
        &dl.join("libX11-1.8.14/include/X11"),
        &inc.join("X11"),
        Some("h"),
    )?;
    copy_glob(
        &dl.join("libX11-1.8.14/include/X11/extensions"),
        &inc.join("X11/extensions"),
        None,
    )?;
    // sed -e 's/#undef XTHREADS/#define XTHREADS 1/' -e 's/#undef XUSE_MTSAFE_API/#define XUSE_MTSAFE_API 1/'
    let conf_in = fs::read_to_string(dl.join("libX11-1.8.14/include/X11/XlibConf.h.in"))
        .ctx("read XlibConf.h.in")?;
    let conf: String = conf_in
        .split_inclusive('\n')
        .map(|l| {
            l.replacen("#undef XTHREADS", "#define XTHREADS 1", 1)
                .replacen("#undef XUSE_MTSAFE_API", "#define XUSE_MTSAFE_API 1", 1)
        })
        .collect();
    fs::write(inc.join("X11/XlibConf.h"), conf).ctx("write XlibConf.h")?;
    fs::write(inc.join("config.h"), FREEGLUT_CONFIG_H).ctx("write config.h")?;
    if !d.join("libglut.a").is_file() {
        let mut sources = c_files(&f.join("src"), "fg_")?;
        sources.extend(sorted_c_files_all(&f.join("src/x11"))?);
        for src in &sources {
            let stem = src
                .file_stem()
                .expect("source file has a stem")
                .to_string_lossy()
                .into_owned();
            run(Command::new("gcc")
                .args(["-O2", "-w", "-DHAVE_CONFIG_H", "-DFREEGLUT_STATIC"])
                .arg(format!("-I{}", inc.display()))
                .arg(format!("-I{}", dl.join("mesa").display()))
                .arg(format!("-I{}", f.join("include").display()))
                .arg(format!("-I{}", f.join("src").display()))
                .arg(format!("-I{}", f.join("src/x11").display()))
                .arg("-c")
                .arg(src)
                .arg("-o")
                .arg(d.join("obj").join(format!("{stem}.o"))))?;
        }
        let objs: Vec<PathBuf> = sorted_entries(&d.join("obj"))?
            .into_iter()
            .filter(|p| p.extension().is_some_and(|e| e == "o"))
            .collect();
        run(Command::new("ar")
            .arg("rcs")
            .arg(d.join("libglut.a"))
            .args(&objs)
            .current_dir(&d))?;
    }
    println!("freeglut (static, X11/GLX) built in {}", d.display());
    Ok(())
}

fn sorted_c_files_all(dir: &Path) -> Result<Vec<PathBuf>> {
    c_files(dir, "")
}

const FREEGLUT_CONFIG_H: &str = "/* freeglut config.h for this build: X11 + GLX; the optional XRandR / XInput2 / XF86VidMode paths are off. */
#define HAVE_SYS_TYPES_H 1
#define HAVE_UNISTD_H 1
#define HAVE_SYS_TIME_H 1
#define HAVE_STDBOOL_H 1
#define HAVE_SYS_PARAM_H 1
#define HAVE_FCNTL_H 1
#define HAVE_ERRNO_H 1
#define HAVE_GETTIMEOFDAY 1
#define HAVE_VFPRINTF 1
#define HAVE_STDINT_H 1
#define HAVE_INTTYPES_H 1
#define HAVE_ULONG_LONG 1
#define FREEGLUT_PRINT_WARNINGS 1
#define FREEGLUT_PRINT_ERRORS 1
";

/// SDL2 release-2.32.10, built static with the dummy video driver, into `third_party/sdl2`.
pub fn sdl(args: &[String]) -> Result<()> {
    expect_no_args("fetch-sdl", args)?;
    const TAG: &str = "release-2.32.10";
    const PIN: &str = "5d249570393f7a37e037abf22cd6012a4cc56a71";
    let here = root();
    let dest = here.join("third_party/sdl2");
    fs::create_dir_all(&dest).ctx("mkdir sdl2")?;
    let src = dest.join("src");
    if !src.join(".git").is_dir() {
        run(Command::new("git")
            .args([
                "clone",
                "-q",
                "--depth",
                "1",
                "--branch",
                TAG,
                "https://github.com/libsdl-org/SDL.git",
            ])
            .arg(&src))?;
    }
    let got = rev_parse(&src)?;
    if got != PIN {
        return Err(format!("SDL commit {got} != pinned {PIN}"));
    }
    if !dest.join("install/lib/libSDL2.a").is_file() {
        let build = dest.join("build");
        let mut cfg = Command::new("cmake");
        cfg.arg("-S")
            .arg(&src)
            .arg("-B")
            .arg(&build)
            .arg("-DCMAKE_BUILD_TYPE=Release");
        cfg.arg(format!(
            "-DCMAKE_INSTALL_PREFIX={}",
            dest.join("install").display()
        ));
        for o in [
            "SDL_SHARED=OFF",
            "SDL_STATIC=ON",
            "SDL_TEST=OFF",
            "SDL_TESTS=OFF",
            "SDL_INSTALL_TESTS=OFF",
            "SDL_X11=OFF",
            "SDL_WAYLAND=OFF",
            "SDL_OPENGL=OFF",
            "SDL_OPENGLES=OFF",
            "SDL_VULKAN=OFF",
            "SDL_KMSDRM=OFF",
            "SDL_RENDER_D3D=OFF",
            "SDL_METAL=OFF",
            "SDL_AUDIO=OFF",
            "SDL_JOYSTICK=OFF",
            "SDL_HAPTIC=OFF",
            "SDL_HIDAPI=OFF",
            "SDL_SENSOR=OFF",
            "SDL_POWER=OFF",
            "SDL_PULSEAUDIO=OFF",
            "SDL_ALSA=OFF",
            "SDL_JACK=OFF",
            "SDL_PIPEWIRE=OFF",
            "SDL_SNDIO=OFF",
            "SDL_DBUS=OFF",
            "SDL_IBUS=OFF",
            "SDL_LIBUDEV=OFF",
            "SDL_OFFSCREEN=OFF",
        ] {
            cfg.arg(format!("-D{o}"));
        }
        run_quiet(&mut cfg)?;
        run_quiet(
            Command::new("cmake")
                .arg("--build")
                .arg(&build)
                .args(["-j", "4"]),
        )?;
        run_quiet(Command::new("cmake").arg("--install").arg(&build))?;
    }
    // SDL's zlib licence, kept next to the port's other third-party licences.
    fs::copy(src.join("LICENSE.txt"), here.join("LICENSE.sdl2")).ctx("copy LICENSE.txt")?;
    println!("SDL2 {TAG} ({got}) installed in {}/install", dest.display());
    Ok(())
}

/// Zig 0.17.1 and qemu-user-static 8.2.2 (Linux x86_64 and aarch64 hosts), into `third_party/mips-tools`.
pub fn mips_tools(args: &[String]) -> Result<()> {
    expect_no_args("fetch-mips-tools", args)?;
    let here = root();
    let dest = here.join("third_party/mips-tools");
    const ZIG_VER: &str = "0.17.1";
    const QEMU_PKG: &str = "qemu-user-static_8.2.2+ds-0ubuntu1.20";
    let (zig_arch, zig_sha, deb_arch, deb_sha) = match std::env::consts::ARCH {
        "aarch64" => (
            "aarch64",
            "a1546d5646eb184437918d6635ca6b762a0e889eac09cef720ee7a1ed3fe7795",
            "arm64",
            "d48d16638d07e0224bd4649dcd61e24be646e835a7aa16e01b65529c9765be8c",
        ),
        "x86_64" => (
            "x86_64",
            "3581863e3cbcfd0fce0efc682ce7e9e93da96668a977791d356a26d2a7e9b17a",
            "amd64",
            "e94a0792dcb65442162635e5c59edde797de30e883e3b6f41927cb9fcdd1dcb2",
        ),
        other => return Err(format!("unsupported host architecture {other}")),
    };
    fs::create_dir_all(&dest).ctx("mkdir mips-tools")?;
    // Download (unless present) and verify; a mismatch removes the file and fails.
    let fetch = |url: &str, sha: &str, file: &Path| -> Result<()> {
        if !file.is_file() {
            let part = PathBuf::from(format!("{}.part", file.display()));
            curl(url, &part, None)?;
            fs::rename(&part, file).ctx(format!("rename {}", part.display()))?;
        }
        if let Err(e) = verify_sha256(file, sha) {
            let _ = fs::remove_file(file);
            return Err(e);
        }
        Ok(())
    };
    let zig_bin = dest.join("zig/zig");
    if !is_executable(&zig_bin) {
        let tarball = format!("zig-{zig_arch}-linux-{ZIG_VER}.tar.xz");
        fetch(
            &format!("https://ziglang.org/download/{ZIG_VER}/{tarball}"),
            zig_sha,
            &dest.join(&tarball),
        )?;
        let tmp = dest.join("zig.tmp");
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).ctx("mkdir zig.tmp")?;
        run(Command::new("tar")
            .arg("-xf")
            .arg(dest.join(&tarball))
            .arg("-C")
            .arg(&tmp)
            .arg("--strip-components=1"))?;
        // `mv zig.tmp zig`: into an existing directory the move would nest, as the shell `mv` did.
        move_dir(&tmp, &dest.join("zig"))?;
    }
    let qemu_bin = dest.join("qemu/usr/bin/qemu-mipsel-static");
    if !is_executable(&qemu_bin) {
        let deb = format!("{QEMU_PKG}_{deb_arch}.deb");
        fetch(
            &format!("https://launchpad.net/ubuntu/+archive/primary/+files/{deb}"),
            deb_sha,
            &dest.join(&deb),
        )?;
        let tmp = dest.join("qemu.tmp");
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).ctx("mkdir qemu.tmp")?;
        run(Command::new("dpkg-deb")
            .arg("-x")
            .arg(dest.join(&deb))
            .arg(&tmp))?;
        move_dir(&tmp, &dest.join("qemu"))?;
    }
    println!(
        "zig:  {}",
        capture(Command::new(&zig_bin).arg("version"))?.trim_end()
    );
    let qv = capture(Command::new(&qemu_bin).arg("--version"))?;
    println!("qemu: {}", qv.lines().next().unwrap_or(""));
    Ok(())
}

/// `mv src dst` for directories: if `dst` exists as a directory, `src` moves inside it (like the shell).
fn move_dir(src: &Path, dst: &Path) -> Result<()> {
    let target = if dst.is_dir() {
        dst.join(src.file_name().expect("source directory has a name"))
    } else {
        dst.to_path_buf()
    };
    fs::rename(src, &target).ctx(format!("move {} -> {}", src.display(), target.display()))
}
