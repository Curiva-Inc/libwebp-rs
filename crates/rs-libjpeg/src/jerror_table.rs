// Generated from libjpeg-turbo jerror.h (tag 3.2.1, JPEG_LIB_VERSION 62) by a one-off script; do not edit.
// Message codes and the standard message table (C: jerror.h / jerror.c:jpeg_std_message_table).

pub const JMSG_NOMESSAGE: i32 = 0;
pub const JERR_ARITH_NOTIMPL: i32 = 1;
pub const JERR_BAD_ALIGN_TYPE: i32 = 2;
pub const JERR_BAD_ALLOC_CHUNK: i32 = 3;
pub const JERR_BAD_BUFFER_MODE: i32 = 4;
pub const JERR_BAD_COMPONENT_ID: i32 = 5;
pub const JERR_BAD_DCT_COEF: i32 = 6;
pub const JERR_BAD_DCTSIZE: i32 = 7;
pub const JERR_BAD_HUFF_TABLE: i32 = 8;
pub const JERR_BAD_IN_COLORSPACE: i32 = 9;
pub const JERR_BAD_J_COLORSPACE: i32 = 10;
pub const JERR_BAD_LENGTH: i32 = 11;
pub const JERR_BAD_LIB_VERSION: i32 = 12;
pub const JERR_BAD_MCU_SIZE: i32 = 13;
pub const JERR_BAD_POOL_ID: i32 = 14;
pub const JERR_BAD_PRECISION: i32 = 15;
pub const JERR_BAD_PROGRESSION: i32 = 16;
pub const JERR_BAD_PROG_SCRIPT: i32 = 17;
pub const JERR_BAD_SAMPLING: i32 = 18;
pub const JERR_BAD_SCAN_SCRIPT: i32 = 19;
pub const JERR_BAD_STATE: i32 = 20;
pub const JERR_BAD_STRUCT_SIZE: i32 = 21;
pub const JERR_BAD_VIRTUAL_ACCESS: i32 = 22;
pub const JERR_BUFFER_SIZE: i32 = 23;
pub const JERR_CANT_SUSPEND: i32 = 24;
pub const JERR_CCIR601_NOTIMPL: i32 = 25;
pub const JERR_COMPONENT_COUNT: i32 = 26;
pub const JERR_CONVERSION_NOTIMPL: i32 = 27;
pub const JERR_DAC_INDEX: i32 = 28;
pub const JERR_DAC_VALUE: i32 = 29;
pub const JERR_DHT_INDEX: i32 = 30;
pub const JERR_DQT_INDEX: i32 = 31;
pub const JERR_EMPTY_IMAGE: i32 = 32;
pub const JERR_EMS_READ: i32 = 33;
pub const JERR_EMS_WRITE: i32 = 34;
pub const JERR_EOI_EXPECTED: i32 = 35;
pub const JERR_FILE_READ: i32 = 36;
pub const JERR_FILE_WRITE: i32 = 37;
pub const JERR_FRACT_SAMPLE_NOTIMPL: i32 = 38;
pub const JERR_HUFF_CLEN_OVERFLOW: i32 = 39;
pub const JERR_HUFF_MISSING_CODE: i32 = 40;
pub const JERR_IMAGE_TOO_BIG: i32 = 41;
pub const JERR_INPUT_EMPTY: i32 = 42;
pub const JERR_INPUT_EOF: i32 = 43;
pub const JERR_MISMATCHED_QUANT_TABLE: i32 = 44;
pub const JERR_MISSING_DATA: i32 = 45;
pub const JERR_MODE_CHANGE: i32 = 46;
pub const JERR_NOTIMPL: i32 = 47;
pub const JERR_NOT_COMPILED: i32 = 48;
pub const JERR_NO_BACKING_STORE: i32 = 49;
pub const JERR_NO_HUFF_TABLE: i32 = 50;
pub const JERR_NO_IMAGE: i32 = 51;
pub const JERR_NO_QUANT_TABLE: i32 = 52;
pub const JERR_NO_SOI: i32 = 53;
pub const JERR_OUT_OF_MEMORY: i32 = 54;
pub const JERR_QUANT_COMPONENTS: i32 = 55;
pub const JERR_QUANT_FEW_COLORS: i32 = 56;
pub const JERR_QUANT_MANY_COLORS: i32 = 57;
pub const JERR_SOF_DUPLICATE: i32 = 58;
pub const JERR_SOF_NO_SOS: i32 = 59;
pub const JERR_SOF_UNSUPPORTED: i32 = 60;
pub const JERR_SOI_DUPLICATE: i32 = 61;
pub const JERR_SOS_NO_SOF: i32 = 62;
pub const JERR_TFILE_CREATE: i32 = 63;
pub const JERR_TFILE_READ: i32 = 64;
pub const JERR_TFILE_SEEK: i32 = 65;
pub const JERR_TFILE_WRITE: i32 = 66;
pub const JERR_TOO_LITTLE_DATA: i32 = 67;
pub const JERR_UNKNOWN_MARKER: i32 = 68;
pub const JERR_VIRTUAL_BUG: i32 = 69;
pub const JERR_WIDTH_OVERFLOW: i32 = 70;
pub const JERR_XMS_READ: i32 = 71;
pub const JERR_XMS_WRITE: i32 = 72;
pub const JMSG_COPYRIGHT: i32 = 73;
pub const JMSG_VERSION: i32 = 74;
pub const JTRC_16BIT_TABLES: i32 = 75;
pub const JTRC_ADOBE: i32 = 76;
pub const JTRC_APP0: i32 = 77;
pub const JTRC_APP14: i32 = 78;
pub const JTRC_DAC: i32 = 79;
pub const JTRC_DHT: i32 = 80;
pub const JTRC_DQT: i32 = 81;
pub const JTRC_DRI: i32 = 82;
pub const JTRC_EMS_CLOSE: i32 = 83;
pub const JTRC_EMS_OPEN: i32 = 84;
pub const JTRC_EOI: i32 = 85;
pub const JTRC_HUFFBITS: i32 = 86;
pub const JTRC_JFIF: i32 = 87;
pub const JTRC_JFIF_BADTHUMBNAILSIZE: i32 = 88;
pub const JTRC_JFIF_EXTENSION: i32 = 89;
pub const JTRC_JFIF_THUMBNAIL: i32 = 90;
pub const JTRC_MISC_MARKER: i32 = 91;
pub const JTRC_PARMLESS_MARKER: i32 = 92;
pub const JTRC_QUANTVALS: i32 = 93;
pub const JTRC_QUANT_3_NCOLORS: i32 = 94;
pub const JTRC_QUANT_NCOLORS: i32 = 95;
pub const JTRC_QUANT_SELECTED: i32 = 96;
pub const JTRC_RECOVERY_ACTION: i32 = 97;
pub const JTRC_RST: i32 = 98;
pub const JTRC_SMOOTH_NOTIMPL: i32 = 99;
pub const JTRC_SOF: i32 = 100;
pub const JTRC_SOF_COMPONENT: i32 = 101;
pub const JTRC_SOI: i32 = 102;
pub const JTRC_SOS: i32 = 103;
pub const JTRC_SOS_COMPONENT: i32 = 104;
pub const JTRC_SOS_PARAMS: i32 = 105;
pub const JTRC_TFILE_CLOSE: i32 = 106;
pub const JTRC_TFILE_OPEN: i32 = 107;
pub const JTRC_THUMB_JPEG: i32 = 108;
pub const JTRC_THUMB_PALETTE: i32 = 109;
pub const JTRC_THUMB_RGB: i32 = 110;
pub const JTRC_UNKNOWN_IDS: i32 = 111;
pub const JTRC_XMS_CLOSE: i32 = 112;
pub const JTRC_XMS_OPEN: i32 = 113;
pub const JWRN_ADOBE_XFORM: i32 = 114;
pub const JWRN_BOGUS_PROGRESSION: i32 = 115;
pub const JWRN_EXTRANEOUS_DATA: i32 = 116;
pub const JWRN_HIT_MARKER: i32 = 117;
pub const JWRN_HUFF_BAD_CODE: i32 = 118;
pub const JWRN_JFIF_MAJOR: i32 = 119;
pub const JWRN_JPEG_EOF: i32 = 120;
pub const JWRN_MUST_RESYNC: i32 = 121;
pub const JWRN_NOT_SEQUENTIAL: i32 = 122;
pub const JWRN_TOO_MUCH_DATA: i32 = 123;
pub const JERR_BAD_CROP_SPEC: i32 = 124;
pub const JERR_NO_ARITH_TABLE: i32 = 125;
pub const JWRN_ARITH_BAD_CODE: i32 = 126;
pub const JWRN_BOGUS_ICC: i32 = 127;
pub const JERR_BAD_DROP_SAMPLING: i32 = 128;
pub const JERR_BAD_RESTART: i32 = 129;

