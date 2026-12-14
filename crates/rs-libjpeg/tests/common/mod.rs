//! Shared helpers for the differential tests: a Rust-side decode driver shaped exactly like the C oracle driver
//! (`libjpeg_oracle::decode`), producing the same `DecodeResult` so the two can be compared field by field.
#![allow(dead_code)]

use libjpeg_oracle as oj;
use oj::{DecodeOptions, DecodeResult, EarlyStop, ReadApi};
use rs_libjpeg::{self as rj, msg, Decompress, JpegError};

fn to_eof(m: oj::EofMode) -> rj::EofMode {
    match m {
        oj::EofMode::ErrorOnEof => rj::EofMode::Error,
        oj::EofMode::FakeEoi => rj::EofMode::FakeEoi,
    }
}

fn nsym(bits: &[u8; 17]) -> usize {
    bits[1..]
        .iter()
        .map(|&b| b as usize)
        .sum::<usize>()
        .min(256)
}

struct Run {
    snapshot_done: bool,
}

fn snapshot(cinfo: &mut Decompress, r: &mut DecodeResult, o: &DecodeOptions, run: &mut Run) {
    if run.snapshot_done {
        return;
    }
    run.snapshot_done = true;
    // gather_scalars
    r.image_width = cinfo.image_width;
    r.image_height = cinfo.image_height;
    r.num_components = cinfo.num_components;
    r.jpeg_color_space = cinfo.jpeg_color_space;
    r.data_precision = cinfo.data_precision;
    r.progressive_mode = cinfo.progressive_mode;
    r.arith_code = cinfo.arith_code;
    r.lossless = cinfo.master.lossless;
    r.restart_interval = cinfo.restart_interval;
    r.saw_jfif_marker = cinfo.saw_JFIF_marker;
    r.jfif_major_version = cinfo.JFIF_major_version;
    r.jfif_minor_version = cinfo.JFIF_minor_version;
    r.density_unit = cinfo.density_unit;
    r.x_density = cinfo.X_density;
    r.y_density = cinfo.Y_density;
    r.saw_adobe_marker = cinfo.saw_Adobe_marker;
    r.adobe_transform = cinfo.Adobe_transform;
    r.ccir601_sampling = cinfo.CCIR601_sampling;
    if r.header_done {
        r.max_h_samp_factor = cinfo.max_h_samp_factor;
        r.max_v_samp_factor = cinfo.max_v_samp_factor;
        r.total_imcu_rows = cinfo.total_iMCU_rows;
        let n = (cinfo.num_components.max(0) as usize)
            .min(cinfo.comp_info.len())
            .min(10);
        for p in cinfo.comp_info.iter().take(n) {
            r.components.push(oj::ComponentInfo {
                component_id: p.component_id,
                component_index: p.component_index,
                h_samp_factor: p.h_samp_factor,
                v_samp_factor: p.v_samp_factor,
                quant_tbl_no: p.quant_tbl_no,
                dc_tbl_no_header: p.dc_tbl_no,
                ac_tbl_no_header: p.ac_tbl_no,
                dc_tbl_no_final: p.dc_tbl_no,
                ac_tbl_no_final: p.ac_tbl_no,
                width_in_blocks: p.width_in_blocks,
                height_in_blocks: p.height_in_blocks,
                ..Default::default()
            });
        }
        for i in 0..4 {
            if let Some(q) = &cinfo.quant_tbl_ptrs[i] {
                r.quant_tables[i] = Some(oj::QuantTable {
                    quantval: q.quantval,
                    sent_table: q.sent_table,
                });
            }
            if let Some(h) = &cinfo.dc_huff_tbl_ptrs[i] {
                r.dc_huff_tables[i] = Some(oj::HuffTable {
                    bits: h.bits,
                    huffval: h.huffval[..nsym(&h.bits)].to_vec(),
                });
            }
            if let Some(h) = &cinfo.ac_huff_tbl_ptrs[i] {
                r.ac_huff_tables[i] = Some(oj::HuffTable {
                    bits: h.bits,
                    huffval: h.huffval[..nsym(&h.bits)].to_vec(),
                });
            }
        }
        r.arith_dc_l = cinfo.arith_dc_L;
        r.arith_dc_u = cinfo.arith_dc_U;
        r.arith_ac_k = cinfo.arith_ac_K;
    }
    if r.start_done {
        r.output_width = cinfo.output_width;
        r.output_height = cinfo.output_height;
        r.out_color_components = cinfo.out_color_components;
        r.output_components = cinfo.output_components;
        r.rec_outbuf_height = cinfo.rec_outbuf_height;
        r.out_color_space = cinfo.out_color_space;
        r.scale_num = cinfo.scale_num;
        r.scale_denom = cinfo.scale_denom;
        r.min_dct_scaled_size = cinfo.min_DCT_scaled_size;
        for (i, c) in r.components.iter_mut().enumerate() {
            let p = &cinfo.comp_info[i];
            c.dct_scaled_size = p.DCT_scaled_size;
            c.downsampled_width = p.downsampled_width;
            c.downsampled_height = p.downsampled_height;
            c.component_needed = p.component_needed;
        }
    }
    for m in &cinfo.marker_list {
        r.markers.push((m.marker, m.data.clone()));
        r.marker_original_lengths.push(m.original_length);
    }
    if o.read_icc && r.header_done {
        r.icc_attempted = true;
        match rj::jpeg_read_icc_profile(cinfo) {
            Ok(p) => r.icc_profile = p,
            Err(e) => r.icc_error_code = e.code,
        }
    }
}

