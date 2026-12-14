//! ICC profile validation for iCCP, and the floating-point string checks used by pCAL/sCAL.
// C: png.c:png_icc_*, png_check_fp_number, png_check_fp_string

use crate::read::{PngRead, Result};

fn be32(b: &[u8]) -> u32 {
    u32::from_be_bytes([b[0], b[1], b[2], b[3]])
}

fn is_icc_signature_char(it: u64) -> bool {
    it == 32 || (48..=57).contains(&it) || (65..=90).contains(&it) || (97..=122).contains(&it)
}

fn is_icc_signature(it: u64) -> bool {
    is_icc_signature_char(it >> 24)
        && is_icc_signature_char((it >> 16) & 0xff)
        && is_icc_signature_char((it >> 8) & 0xff)
        && is_icc_signature_char(it & 0xff)
}

fn tag_char(byte: u32) -> u8 {
    let b = (byte & 0xff) as u8;
    if (32..=126).contains(&b) {
        b
    } else {
        b'?'
    }
}

/// `png_safecat()` over a byte vector standing for the C buffer of `bufsize` bytes.
fn safecat(buf: &mut Vec<u8>, bufsize: usize, s: &[u8]) {
    // `pos` is `buf.len()`.
    if buf.len() < bufsize {
        for &c in s {
            if c == 0 || buf.len() >= bufsize - 1 {
                break;
            }
            buf.push(c);
        }
    }
}

/// `png_icc_profile_error()`: raises the (benign, so warned) error and returns `false`.
// C: png.c:png_icc_profile_error
fn profile_error(png: &mut PngRead<'_>, name: &[u8], value: u64, reason: &str) -> Result<bool> {
    let mut message: Vec<u8> = Vec::with_capacity(196);
    safecat(&mut message, 196, b"profile '");
    let pos = message.len();
    // `png_safecat(message, pos+79, pos, name)` copies at most 78 bytes of the name.
    safecat(&mut message, pos + 79, name);
    safecat(&mut message, 196, b"': ");
    if is_icc_signature(value) {
        message.push(b'\'');
        message.push(tag_char((value >> 24) as u32));
        message.push(tag_char((value >> 16) as u32));
        message.push(tag_char((value >> 8) as u32));
        message.push(tag_char(value as u32));
        message.push(b'\'');
        message.push(b':');
        message.push(b' ');
    } else {
        let hex = format!("{value:X}");
        safecat(&mut message, 196, hex.as_bytes());
        safecat(&mut message, 196, b"h: ");
    }
    safecat(&mut message, 196, reason.as_bytes());
    png.chunk_benign_error(&message)?;
    Ok(false)
}

/// `png_icc_check_length()`
// C: png.c:png_icc_check_length
pub(crate) fn check_length(png: &mut PngRead<'_>, name: &[u8], profile_length: u32) -> Result<bool> {
    if profile_length < 132 {
        return profile_error(png, name, u64::from(profile_length), "too short");
    }
    if profile_length as usize > png.user_chunk_malloc_max {
        return profile_error(png, name, u64::from(profile_length), "profile too long");
    }
    Ok(true)
}

const D50_NCIEXYZ: [u8; 12] = [0x00, 0x00, 0xf6, 0xd6, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0xd3, 0x2d];

/// `png_icc_check_header()`
// C: png.c:png_icc_check_header
pub(crate) fn check_header(
    png: &mut PngRead<'_>,
    name: &[u8],
    profile_length: u32,
    profile: &[u8],
    color_type: u8,
) -> Result<bool> {
    let mut temp = be32(profile);
    if temp != profile_length {
        return profile_error(png, name, u64::from(temp), "length does not match profile");
    }
    temp = u32::from(profile[8]);
    if temp > 3 && (profile_length & 3) != 0 {
        return profile_error(png, name, u64::from(profile_length), "invalid length");
    }
    temp = be32(&profile[128..]);
    if temp > 357_913_930 || u64::from(profile_length) < 132 + 12 * u64::from(temp) {
        return profile_error(png, name, u64::from(temp), "tag count too large");
    }
    temp = be32(&profile[64..]);
    if temp >= 0xffff {
        return profile_error(png, name, u64::from(temp), "invalid rendering intent");
    }
    if temp >= 4 {
        profile_error(png, name, u64::from(temp), "intent outside defined range")?;
    }
    temp = be32(&profile[36..]);
    if temp != 0x6163_7370 {
        return profile_error(png, name, u64::from(temp), "invalid signature");
    }
    if profile[68..80] != D50_NCIEXYZ {
        profile_error(png, name, 0, "PCS illuminant is not D50")?;
    }
    temp = be32(&profile[16..]);
    match temp {
        0x5247_4220 => {
            if color_type & crate::PNG_COLOR_MASK_COLOR == 0 {
                return profile_error(png, name, u64::from(temp), "RGB color space not permitted on grayscale PNG");
            }
        }
        0x4752_4159 => {
            if color_type & crate::PNG_COLOR_MASK_COLOR != 0 {
                return profile_error(png, name, u64::from(temp), "Gray color space not permitted on RGB PNG");
            }
        }
        _ => return profile_error(png, name, u64::from(temp), "invalid ICC profile color space"),
    }
    temp = be32(&profile[12..]);
    match temp {
        0x7363_6e72 | 0x6d6e_7472 | 0x7072_7472 | 0x7370_6163 => {}
        0x6162_7374 => {
            return profile_error(png, name, u64::from(temp), "invalid embedded Abstract ICC profile");
        }
        0x6c69_6e6b => {
            return profile_error(png, name, u64::from(temp), "unexpected DeviceLink ICC profile class");
        }
        0x6e6d_636c => {
            profile_error(png, name, u64::from(temp), "unexpected NamedColor ICC profile class")?;
        }
        _ => {
            profile_error(png, name, u64::from(temp), "unrecognized ICC profile class")?;
        }
    }
    temp = be32(&profile[20..]);
    match temp {
        0x5859_5a20 | 0x4c61_6220 => {}
        _ => return profile_error(png, name, u64::from(temp), "unexpected ICC PCS encoding"),
    }
    Ok(true)
}

