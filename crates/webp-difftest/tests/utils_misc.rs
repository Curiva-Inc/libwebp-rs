//! Differential tests: `webp::utils::misc` against the original C `utils.c`, `utils.h` and
//! `endian_inl_utils.h` (through the flat shims in crates/webp-oracle/c/shim_utils_filters.c and
//! shim_utils_palette.c).
use webp::utils::misc::*;
use webp_difftest::Rng;
use webp_oracle as _;

extern "C" {
    fn shim_bits_log2_floor(n: u32) -> i32;
    fn shim_bits_ctz(n: u32) -> i32;
    fn shim_check_stride(stride: i32, step: i32, width: i32) -> i32;
    fn shim_check_size_overflow(size: u64) -> i32;
    fn shim_bswap16(x: u16) -> u16;
    fn shim_bswap32(x: u32) -> u32;
    fn shim_bswap64(x: u64) -> u64;
    fn shim_htole32(x: u32) -> u32;
    fn shim_htole16(x: u16) -> u16;
    fn shim_get_le16(d: *const u8) -> i32;
    fn shim_get_le24(d: *const u8) -> i32;
    fn shim_get_le32(d: *const u8) -> u32;
    fn shim_put_le16(d: *mut u8, v: i32);
    fn shim_put_le24(d: *mut u8, v: i32);
    fn shim_put_le32(d: *mut u8, v: u32);
    fn shim_mem_to_u32(d: *const u8) -> u32;
    fn shim_mem_to_i32(d: *const u8) -> i32;
    fn shim_u32_to_mem(d: *mut u8, v: u32);
    fn shim_i32_to_mem(d: *mut u8, v: i32);
    fn shim_align(p: usize) -> usize;
    fn shim_is_aligned_u16(p: usize) -> i32;
    fn shim_is_aligned_u32(p: usize) -> i32;
    fn shim_is_aligned_u64(p: usize) -> i32;
    fn shim_safe_malloc_ok(nmemb: u64, size: usize) -> i32;
    fn shim_safe_calloc_ok(nmemb: u64, size: usize) -> i32;
    fn shim_copy_plane(
        src: *const u8,
        src_off: isize,
        src_stride: i32,
        dst: *mut u8,
        dst_off: isize,
        dst_stride: i32,
        w: i32,
        h: i32,
    );
    fn shim_copy_pixels(
        src: *const u32,
        src_stride: i32,
        dst: *mut u32,
        dst_stride: i32,
        w: i32,
        h: i32,
    );
}

fn interesting_u32(rng: &mut Rng) -> Vec<u32> {
    let mut v: Vec<u32> = vec![
        1,
        2,
        3,
        0xff,
        0x100,
        0x7fff_ffff,
        0x8000_0000,
        0xffff_ffff,
        0xffff_fffe,
        0x1234_5678,
    ];
    for s in 0..32 {
        v.push(1 << s);
        v.push((1u32 << s).wrapping_sub(1).max(1));
        v.push(((1u64 << s) as u32).wrapping_add(1));
    }
    for _ in 0..5000 {
        let x = rng.next() as u32;
        v.push(x >> rng.range(32));
    }
    v.retain(|&x| x != 0); // BitsLog2Floor / BitsCtz are undefined for 0
    v
}

#[test]
fn utils_misc_bit_tricks_and_endian() {
    let mut rng = Rng(0x62697473);
    let mut cases = 0;
    for n in interesting_u32(&mut rng) {
        assert_eq!(
            unsafe { shim_bits_log2_floor(n) },
            bits_log2_floor(n),
            "log2 {n:#x}"
        );
        assert_eq!(unsafe { shim_bits_ctz(n) }, bits_ctz(n), "ctz {n:#x}");
        // webp_log2_floor_c is the portable fallback of BitsLog2Floor: it must agree with the builtin.
        assert_eq!(
            unsafe { shim_bits_log2_floor(n) },
            webp_log2_floor_c(n),
            "log2c {n:#x}"
        );
        assert_eq!(unsafe { shim_bswap32(n) }, bswap32(n));
        assert_eq!(unsafe { shim_htole32(n) }, h_to_le32(n));
        assert_eq!(unsafe { shim_bswap16(n as u16) }, bswap16(n as u16));
        assert_eq!(unsafe { shim_htole16(n as u16) }, h_to_le16(n as u16));
        let w = (n as u64) << 32 | rng.next() as u32 as u64;
        assert_eq!(unsafe { shim_bswap64(w) }, bswap64(w));
        cases += 1;
    }
    // WebPLogTable8bit is `31 ^ clz(i)` for i in 1..256 (entry 0 is 0)
    for i in 1..256u32 {
        assert_eq!(WEBP_LOG_TABLE_8BIT[i as usize] as i32, unsafe {
            shim_bits_log2_floor(i)
        });
    }
    println!("utils_misc_bit_tricks_and_endian: {cases} differential cases matched");
}