fn steps(
    cinfo: &mut Decompress,
    r: &mut DecodeResult,
    o: &DecodeOptions,
    run: &mut Run,
) -> Result<(), JpegError> {
    for &(m, limit) in &o.save_markers {
        rj::jpeg_save_markers(cinfo, m as i32, limit)?;
    }
    r.stage = 0;
    r.read_header_result = rj::jpeg_read_header(cinfo, true)?;
    r.header_done = true;
    if o.stop_after_header {
        r.ok = true;
        r.stage = 4;
        return Ok(());
    }
    if o.out_color_space >= 0 {
        cinfo.out_color_space = o.out_color_space;
    }
    cinfo.dct_method = o.dct_method;
    cinfo.do_fancy_upsampling = o.do_fancy_upsampling;
    cinfo.do_block_smoothing = o.do_block_smoothing;
    cinfo.scale_num = o.scale_num;
    cinfo.scale_denom = o.scale_denom;

    r.stage = 1;
    r.start_decompress_result = rj::jpeg_start_decompress(cinfo)? as i32;
    r.start_done = true;

    r.stage = 2;
    let api = match o.read_api {
        ReadApi::Force8 => 8,
        ReadApi::Auto => {
            if cinfo.data_precision > 12 {
                16
            } else if cinfo.data_precision > 8 {
                12
            } else {
                8
            }
        }
    };
    r.read_api_used = api;
    r.sample_size = if api == 8 { 1 } else { 2 };
    if api != 8 {
        // The Rust port decodes 8-bit samples only; tests restrict themselves to ReadApi::Force8 for such files.
        return Err(cinfo.errexit(msg::JERR_BAD_PRECISION, &[cinfo.data_precision]));
    }
    let stride = cinfo.output_width as usize * cinfo.output_components as usize;
    let per = if o.rows_per_call == 0 {
        1
    } else {
        o.rows_per_call
    } as usize;
    let mut bufs: Vec<Vec<u8>> = vec![vec![0u8; stride]; per];
    while cinfo.output_scanline < cinfo.output_height
        && o.max_rows.is_none_or(|m| cinfo.output_scanline < m)
    {
        for b in bufs.iter_mut() {
            b.fill(0);
        }
        let n = {
            let mut refs: Vec<&mut [u8]> = bufs.iter_mut().map(|b| &mut b[..]).collect();
            rj::jpeg_read_scanlines(cinfo, &mut refs, per as u32)?
        } as usize;
        if n == 0 {
            r.zero_read = true;
            break;
        }
        let n = n.min(per);
        if r.pixels.len() + n * stride > o.pixel_limit_bytes {
            r.pixel_limit_hit = true;
            break;
        }
        for b in bufs.iter().take(n) {
            r.pixels.extend_from_slice(b);
        }
        r.rows_read = r
            .pixels
            .len()
            .checked_div(stride)
            .map_or(cinfo.output_scanline, |v| v as u32);
    }
    if r.zero_read || r.pixel_limit_hit {
        return Ok(());
    }
    snapshot(cinfo, r, o, run);
    if cinfo.output_scanline < cinfo.output_height && o.early_stop == EarlyStop::Abort {
        rj::jpeg_abort_decompress(cinfo);
        r.aborted = true;
        r.ok = true;
        r.stage = 4;
        return Ok(());
    }
    r.stage = 3;
    r.finish_result = rj::jpeg_finish_decompress(cinfo)? as i32;
    r.ok = true;
    r.stage = 4;
    Ok(())
}

