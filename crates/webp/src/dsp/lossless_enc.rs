//! Port of `src/dsp/lossless_enc.c` (and the encoder half of `lossless.h`, plus the log / prefix-encode parts of
//! `lossless_common.h` whose tables are defined in that `.c`): VP8L encoder-side DSP, scalar path only.
//!
//! Pointer conventions follow `lossless.rs`: where the C functions read `in[-1]` / `upper[x +- 1]` through
//! pointers into one buffer, the Rust functions take the slice plus explicit positions.
//!
//! DEVIATION (floating point): `FastSLog2Slow_C` / `FastLog2Slow_C` evaluate
//! `LOG_2_RECIPROCAL_FIXED_DOUBLE * v * log((double)v) + .5` in `double` for `v >= 65536`. GCC on aarch64
//! contracts `a * b + c` into a fused multiply-add (`-ffp-contract=fast` is its GNU-C default), on x86-64
//! without `-mfma` it does not. The Rust port selects the matching form per target
//! (`target_arch = "aarch64"` or `target_feature = "fma"` fused via `f64::mul_add`, otherwise separate multiply and add); the operation
//! order is otherwise the C one. `ln` is the platform libm `log`, like the C. See the differential tests.

use super::lossless::{
    color_transform_delta, div_round, left_of, vp8l_predictor10, vp8l_predictor11,
    vp8l_predictor12, vp8l_predictor13, vp8l_predictor2, vp8l_predictor3, vp8l_predictor4,
    vp8l_predictor5, vp8l_predictor6, vp8l_predictor7, vp8l_predictor8, vp8l_predictor9,
    vp8l_sub_pixels, Multipliers,
};
use crate::types::ARGB_BLACK;

/// `VP8L_NON_TRIVIAL_SYM` (`(uint16_t)0xffff`, src/enc/histogram_enc.h).
pub const VP8L_NON_TRIVIAL_SYM: u32 = 0xffff;

pub const APPROX_LOG_WITH_CORRECTION_MAX: u32 = 65536;
pub const APPROX_LOG_MAX: u32 = 4096;
pub const LOG_2_PRECISION_BITS: u32 = 23;
pub const LOG_2_RECIPROCAL: f64 = std::f64::consts::LOG2_E;
/// `LOG_2_RECIPROCAL * (1 << LOG_2_PRECISION_BITS)`.
pub const LOG_2_RECIPROCAL_FIXED_DOUBLE: f64 = 12102203.161561485379934310913085937500;
pub const LOG_2_RECIPROCAL_FIXED: u64 = 12102203;
pub const LOG_LOOKUP_IDX_MAX: u32 = 256;
pub const PREFIX_LOOKUP_IDX_MAX: usize = 512;

/// `VP8LPrefixCode`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PrefixCode {
    pub code: i8,
    pub extra_bits: i8,
}

const fn pc(code: i8, extra_bits: i8) -> PrefixCode {
    PrefixCode { code, extra_bits }
}

// C: src/dsp/lossless_enc.c:32 (lookup table of round(log2(i) * (1 << 23)))
pub static K_LOG2_TABLE: [u32; 256] = [
    0, 0, 8388608, 13295629, 16777216, 19477745, 21684237, 23549800, 25165824, 26591258, 27866353,
    29019816, 30072845, 31041538, 31938408, 32773374, 33554432, 34288123, 34979866, 35634199,
    36254961, 36845429, 37408424, 37946388, 38461453, 38955489, 39430146, 39886887, 40327016,
    40751698, 41161982, 41558811, 41943040, 42315445, 42676731, 43027545, 43368474, 43700062,
    44022807, 44337167, 44643569, 44942404, 45234037, 45518808, 45797032, 46069003, 46334996,
    46595268, 46850061, 47099600, 47344097, 47583753, 47818754, 48049279, 48275495, 48497560,
    48715624, 48929828, 49140306, 49347187, 49550590, 49750631, 49947419, 50141058, 50331648,
    50519283, 50704053, 50886044, 51065339, 51242017, 51416153, 51587818, 51757082, 51924012,
    52088670, 52251118, 52411415, 52569616, 52725775, 52879946, 53032177, 53182516, 53331012,
    53477707, 53622645, 53765868, 53907416, 54047327, 54185640, 54322389, 54457611, 54591338,
    54723604, 54854440, 54983876, 55111943, 55238669, 55364082, 55488208, 55611074, 55732705,
    55853126, 55972361, 56090432, 56207362, 56323174, 56437887, 56551524, 56664103, 56775645,
    56886168, 56995691, 57104232, 57211808, 57318436, 57424133, 57528914, 57632796, 57735795,
    57837923, 57939198, 58039632, 58139239, 58238033, 58336027, 58433234, 58529666, 58625336,
    58720256, 58814437, 58907891, 59000628, 59092661, 59183999, 59274652, 59364632, 59453947,
    59542609, 59630625, 59718006, 59804761, 59890898, 59976426, 60061354, 60145690, 60229443,
    60312620, 60395229, 60477278, 60558775, 60639726, 60720140, 60800023, 60879382, 60958224,
    61036555, 61114383, 61191714, 61268554, 61344908, 61420785, 61496188, 61571124, 61645600,
    61719620, 61793189, 61866315, 61939001, 62011253, 62083076, 62154476, 62225457, 62296024,
    62366182, 62435935, 62505289, 62574248, 62642816, 62710997, 62778797, 62846219, 62913267,
    62979946, 63046260, 63112212, 63177807, 63243048, 63307939, 63372484, 63436687, 63500551,
    63564080, 63627277, 63690146, 63752690, 63814912, 63876816, 63938405, 63999682, 64060650,
    64121313, 64181673, 64241734, 64301498, 64360969, 64420148, 64479040, 64537646, 64595970,
    64654014, 64711782, 64769274, 64826495, 64883447, 64940132, 64996553, 65052711, 65108611,
    65164253, 65219641, 65274776, 65329662, 65384299, 65438691, 65492840, 65546747, 65600416,
    65653847, 65707044, 65760008, 65812741, 65865245, 65917522, 65969575, 66021404, 66073013,
    66124403, 66175575, 66226531, 66277275, 66327806, 66378127, 66428240, 66478146, 66527847,
    66577345, 66626641, 66675737, 66724635, 66773336, 66821842, 66870154, 66918274, 66966204,
    67013944, 67061497,
];