#[test]
fn utils_misc_le_access_and_memcpy_helpers() {
    let mut rng = Rng(0x6c65);
    let mut cases = 0;
    for _ in 0..5000 {
        let mut b = [0u8; 8];
        for x in b.iter_mut() {
            *x = rng.byte();
        }
        assert_eq!(unsafe { shim_get_le16(b.as_ptr()) }, get_le16(&b));
        assert_eq!(unsafe { shim_get_le24(b.as_ptr()) }, get_le24(&b));
        assert_eq!(unsafe { shim_get_le32(b.as_ptr()) }, get_le32(&b));
        assert_eq!(
            unsafe { shim_mem_to_u32(b.as_ptr()) },
            webp_mem_to_uint32(&b)
        );
        assert_eq!(
            unsafe { shim_mem_to_i32(b.as_ptr()) },
            webp_mem_to_int32(&b)
        );
        let v16 = rng.range(1 << 16) as i32;
        let v24 = rng.range(1 << 24) as i32;
        let v32 = rng.next() as u32;
        let (mut c, mut r) = ([0xaau8; 8], [0xaau8; 8]);
        unsafe { shim_put_le16(c.as_mut_ptr(), v16) };
        put_le16(&mut r, v16);
        assert_eq!(c, r);
        unsafe { shim_put_le24(c.as_mut_ptr().add(1), v24) };
        put_le24(&mut r[1..], v24);
        assert_eq!(c, r);
        unsafe { shim_put_le32(c.as_mut_ptr().add(4), v32) };
        put_le32(&mut r[4..], v32);
        assert_eq!(c, r);
        unsafe { shim_u32_to_mem(c.as_mut_ptr(), v32) };
        webp_uint32_to_mem(&mut r, v32);
        assert_eq!(c, r);
        unsafe { shim_i32_to_mem(c.as_mut_ptr().add(2), v32 as i32) };
        webp_int32_to_mem(&mut r[2..], v32 as i32);
        assert_eq!(c, r);
        cases += 1;
    }
    for v in [0i32, 0xffff, 0xffffff] {
        let (mut c, mut r) = ([0u8; 4], [0u8; 4]);
        unsafe { shim_put_le24(c.as_mut_ptr(), v) };
        put_le24(&mut r, v);
        assert_eq!(c, r);
        cases += 1;
    }
    println!("utils_misc_le_access_and_memcpy_helpers: {cases} differential cases matched");
}

#[test]
fn utils_misc_stride_alignment_and_size_rules() {
    let mut cases = 0;
    let vals = [
        i32::MIN,
        i32::MIN + 1,
        -1000,
        -17,
        -16,
        -1,
        0,
        1,
        2,
        3,
        4,
        15,
        16,
        17,
        100,
        1 << 20,
        i32::MAX - 1,
        i32::MAX,
    ];
    for &stride in &vals {
        for &step in &[i32::MIN, -1, 0, 1, 2, 3, 4, 8] {
            for &width in &vals {
                assert_eq!(
                    unsafe { shim_check_stride(stride, step, width) } != 0,
                    check_stride(stride, step, width),
                    "CheckStride({stride},{step},{width})"
                );
                cases += 1;
            }
        }
    }
    for &s in &[0u64, 1, u32::MAX as u64, 1 << 32, 1 << 40, u64::MAX] {
        assert_eq!(
            unsafe { shim_check_size_overflow(s) } != 0,
            check_size_overflow(s)
        );
        cases += 1;
    }
    let mut rng = Rng(0x616c);
    for _ in 0..5000 {
        let p = rng.next() as usize >> rng.range(40);
        assert_eq!(unsafe { shim_align(p) }, webp_align(p));
        assert_eq!(
            unsafe { shim_is_aligned_u16(p) } != 0,
            webp_is_aligned::<u16>(p)
        );
        assert_eq!(
            unsafe { shim_is_aligned_u32(p) } != 0,
            webp_is_aligned::<u32>(p)
        );
        assert_eq!(
            unsafe { shim_is_aligned_u64(p) } != 0,
            webp_is_aligned::<u64>(p)
        );
        assert!(!webp_is_aligned::<[u8; 3]>(p)); // sizeof not a power of 2 (C: struct of 3 bytes)
        cases += 1;
    }
    // WebPSafeMalloc/Calloc size rules. Only sizes whose answer does not depend on the host's real allocator
    // are compared against C (refused by the rules, or <= 64 MiB).
    let nmembs = [
        0u64,
        1,
        2,
        3,
        255,
        256,
        65536,
        1 << 20,
        (1 << 26) + 1,
        1 << 31,
        (1 << 32) + 1,
        1 << 40,
        (1 << 63) + 1,
        u64::MAX,
    ];
    let sizes = [
        0usize,
        1,
        2,
        3,
        4,
        8,
        64,
        1 << 20,
        1 << 26,
        1 << 33,
        (1 << 34) + 1,
        usize::MAX,
    ];
    for &n in &nmembs {
        for &s in &sizes {
            let rule = check_size_arguments_overflow(n, s);
            let product = n as u128 * s as u128;
            // independent statement of the rule
            assert_eq!(
                rule,
                n != 0 && s != 0 && product <= 1u128 << 34,
                "rule({n},{s})"
            );
            if !rule || product <= 1 << 26 {
                assert_eq!(
                    unsafe { shim_safe_malloc_ok(n, s) } != 0,
                    rule,
                    "WebPSafeMalloc({n},{s})"
                );
                assert_eq!(
                    unsafe { shim_safe_calloc_ok(n, s) } != 0,
                    rule,
                    "WebPSafeCalloc({n},{s})"
                );
            }
            cases += 1;
        }
    }
    assert!(
        safe_calloc::<u32>(0).is_none()
            && safe_malloc::<u8>(1 << 35).is_none()
            && webp_malloc(0).is_none()
    );
    assert_eq!(safe_calloc::<u32>(5), Some(vec![0u32; 5]));
    println!("utils_misc_stride_alignment_and_size_rules: {cases} differential cases matched");
}