pub const MESSAGE_TABLE: [&str; 130] = [
    "Bogus message code %d",
    "Sorry, arithmetic coding is not implemented",
    "ALIGN_TYPE is wrong, please fix",
    "MAX_ALLOC_CHUNK is wrong, please fix",
    "Bogus buffer control mode",
    "Invalid component ID %d in SOS",
    "DCT coefficient (lossy) or spatial difference (lossless) out of range",
    "IDCT output block size %d not supported",
    "Bogus Huffman table definition",
    "Bogus input colorspace",
    "Bogus JPEG colorspace",
    "Bogus marker length",
    "Wrong JPEG library version: library is %d, caller expects %d",
    "Sampling factors too large for interleaved scan",
    "Invalid memory pool code %d",
    "Unsupported JPEG data precision %d",
    "Invalid progressive/lossless parameters Ss=%d Se=%d Ah=%d Al=%d",
    "Invalid progressive/lossless parameters at scan script entry %d",
    "Bogus sampling factors",
    "Invalid scan script at entry %d",
    "Improper call to JPEG library in state %d",
    "JPEG parameter struct mismatch: library thinks size is %u, caller expects %u",
    "Bogus virtual array access",
    "Buffer passed to JPEG library is too small",
    "Suspension not allowed here",
    "CCIR601 sampling not implemented yet",
    "Too many color components: %d, max %d",
    "Unsupported color conversion request",
    "Bogus DAC index %d",
    "Bogus DAC value 0x%x",
    "Bogus DHT index %d",
    "Bogus DQT index %d",
    "Empty JPEG image (DNL not supported)",
    "Read from EMS failed",
    "Write to EMS failed",
    "Didn't expect more than one scan",
    "Input file read error",
    "Output file write error --- out of disk space?",
    "Fractional sampling not implemented yet",
    "Huffman code size table overflow",
    "Missing Huffman code table entry",
    "Maximum supported image dimension is %u pixels",
    "Empty input file",
    "Premature end of input file",
    "Cannot transcode due to multiple use of quantization table %d",
    "Scan script does not transmit all data",
    "Invalid color quantization mode change",
    "Requested features are incompatible",
    "Requested feature was omitted at compile time",
    "Memory limit exceeded",
    "Huffman table 0x%02x was not defined",
    "JPEG datastream contains no image",
    "Quantization table 0x%02x was not defined",
    "Not a JPEG file: starts with 0x%02x 0x%02x",
    "Insufficient memory (case %d)",
    "Cannot quantize more than %d color components",
    "Cannot quantize to fewer than %d colors",
    "Cannot quantize to more than %d colors",
    "Invalid JPEG file structure: two SOF markers",
    "Invalid JPEG file structure: missing SOS marker",
    "Unsupported JPEG process: SOF type 0x%02x",
    "Invalid JPEG file structure: two SOI markers",
    "Invalid JPEG file structure: SOS before SOF",
    "Failed to create temporary file %s",
    "Read failed on temporary file",
    "Seek failed on temporary file",
    "Write failed on temporary file --- out of disk space?",
    "Application transferred too few scanlines",
    "Unsupported marker type 0x%02x",
    "Virtual array controller messed up",
    "Image too wide for this implementation",
    "Read from XMS failed",
    "Write to XMS failed",
    "Copyright (C) 1991-1998, Thomas G. Lane, Guido Vollbeding",
    "6b  27-Mar-1998",
    "Caution: quantization tables are too coarse for baseline JPEG",
    "Adobe APP14 marker: version %d, flags 0x%04x 0x%04x, transform %d",
    "Unknown APP0 marker (not JFIF), length %u",
    "Unknown APP14 marker (not Adobe), length %u",
    "Define Arithmetic Table 0x%02x: 0x%02x",
    "Define Huffman Table 0x%02x",
    "Define Quantization Table %d  precision %d",
    "Define Restart Interval %u",
    "Freed EMS handle %u",
    "Obtained EMS handle %u",
    "End Of Image",
    "        %3d %3d %3d %3d %3d %3d %3d %3d",
    "JFIF APP0 marker: version %d.%02d, density %dx%d  %d",
    "Warning: thumbnail image size does not match data length %u",
    "JFIF extension marker: type 0x%02x, length %u",
    "    with %d x %d thumbnail image",
    "Miscellaneous marker 0x%02x, length %u",
    "Unexpected marker 0x%02x",
    "        %4u %4u %4u %4u %4u %4u %4u %4u",
    "Quantizing to %d = %d*%d*%d colors",
    "Quantizing to %d colors",
    "Selected %d colors for quantization",
    "At marker 0x%02x, recovery action %d",
    "RST%d",
    "Smoothing not supported with nonstandard sampling ratios",
    "Start Of Frame 0x%02x: width=%u, height=%u, components=%d",
    "    Component %d: %dhx%dv q=%d",
    "Start of Image",
    "Start Of Scan: %d components",
    "    Component %d: dc=%d ac=%d",
    "  Ss=%d, Se=%d, Ah=%d, Al=%d",
    "Closed temporary file %s",
    "Opened temporary file %s",
    "JFIF extension marker: JPEG-compressed thumbnail image, length %u",
    "JFIF extension marker: palette thumbnail image, length %u",
    "JFIF extension marker: RGB thumbnail image, length %u",
    "Unrecognized component IDs %d %d %d, assuming YCbCr (lossy) or RGB (lossless)",
    "Freed XMS handle %u",
    "Obtained XMS handle %u",
    "Unknown Adobe color transform code %d",
    "Inconsistent progression sequence for component %d coefficient %d",
    "Corrupt JPEG data: %u extraneous bytes before marker 0x%02x",
    "Corrupt JPEG data: premature end of data segment",
    "Corrupt JPEG data: bad Huffman code",
    "Warning: unknown JFIF revision number %d.%02d",
    "Premature end of JPEG file",
    "Corrupt JPEG data: found marker 0x%02x instead of RST%d",
    "Invalid SOS parameters for sequential JPEG",
    "Application transferred too many scanlines",
    "Invalid crop request",
    "Arithmetic table 0x%02x was not defined",
    "Corrupt JPEG data: bad arithmetic code",
    "Corrupt JPEG data: bad ICC marker",
    "Component index %d: mismatching sampling ratio %d:%d, %d:%d, %c",
    "Invalid restart interval %d; must be an integer multiple of the number of MCUs in an MCU row (%d)",
];
pub const LAST_MESSAGE_CODE: i32 = 130;
