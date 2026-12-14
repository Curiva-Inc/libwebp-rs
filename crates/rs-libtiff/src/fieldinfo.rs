//! Field (tag) descriptors, the counterpart of `TIFFField` in libtiff.
use std::borrow::Cow;

use crate::consts::*;

pub const TIFF_NOTYPE: u16 = 0;
pub const TIFF_ANY: u16 = 0;
pub const TIFF_BYTE: u16 = 1;
pub const TIFF_ASCII: u16 = 2;
pub const TIFF_SHORT: u16 = 3;
pub const TIFF_LONG: u16 = 4;
pub const TIFF_RATIONAL: u16 = 5;
pub const TIFF_SBYTE: u16 = 6;
pub const TIFF_UNDEFINED: u16 = 7;
pub const TIFF_SSHORT: u16 = 8;
pub const TIFF_SLONG: u16 = 9;
pub const TIFF_SRATIONAL: u16 = 10;
pub const TIFF_FLOAT: u16 = 11;
pub const TIFF_DOUBLE: u16 = 12;
pub const TIFF_IFD: u16 = 13;
pub const TIFF_LONG8: u16 = 16;
pub const TIFF_SLONG8: u16 = 17;
pub const TIFF_IFD8: u16 = 18;

/// Static field-table row (see `fieldtab.rs`).
#[derive(Debug, Clone, Copy)]
pub struct FieldDef {
    pub tag: u32,
    pub readcount: i16,
    pub writecount: i16,
    pub ftype: u16,
    /// `TIFF_SETGET_*` value.
    pub sg: u8,
    pub bit: u16,
    pub oktochange: bool,
    pub passcount: bool,
    pub name: &'static str,
}

/// A registered field. Anonymous fields (unknown tags) own their name.
#[derive(Debug, Clone)]
pub struct Field {
    pub tag: u32,
    pub readcount: i32,
    pub writecount: i32,
    pub ftype: u16,
    pub sg: u8,
    pub bit: u16,
    pub oktochange: bool,
    pub passcount: bool,
    pub anonymous: bool,
    pub name: Cow<'static, str>,
}

impl From<&FieldDef> for Field {
    fn from(d: &FieldDef) -> Field {
        Field {
            tag: d.tag,
            readcount: d.readcount as i32,
            writecount: d.writecount as i32,
            ftype: d.ftype,
            sg: d.sg,
            bit: d.bit,
            oktochange: d.oktochange,
            passcount: d.passcount,
            anonymous: false,
            name: Cow::Borrowed(d.name),
        }
    }
}

/// `TIFFDataWidth`.
pub fn data_width(t: u16) -> usize {
    match t {
        0 | TIFF_BYTE | TIFF_ASCII | TIFF_SBYTE | TIFF_UNDEFINED => 1,
        TIFF_SHORT | TIFF_SSHORT => 2,
        TIFF_LONG | TIFF_SLONG | TIFF_FLOAT | TIFF_IFD => 4,
        TIFF_RATIONAL | TIFF_SRATIONAL | TIFF_DOUBLE | TIFF_LONG8 | TIFF_SLONG8 | TIFF_IFD8 => 8,
        _ => 0,
    }
}

/// `TIFFFieldSetGetSize`.
pub fn setget_size(sg: u8) -> usize {
    match sg {
        TIFF_SETGET_UNDEFINED | TIFF_SETGET_ASCII | TIFF_SETGET_C0_ASCII | TIFF_SETGET_C16_ASCII
        | TIFF_SETGET_C32_ASCII | TIFF_SETGET_OTHER => 1,
        TIFF_SETGET_UINT8 | TIFF_SETGET_SINT8 | TIFF_SETGET_C0_UINT8 | TIFF_SETGET_C0_SINT8
        | TIFF_SETGET_C16_UINT8 | TIFF_SETGET_C16_SINT8 | TIFF_SETGET_C32_UINT8
        | TIFF_SETGET_C32_SINT8 => 1,
        TIFF_SETGET_UINT16 | TIFF_SETGET_SINT16 | TIFF_SETGET_C0_UINT16 | TIFF_SETGET_C0_SINT16
        | TIFF_SETGET_C16_UINT16 | TIFF_SETGET_C16_SINT16 | TIFF_SETGET_C32_UINT16
        | TIFF_SETGET_C32_SINT16 => 2,
        TIFF_SETGET_INT | TIFF_SETGET_UINT32 | TIFF_SETGET_SINT32 | TIFF_SETGET_FLOAT
        | TIFF_SETGET_UINT16_PAIR | TIFF_SETGET_C0_UINT32 | TIFF_SETGET_C0_SINT32
        | TIFF_SETGET_C0_FLOAT | TIFF_SETGET_C16_UINT32 | TIFF_SETGET_C16_SINT32
        | TIFF_SETGET_C16_FLOAT | TIFF_SETGET_C32_UINT32 | TIFF_SETGET_C32_SINT32
        | TIFF_SETGET_C32_FLOAT => 4,
        TIFF_SETGET_UINT64 | TIFF_SETGET_SINT64 | TIFF_SETGET_DOUBLE | TIFF_SETGET_IFD8
        | TIFF_SETGET_C0_UINT64 | TIFF_SETGET_C0_SINT64 | TIFF_SETGET_C0_DOUBLE
        | TIFF_SETGET_C0_IFD8 | TIFF_SETGET_C16_UINT64 | TIFF_SETGET_C16_SINT64
        | TIFF_SETGET_C16_DOUBLE | TIFF_SETGET_C16_IFD8 | TIFF_SETGET_C32_UINT64
        | TIFF_SETGET_C32_SINT64 | TIFF_SETGET_C32_DOUBLE | TIFF_SETGET_C32_IFD8 => 8,
        _ => 0,
    }
}

/// `_TIFFCreateAnonField`.
pub fn anon_field(tag: u32, ftype: u16) -> Field {
    let sg = match ftype {
        TIFF_BYTE | TIFF_UNDEFINED => TIFF_SETGET_C32_UINT8,
        TIFF_ASCII => TIFF_SETGET_C32_ASCII,
        TIFF_SHORT => TIFF_SETGET_C32_UINT16,
        TIFF_LONG => TIFF_SETGET_C32_UINT32,
        TIFF_RATIONAL | TIFF_SRATIONAL | TIFF_FLOAT => TIFF_SETGET_C32_FLOAT,
        TIFF_SBYTE => TIFF_SETGET_C32_SINT8,
        TIFF_SSHORT => TIFF_SETGET_C32_SINT16,
        TIFF_SLONG => TIFF_SETGET_C32_SINT32,
        TIFF_DOUBLE => TIFF_SETGET_C32_DOUBLE,
        TIFF_IFD | TIFF_IFD8 => TIFF_SETGET_C32_IFD8,
        TIFF_LONG8 => TIFF_SETGET_C32_UINT64,
        TIFF_SLONG8 => TIFF_SETGET_C32_SINT64,
        _ => TIFF_SETGET_UNDEFINED,
    };
    Field {
        tag,
        readcount: TIFF_VARIABLE2,
        writecount: TIFF_VARIABLE2,
        ftype,
        sg,
        bit: FIELD_CUSTOM as u16,
        oktochange: true,
        passcount: true,
        anonymous: true,
        name: Cow::Owned(format!("Tag {}", tag as i32)),
    }
}