/// The Rust-port counterpart of `libjpeg_oracle::decode`.
pub fn rs_decode(data: &[u8], o: &DecodeOptions) -> DecodeResult {
    let mut r = DecodeResult {
        finish_result: -1,
        start_decompress_result: -1,
        read_header_result: -1,
        ..Default::default()
    };
    if o.require_soi && (data.len() < 2 || data[0] != 0xFF || data[1] != 0xD8) {
        r.precheck_failed = true;
        return r;
    }
    let mut cinfo = Decompress::new(data, to_eof(o.eof_mode));
    cinfo.err.output = rj::error::OutputMode::Silent;
    let mut run = Run {
        snapshot_done: false,
    };
    if let Err(e) = steps(&mut cinfo, &mut r, o, &mut run) {
        r.ok = false;
        r.error_code = e.code;
        r.error_parms = cinfo.err.msg_parm;
        r.error_message = cinfo.err.format_message();
    }
    snapshot(&mut cinfo, &mut r, o, &mut run);
    r.num_warnings = cinfo.err.num_warnings;
    r.warnings = cinfo
        .err
        .warnings
        .iter()
        .take(4096)
        .map(|w| oj::Warning {
            code: w.code,
            parms: w.parm,
        })
        .collect();
    r.output_scanline = cinfo.output_scanline;
    r.input_scan_number = cinfo.input_scan_number;
    r.input_imcu_row = cinfo.input_iMCU_row;
    r.output_scan_number = cinfo.output_scan_number;
    r.output_imcu_row = cinfo.output_iMCU_row;
    r.unread_marker = cinfo.unread_marker;
    r.bytes_in_buffer = cinfo.bytes_in_buffer();
    if cinfo.src.data.len() > data.len() {
        r.bytes_consumed = data.len();
        r.fake_eoi_inserted = true;
    } else {
        r.bytes_consumed = cinfo.src.pos;
    }
    r
}

/// Number of printf conversions in the message text (`%%` not counted): how many `msg_parm` slots matter.
fn nparms(code: i32) -> usize {
    if code <= 0 || code >= msg::LAST_MESSAGE_CODE {
        return 1;
    }
    let t = msg::MESSAGE_TABLE[code as usize].as_bytes();
    let (mut n, mut i) = (0, 0);
    while i < t.len() {
        if t[i] == b'%' {
            if i + 1 < t.len() && t[i + 1] == b'%' {
                i += 1;
            } else {
                n += 1;
            }
        }
        i += 1;
    }
    n
}