// C: src/dsp/lossless_enc.c:81
pub static K_SLOG2_TABLE: [u64; 256] = [
    0,
    0,
    16777216,
    39886887,
    67108864,
    97388723,
    130105423,
    164848600,
    201326592,
    239321324,
    278663526,
    319217973,
    360874141,
    403539997,
    447137711,
    491600606,
    536870912,
    582898099,
    629637592,
    677049776,
    725099212,
    773754010,
    822985323,
    872766924,
    923074875,
    973887230,
    1025183802,
    1076945958,
    1129156447,
    1181799249,
    1234859451,
    1288323135,
    1342177280,
    1396409681,
    1451008871,
    1505964059,
    1561265072,
    1616902301,
    1672866655,
    1729149526,
    1785742744,
    1842638548,
    1899829557,
    1957308741,
    2015069397,
    2073105127,
    2131409817,
    2189977618,
    2248802933,
    2307880396,
    2367204859,
    2426771383,
    2486575220,
    2546611805,
    2606876748,
    2667365819,
    2728074942,
    2789000187,
    2850137762,
    2911484006,
    2973035382,
    3034788471,
    3096739966,
    3158886666,
    3221225472,
    3283753383,
    3346467489,
    3409364969,
    3472443085,
    3535699182,
    3599130679,
    3662735070,
    3726509920,
    3790452862,
    3854561593,
    3918833872,
    3983267519,
    4047860410,
    4112610476,
    4177515704,
    4242574127,
    4307783833,
    4373142952,
    4438649662,
    4504302186,
    4570098787,
    4636037770,
    4702117480,
    4768336298,
    4834692645,
    4901184974,
    4967811774,
    5034571569,
    5101462912,
    5168484389,
    5235634615,
    5302912235,
    5370315922,
    5437844376,
    5505496324,
    5573270518,
    5641165737,
    5709180782,
    5777314477,
    5845565671,
    5913933235,
    5982416059,
    6051013057,
    6119723161,
    6188545324,
    6257478518,
    6326521733,
    6395673979,
    6464934282,
    6534301685,
    6603775250,
    6673354052,
    6743037185,
    6812823756,
    6882712890,
    6952703725,
    7022795412,
    7092987118,
    7163278025,
    7233667324,
    7304154222,
    7374737939,
    7445417707,
    7516192768,
    7587062379,
    7658025806,
    7729082328,
    7800231234,
    7871471825,
    7942803410,
    8014225311,
    8085736859,
    8157337394,
    8229026267,
    8300802839,
    8372666477,
    8444616560,
    8516652476,
    8588773618,
    8660979393,
    8733269211,
    8805642493,
    8878098667,
    8950637170,
    9023257446,
    9095958945,
    9168741125,
    9241603454,
    9314545403,
    9387566451,
    9460666086,
    9533843800,
    9607099093,
    9680431471,
    9753840445,
    9827325535,
    9900886263,
    9974522161,
    10048232765,
    10122017615,
    10195876260,
    10269808253,
    10343813150,
    10417890516,
    10492039919,
    10566260934,
    10640553138,
    10714916116,
    10789349456,
    10863852751,
    10938425600,
    11013067604,
    11087778372,
    11162557513,
    11237404645,
    11312319387,
    11387301364,
    11462350205,
    11537465541,
    11612647010,
    11687894253,
    11763206912,
    11838584638,
    11914027082,
    11989533899,
    12065104750,
    12140739296,
    12216437206,
    12292198148,
    12368021795,
    12443907826,
    12519855920,
    12595865759,
    12671937032,
    12748069427,
    12824262637,
    12900516358,
    12976830290,
    13053204134,
    13129637595,
    13206130381,
    13282682202,
    13359292772,
    13435961806,
    13512689025,
    13589474149,
    13666316903,
    13743217014,
    13820174211,
    13897188225,
    13974258793,
    14051385649,
    14128568535,
    14205807192,
    14283101363,
    14360450796,
    14437855239,
    14515314443,
    14592828162,
    14670396151,
    14748018167,
    14825693972,
    14903423326,
    14981205995,
    15059041743,
    15136930339,
    15214871554,
    15292865160,
    15370910930,
    15449008641,
    15527158071,
    15605359001,
    15683611210,
    15761914485,
    15840268608,
    15918673369,
    15997128556,
    16075633960,
    16154189373,
    16232794589,
    16311449405,
    16390153617,
    16468907026,
    16547709431,
    16626560636,
    16705460444,
    16784408661,
    16863405094,
    16942449552,
    17021541845,
    17100681785,
];

