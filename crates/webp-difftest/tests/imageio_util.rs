//! WebPGuessImageType, ImgIoUtilCheckSizeArgumentsOverflow and example_util number parsing vs the original C.
use webp_difftest::Rng;
use webp_imageio::example_util::*;
use webp_imageio::image_dec::webp_guess_image_type;
use webp_imageio::imageio_util::img_io_util_check_size_arguments_overflow;
use webp_imageio::oracle;

#[test]
fn imageio_guess_type() {
    let mut rng = Rng(5);
    let mut n = 0;
    let magics: [&[u8]; 12] = [
        b"\x89PNG\r\n\x1a\n",
        b"\xff\xd8\xff\xe0",
        b"\xff\xd8\xff\x00",
        b"\xff\xd7\xff\xe0",
        b"II*\0",
        b"MM\0*",
        b"RIFF",
        b"P5\n",
        b"P6 ",
        b"P7\n",
        b"P4\n",
        b"P8\n",
    ];
    for m in magics {
        for len in [0usize, 4, 11, 12, 13, 40] {
            for fill in 0..6 {
                let mut d = vec![0u8; len];
                for b in d.iter_mut() {
                    *b = rng.byte();
                }
                let k = m.len().min(len);
                d[..k].copy_from_slice(&m[..k]);
                if &m[..4.min(m.len())] == b"RIFF" && len >= 12 && fill % 2 == 0 {
                    d[8..12].copy_from_slice(b"WEBP");
                }
                assert_eq!(
                    oracle::guess_image_type(&d),
                    webp_guess_image_type(&d) as i32,
                    "{m:?} len={len}"
                );
                n += 1;
            }
        }
    }
    for _ in 0..5000 {
        let len = rng.range(20) as usize;
        let mut d: Vec<u8> = (0..len).map(|_| rng.byte()).collect();
        if len >= 4 && rng.range(2) == 0 {
            d[0] = [0x89, 0xff, b'I', b'M', b'R', b'P'][rng.range(6) as usize];
        }
        assert_eq!(
            oracle::guess_image_type(&d),
            webp_guess_image_type(&d) as i32
        );
        n += 1;
    }
    eprintln!("imageio_guess_type: {n} differential cases matched");
}

#[test]
fn imageio_check_size_overflow() {
    let mut rng = Rng(77);
    let mut n = 0;
    let specials: [u64; 10] = [
        0,
        1,
        4,
        0x7fff_ffff,
        0x8000_0000,
        0xffff_ffff,
        0x1_0000_0000,
        1 << 40,
        u64::MAX,
        16383 * 4,
    ];
    for &s in &specials {
        for &h in &[0usize, 1, 2, 16383, 1 << 20, 1 << 31, usize::MAX] {
            assert_eq!(
                oracle::check_size_overflow(s, h),
                img_io_util_check_size_arguments_overflow(s, h),
                "{s} {h}"
            );
            n += 1;
        }
    }
    for _ in 0..20000 {
        let s = rng.next() >> rng.range(60);
        let h = (rng.next() >> rng.range(60)) as usize;
        assert_eq!(
            oracle::check_size_overflow(s, h),
            img_io_util_check_size_arguments_overflow(s, h),
            "{s} {h}"
        );
        n += 1;
    }
    eprintln!("imageio_check_size_overflow: {n} differential cases matched");
}

#[test]
fn imageio_example_util_numbers() {
    let strs = [
        "0",
        "1",
        "12",
        "-5",
        "+7",
        " 42",
        "\t9",
        "0x1f",
        "0X1F",
        "0x",
        "0xg",
        "010",
        "08",
        "abc",
        "",
        " ",
        "-",
        "+",
        "99999999999",
        "4294967295",
        "4294967296",
        "-4294967296",
        "18446744073709551615",
        "18446744073709551616",
        "12abc",
        "12 34",
        "z",
        "Z9",
        "1,2,3",
        "1,x",
        "1,,3",
        ",",
        "7,",
        "3.5",
        "-0",
        "00",
        "0b11",
    ];
    let mut n = 0;
    for s in strs {
        for base in [0, 8, 10, 16, 2, 36] {
            for err_in in [0, 1] {
                let c = oracle::ex_get_uint(s, base, err_in);
                let mut e = err_in;
                let r = ex_util_get_uint(Some(s), base, Some(&mut e));
                assert_eq!(c, (r, e), "uint {s:?} base {base} err_in {err_in}");
                let c = oracle::ex_get_int(s, base, err_in);
                let mut e = err_in;
                let r = ex_util_get_int(Some(s), base, Some(&mut e));
                assert_eq!(c, (r, e), "int {s:?} base {base}");
                n += 2;
            }
            for max in [0, 1, 2, 4] {
                let (cn, cv) = oracle::ex_get_ints(s, base, max);
                let mut out = vec![0i32; max as usize];
                let rn = ex_util_get_ints(Some(s), base, max, &mut out);
                assert_eq!(cn, rn, "ints count {s:?} base {base} max {max}");
                if cn > 0 {
                    assert_eq!(cv[..cn as usize], out[..cn as usize], "ints {s:?}");
                }
                n += 1;
            }
        }
    }
    let floats = [
        "0",
        "1",
        "-1.5",
        "+2.25",
        ".5",
        "5.",
        "1e3",
        "1E-3",
        "1e",
        "1e+",
        "1e+2x",
        "abc",
        "",
        "  3.14",
        "3.14abc",
        "-",
        ".",
        "inf",
        "-inf",
        "INF",
        "infinity",
        "nan",
        "NaN",
        "1.7976931348623157e308",
        "1e400",
        "1e-400",
        "0.1",
        "16777217",
        "3.4028236e38",
        "123456789.123456789",
        "00012",
        "-0",
        "1.5.5",
        "1,5",
    ];
    for s in floats {
        for err_in in [0, 1] {
            let (cf, ce) = oracle::ex_get_float(s, err_in);
            let mut e = err_in;
            let rf = ex_util_get_float(Some(s), Some(&mut e));
            assert_eq!(ce, e, "float err {s:?}");
            assert!(
                cf.to_bits() == rf.to_bits() || (cf.is_nan() && rf.is_nan()),
                "float {s:?}: C {cf} Rust {rf}"
            );
            n += 1;
        }
    }
    eprintln!("imageio_example_util_numbers: {n} differential cases matched");
}