#[test]
fn utils_misc_copy_plane_and_pixels() {
    let mut rng = Rng(0x706c616e);
    let mut cases = 0;
    for _ in 0..3000 {
        let w = 1 + rng.range(40) as i32;
        let h = 1 + rng.range(20) as i32;
        let pad_s = rng.range(9) as i32;
        let pad_d = rng.range(9) as i32;
        let neg_s = rng.range(3) == 0;
        let neg_d = rng.range(3) == 0;
        let (ss, ds) = (
            (w + pad_s) * if neg_s { -1 } else { 1 },
            (w + pad_d) * if neg_d { -1 } else { 1 },
        );
        // buffers big enough for any direction; offsets point at the first row copied
        let (sl, dl) = (
            ((w + pad_s) * h) as usize + 7,
            ((w + pad_d) * h) as usize + 7,
        );
        let so = if neg_s {
            ((h - 1) * (w + pad_s)) as usize
        } else {
            rng.range(7) as usize
        };
        let dof = if neg_d {
            ((h - 1) * (w + pad_d)) as usize
        } else {
            rng.range(7) as usize
        };
        let src: Vec<u8> = (0..sl).map(|_| rng.byte()).collect();
        let dst0: Vec<u8> = (0..dl).map(|_| rng.byte()).collect();
        let mut cd = dst0.clone();
        unsafe {
            shim_copy_plane(
                src.as_ptr(),
                so as isize,
                ss,
                cd.as_mut_ptr(),
                dof as isize,
                ds,
                w,
                h,
            )
        };
        let mut rd = dst0.clone();
        assert!(webp_copy_plane(&src, so, ss, &mut rd, dof, ds, w, h));
        assert_eq!(cd, rd, "WebPCopyPlane {w}x{h} strides {ss}/{ds}");
        cases += 1;

        // WebPCopyPixels: stride in pixels, positive
        let (sps, dps) = (w + pad_s, w + pad_d);
        let src32: Vec<u32> = (0..(sps * h) as usize).map(|_| rng.next() as u32).collect();
        let dst32: Vec<u32> = (0..(dps * h) as usize).map(|_| rng.next() as u32).collect();
        let mut c32 = dst32.clone();
        unsafe { shim_copy_pixels(src32.as_ptr(), sps, c32.as_mut_ptr(), dps, w, h) };
        let mut r32 = dst32.clone();
        assert!(webp_copy_pixels(&src32, sps, &mut r32, dps, w, h));
        assert_eq!(c32, r32, "WebPCopyPixels {w}x{h}");
        cases += 1;
    }
    // out-of-range rows are refused and leave the destination untouched (C: out-of-bounds access)
    let src = vec![1u8; 10];
    let mut dst = vec![9u8; 10];
    assert!(!webp_copy_plane(&src, 0, 4, &mut dst, 0, 4, 4, 5));
    assert_eq!(dst, vec![9u8; 10]);
    assert!(!webp_copy_plane(&src, 0, -4, &mut dst, 0, 4, 4, 2));
    assert!(webp_copy_plane(&src, 0, 4, &mut dst, 0, 4, 0, 5));
    println!("utils_misc_copy_plane_and_pixels: {cases} differential cases matched");
}