// C: src/dsp/lossless_enc.c:147
pub static K_PREFIX_ENCODE_CODE: [PrefixCode; 512] = [
    pc(0, 0),
    pc(0, 0),
    pc(1, 0),
    pc(2, 0),
    pc(3, 0),
    pc(4, 1),
    pc(4, 1),
    pc(5, 1),
    pc(5, 1),
    pc(6, 2),
    pc(6, 2),
    pc(6, 2),
    pc(6, 2),
    pc(7, 2),
    pc(7, 2),
    pc(7, 2),
    pc(7, 2),
    pc(8, 3),
    pc(8, 3),
    pc(8, 3),
    pc(8, 3),
    pc(8, 3),
    pc(8, 3),
    pc(8, 3),
    pc(8, 3),
    pc(9, 3),
    pc(9, 3),
    pc(9, 3),
    pc(9, 3),
    pc(9, 3),
    pc(9, 3),
    pc(9, 3),
    pc(9, 3),
    pc(10, 4),
    pc(10, 4),
    pc(10, 4),
    pc(10, 4),
    pc(10, 4),
    pc(10, 4),
    pc(10, 4),
    pc(10, 4),
    pc(10, 4),
    pc(10, 4),
    pc(10, 4),
    pc(10, 4),
    pc(10, 4),
    pc(10, 4),
    pc(10, 4),
    pc(10, 4),
    pc(11, 4),
    pc(11, 4),
    pc(11, 4),
    pc(11, 4),
    pc(11, 4),
    pc(11, 4),
    pc(11, 4),
    pc(11, 4),
    pc(11, 4),
    pc(11, 4),
    pc(11, 4),
    pc(11, 4),
    pc(11, 4),
    pc(11, 4),
    pc(11, 4),
    pc(11, 4),
    pc(12, 5),
    pc(12, 5),
    pc(12, 5),
    pc(12, 5),
    pc(12, 5),
    pc(12, 5),
    pc(12, 5),
    pc(12, 5),
    pc(12, 5),
    pc(12, 5),
    pc(12, 5),
    pc(12, 5),
    pc(12, 5),
    pc(12, 5),
    pc(12, 5),
    pc(12, 5),
    pc(12, 5),
    pc(12, 5),
    pc(12, 5),
    pc(12, 5),
    pc(12, 5),
    pc(12, 5),
    pc(12, 5),
    pc(12, 5),
    pc(12, 5),
    pc(12, 5),
    pc(12, 5),
    pc(12, 5),
    pc(12, 5),
    pc(12, 5),
    pc(12, 5),
    pc(12, 5),
    pc(13, 5),
    pc(13, 5),
    pc(13, 5),
    pc(13, 5),
    pc(13, 5),
    pc(13, 5),
    pc(13, 5),
    pc(13, 5),
    pc(13, 5),
    pc(13, 5),
    pc(13, 5),
    pc(13, 5),
    pc(13, 5),
    pc(13, 5),
    pc(13, 5),
    pc(13, 5),
    pc(13, 5),
    pc(13, 5),
    pc(13, 5),
    pc(13, 5),
    pc(13, 5),
    pc(13, 5),
    pc(13, 5),
    pc(13, 5),
    pc(13, 5),
    pc(13, 5),
    pc(13, 5),
    pc(13, 5),
    pc(13, 5),
    pc(13, 5),
    pc(13, 5),
    pc(13, 5),
    pc(14, 6),
    pc(14, 6),
    pc(14, 6),
    pc(14, 6),
    pc(14, 6),
    pc(14, 6),
    pc(14, 6),
    pc(14, 6),
    pc(14, 6),
    pc(14, 6),
    pc(14, 6),
    pc(14, 6),
    pc(14, 6),
    pc(14, 6),
    pc(14, 6),
    pc(14, 6),
    pc(14, 6),
    pc(14, 6),
    pc(14, 6),
    pc(14, 6),
    pc(14, 6),
    pc(14, 6),
    pc(14, 6),
    pc(14, 6),
    pc(14, 6),
    pc(14, 6),
    pc(14, 6),
    pc(14, 6),
    pc(14, 6),
    pc(14, 6),
    pc(14, 6),
    pc(14, 6),
    pc(14, 6),
    pc(14, 6),
    pc(14, 6),
    pc(14, 6),
    pc(14, 6),
    pc(14, 6),
    pc(14, 6),
    pc(14, 6),
    pc(14, 6),
    pc(14, 6),
    pc(14, 6),
    pc(14, 6),
    pc(14, 6),
    pc(14, 6),
    pc(14, 6),
    pc(14, 6),
    pc(14, 6),
    pc(14, 6),
    pc(14, 6),
    pc(14, 6),
    pc(14, 6),
    pc(14, 6),
    pc(14, 6),
    pc(14, 6),
    pc(14, 6),
    pc(14, 6),
    pc(14, 6),
    pc(14, 6),
    pc(14, 6),
    pc(14, 6),
    pc(14, 6),
    pc(14, 6),
    pc(15, 6),
    pc(15, 6),
    pc(15, 6),
    pc(15, 6),
    pc(15, 6),
    pc(15, 6),
    pc(15, 6),
    pc(15, 6),
    pc(15, 6),
    pc(15, 6),
    pc(15, 6),
    pc(15, 6),
    pc(15, 6),
    pc(15, 6),
    pc(15, 6),
    pc(15, 6),
    pc(15, 6),
    pc(15, 6),
    pc(15, 6),
    pc(15, 6),
    pc(15, 6),
    pc(15, 6),
    pc(15, 6),
    pc(15, 6),
    pc(15, 6),
    pc(15, 6),
    pc(15, 6),
    pc(15, 6),
    pc(15, 6),
    pc(15, 6),
    pc(15, 6),
    pc(15, 6),
    pc(15, 6),
    pc(15, 6),
    pc(15, 6),
    pc(15, 6),
    pc(15, 6),
    pc(15, 6),
    pc(15, 6),
    pc(15, 6),
    pc(15, 6),
    pc(15, 6),
    pc(15, 6),
    pc(15, 6),
    pc(15, 6),
    pc(15, 6),
    pc(15, 6),
    pc(15, 6),
    pc(15, 6),
    pc(15, 6),
    pc(15, 6),
    pc(15, 6),
    pc(15, 6),
    pc(15, 6),
    pc(15, 6),
    pc(15, 6),
    pc(15, 6),
    pc(15, 6),
    pc(15, 6),
    pc(15, 6),
    pc(15, 6),
    pc(15, 6),
    pc(15, 6),
    pc(15, 6),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(16, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
    pc(17, 7),
];

// C: src/dsp/lossless_enc.c:214
pub static K_PREFIX_ENCODE_EXTRA_BITS_VALUE: [u8; 512] = [
    0, 0, 0, 0, 0, 0, 1, 0, 1, 0, 1, 2, 3, 0, 1, 2, 3, 0, 1, 2, 3, 4, 5, 6, 7, 0, 1, 2, 3, 4, 5, 6,
    7, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11,
    12, 13, 14, 15, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21,
    22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15,
    16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9,
    10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32, 33,
    34, 35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47, 48, 49, 50, 51, 52, 53, 54, 55, 56, 57,
    58, 59, 60, 61, 62, 63, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19,
    20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 41, 42, 43,
    44, 45, 46, 47, 48, 49, 50, 51, 52, 53, 54, 55, 56, 57, 58, 59, 60, 61, 62, 63, 0, 1, 2, 3, 4,
    5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29,
    30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47, 48, 49, 50, 51, 52, 53,
    54, 55, 56, 57, 58, 59, 60, 61, 62, 63, 64, 65, 66, 67, 68, 69, 70, 71, 72, 73, 74, 75, 76, 77,
    78, 79, 80, 81, 82, 83, 84, 85, 86, 87, 88, 89, 90, 91, 92, 93, 94, 95, 96, 97, 98, 99, 100,
    101, 102, 103, 104, 105, 106, 107, 108, 109, 110, 111, 112, 113, 114, 115, 116, 117, 118, 119,
    120, 121, 122, 123, 124, 125, 126, 127, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15,
    16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39,
    40, 41, 42, 43, 44, 45, 46, 47, 48, 49, 50, 51, 52, 53, 54, 55, 56, 57, 58, 59, 60, 61, 62, 63,
    64, 65, 66, 67, 68, 69, 70, 71, 72, 73, 74, 75, 76, 77, 78, 79, 80, 81, 82, 83, 84, 85, 86, 87,
    88, 89, 90, 91, 92, 93, 94, 95, 96, 97, 98, 99, 100, 101, 102, 103, 104, 105, 106, 107, 108,
    109, 110, 111, 112, 113, 114, 115, 116, 117, 118, 119, 120, 121, 122, 123, 124, 125, 126,
];

// C: src/dsp/lossless_common.h:84 (`VP8LFastLog2`): `v * log2(v)`-style table lookup for small values.
#[inline]
pub fn vp8l_fast_log2(v: u32) -> u32 {
    if v < LOG_LOOKUP_IDX_MAX {
        K_LOG2_TABLE[v as usize]
    } else {
        vp8l_fast_log2_slow(v)
    }
}

// C: src/dsp/lossless_common.h:88 (`VP8LFastSLog2`): fast calculation of `v * log2(v)` for integer input.
#[inline]
pub fn vp8l_fast_slog2(v: u32) -> u64 {
    if v < LOG_LOOKUP_IDX_MAX {
        K_SLOG2_TABLE[v as usize]
    } else {
        vp8l_fast_slog2_slow(v)
    }
}

// `a * b + .5` as the C compiler on the target evaluates it (see the module-level DEVIATION note).
#[cfg(any(target_arch = "aarch64", target_feature = "fma"))]
#[inline]
fn mul_add_half(a: f64, b: f64) -> f64 {
    a.mul_add(b, 0.5)
}
#[cfg(not(any(target_arch = "aarch64", target_feature = "fma")))]
#[inline]
fn mul_add_half(a: f64, b: f64) -> f64 {
    a * b + 0.5
}

/// `VP8LFastSLog2Slow` (`FastSLog2Slow_C`). `v >= 256`.
// C: src/dsp/lossless_enc.c:251
pub fn vp8l_fast_slog2_slow(v: u32) -> u64 {
    #[cfg(target_arch = "mips")]
    if super::cpu::have_mips32() {
        return super::lossless_enc_mips32::vp8l_fast_slog2_slow(v);
    }
    debug_assert!(v >= LOG_LOOKUP_IDX_MAX);
    if v < APPROX_LOG_WITH_CORRECTION_MAX {
        let orig_v = u64::from(v);
        let log_cnt = (31 - v.leading_zeros() as u64) - 7; // BitsLog2Floor(v) - 7
        let y = 1u32 << log_cnt;
        let v = v >> log_cnt;
        // vf = (2^log_cnt) * Xf; where y = 2^log_cnt and Xf < 256
        let correction = LOG_2_RECIPROCAL_FIXED.wrapping_mul(orig_v & u64::from(y - 1));
        orig_v
            .wrapping_mul(u64::from(K_LOG2_TABLE[v as usize]) + (log_cnt << LOG_2_PRECISION_BITS))
            .wrapping_add(correction)
    } else {
        // (K * v) * log(v) + .5 : see the module-level DEVIATION note.
        let vf = f64::from(v);
        mul_add_half(LOG_2_RECIPROCAL_FIXED_DOUBLE * vf, vf.ln()) as u64
    }
}

/// `VP8LFastLog2Slow` (`FastLog2Slow_C`). `v >= 256`.
// C: src/dsp/lossless_enc.c:283
pub fn vp8l_fast_log2_slow(v: u32) -> u32 {
    #[cfg(target_arch = "mips")]
    if super::cpu::have_mips32() {
        return super::lossless_enc_mips32::vp8l_fast_log2_slow(v);
    }
    debug_assert!(v >= LOG_LOOKUP_IDX_MAX);
    if v < APPROX_LOG_WITH_CORRECTION_MAX {
        let orig_v = v;
        let log_cnt = (31 - v.leading_zeros()) - 7; // BitsLog2Floor(v) - 7
        let y = 1u32 << log_cnt;
        let v = v >> log_cnt;
        let mut log_2 = K_LOG2_TABLE[v as usize].wrapping_add(log_cnt << LOG_2_PRECISION_BITS);
        if orig_v >= APPROX_LOG_MAX {
            // Add the correction factor only for large values of 'v' (the division is expensive).
            let correction = LOG_2_RECIPROCAL_FIXED.wrapping_mul(u64::from(orig_v & (y - 1)));
            log_2 = log_2.wrapping_add(div_round(correction as i64, i64::from(orig_v)) as u32);
        }
        log_2
    } else {
        mul_add_half(LOG_2_RECIPROCAL_FIXED_DOUBLE, f64::from(v).ln()) as u32
    }
}

// C: src/dsp/lossless_common.h:114 (`VP8LPrefixEncodeBitsNoLUT`). Defined in C only for `distance >= 3` (the
// callers use it from 512 up): 1 makes `BitsLog2Floor(0)` and 2 shifts by -1, both UB. The shifts here wrap their
// count like the hardware shifts of x86-64/aarch64 so that those inputs do not panic.
pub fn vp8l_prefix_encode_bits_no_lut(distance: i32) -> (i32, i32) {
    let distance = distance - 1;
    debug_assert!(distance > 0);
    let highest_bit = 31 - (distance as u32).leading_zeros() as i32; // BitsLog2Floor
    let second_highest_bit = (distance.wrapping_shr((highest_bit - 1) as u32)) & 1;
    let extra_bits = highest_bit - 1;
    let code = 2 * highest_bit + second_highest_bit;
    (code, extra_bits)
}

// C: src/dsp/lossless_common.h:122 (`VP8LPrefixEncodeNoLUT`): `(code, extra_bits, extra_bits_value)`.
pub fn vp8l_prefix_encode_no_lut(distance: i32) -> (i32, i32, i32) {
    let distance = distance - 1;
    debug_assert!(distance > 0);
    let highest_bit = 31 - (distance as u32).leading_zeros() as i32;
    let second_highest_bit = (distance.wrapping_shr((highest_bit - 1) as u32)) & 1;
    let extra_bits = highest_bit - 1;
    let extra_bits_value = distance & (1i32.wrapping_shl(extra_bits as u32).wrapping_sub(1));
    let code = 2 * highest_bit + second_highest_bit;
    (code, extra_bits, extra_bits_value)
}

// C: src/dsp/lossless_common.h:145 (`VP8LPrefixEncodeBits`): `(code, extra_bits)`.
pub fn vp8l_prefix_encode_bits(distance: i32) -> (i32, i32) {
    if (distance as usize) < PREFIX_LOOKUP_IDX_MAX && distance >= 0 {
        let p = K_PREFIX_ENCODE_CODE[distance as usize];
        (i32::from(p.code), i32::from(p.extra_bits))
    } else {
        vp8l_prefix_encode_bits_no_lut(distance)
    }
}

// C: src/dsp/lossless_common.h:157 (`VP8LPrefixEncode`): `(code, extra_bits, extra_bits_value)`.
pub fn vp8l_prefix_encode(distance: i32) -> (i32, i32, i32) {
    if (distance as usize) < PREFIX_LOOKUP_IDX_MAX && distance >= 0 {
        let p = K_PREFIX_ENCODE_CODE[distance as usize];
        (
            i32::from(p.code),
            i32::from(p.extra_bits),
            i32::from(K_PREFIX_ENCODE_EXTRA_BITS_VALUE[distance as usize]),
        )
    } else {
        vp8l_prefix_encode_no_lut(distance)
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Methods to calculate Entropy (Shannon).

/// `VP8LStreaks`: small struct to hold counters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Streaks {
    /// index: 0 = zero streak, 1 = non-zero streak
    pub counts: [i32; 2],
    /// `[zero/non-zero][streak<3 / streak>=3]`
    pub streaks: [[i32; 2]; 2],
}

/// `VP8LBitEntropy`: small struct to hold bit entropy results.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BitEntropy {
    pub entropy: u64,
    pub sum: u32,
    pub nonzeros: i32,
    pub max_val: u32,
    pub nonzero_code: u32,
}

impl Default for BitEntropy {
    fn default() -> Self {
        BitEntropy {
            entropy: 0,
            sum: 0,
            nonzeros: 0,
            max_val: 0,
            nonzero_code: VP8L_NON_TRIVIAL_SYM,
        }
    }
}

/// Combined Shannon entropy for distribution {X} and {X+Y}.
// C: src/dsp/lossless_enc.c:319 (`CombinedShannonEntropy_C`)
pub fn vp8l_combined_shannon_entropy_c(x: &[u32; 256], y: &[u32; 256]) -> u64 {
    let mut retval = 0u64;
    let mut sum_x = 0u32;
    let mut sum_xy = 0u32;
    for i in 0..256 {
        let xi = x[i];
        if xi != 0 {
            let xy = xi.wrapping_add(y[i]);
            sum_x = sum_x.wrapping_add(xi);
            retval = retval.wrapping_add(vp8l_fast_slog2(xi));
            sum_xy = sum_xy.wrapping_add(xy);
            retval = retval.wrapping_add(vp8l_fast_slog2(xy));
        } else if y[i] != 0 {
            sum_xy = sum_xy.wrapping_add(y[i]);
            retval = retval.wrapping_add(vp8l_fast_slog2(y[i]));
        }
    }
    vp8l_fast_slog2(sum_x)
        .wrapping_add(vp8l_fast_slog2(sum_xy))
        .wrapping_sub(retval)
}

#[inline]
pub fn vp8l_combined_shannon_entropy(x: &[u32; 256], y: &[u32; 256]) -> u64 {
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::lossless_enc_neon::vp8l_combined_shannon_entropy(x, y);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_avx2() {
            return super::lossless_enc_avx2::vp8l_combined_shannon_entropy(x, y);
        }
        if super::cpu::have_sse2() {
            return super::lossless_enc_sse2::vp8l_combined_shannon_entropy(x, y);
        }
    }
    vp8l_combined_shannon_entropy_c(x, y)
}

