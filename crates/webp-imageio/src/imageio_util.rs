// Port of imageio/imageio_util.c and imageio_util.h (libwebp).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! File/stdin/stdout helpers shared by the image readers and the CLI tools.
use std::io::{Read, Write};

// C: imageio_util.c:ImgIoUtilReadFromStdin
// DEVIATION: the C buffer carries one extra trailing '\0' byte beyond `data_size`; a `Vec<u8>` needs none.
pub fn img_io_util_read_from_stdin() -> Option<Vec<u8>> {
    let mut input = Vec::new();
    match std::io::stdin().lock().read_to_end(&mut input) {
        Ok(_) => Some(input),
        Err(_) => {
            eprintln!("Could not read from stdin");
            None
        }
    }
}

// C: imageio_util.c:ImgIoUtilReadFile (`None` or "-" reads stdin)
pub fn img_io_util_read_file(file_name: Option<&str>) -> Option<Vec<u8>> {
    let name = match file_name {
        None | Some("-") => return img_io_util_read_from_stdin(),
        Some(n) => n,
    };
    let mut file = match std::fs::File::open(name) {
        Ok(f) => f,
        Err(_) => {
            eprintln!("cannot open input file '{name}'");
            return None;
        }
    };
    let size = match file.metadata() {
        Ok(m) => m.len() as usize,
        Err(_) => {
            eprintln!("error getting size of '{name}'");
            return None;
        }
    };
    // C: for a directory ftell() after fseek(SEEK_END) is huge, so the buffer allocation fails.
    if file.metadata().is_ok_and(|m| m.is_dir()) {
        eprintln!("memory allocation failure when reading file {name}");
        return None;
    }
    // C: `fread(data, size, 1, in) == 1` fails for an empty file.
    let mut data = Vec::new();
    if size == 0 {
        eprintln!("Could not read 0 bytes of data from file {name}");
        return None;
    }
    if data.try_reserve_exact(size + 1).is_err() {
        eprintln!("memory allocation failure when reading file {name}");
        return None;
    }
    data.resize(size, 0);
    if file.read_exact(&mut data).is_err() {
        eprintln!("Could not read {size} bytes of data from file {name}");
        return None;
    }
    Some(data)
}

// C: imageio_util.c:ImgIoUtilWriteFile (`None` or "-" writes stdout)
pub fn img_io_util_write_file(file_name: Option<&str>, data: &[u8]) -> bool {
    match file_name {
        None | Some("-") => {
            let mut out = std::io::stdout().lock();
            out.write_all(data).is_ok() && out.flush().is_ok()
        }
        Some(name) => match std::fs::File::create(name) {
            Ok(mut f) => f.write_all(data).is_ok(),
            Err(_) => {
                eprintln!("Error! Cannot open output file '{name}'");
                false
            }
        },
    }
}

// C: imageio_util.c:ImgIoUtilCopyPlane
pub fn img_io_util_copy_plane(
    src: &[u8],
    src_stride: i32,
    dst: &mut [u8],
    dst_stride: i32,
    width: i32,
    height: i32,
) {
    let (mut s, mut d) = (0usize, 0usize);
    for _ in 0..height.max(0) {
        let w = width.max(0) as usize;
        dst[d..d + w].copy_from_slice(&src[s..s + w]);
        s = (s as i64 + src_stride as i64) as usize;
        d = (d as i64 + dst_stride as i64) as usize;
    }
}

// C: imageio_util.c:ImgIoUtilCheckSizeArgumentsOverflow
// (`WEBP_MAX_IMAGE_SIZE` is not defined in the pinned build, so that clause is absent.)
pub fn img_io_util_check_size_arguments_overflow(stride: u64, height: usize) -> bool {
    let total_size = stride.wrapping_mul(height as u64);
    let mut ok = total_size == (total_size as usize) as u64;
    // check that 'stride' is representable as int:
    ok = ok && (stride as i32) as i64 as u64 == stride;
    ok
}