/// Compare everything the two decoders report. Returns a description of the first difference.
/// `pixels`: also compare decoded samples. `strict_stage`: require equal `stage` (false for the documented
/// precision > 8 deviation).
pub fn diff(c: &DecodeResult, r: &DecodeResult) -> Option<String> {
    macro_rules! chk {
        ($($f:ident),+ $(,)?) => {$(
            if c.$f != r.$f { return Some(format!("{}: C {:?} vs Rust {:?}", stringify!($f), c.$f, r.$f)); }
        )+};
    }
    chk!(
        ok,
        precheck_failed,
        error_code,
        error_message,
        header_done,
        read_header_result
    );
    chk!(num_warnings);
    if !c.ok {
        chk!(stage);
    }
    let n = nparms(c.error_code);
    if c.error_code != 0 && c.error_parms[..n] != r.error_parms[..n] {
        return Some(format!(
            "error_parms: C {:?} vs Rust {:?}",
            &c.error_parms[..n],
            &r.error_parms[..n]
        ));
    }
    if c.warnings.len() != r.warnings.len() {
        return Some(format!(
            "warnings len: C {:?} vs Rust {:?}",
            c.warnings, r.warnings
        ));
    }
    for (a, b) in c.warnings.iter().zip(&r.warnings) {
        let n = nparms(a.code);
        if a.code != b.code || a.parms[..n] != b.parms[..n] {
            return Some(format!("warning: C {:?} vs Rust {:?}", a, b));
        }
    }
    chk!(
        image_width,
        image_height,
        num_components,
        jpeg_color_space,
        data_precision,
        progressive_mode,
        arith_code,
        lossless,
        restart_interval,
        saw_jfif_marker,
        jfif_major_version,
        jfif_minor_version,
        density_unit,
        x_density,
        y_density,
        saw_adobe_marker,
        adobe_transform,
        ccir601_sampling,
        max_h_samp_factor,
        max_v_samp_factor,
        total_imcu_rows,
        arith_dc_l,
        arith_dc_u,
        arith_ac_k,
        quant_tables,
        dc_huff_tables,
        ac_huff_tables,
        markers,
        marker_original_lengths,
        icc_attempted,
        icc_profile,
        icc_error_code,
        output_scanline,
        input_scan_number,
        input_imcu_row,
        output_scan_number,
        output_imcu_row,
        unread_marker,
        bytes_consumed,
        bytes_in_buffer,
        fake_eoi_inserted,
        zero_read,
        finish_result,
        aborted,
        stage,
        rows_read,
        start_done,
        start_decompress_result,
    );
    // components: compare the fields both sides fill
    if c.components.len() != r.components.len() {
        return Some(format!(
            "components len {} vs {}",
            c.components.len(),
            r.components.len()
        ));
    }
    for (i, (a, b)) in c.components.iter().zip(&r.components).enumerate() {
        let mut a2 = a.clone();
        // dc_tbl_no/ac_tbl_no are uninitialised heap memory in the C until a scan that contains the component has
        // been read, so they are not compared (their effect is compared through the decoded samples).
        a2.dc_tbl_no_header = b.dc_tbl_no_header;
        a2.ac_tbl_no_header = b.ac_tbl_no_header;
        a2.dc_tbl_no_final = b.dc_tbl_no_final;
        a2.ac_tbl_no_final = b.ac_tbl_no_final;
        if &a2 != b {
            return Some(format!("component {}: C {:?} vs Rust {:?}", i, a, b));
        }
    }
    if c.start_done {
        chk!(
            output_width,
            output_height,
            out_color_components,
            output_components,
            rec_outbuf_height,
            out_color_space,
            scale_num,
            scale_denom,
            min_dct_scaled_size,
            read_api_used,
            sample_size
        );
    }
    if c.pixels != r.pixels {
        let first = c.pixels.iter().zip(&r.pixels).position(|(a, b)| a != b);
        return Some(format!(
            "pixels differ: len C {} Rust {}, first diff at {:?}",
            c.pixels.len(),
            r.pixels.len(),
            first
        ));
    }
    None
}

// ---------------------------------------------------------------------------------------------------------------
// Corpus generation with the C compressor

