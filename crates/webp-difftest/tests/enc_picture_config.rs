//! Differential tests: `webp::enc::config` against the original C `config_enc.c`.
mod enc_picture_common;
use enc_picture_common::{arr_to_cfg, cfg_to_arr};
use webp::enc::config::*;
use webp::types::Preset;
use webp_difftest::Rng;
use webp_oracle as _;

extern "C" {
    fn shim_config_nfields() -> i32;
    fn shim_config_preset(preset: i32, quality: f32, out: *mut i32) -> i32;
    fn shim_config_lossless_preset(inp: *const i32, level: i32, out: *mut i32) -> i32;
    fn shim_config_validate(inp: *const i32) -> i32;
}

const PRESETS: [Preset; 6] = [
    Preset::Default,
    Preset::Picture,
    Preset::Photo,
    Preset::Drawing,
    Preset::Icon,
    Preset::Text,
];

#[test]
fn enc_picture_config_struct_size() {
    assert_eq!(unsafe { shim_config_nfields() }, 29);
}

#[test]
fn enc_picture_config_presets() {
    let qualities = [
        0.0f32,
        1.0,
        25.5,
        50.0,
        75.0,
        99.9,
        100.0,
        100.5,
        -1.0,
        f32::NAN,
        f32::INFINITY,
        -0.0,
    ];
    let mut n = 0;
    for (pi, &p) in PRESETS.iter().enumerate() {
        for &q in &qualities {
            let mut c = WebPConfig::zeroed();
            let ok = webp_config_preset(&mut c, p, q);
            let mut out = [0i32; 29];
            let cok = unsafe { shim_config_preset(pi as i32, q, out.as_mut_ptr()) };
            assert_eq!(ok as i32, cok, "preset {pi} q {q}");
            assert_eq!(cfg_to_arr(&c), out, "preset {pi} q {q}");
            n += 1;
        }
    }
    // abi mismatch
    let mut c = WebPConfig::zeroed();
    assert!(!webp_config_init_internal(
        &mut c,
        Preset::Default,
        75.0,
        0x0310
    ));
    assert!(webp_config_init_internal(
        &mut c,
        Preset::Default,
        75.0,
        0x0200 + 0x10
    ));
    assert_eq!(WebPConfig::default(), {
        let mut d = WebPConfig::zeroed();
        assert!(webp_config_preset(&mut d, Preset::Default, 75.0));
        d
    });
    println!("{n} differential cases matched");
}

#[test]
fn enc_picture_config_lossless_presets() {
    let mut n = 0;
    for level in -2..=12 {
        for &preset in PRESETS.iter() {
            let mut c = WebPConfig::zeroed();
            assert!(webp_config_preset(&mut c, preset, 60.0));
            let arr = cfg_to_arr(&c);
            let ok = webp_config_lossless_preset(&mut c, level);
            let mut out = [0i32; 29];
            let cok = unsafe { shim_config_lossless_preset(arr.as_ptr(), level, out.as_mut_ptr()) };
            assert_eq!(ok as i32, cok);
            if ok {
                assert_eq!(cfg_to_arr(&c), out, "level {level}");
            } else {
                assert_eq!(cfg_to_arr(&c), arr);
            }
            n += 1;
        }
    }
    println!("{n} differential cases matched");
}

#[test]
fn enc_picture_config_validate_random() {
    let mut rng = Rng(0xC0FFEE);
    let mut base = WebPConfig::zeroed();
    assert!(webp_config_preset(&mut base, Preset::Default, 75.0));
    let special_ints = [
        i32::MIN,
        -1,
        0,
        1,
        2,
        3,
        4,
        5,
        6,
        7,
        8,
        10,
        11,
        50,
        99,
        100,
        101,
        i32::MAX,
    ];
    let special_f = [
        0.0f32,
        -0.0,
        1.0,
        100.0,
        100.0001,
        -0.0001,
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        1e30,
    ];
    let (mut n, mut valid) = (0, 0);
    for _ in 0..60000 {
        let mut a = cfg_to_arr(&base);
        let nmut = 1 + rng.range(3);
        for _ in 0..nmut {
            let i = rng.range(29) as usize;
            a[i] = if i == 1 || i == 5 {
                special_f[rng.range(special_f.len() as u32) as usize].to_bits() as i32
            } else if rng.range(3) == 0 {
                rng.next() as i32
            } else {
                special_ints[rng.range(special_ints.len() as u32) as usize]
            };
        }
        let c = arr_to_cfg(&a);
        let r = webp_validate_config(&c);
        let cr = unsafe { shim_config_validate(a.as_ptr()) };
        assert_eq!(r as i32, cr, "{a:?}");
        valid += r as i32;
        n += 1;
    }
    assert!(valid > 1000 && valid < n);
    println!("{n} differential cases matched ({valid} valid)");
}