// C: src/dsp/lossless_enc.c:341 (`ShannonEntropy_C`)
pub fn vp8l_shannon_entropy(x: &[u32], n: usize) -> u64 {
    let mut retval = 0u64;
    let mut sum_x = 0u32;
    for &xi in &x[..n] {
        if xi != 0 {
            sum_x = sum_x.wrapping_add(xi);
            retval = retval.wrapping_add(vp8l_fast_slog2(xi));
        }
    }
    vp8l_fast_slog2(sum_x).wrapping_sub(retval)
}

// C: src/dsp/lossless_enc.c:356 (`VP8LBitEntropyInit`)
pub fn vp8l_bit_entropy_init(entropy: &mut BitEntropy) {
    *entropy = BitEntropy::default();
}

// C: src/dsp/lossless_enc.c:364 (`VP8LBitsEntropyUnrefined`)
pub fn vp8l_bits_entropy_unrefined(array: &[u32], n: usize, entropy: &mut BitEntropy) {
    vp8l_bit_entropy_init(entropy);
    for (i, &a) in array[..n].iter().enumerate() {
        if a != 0 {
            entropy.sum = entropy.sum.wrapping_add(a);
            entropy.nonzero_code = i as u32;
            entropy.nonzeros += 1;
            entropy.entropy = entropy.entropy.wrapping_add(vp8l_fast_slog2(a));
            if entropy.max_val < a {
                entropy.max_val = a;
            }
        }
    }
    entropy.entropy = vp8l_fast_slog2(entropy.sum).wrapping_sub(entropy.entropy);
}

