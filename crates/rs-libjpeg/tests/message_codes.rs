//! The Rust message-code table must have exactly the names and numbers of the C `J_MESSAGE_CODE` enum.
use libjpeg_oracle as oj;

#[test]
fn message_codes_match_c_enum() {
    let src = include_str!("../src/jerror_table.rs");
    let mut n = 0;
    for line in src.lines() {
        if let Some(rest) = line.strip_prefix("pub const ") {
            let Some((name, val)) = rest.split_once(": i32 = ") else {
                continue;
            };
            if !(name.starts_with("JERR_")
                || name.starts_with("JWRN_")
                || name.starts_with("JTRC_")
                || name.starts_with("JMSG_"))
            {
                continue;
            }
            let code: usize = val.trim_end_matches(';').parse().unwrap();
            if name == "JMSG_LASTMSGCODE" {
                continue;
            }
            assert_eq!(oj::codes::MESSAGE_NAMES[code], name, "code {code}");
            n += 1;
        }
    }
    assert_eq!(n, rs_libjpeg::msg::LAST_MESSAGE_CODE as usize);
    eprintln!("message_codes_match_c_enum: {n} codes compared, 0 mismatches");
}