pub struct Rng(pub u64);
impl Rng {
    pub fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    pub fn below(&mut self, n: u64) -> u64 {
        (self.next() >> 11) % n
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Samp {
    S444,
    S422,
    S420,
    S440,
    S411,
    S410,
    Gray,
    /// luma 2x2, chroma 2x1 (unusual factors)
    Odd,
}

#[derive(Clone, Copy, Debug)]
pub enum Mode {
    Baseline,
    Progressive,
    Arith,
    ProgArith,
    Optimized,
    RstMcu(u32),
    RstRows(u32),
    ProgRst(u32),
    ArithRst(u32),
    /// baseline with one scan per component
    MultiScan,
}

pub const SAMPS: [Samp; 8] = [
    Samp::S444,
    Samp::S422,
    Samp::S420,
    Samp::S440,
    Samp::S411,
    Samp::S410,
    Samp::Gray,
    Samp::Odd,
];
pub const MODES: [Mode; 10] = [
    Mode::Baseline,
    Mode::Progressive,
    Mode::Arith,
    Mode::ProgArith,
    Mode::Optimized,
    Mode::RstMcu(3),
    Mode::RstRows(1),
    Mode::ProgRst(2),
    Mode::ArithRst(5),
    Mode::MultiScan,
];

pub fn params(
    w: u32,
    h: u32,
    samp: Samp,
    mode: Mode,
    quality: i32,
    kind: oj::SynthKind,
    seed: u64,
) -> oj::CompressParams {
    let gray = matches!(samp, Samp::Gray);
    let nc = if gray { 1 } else { 3 };
    let px = oj::synth_image(w, h, nc, seed, kind);
    let mut p = oj::CompressParams::new8(
        w,
        h,
        nc,
        if gray {
            oj::jcs::GRAYSCALE
        } else {
            oj::jcs::RGB
        },
        px,
    );
    p.quality = Some(quality);
    p.sampling = match samp {
        Samp::S444 => Some(vec![(1, 1), (1, 1), (1, 1)]),
        Samp::S422 => Some(vec![(2, 1), (1, 1), (1, 1)]),
        Samp::S420 => Some(vec![(2, 2), (1, 1), (1, 1)]),
        Samp::S440 => Some(vec![(1, 2), (1, 1), (1, 1)]),
        Samp::S411 => Some(vec![(4, 1), (1, 1), (1, 1)]),
        Samp::S410 => Some(vec![(4, 2), (1, 1), (1, 1)]),
        Samp::Odd => Some(vec![(2, 2), (2, 1), (1, 1)]),
        Samp::Gray => None,
    };
    match mode {
        Mode::Baseline => {}
        Mode::Progressive => p.progressive = true,
        Mode::Arith => p.arith_code = true,
        Mode::ProgArith => {
            p.progressive = true;
            p.arith_code = true
        }
        Mode::Optimized => p.optimize_coding = true,
        Mode::RstMcu(n) => p.restart_interval = n,
        Mode::RstRows(n) => p.restart_in_rows = n,
        Mode::ProgRst(n) => {
            p.progressive = true;
            p.restart_interval = n
        }
        Mode::ArithRst(n) => {
            p.arith_code = true;
            p.restart_interval = n
        }
        Mode::MultiScan => {
            p.scan_script = Some(
                (0..nc as i32)
                    .map(|c| oj::ScanInfo {
                        comps: vec![c],
                        ss: 0,
                        se: 63,
                        ah: 0,
                        al: 0,
                    })
                    .collect(),
            )
        }
    }
    p
}

/// A reproducible corpus of JPEG files produced by the original libjpeg compressor.
pub fn build_corpus(random_extra: usize) -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    let kinds = [
        oj::SynthKind::Photo,
        oj::SynthKind::Noise,
        oj::SynthKind::Gradient,
        oj::SynthKind::Flat,
    ];
    let sizes: [(u32, u32); 12] = [
        (1, 1),
        (2, 3),
        (8, 8),
        (9, 9),
        (15, 17),
        (16, 16),
        (17, 19),
        (33, 31),
        (64, 48),
        (100, 75),
        (5, 70),
        (130, 3),
    ];
    // full cross of sampling x mode at one size
    for (si, &s) in SAMPS.iter().enumerate() {
        for (mi, &m) in MODES.iter().enumerate() {
            let p = params(
                33,
                31,
                s,
                m,
                75,
                oj::SynthKind::Photo,
                1 + si as u64 * 16 + mi as u64,
            );
            if let Ok(j) = oj::compress(&p) {
                out.push((format!("cross {:?} {:?}", s, m), j));
            }
        }
    }
    // quality sweep 1..=100 (420 baseline and 444 progressive)
    for q in 1..=100 {
        for (s, m) in [
            (Samp::S420, Mode::Baseline),
            (Samp::S444, Mode::Progressive),
        ] {
            let p = params(48, 40, s, m, q, kinds[(q % 4) as usize], 1000 + q as u64);
            if let Ok(j) = oj::compress(&p) {
                out.push((format!("quality {q} {:?} {:?}", s, m), j));
            }
        }
    }
    // sizes x kinds for 420 / gray / 444, baseline and progressive
    for &(w, h) in &sizes {
        for (ki, &k) in kinds.iter().enumerate() {
            for (s, m, q) in [
                (Samp::S420, Mode::Baseline, 80),
                (Samp::S444, Mode::Progressive, 60),
                (Samp::Gray, Mode::Baseline, 90),
                (Samp::S422, Mode::Arith, 70),
                (Samp::S440, Mode::ProgRst(2), 50),
            ] {
                let p = params(w, h, s, m, q, k, (w * 7 + h * 3) as u64 + ki as u64);
                if let Ok(j) = oj::compress(&p) {
                    out.push((format!("size {w}x{h} {:?} {:?} {:?} q{q}", k, s, m), j));
                }
            }
        }
    }
    // random combinations
    let mut rng = Rng(0xC0FFEE);
    for i in 0..random_extra {
        let (w, h) = (1 + rng.below(140) as u32, 1 + rng.below(100) as u32);
        let s = SAMPS[rng.below(SAMPS.len() as u64) as usize];
        let m = match MODES[rng.below(MODES.len() as u64) as usize] {
            Mode::RstMcu(_) => Mode::RstMcu(1 + rng.below(9) as u32),
            Mode::RstRows(_) => Mode::RstRows(1 + rng.below(3) as u32),
            Mode::ProgRst(_) => Mode::ProgRst(1 + rng.below(9) as u32),
            Mode::ArithRst(_) => Mode::ArithRst(1 + rng.below(9) as u32),
            m => m,
        };
        let q = 1 + rng.below(100) as i32;
        let k = kinds[rng.below(4) as usize];
        let p = params(w, h, s, m, q, k, 5000 + i as u64);
        if let Ok(j) = oj::compress(&p) {
            out.push((
                format!("random#{i} {w}x{h} {:?} {:?} q{q} {:?}", s, m, k),
                j,
            ));
        }
    }
    out
}

/// Files with markers, JFIF/Adobe variants, colour spaces and the odd structures (CMYK, YCCK, RGB, unknown).
pub fn build_special_corpus() -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    let mut push = |name: String, p: oj::CompressParams| match oj::compress(&p) {
        Ok(j) => out.push((name, j)),
        Err(e) => eprintln!("(corpus) {name}: compress failed: {e}"),
    };
    let (w, h) = (37u32, 29u32);
    // CMYK / YCCK
    for (nm, cs) in [("cmyk", oj::jcs::CMYK), ("ycck", oj::jcs::YCCK)] {
        for prog in [false, true] {
            let px = oj::synth_image(w, h, 4, 11, oj::SynthKind::Photo);
            let mut p = oj::CompressParams::new8(w, h, 4, oj::jcs::CMYK, px);
            p.jpeg_color_space = Some(cs);
            p.progressive = prog;
            p.quality = Some(85);
            push(format!("{nm} prog={prog}"), p);
        }
    }
    // RGB (no YCC transform), with and without Adobe marker
    for adobe in [Some(true), Some(false)] {
        let px = oj::synth_image(w, h, 3, 12, oj::SynthKind::Photo);
        let mut p = oj::CompressParams::new8(w, h, 3, oj::jcs::RGB, px);
        p.jpeg_color_space = Some(oj::jcs::RGB);
        p.write_adobe_marker = adobe;
        p.write_jfif_header = Some(false);
        push(format!("rgb-jpeg adobe={adobe:?}"), p);
    }
    // no JFIF, no Adobe (colour space guessed from component ids)
    {
        let px = oj::synth_image(w, h, 3, 13, oj::SynthKind::Photo);
        let mut p = oj::CompressParams::new8(w, h, 3, oj::jcs::RGB, px);
        p.write_jfif_header = Some(false);
        p.write_adobe_marker = Some(false);
        push("ycc no-markers".into(), p);
    }
    // 2 components (unknown colour space)
    {
        let px = oj::synth_image(w, h, 2, 14, oj::SynthKind::Photo);
        let mut p = oj::CompressParams::new8(w, h, 2, oj::jcs::UNKNOWN, px);
        p.jpeg_color_space = Some(oj::jcs::UNKNOWN);
        push("two-comp unknown".into(), p);
    }
    // metadata
    let exif = [&b"Exif\0\0"[..], &[1, 2, 3, 4, 5, 6, 7, 8][..]].concat();
    let xmp = [&b"http://ns.adobe.com/xap/1.0/\0"[..], b"<x:xmpmeta/>"].concat();
    let mut icc = Vec::new();
    for i in 0..150_000u32 {
        icc.push((i.wrapping_mul(2654435761) >> 24) as u8);
    }
    for (nm, markers, iccp, comment) in [
        ("exif", vec![(0xE1u8, exif.clone())], None, None),
        ("xmp", vec![(0xE1, xmp.clone())], None, None),
        (
            "exif+xmp+exif",
            vec![
                (0xE1, exif.clone()),
                (0xE1, xmp.clone()),
                (0xE1, exif.clone()),
            ],
            None,
            None,
        ),
        ("icc", vec![], Some(icc.clone()), None),
        (
            "icc+exif+com",
            vec![(0xE1, exif.clone())],
            Some(icc[..70_000].to_vec()),
            Some(b"hello".to_vec()),
        ),
        (
            "app0-app15",
            (0xE0u8..=0xEF)
                .map(|m| (m, vec![m; 20 + m as usize]))
                .collect(),
            None,
            None,
        ),
        ("big-app1", vec![(0xE1, vec![0x55; 65000])], None, None),
        (
            "icc-bad-sig",
            vec![(0xE2, [&b"ICC_PROFILX\0"[..], &[1, 1, 9, 9, 9][..]].concat())],
            None,
            None,
        ),
        (
            "icc-seq0",
            vec![(0xE2, [&b"ICC_PROFILE\0"[..], &[0, 1, 9, 9, 9][..]].concat())],
            None,
            None,
        ),
        (
            "icc-dup",
            vec![
                (0xE2, [&b"ICC_PROFILE\0"[..], &[1, 2, 9, 9, 9][..]].concat()),
                (0xE2, [&b"ICC_PROFILE\0"[..], &[1, 2, 8, 8, 8][..]].concat()),
            ],
            None,
            None,
        ),
        (
            "icc-gap",
            vec![
                (0xE2, [&b"ICC_PROFILE\0"[..], &[1, 3, 9, 9, 9][..]].concat()),
                (0xE2, [&b"ICC_PROFILE\0"[..], &[3, 3, 8, 8, 8][..]].concat()),
            ],
            None,
            None,
        ),
        (
            "icc-inconsistent-count",
            vec![
                (0xE2, [&b"ICC_PROFILE\0"[..], &[1, 2, 9, 9, 9][..]].concat()),
                (0xE2, [&b"ICC_PROFILE\0"[..], &[2, 3, 8, 8, 8][..]].concat()),
            ],
            None,
            None,
        ),
    ] {
        for prog in [false, true] {
            let px = oj::synth_image(w, h, 3, 15, oj::SynthKind::Photo);
            let mut p = oj::CompressParams::new8(w, h, 3, oj::jcs::RGB, px);
            p.progressive = prog;
            p.markers = markers.clone();
            p.icc_profile = iccp.clone();
            p.comment = comment.clone();
            p.density = Some((1, 72, 96));
            push(format!("meta {nm} prog={prog}"), p);
        }
    }
    out
}

/// The libjpeg-turbo test images shipped with the pinned source (skipped if `cargo xtask fetch-libjpeg` was not run).
pub fn real_images() -> Vec<(String, Vec<u8>)> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../third_party/libjpeg-turbo/testimages");
    let mut v = Vec::new();
    if let Ok(rd) = std::fs::read_dir(&dir) {
        let mut names: Vec<_> = rd.filter_map(|e| e.ok()).map(|e| e.path()).collect();
        names.sort();
        for p in names {
            if p.extension().is_some_and(|e| e == "jpg" || e == "jpeg") {
                if let Ok(b) = std::fs::read(&p) {
                    v.push((p.file_name().unwrap().to_string_lossy().into_owned(), b));
                }
            }
        }
    }
    v
}