// C: src/dsp/lossless_enc.c:384 (`GetEntropyUnrefinedHelper`)
#[inline]
fn get_entropy_unrefined_helper(
    val_prev: u32,
    i: i32,
    i_prev: i32,
    bit_entropy: &mut BitEntropy,
    stats: &mut Streaks,
) {
    let streak = i - i_prev;
    let long = usize::from(streak > 3);

    // Gather info for the bit entropy and Huffman cost.
    if val_prev != 0 {
        bit_entropy.sum = bit_entropy
            .sum
            .wrapping_add(val_prev.wrapping_mul(streak as u32));
        bit_entropy.nonzeros += streak;
        bit_entropy.nonzero_code = i_prev as u32;
        bit_entropy.entropy = bit_entropy
            .entropy
            .wrapping_add(vp8l_fast_slog2(val_prev).wrapping_mul(streak as u64));
        if bit_entropy.max_val < val_prev {
            bit_entropy.max_val = val_prev;
        }
        stats.counts[1] += long as i32;
        stats.streaks[1][long] += streak;
    } else {
        stats.counts[0] += long as i32;
        stats.streaks[0][long] += streak;
    }
}

/// `x[0]` is always read, so `x` must be non-empty (as `X[0]` in the C); `length` counts the entries used.
// C: src/dsp/lossless_enc.c:407 (`GetEntropyUnrefined_C`)
pub fn vp8l_get_entropy_unrefined(
    x: &[u32],
    length: usize,
    bit_entropy: &mut BitEntropy,
    stats: &mut Streaks,
) {
    #[cfg(target_arch = "mips")]
    if super::cpu::have_mips32() {
        return super::lossless_enc_mips32::vp8l_get_entropy_unrefined(x, length, bit_entropy, stats);
    }
    let mut i_prev = 0i32;
    let mut x_prev = x[0];

    *stats = Streaks::default();
    vp8l_bit_entropy_init(bit_entropy);

    let mut i = 1i32;
    while (i as usize) < length {
        let xi = x[i as usize];
        if xi != x_prev {
            get_entropy_unrefined_helper(x_prev, i, i_prev, bit_entropy, stats);
            x_prev = xi;
            i_prev = i;
        }
        i += 1;
    }
    get_entropy_unrefined_helper(x_prev, i, i_prev, bit_entropy, stats);

    bit_entropy.entropy = vp8l_fast_slog2(bit_entropy.sum).wrapping_sub(bit_entropy.entropy);
}

/// Like [`vp8l_get_entropy_unrefined`] on the element-wise sum `x + y`; `x[0]` and `y[0]` are always read.
// C: src/dsp/lossless_enc.c:431 (`GetCombinedEntropyUnrefined_C`)
pub fn vp8l_get_combined_entropy_unrefined(
    x: &[u32],
    y: &[u32],
    length: usize,
    bit_entropy: &mut BitEntropy,
    stats: &mut Streaks,
) {
    #[cfg(target_arch = "mips")]
    if super::cpu::have_mips32() {
        return super::lossless_enc_mips32::vp8l_get_combined_entropy_unrefined(x, y, length, bit_entropy, stats);
    }
    let mut i_prev = 0i32;
    let mut xy_prev = x[0].wrapping_add(y[0]);

    *stats = Streaks::default();
    vp8l_bit_entropy_init(bit_entropy);

    let mut i = 1i32;
    while (i as usize) < length {
        let xy = x[i as usize].wrapping_add(y[i as usize]);
        if xy != xy_prev {
            get_entropy_unrefined_helper(xy_prev, i, i_prev, bit_entropy, stats);
            xy_prev = xy;
            i_prev = i;
        }
        i += 1;
    }
    get_entropy_unrefined_helper(xy_prev, i, i_prev, bit_entropy, stats);

    bit_entropy.entropy = vp8l_fast_slog2(bit_entropy.sum).wrapping_sub(bit_entropy.entropy);
}