/// `png_icc_check_tag_table()`
// C: png.c:png_icc_check_tag_table
pub(crate) fn check_tag_table(png: &mut PngRead<'_>, name: &[u8], profile_length: u32, profile: &[u8]) -> Result<bool> {
    let tag_count = be32(&profile[128..]);
    let mut tag = 132usize;
    for _ in 0..tag_count {
        let tag_id = be32(&profile[tag..]);
        let tag_start = be32(&profile[tag + 4..]);
        let tag_length = be32(&profile[tag + 8..]);
        if tag_start > profile_length || tag_length > profile_length - tag_start {
            return profile_error(png, name, u64::from(tag_id), "ICC profile tag outside profile");
        }
        if tag_start & 3 != 0 {
            profile_error(png, name, u64::from(tag_id), "ICC profile tag start not a multiple of 4")?;
        }
        tag += 12;
    }
    Ok(true)
}

// ---------------------------------------------------------------------------------------------
// png_check_fp_number / png_check_fp_string
// ---------------------------------------------------------------------------------------------

const FP_INTEGER: i32 = 0;
const FP_FRACTION: i32 = 1;
const FP_EXPONENT: i32 = 2;
const FP_STATE: i32 = 3;
const FP_SAW_SIGN: i32 = 4;
const FP_SAW_DIGIT: i32 = 8;
const FP_SAW_DOT: i32 = 16;
const FP_SAW_E: i32 = 32;
const FP_SAW_ANY: i32 = 60;
const FP_WAS_VALID: i32 = 64;
const FP_NEGATIVE: i32 = 128;
const FP_NONZERO: i32 = 256;
const FP_STICKY: i32 = 448;

/// `PNG_FP_IS_POSITIVE(state)`
pub(crate) fn fp_is_positive(state: i32) -> bool {
    state & (FP_NONZERO | FP_NEGATIVE) == FP_NONZERO
}

/// `png_check_fp_number()`: scans from `*whereami`, updating the state; `true` when a digit was seen.
// C: png.c:png_check_fp_number
pub(crate) fn check_fp_number(string: &[u8], statep: &mut i32, whereami: &mut usize) -> bool {
    let mut state = *statep;
    let mut i = *whereami;
    let size = string.len();
    'scan: while i < size {
        let ty = match string[i] {
            43 => FP_SAW_SIGN,
            45 => FP_SAW_SIGN + FP_NEGATIVE,
            46 => FP_SAW_DOT,
            48 => FP_SAW_DIGIT,
            49..=57 => FP_SAW_DIGIT + FP_NONZERO,
            69 | 101 => FP_SAW_E,
            _ => break 'scan,
        };
        let add = |state: &mut i32, flags: i32| *state |= flags;
        let set = |state: &mut i32, value: i32| *state = value | (*state & FP_STICKY);
        match (state & FP_STATE) + (ty & FP_SAW_ANY) {
            x if x == FP_INTEGER + FP_SAW_SIGN => {
                if state & FP_SAW_ANY != 0 {
                    break 'scan;
                }
                add(&mut state, ty);
            }
            x if x == FP_INTEGER + FP_SAW_DOT => {
                if state & FP_SAW_DOT != 0 {
                    break 'scan;
                } else if state & FP_SAW_DIGIT != 0 {
                    add(&mut state, ty);
                } else {
                    set(&mut state, FP_FRACTION | ty);
                }
            }
            x if x == FP_INTEGER + FP_SAW_DIGIT => {
                if state & FP_SAW_DOT != 0 {
                    set(&mut state, FP_FRACTION | FP_SAW_DOT);
                }
                add(&mut state, ty | FP_WAS_VALID);
            }
            x if x == FP_INTEGER + FP_SAW_E => {
                if state & FP_SAW_DIGIT == 0 {
                    break 'scan;
                }
                set(&mut state, FP_EXPONENT);
            }
            x if x == FP_FRACTION + FP_SAW_DIGIT => {
                add(&mut state, ty | FP_WAS_VALID);
            }
            x if x == FP_FRACTION + FP_SAW_E => {
                if state & FP_SAW_DIGIT == 0 {
                    break 'scan;
                }
                set(&mut state, FP_EXPONENT);
            }
            x if x == FP_EXPONENT + FP_SAW_SIGN => {
                if state & FP_SAW_ANY != 0 {
                    break 'scan;
                }
                add(&mut state, FP_SAW_SIGN);
            }
            x if x == FP_EXPONENT + FP_SAW_DIGIT => {
                add(&mut state, FP_SAW_DIGIT | FP_WAS_VALID);
            }
            _ => break 'scan,
        }
        i += 1;
    }
    *statep = state;
    *whereami = i;
    state & FP_SAW_DIGIT != 0
}

/// `png_check_fp_string()` (non-zero state means valid)
// C: png.c:png_check_fp_string
pub(crate) fn check_fp_string(string: &[u8]) -> bool {
    let mut state = 0;
    let mut idx = 0usize;
    check_fp_number(string, &mut state, &mut idx) && (idx == string.len() || string[idx] == 0)
}
