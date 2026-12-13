// Differential tests of the webpmux port against the original C tool.
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
mod common;
use common::*;
use webp_difftest::corpus;

fn mux_c(args: &[&str], ins: &[(&str, &[u8])]) -> Option<Vec<u8>> {
    let r = run_bin(&oracle_bin("webpmux"), args, ins, b"");
    r.files.get("o.webp").cloned()
}

#[test]
fn webpmux_matches_c() {
    let files = corpus(53);
    let imgs: Vec<&Vec<u8>> = files
        .iter()
        .map(|(_, d)| d)
        .filter(|d| d.len() > 30)
        .take(5)
        .collect();
    assert!(imgs.len() >= 5);
    let meta = b"0123456789abcdefXYZ".to_vec();
    let meta_even = b"0123456789abcdef".to_vec();
    let mut b = Batch::new("webpmux");

    // Animations created from frames, many frame-argument spellings.
    let frame_ins: Vec<(&str, &[u8])> = vec![
        ("f0.webp", imgs[0]),
        ("f1.webp", imgs[1]),
        ("f2.webp", imgs[2]),
        ("f3.webp", imgs[3]),
        ("f4.webp", imgs[4]),
        ("m.bin", &meta),
    ];
    let frame_specs = [
        "+100",
        "+100+10+20",
        "+100+10+20+1",
        "+100+10+20+1+b",
        "+100+10+20+0-b",
        "+100+11+21+1+b",
        "+0+0+0+0+b",
        "+5+2+2+2+b",
        "+100+10",
        "+100+10+20+1+x",
        "+100+10+20+1+b+7",
        "+",
        "abc",
        "+16777215",
        "+-5",
        "+100+0+0+1b",
        "+100+0+0+1-b",
    ];
    for spec in frame_specs {
        b.case(
            "webpmux",
            &["-frame", "f0.webp", spec, "-o", "o.webp"],
            &frame_ins,
            b"",
        );
    }
    b.case(
        "webpmux",
        &[
            "-frame", "f0.webp", "+100", "-frame", "f1.webp", "+50+2+2", "-frame", "f2.webp",
            "+25", "-o", "o.webp",
        ],
        &frame_ins,
        b"",
    );
    for lc in ["0", "1", "65535", "65536", "-1", "abc", "7"] {
        b.case(
            "webpmux",
            &[
                "-frame", "f0.webp", "+100", "-frame", "f1.webp", "+20", "-loop", lc, "-o",
                "o.webp",
            ],
            &frame_ins,
            b"",
        );
    }
    for bg in [
        "0,0,0,0",
        "255,255,255,255",
        "128,255,255,255",
        "1,2,3",
        "256,0,0,0",
        "a,b,c,d",
        "1, 2, 3, 4",
        "-1,2,3,4",
    ] {
        b.case(
            "webpmux",
            &[
                "-frame", "f0.webp", "+100", "-frame", "f1.webp", "+20", "-bgcolor", bg, "-o",
                "o.webp",
            ],
            &frame_ins,
            b"",
        );
    }
    b.case(
        "webpmux",
        &[
            "-frame", "f0.webp", "+100", "-loop", "3", "-bgcolor", "9,8,7,6", "-frame", "f1.webp",
            "+20", "-o", "o.webp",
        ],
        &frame_ins,
        b"",
    );
    // Frame errors.
    b.case(
        "webpmux",
        &["-frame", "missing.webp", "+100", "-o", "o.webp"],
        &frame_ins,
        b"",
    );
    b.case(
        "webpmux",
        &["-frame", "m.bin", "+100", "-o", "o.webp"],
        &frame_ins,
        b"",
    );
    b.case(
        "webpmux",
        &["-frame", "f0.webp", "+100", "-o", "-"],
        &frame_ins,
        b"",
    );
    b.case("webpmux", &["-loop", "3", "-o", "o.webp"], &frame_ins, b"");
    b.case(
        "webpmux",
        &[
            "-frame",
            "f0.webp",
            "+10",
            "-duration",
            "10",
            "-o",
            "o.webp",
        ],
        &frame_ins,
        b"",
    );

    let anim = mux_c(
        &[
            "-frame",
            "f0.webp",
            "+100",
            "-frame",
            "f1.webp",
            "+50+4+4+1",
            "-frame",
            "f2.webp",
            "+25+0+0+0-b",
            "-frame",
            "f3.webp",
            "+30",
            "-loop",
            "5",
            "-bgcolor",
            "10,20,30,40",
            "-o",
            "o.webp",
        ],
        &frame_ins,
    )
    .expect("anim");
    let still = imgs[0].clone();
    let with_meta = mux_c(
        &["-set", "icc", "m.bin", "still.webp", "-o", "o.webp"],
        &[("still.webp", &still), ("m.bin", &meta)],
    )
    .expect("icc");
    let with_all = {
        let a = run_bin(
            &oracle_bin("webpmux"),
            &["-set", "exif", "m2.bin", "icc.webp", "-o", "o1.webp"],
            &[("icc.webp", &with_meta), ("m2.bin", &meta_even)],
            b"",
        );
        let o1 = a.files["o1.webp"].clone();
        let a = run_bin(
            &oracle_bin("webpmux"),
            &["-set", "xmp", "m.bin", "o1.webp", "-o", "o.webp"],
            &[("o1.webp", &o1), ("m.bin", &meta)],
            b"",
        );
        a.files["o.webp"].clone()
    };
    let anim_meta = mux_c(
        &["-set", "xmp", "m.bin", "anim.webp", "-o", "o.webp"],
        &[("anim.webp", &anim), ("m.bin", &meta)],
    )
    .expect("anim xmp");
    let ins: Vec<(&str, &[u8])> = vec![
        ("anim.webp", &anim),
        ("still.webp", &still),
        ("meta.webp", &with_meta),
        ("all.webp", &with_all),
        ("animmeta.webp", &anim_meta),
        ("m.bin", &meta),
        ("m2.bin", &meta_even),
        ("junk.webp", b"not a webp"),
        ("empty.bin", b""),
    ];
    let inputs = [
        "anim.webp",
        "still.webp",
        "meta.webp",
        "all.webp",
        "animmeta.webp",
        "junk.webp",
        "missing.webp",
    ];

    for inp in inputs {
        b.case("webpmux", &["-info", inp], &ins, b"");
        for kind in ["icc", "exif", "xmp"] {
            b.case("webpmux", &["-get", kind, inp, "-o", "o.bin"], &ins, b"");
            b.case("webpmux", &["-strip", kind, inp, "-o", "o.webp"], &ins, b"");
            b.case(
                "webpmux",
                &["-set", kind, "m.bin", inp, "-o", "o.webp"],
                &ins,
                b"",
            );
            b.case(
                "webpmux",
                &["-set", kind, "m2.bin", inp, "-o", "o.webp"],
                &ins,
                b"",
            );
            b.case(
                "webpmux",
                &["-set", kind, "empty.bin", inp, "-o", "o.webp"],
                &ins,
                b"",
            );
            b.case(
                "webpmux",
                &["-set", kind, "missing.bin", inp, "-o", "o.webp"],
                &ins,
                b"",
            );
        }
        for n in ["0", "1", "2", "3", "4", "5", "-1", "x"] {
            b.case(
                "webpmux",
                &["-get", "frame", n, inp, "-o", "o.webp"],
                &ins,
                b"",
            );
        }
        for d in [
            "100", "0", "33,2", "200,10,0", "50,2,3", "7,3", "7,0,2", "-3", "a", "5,x", "10,99,0",
            "10,2,99", "1,1,1",
        ] {
            b.case("webpmux", &["-duration", d, inp, "-o", "o.webp"], &ins, b"");
        }
        b.case(
            "webpmux",
            &[
                "-duration",
                "200,10,0",
                "-duration",
                "150,6,50",
                inp,
                "-o",
                "o.webp",
            ],
            &ins,
            b"",
        );
        b.case(
            "webpmux",
            &[
                "-duration",
                "100,1",
                "-duration",
                "20,2,3",
                inp,
                "-o",
                "o.webp",
            ],
            &ins,
            b"",
        );
        for lc in ["0", "9", "65535", "65536", "x"] {
            b.case(
                "webpmux",
                &["-set", "loop", lc, inp, "-o", "o.webp"],
                &ins,
                b"",
            );
        }
        for bg in ["1,2,3,4", "0,0,0,0", "300,0,0,0", "x"] {
            b.case(
                "webpmux",
                &["-set", "bgcolor", bg, inp, "-o", "o.webp"],
                &ins,
                b"",
            );
        }
    }
    b.case(
        "webpmux",
        &["-get", "icc", "all.webp", "-o", "-"],
        &ins,
        b"",
    );
    b.case("webpmux", &["-info", "-"], &[], &anim);
    b.case(
        "webpmux",
        &["-get", "exif", "-", "-o", "o.bin"],
        &[],
        &with_all,
    );
    b.case(
        "webpmux",
        &["-strip", "icc", "all.webp", "-o", "/nonexistent-dir/o.webp"],
        &ins,
        b"",
    );

    // Argument-file mode.
    b.case(
        "webpmux",
        &["args.txt"],
        &[("args.txt", b"-info anim.webp\n"), ("anim.webp", &anim)],
        b"",
    );
    b.case(
        "webpmux",
        &["args.txt"],
        &[
            ("args.txt", b"-get icc\nall.webp -o o.bin\n"),
            ("all.webp", &with_all),
        ],
        b"",
    );
    b.case("webpmux", &["nothere.txt"], &[], b"");

    // Syntax errors and messages.
    let cases: &[&[&str]] = &[
        &[],
        &["-h"],
        &["-help"],
        &["-version"],
        &["-get"],
        &["-set"],
        &["-strip"],
        &["-info"],
        &["-info", "a", "b"],
        &["-get", "icc"],
        &["-get", "icc", "anim.webp"],
        &["-get", "-get", "icc", "anim.webp", "-o", "o"],
        &["-set", "-set", "icc", "x", "anim.webp", "-o", "o"],
        &["-strip", "-strip", "icc", "anim.webp", "-o", "o"],
        &["-info", "anim.webp", "-info", "anim.webp"],
        &["-get", "icc", "anim.webp", "-o", "a", "-o", "b"],
        &["-get", "icc", "-strip", "icc", "anim.webp", "-o", "o"],
        &["-get", "frame", "anim.webp", "-o", "o"],
        &["-get", "frame"],
        &["-get", "icc", "exif", "anim.webp", "-o", "o"],
        &["-get", "bogus", "anim.webp", "-o", "o"],
        &["-bogus"],
        &["icc"],
        &["-get", "icc", "anim.webp", "meta.webp", "-o", "o"],
        &["-get", "icc", "--", "anim.webp", "-o", "o.bin"],
        &["-get", "icc", "--"],
        &["-o"],
        &["-frame"],
        &["-frame", "f"],
        &["-loop"],
        &["-duration"],
        &["-duration", "5"],
        &["-strip", "frame", "anim.webp", "-o", "o"],
        &["-set", "frame", "anim.webp", "-o", "o"],
        &["-set", "loop", "-o", "o.webp"],
        &["-strip", "icc", "icc", "-o", "o.webp"],
        &["-get", "icc", "icc", "-o", "o.bin"],
        &["-info", "anim.webp", "-o", "x"],
        &[
            "-get", "exif", "all.webp", "-o", "o.bin", "-frame", "x", "+1",
        ],
    ];
    for c in cases {
        b.case("webpmux", c, &ins, b"");
    }
    eprintln!(
        "webpmux inputs: anim {} bytes, still {} bytes",
        anim.len(),
        still.len()
    );
    b.finish();
}