// ---------------------------------------------------------------------------------------------------------------

/// `VP8LSubtractGreenFromBlueAndRed_C`.
// C: src/dsp/lossless_enc.c:457
pub fn vp8l_subtract_green_from_blue_and_red_c(argb_data: &mut [u32], num_pixels: usize) {
    for p in &mut argb_data[..num_pixels] {
        let argb = *p as i32;
        let green = (argb >> 8) & 0xff;
        let new_r = ((((argb >> 16) & 0xff) - green) & 0xff) as u32;
        let new_b = (((argb & 0xff) - green) & 0xff) as u32;
        *p = (argb as u32 & 0xff00_ff00) | (new_r << 16) | new_b;
    }
}

#[inline]
pub fn vp8l_subtract_green_from_blue_and_red(argb_data: &mut [u32], num_pixels: usize) {
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::lossless_enc_neon::vp8l_subtract_green_from_blue_and_red(argb_data, num_pixels);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_avx2() {
            return super::lossless_enc_avx2::vp8l_subtract_green_from_blue_and_red(argb_data, num_pixels);
        }
        if super::cpu::have_sse4_1() {
            return super::lossless_enc_sse41::vp8l_subtract_green_from_blue_and_red(argb_data, num_pixels);
        }
        if super::cpu::have_sse2() {
            return super::lossless_enc_sse2::vp8l_subtract_green_from_blue_and_red(argb_data, num_pixels);
        }
    }
    // C `VP8LEncDspInit`: the MSA init runs after (and overrides) the DSP R2 one.
    #[cfg(target_arch = "mips")]
    if super::cpu::have_msa() {
        return super::lossless_enc_msa::vp8l_subtract_green_from_blue_and_red(argb_data, num_pixels);
    }
    #[cfg(target_arch = "mips")]
    if super::cpu::have_mips_dsp_r2() {
        return super::lossless_enc_mips_dsp_r2::vp8l_subtract_green_from_blue_and_red(argb_data, num_pixels);
    }
    vp8l_subtract_green_from_blue_and_red_c(argb_data, num_pixels)
}

// C: src/dsp/lossless_enc.c:472 (`U32ToS8`)
#[inline]
fn u32_to_s8(v: u32) -> i8 {
    (v & 0xff) as u8 as i8
}

/// `VP8LTransformColor_C`.
// C: src/dsp/lossless_enc.c:474
pub fn vp8l_transform_color_c(m: &Multipliers, data: &mut [u32], num_pixels: usize) {
    for p in &mut data[..num_pixels] {
        let argb = *p;
        let green = u32_to_s8(argb >> 8);
        let red = u32_to_s8(argb >> 16);
        let mut new_red = i32::from(red) & 0xff;
        let mut new_blue = (argb & 0xff) as i32;
        new_red -= color_transform_delta(m.green_to_red as i8, green);
        new_red &= 0xff;
        new_blue -= color_transform_delta(m.green_to_blue as i8, green);
        new_blue -= color_transform_delta(m.red_to_blue as i8, red);
        new_blue &= 0xff;
        *p = (argb & 0xff00_ff00) | ((new_red as u32) << 16) | (new_blue as u32);
    }
}

#[inline]
pub fn vp8l_transform_color(m: &Multipliers, data: &mut [u32], num_pixels: usize) {
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::lossless_enc_neon::vp8l_transform_color(m, data, num_pixels);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_avx2() {
            return super::lossless_enc_avx2::vp8l_transform_color(m, data, num_pixels);
        }
        if super::cpu::have_sse2() {
            return super::lossless_enc_sse2::vp8l_transform_color(m, data, num_pixels);
        }
    }
    // C `VP8LEncDspInit`: the MSA init runs after (and overrides) the DSP R2 one.
    #[cfg(target_arch = "mips")]
    if super::cpu::have_msa() {
        return super::lossless_enc_msa::vp8l_transform_color(m, data, num_pixels);
    }
    #[cfg(target_arch = "mips")]
    if super::cpu::have_mips_dsp_r2() {
        return super::lossless_enc_mips_dsp_r2::vp8l_transform_color(m, data, num_pixels);
    }
    vp8l_transform_color_c(m, data, num_pixels)
}

// C: src/dsp/lossless_enc.c:492 (`TransformColorRed`)
#[inline]
fn transform_color_red(green_to_red: u8, argb: u32) -> u8 {
    let green = u32_to_s8(argb >> 8);
    let mut new_red = (argb >> 16) as i32;
    new_red -= color_transform_delta(green_to_red as i8, green);
    (new_red & 0xff) as u8
}

// C: src/dsp/lossless_enc.c:500 (`TransformColorBlue`)
#[inline]
fn transform_color_blue(green_to_blue: u8, red_to_blue: u8, argb: u32) -> u8 {
    let green = u32_to_s8(argb >> 8);
    let red = u32_to_s8(argb >> 16);
    let mut new_blue = (argb & 0xff) as i32;
    new_blue -= color_transform_delta(green_to_blue as i8, green);
    new_blue -= color_transform_delta(red_to_blue as i8, red);
    (new_blue & 0xff) as u8
}

/// `vp8l_collect_color_red_transforms`: runtime-dispatched (C `VP8LEncDspInit`); scalar fallback is `vp8l_collect_color_red_transforms_c`.
pub fn vp8l_collect_color_red_transforms(argb: &[u32], stride: usize, tile_width: usize, tile_height: usize, green_to_red: i32, histo: &mut [u32]) {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_avx2() {
            return super::lossless_enc_avx2::vp8l_collect_color_red_transforms(argb, stride, tile_width, tile_height, green_to_red, histo);
        }
        if super::cpu::have_sse4_1() {
            return super::lossless_enc_sse41::vp8l_collect_color_red_transforms(argb, stride, tile_width, tile_height, green_to_red, histo);
        }
        if super::cpu::have_sse2() {
            return super::lossless_enc_sse2::vp8l_collect_color_red_transforms(argb, stride, tile_width, tile_height, green_to_red, histo);
        }
    }
    #[cfg(target_arch = "mips")]
    if super::cpu::have_mips_dsp_r2() {
        return super::lossless_enc_mips_dsp_r2::vp8l_collect_color_red_transforms(argb, stride, tile_width, tile_height, green_to_red, histo);
    }
    vp8l_collect_color_red_transforms_c(argb, stride, tile_width, tile_height, green_to_red, histo)
}

/// `VP8LCollectColorRedTransforms_C`. `argb[0]` is the top-left pixel of the tile; `histo` has 256 entries.
// C: src/dsp/lossless_enc.c:511
pub fn vp8l_collect_color_red_transforms_c(
    argb: &[u32],
    stride: usize,
    tile_width: usize,
    tile_height: usize,
    green_to_red: i32,
    histo: &mut [u32],
) {
    let mut base = 0usize;
    for _ in 0..tile_height {
        for x in 0..tile_width {
            let idx = transform_color_red(green_to_red as u8, argb[base + x]) as usize;
            histo[idx] = histo[idx].wrapping_add(1);
        }
        base += stride;
    }
}

/// `vp8l_collect_color_blue_transforms`: runtime-dispatched (C `VP8LEncDspInit`); scalar fallback is `vp8l_collect_color_blue_transforms_c`.
pub fn vp8l_collect_color_blue_transforms(argb: &[u32], stride: usize, tile_width: usize, tile_height: usize, green_to_blue: i32, red_to_blue: i32, histo: &mut [u32]) {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_avx2() {
            return super::lossless_enc_avx2::vp8l_collect_color_blue_transforms(argb, stride, tile_width, tile_height, green_to_blue, red_to_blue, histo);
        }
        if super::cpu::have_sse4_1() {
            return super::lossless_enc_sse41::vp8l_collect_color_blue_transforms(argb, stride, tile_width, tile_height, green_to_blue, red_to_blue, histo);
        }
        if super::cpu::have_sse2() {
            return super::lossless_enc_sse2::vp8l_collect_color_blue_transforms(argb, stride, tile_width, tile_height, green_to_blue, red_to_blue, histo);
        }
    }
    #[cfg(target_arch = "mips")]
    if super::cpu::have_mips_dsp_r2() {
        return super::lossless_enc_mips_dsp_r2::vp8l_collect_color_blue_transforms(argb, stride, tile_width, tile_height, green_to_blue, red_to_blue, histo);
    }
    vp8l_collect_color_blue_transforms_c(argb, stride, tile_width, tile_height, green_to_blue, red_to_blue, histo)
}

/// `VP8LCollectColorBlueTransforms_C`. `argb[0]` is the top-left pixel of the tile; `histo` has 256 entries.
// C: src/dsp/lossless_enc.c:524
pub fn vp8l_collect_color_blue_transforms_c(
    argb: &[u32],
    stride: usize,
    tile_width: usize,
    tile_height: usize,
    green_to_blue: i32,
    red_to_blue: i32,
    histo: &mut [u32],
) {
    let mut base = 0usize;
    for _ in 0..tile_height {
        for x in 0..tile_width {
            let idx = transform_color_blue(green_to_blue as u8, red_to_blue as u8, argb[base + x])
                as usize;
            histo[idx] = histo[idx].wrapping_add(1);
        }
        base += stride;
    }
}

// ---------------------------------------------------------------------------------------------------------------

/// `vp8l_vector_mismatch`: runtime-dispatched (C `VP8LEncDspInit`); scalar fallback is `vp8l_vector_mismatch_c`.
pub fn vp8l_vector_mismatch(array1: &[u32], array2: &[u32], length: usize) -> usize {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_avx2() {
            return super::lossless_enc_avx2::vp8l_vector_mismatch(array1, array2, length);
        }
        if super::cpu::have_sse2() {
            return super::lossless_enc_sse2::vp8l_vector_mismatch(array1, array2, length);
        }
    }
    vp8l_vector_mismatch_c(array1, array2, length)
}

/// `VP8LVectorMismatch` (`VectorMismatch_C`): first index (< `length`) where the arrays differ, else `length`.
// C: src/dsp/lossless_enc.c:540
pub fn vp8l_vector_mismatch_c(array1: &[u32], array2: &[u32], length: usize) -> usize {
    let mut match_len = 0usize;
    while match_len < length && array1[match_len] == array2[match_len] {
        match_len += 1;
    }
    match_len
}

/// `vp8l_bundle_color_map`: runtime-dispatched (C `VP8LEncDspInit`); scalar fallback is `vp8l_bundle_color_map_c`.
pub fn vp8l_bundle_color_map(row: &[u8], width: usize, xbits: i32, dst: &mut [u32]) {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_avx2() {
            return super::lossless_enc_avx2::vp8l_bundle_color_map(row, width, xbits, dst);
        }
        if super::cpu::have_sse2() {
            return super::lossless_enc_sse2::vp8l_bundle_color_map(row, width, xbits, dst);
        }
    }
    vp8l_bundle_color_map_c(row, width, xbits, dst)
}

/// Bundles multiple (1, 2, 4 or 8) pixels into a single pixel. `xbits` in `0..=3` (C: UB above 3).
// C: src/dsp/lossless_enc.c:551 (`VP8LBundleColorMap_C`)
pub fn vp8l_bundle_color_map_c(row: &[u8], width: usize, xbits: i32, dst: &mut [u32]) {
    if xbits > 0 {
        debug_assert!(xbits <= 3);
        let bit_depth = 1usize << (3 - xbits);
        let mask = (1usize << xbits) - 1;
        let mut code = 0xff00_0000u32;
        for x in 0..width {
            let xsub = x & mask;
            if xsub == 0 {
                code = 0xff00_0000;
            }
            code |= u32::from(row[x]) << (8 + bit_depth * xsub);
            dst[x >> xbits] = code;
        }
    } else {
        for x in 0..width {
            dst[x] = 0xff00_0000 | (u32::from(row[x]) << 8);
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------

/// `vp8l_extra_cost`: runtime-dispatched (C `VP8LEncDspInit`); scalar fallback is `vp8l_extra_cost_c`.
pub fn vp8l_extra_cost(population: &[u32], length: usize) -> u32 {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse4_1() {
            return super::lossless_enc_sse41::vp8l_extra_cost(population, length);
        }
    }
    #[cfg(target_arch = "mips")]
    if super::cpu::have_mips32() {
        return super::lossless_enc_mips32::vp8l_extra_cost(population, length);
    }
    vp8l_extra_cost_c(population, length)
}

/// `VP8LExtraCost` (`ExtraCost_C`). `length` must be even.
// C: src/dsp/lossless_enc.c:573
pub fn vp8l_extra_cost_c(population: &[u32], length: usize) -> u32 {
    debug_assert!(length.is_multiple_of(2));
    let mut cost = population[4].wrapping_add(population[5]);
    let mut i = 2usize;
    while i < length / 2 - 1 {
        cost = cost.wrapping_add(
            (i as u32).wrapping_mul(population[2 * i + 2].wrapping_add(population[2 * i + 3])),
        );
        i += 1;
    }
    cost
}

// ---------------------------------------------------------------------------------------------------------------

/// `vp8l_add_vector`: runtime-dispatched (C `VP8LEncDspInit`); scalar fallback is `vp8l_add_vector_c`.
pub fn vp8l_add_vector(a: &[u32], b: &[u32], out: &mut [u32], size: usize) {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_avx2() {
            return super::lossless_enc_avx2::vp8l_add_vector(a, b, out, size);
        }
        if super::cpu::have_sse2() {
            return super::lossless_enc_sse2::vp8l_add_vector(a, b, out, size);
        }
    }
    #[cfg(target_arch = "mips")]
    if super::cpu::have_mips32() {
        return super::lossless_enc_mips32::vp8l_add_vector(a, b, out, size);
    }
    vp8l_add_vector_c(a, b, out, size)
}

/// `VP8LAddVector` (`AddVector_C`): `out[i] = a[i] + b[i]` (wrapping) for `i < size`.
// C: src/dsp/lossless_enc.c:585
pub fn vp8l_add_vector_c(a: &[u32], b: &[u32], out: &mut [u32], size: usize) {
    for i in 0..size {
        out[i] = a[i].wrapping_add(b[i]);
    }
}

/// `vp8l_add_vector_eq`: runtime-dispatched (C `VP8LEncDspInit`); scalar fallback is `vp8l_add_vector_eq_c`.
pub fn vp8l_add_vector_eq(a: &[u32], out: &mut [u32], size: usize) {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_avx2() {
            return super::lossless_enc_avx2::vp8l_add_vector_eq(a, out, size);
        }
        if super::cpu::have_sse2() {
            return super::lossless_enc_sse2::vp8l_add_vector_eq(a, out, size);
        }
    }
    #[cfg(target_arch = "mips")]
    if super::cpu::have_mips32() {
        return super::lossless_enc_mips32::vp8l_add_vector_eq(a, out, size);
    }
    vp8l_add_vector_eq_c(a, out, size)
}

/// `VP8LAddVectorEq` (`AddVectorEq_C`): `out[i] += a[i]` (wrapping) for `i < size`.
// C: src/dsp/lossless_enc.c:592
pub fn vp8l_add_vector_eq_c(a: &[u32], out: &mut [u32], size: usize) {
    for i in 0..size {
        out[i] = out[i].wrapping_add(a[i]);
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Forward predictors. `inp[in_pos..]` are the input pixels (`inp[in_pos - 1]` is read as the left neighbour),
// `upper[upper_pos..]` the row above (`upper[upper_pos - 1]` and `upper[upper_pos + num_pixels]` readable
// where the mode needs them), and the residuals go to `out[0..num_pixels]`.

/// `PredictorSub0_C`.
// C: src/dsp/lossless_enc.c:601
pub fn predictor_sub0(
    inp: &[u32],
    in_pos: usize,
    _upper: &[u32],
    _upper_pos: usize,
    num_pixels: usize,
    out: &mut [u32],
) {
    for i in 0..num_pixels {
        out[i] = vp8l_sub_pixels(inp[in_pos + i], ARGB_BLACK);
    }
}

/// `PredictorSub1_C`.
// C: src/dsp/lossless_enc.c:608
pub fn predictor_sub1(
    inp: &[u32],
    in_pos: usize,
    _upper: &[u32],
    _upper_pos: usize,
    num_pixels: usize,
    out: &mut [u32],
) {
    for i in 0..num_pixels {
        out[i] = vp8l_sub_pixels(inp[in_pos + i], left_of(inp, in_pos + i));
    }
}

// C: src/dsp/lossless_enc.c:617 (`GENERATE_PREDICTOR_SUB`)
macro_rules! generate_predictor_sub {
    ($name:ident, $pred:ident) => {
        pub fn $name(
            inp: &[u32],
            in_pos: usize,
            upper: &[u32],
            upper_pos: usize,
            num_pixels: usize,
            out: &mut [u32],
        ) {
            for x in 0..num_pixels {
                let left = left_of(inp, in_pos + x);
                let pred = $pred(left, upper, upper_pos + x);
                out[x] = vp8l_sub_pixels(inp[in_pos + x], pred);
            }
        }
    };
}

generate_predictor_sub!(predictor_sub2, vp8l_predictor2);
generate_predictor_sub!(predictor_sub3, vp8l_predictor3);
generate_predictor_sub!(predictor_sub4, vp8l_predictor4);
generate_predictor_sub!(predictor_sub5, vp8l_predictor5);
generate_predictor_sub!(predictor_sub6, vp8l_predictor6);
generate_predictor_sub!(predictor_sub7, vp8l_predictor7);
generate_predictor_sub!(predictor_sub8, vp8l_predictor8);
generate_predictor_sub!(predictor_sub9, vp8l_predictor9);
generate_predictor_sub!(predictor_sub10, vp8l_predictor10);
generate_predictor_sub!(predictor_sub11, vp8l_predictor11);
generate_predictor_sub!(predictor_sub12, vp8l_predictor12);
generate_predictor_sub!(predictor_sub13, vp8l_predictor13);

/// `vp8l_predictor_sub`: runtime-dispatched (C `VP8LEncDspInit`); scalar fallback is `vp8l_predictor_sub_c`.
pub fn vp8l_predictor_sub(mode: usize, inp: &[u32], in_pos: usize, upper: &[u32], upper_pos: usize, num_pixels: usize, out: &mut [u32]) {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_avx2() {
            return super::lossless_enc_avx2::vp8l_predictor_sub(mode, inp, in_pos, upper, upper_pos, num_pixels, out);
        }
        if super::cpu::have_sse2() {
            return super::lossless_enc_sse2::vp8l_predictor_sub(mode, inp, in_pos, upper, upper_pos, num_pixels, out);
        }
    }
    vp8l_predictor_sub_c(mode, inp, in_pos, upper, upper_pos, num_pixels, out)
}

/// `VP8LPredictorsSub[mode]` (== `VP8LPredictorsSub_C[mode]`); modes 14 and 15 are the padding sentinels
/// (`PredictorSub0`).
// C: src/dsp/lossless_enc.c:690
pub fn vp8l_predictor_sub_c(
    mode: usize,
    inp: &[u32],
    in_pos: usize,
    upper: &[u32],
    upper_pos: usize,
    num_pixels: usize,
    out: &mut [u32],
) {
    match mode {
        1 => predictor_sub1(inp, in_pos, upper, upper_pos, num_pixels, out),
        2 => predictor_sub2(inp, in_pos, upper, upper_pos, num_pixels, out),
        3 => predictor_sub3(inp, in_pos, upper, upper_pos, num_pixels, out),
        4 => predictor_sub4(inp, in_pos, upper, upper_pos, num_pixels, out),
        5 => predictor_sub5(inp, in_pos, upper, upper_pos, num_pixels, out),
        6 => predictor_sub6(inp, in_pos, upper, upper_pos, num_pixels, out),
        7 => predictor_sub7(inp, in_pos, upper, upper_pos, num_pixels, out),
        8 => predictor_sub8(inp, in_pos, upper, upper_pos, num_pixels, out),
        9 => predictor_sub9(inp, in_pos, upper, upper_pos, num_pixels, out),
        10 => predictor_sub10(inp, in_pos, upper, upper_pos, num_pixels, out),
        11 => predictor_sub11(inp, in_pos, upper, upper_pos, num_pixels, out),
        12 => predictor_sub12(inp, in_pos, upper, upper_pos, num_pixels, out),
        13 => predictor_sub13(inp, in_pos, upper, upper_pos, num_pixels, out),
        _ => predictor_sub0(inp, in_pos, upper, upper_pos, num_pixels, out),
    }
}
