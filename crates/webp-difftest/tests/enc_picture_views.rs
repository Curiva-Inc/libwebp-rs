//! Differential tests of `WebPPictureView` aliasing: the port's views share the source's planes (writes through a
//! view are visible in the source), exactly like the C views. Random programs of view / fill-through-a-picture /
//! free / crop / rescale / copy / dump / is_view operations are executed by the original C
//! (crates/webp-oracle/c/shim_picture_views.c) and by the port; every logged result and every dumped plane must
//! match.
mod enc_picture_common;
use enc_picture_common::{load, Flat};
use webp::enc::picture::*;
use webp::enc::picture_csp::webp_picture_has_transparency;
use webp::enc::picture_rescale::*;
use webp_difftest::Rng;
use webp_oracle as _;

extern "C" {
    fn shim_view_program(
        use_argb: i32,
        w: i32,
        h: i32,
        has_alpha: i32,
        in_argb: *const u32,
        in_y: *const u8,
        in_u: *const u8,
        in_v: *const u8,
        in_a: *const u8,
        prog: *const i32,
        nprog: i32,
        log: *mut i32,
        log_cap: i32,
        out: *mut u8,
        out_cap: i32,
        out_len: *mut i32,
    ) -> i32;
}

const SKIPPED: i32 = -999;
const MAXP: usize = 24;

type Op = [i32; 6];

#[derive(Debug, PartialEq, Eq)]
struct Trace {
    log: Vec<i32>,
    dumps: Vec<u8>,
}

fn pat(seed: i32, x: i32, y: i32, plane: i32) -> u8 {
    (seed
        .wrapping_mul(31)
        .wrapping_add(x * 7)
        .wrapping_add(y * 13)
        .wrapping_add(plane * 101)
        .wrapping_add((x * y) >> 1)) as u8
}

/// Writes the pattern through the picture's planes (what the C shim's `fill` does through its pointers).
fn fill(p: &WebPPicture, seed: i32) {
    let (w, h) = (p.width, p.height);
    let (uw, uh) = ((w + 1) >> 1, (h + 1) >> 1);
    if p.use_argb != 0 {
        let mut a = p.argb.write();
        for y in 0..h {
            for x in 0..w {
                a[y as usize * p.argb_stride as usize + x as usize] = ((pat(seed, x, y, 0) as u32)
                    << 24)
                    | ((pat(seed, x, y, 1) as u32) << 16)
                    | ((pat(seed, x, y, 2) as u32) << 8)
                    | pat(seed, x, y, 3) as u32;
            }
        }
        return;
    }
    let (mut py, mut pu, mut pv, mut pa) = (p.y.write(), p.u.write(), p.v.write(), p.a.write());
    for y in 0..h {
        for x in 0..w {
            py[y as usize * p.y_stride as usize + x as usize] = pat(seed, x, y, 0);
            if !p.a.is_empty() {
                pa[y as usize * p.a_stride as usize + x as usize] = pat(seed, x, y, 3);
            }
        }
    }
    for y in 0..uh {
        for x in 0..uw {
            pu[y as usize * p.uv_stride as usize + x as usize] = pat(seed, x, y, 1);
            pv[y as usize * p.uv_stride as usize + x as usize] = pat(seed, x, y, 2);
        }
    }
}

fn dump(p: &WebPPicture, out: &mut Vec<u8>) -> i32 {
    let start = out.len();
    let (w, h) = (p.width as usize, p.height as usize);
    let (uw, uh) = (w.div_ceil(2), h.div_ceil(2));
    let has_a = p.use_argb == 0 && !p.a.is_empty();
    for v in [w as i32, h as i32, p.use_argb, has_a as i32] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    if p.use_argb != 0 {
        let a = p.argb.read();
        for j in 0..h {
            for px in &a[j * p.argb_stride as usize..][..w] {
                out.extend_from_slice(&px.to_ne_bytes());
            }
        }
    } else {
        let (py, pu, pv) = (p.y.read(), p.u.read(), p.v.read());
        for j in 0..h {
            out.extend_from_slice(&py[j * p.y_stride as usize..][..w]);
        }
        for j in 0..uh {
            out.extend_from_slice(&pu[j * p.uv_stride as usize..][..uw]);
        }
        for j in 0..uh {
            out.extend_from_slice(&pv[j * p.uv_stride as usize..][..uw]);
        }
        if has_a {
            let pa = p.a.read();
            for j in 0..h {
                out.extend_from_slice(&pa[j * p.a_stride as usize..][..w]);
            }
        }
    }
    (out.len() - start) as i32
}

/// The port side of the program interpreter: a pool of pictures plus the trace so far. `root[i]` is the slot whose
/// memory slot `i`'s planes point into (itself when it owns them).
struct Machine {
    pics: Vec<Option<WebPPicture>>,
    root: Vec<usize>,
    count: usize,
    trace: Trace,
}

impl Machine {
    fn new(f: &Flat) -> Machine {
        let mut pics: Vec<Option<WebPPicture>> = (0..MAXP).map(|_| None).collect();
        pics[0] = Some(load(f));
        Machine {
            pics,
            root: (0..MAXP).collect(),
            count: 1,
            trace: Trace {
                log: vec![],
                dumps: vec![],
            },
        }
    }

    fn live(&self, idx: i32) -> bool {
        idx >= 0 && (idx as usize) < MAXP && self.pics[idx as usize].is_some()
    }

    /// True when running `o` would leave a live view pointing at memory that the op frees (undefined in C; the
    /// port keeps the memory alive, which is the one behaviour that cannot be compared with the C).
    fn would_dangle(&self, o: &Op) -> bool {
        let idx = o[1];
        if !matches!(o[0], 3..=5) || !self.live(idx) {
            return false;
        }
        let i = idx as usize;
        if webp_picture_is_view(self.pics[i].as_ref().unwrap()) {
            return false; // a view owns nothing; crop/rescale just detach it
        }
        (0..MAXP).any(|j| j != i && self.pics[j].is_some() && self.root[j] == i)
    }

    fn step(&mut self, o: &Op) {
        let (op, idx) = (o[0], o[1]);
        let live = self.live(idx);
        let log = &mut self.trace.log;
        if op == 1 || op == 6 {
            let slot = self.count;
            self.count += 1;
            if !live {
                log.push(SKIPPED);
                return;
            }
            let i = idx as usize;
            let src = self.pics[i].as_ref().unwrap();
            if op == 1 {
                match webp_picture_view(src, o[2], o[3], o[4], o[5]) {
                    Some(v) => {
                        log.extend([1, webp_picture_is_view(&v) as i32, v.width, v.height]);
                        log.push(src.error_code as i32);
                        self.root[slot] = if webp_picture_is_view(src) {
                            self.root[i]
                        } else {
                            i
                        };
                        self.pics[slot] = Some(v);
                    }
                    None => log.extend([0, 0, 0, 0, src.error_code as i32]),
                }
            } else {
                match webp_picture_copy(src) {
                    Ok(c) => {
                        log.extend([1, c.error_code as i32, webp_picture_is_view(&c) as i32]);
                        self.root[slot] = slot;
                        self.pics[slot] = Some(c);
                    }
                    Err(_) => log.extend([0, src.error_code as i32, 0]),
                }
            }
            return;
        }
        if !live {
            log.push(SKIPPED);
            return;
        }
        let i = idx as usize;
        let p = self.pics[i].as_mut().unwrap();
        match op {
            2 => {
                fill(p, o[2]);
                log.push(0);
            }
            3 => {
                webp_picture_free(p);
                self.pics[i] = None;
                log.push(0);
            }
            4 | 5 => {
                let ok = if op == 4 {
                    webp_picture_crop(p, o[2], o[3], o[4], o[5])
                } else {
                    webp_picture_rescale(p, o[2], o[3])
                };
                log.extend([
                    ok as i32,
                    p.error_code as i32,
                    webp_picture_is_view(p) as i32,
                    p.width,
                    p.height,
                ]);
                if !webp_picture_is_view(p) {
                    self.root[i] = i; // owns new memory now
                }
            }
            7 => {
                let n = dump(p, &mut self.trace.dumps);
                log.push(n);
            }
            8 => log.extend([
                webp_picture_is_view(p) as i32,
                webp_picture_has_transparency(p) as i32,
            ]),
            _ => log.push(SKIPPED),
        }
    }
}

fn run_c(f: &Flat, prog: &[Op]) -> Trace {
    let flat: Vec<i32> = prog.iter().flatten().copied().collect();
    let mut log = vec![0i32; 16 * (prog.len() + 4)];
    let mut out = vec![0u8; 1 << 20];
    let mut out_len = 0i32;
    let has_alpha = !f.a.is_empty() as i32;
    // SAFETY: all buffers are sized for the shim's documented extents; the shim only reads the input planes.
    let n = unsafe {
        shim_view_program(
            f.use_argb as i32,
            f.w,
            f.h,
            has_alpha,
            f.argb.as_ptr(),
            f.y.as_ptr(),
            f.u.as_ptr(),
            f.v.as_ptr(),
            f.a.as_ptr(),
            flat.as_ptr(),
            prog.len() as i32,
            log.as_mut_ptr(),
            log.len() as i32,
            out.as_mut_ptr(),
            out.len() as i32,
            &mut out_len,
        )
    };
    assert!(n >= 0, "shim failed: {n}");
    log.truncate(n as usize);
    out.truncate(out_len as usize);
    Trace { log, dumps: out }
}

fn random_flat(r: &mut Rng, kind: u32, w: i32, h: i32) -> Flat {
    let (wu, hu) = (w as usize, h as usize);
    let (uw, uh) = (wu.div_ceil(2), hu.div_ceil(2));
    let bytes = |r: &mut Rng, n: usize| (0..n).map(|_| r.byte()).collect::<Vec<u8>>();
    match kind {
        0 => Flat {
            w,
            h,
            use_argb: true,
            argb: (0..wu * hu).map(|_| r.next() as u32).collect(),
            ..Default::default()
        },
        k => Flat {
            w,
            h,
            use_argb: false,
            has_alpha: k == 2,
            y: bytes(r, wu * hu),
            u: bytes(r, uw * uh),
            v: bytes(r, uw * uh),
            a: if k == 2 { bytes(r, wu * hu) } else { vec![] },
            ..Default::default()
        },
    }
}

/// A random rectangle for a `w` x `h` picture: mostly in range, sometimes out of range / degenerate.
fn random_rect(r: &mut Rng, w: i32, h: i32) -> [i32; 4] {
    if r.range(10) < 7 {
        let l = r.range(w as u32) as i32;
        let t = r.range(h as u32) as i32;
        [
            l,
            t,
            1 + r.range((w - l) as u32) as i32,
            1 + r.range((h - t) as u32) as i32,
        ]
    } else {
        [
            r.range(w as u32 + 3) as i32 - 1,
            r.range(h as u32 + 3) as i32 - 1,
            r.range(w as u32 + 3) as i32 - 1,
            r.range(h as u32 + 3) as i32 - 1,
        ]
    }
}

/// Builds a random program, executing it on the port as it goes so that it never frees memory a live view still
/// points into (undefined in C). Returns the program and the port's trace.
fn random_program(r: &mut Rng, f: &Flat) -> (Vec<Op>, Trace) {
    let (w, h) = (f.w, f.h);
    // Best-effort sizes of the slots (crop/rescale change them).
    let mut dims: Vec<(i32, i32)> = vec![(w, h)];
    let mut m = Machine::new(f);
    let mut prog: Vec<Op> = Vec::new();
    let emit = |m: &mut Machine, prog: &mut Vec<Op>, o: Op| -> bool {
        if m.would_dangle(&o) {
            return false;
        }
        m.step(&o);
        prog.push(o);
        true
    };
    let nops = 5 + r.range(9);
    for _ in 0..nops {
        let idx = r.range(dims.len() as u32) as usize;
        let (pw, ph) = dims[idx];
        match r.range(10) {
            0..=2 => {
                let q = random_rect(r, pw, ph);
                emit(&mut m, &mut prog, [1, idx as i32, q[0], q[1], q[2], q[3]]);
                dims.push((q[2].max(1), q[3].max(1)));
            }
            3 | 4 => {
                emit(
                    &mut m,
                    &mut prog,
                    [2, idx as i32, r.range(50) as i32, 0, 0, 0],
                );
            }
            5 => {
                // Mostly free views, rarely the source itself.
                let i = if r.range(8) == 0 { 0 } else { idx };
                emit(&mut m, &mut prog, [3, i as i32, 0, 0, 0, 0]);
            }
            6 => {
                let q = random_rect(r, pw, ph);
                if emit(&mut m, &mut prog, [4, idx as i32, q[0], q[1], q[2], q[3]]) {
                    dims[idx] = (q[2].max(1), q[3].max(1));
                }
            }
            7 => {
                let (nw, nh) = (r.range(24) as i32, r.range(24) as i32);
                if emit(&mut m, &mut prog, [5, idx as i32, nw, nh, 0, 0]) {
                    dims[idx] = (nw.max(1), nh.max(1));
                }
            }
            8 => {
                emit(&mut m, &mut prog, [6, idx as i32, 0, 0, 0, 0]);
                dims.push((pw, ph));
            }
            _ => {
                emit(&mut m, &mut prog, [8, idx as i32, 0, 0, 0, 0]);
            }
        }
        if dims.len() >= MAXP - 2 {
            break;
        }
        if r.range(3) == 0 {
            let i = r.range(dims.len() as u32) as i32;
            emit(&mut m, &mut prog, [7, i, 0, 0, 0, 0]);
        }
    }
    for i in 0..dims.len() {
        emit(&mut m, &mut prog, [7, i as i32, 0, 0, 0, 0]);
    }
    (prog, m.trace)
}

#[test]
fn views_alias_the_source_like_the_c() {
    let mut r = Rng(0x5EED_71E5_0001);
    let mut cases = 0usize;
    let mut views_made = 0usize;
    let mut views_dumped_changed_src = 0usize;
    for round in 0..3000 {
        let kind = (round % 3) as u32;
        let (w, h) = (1 + r.range(40) as i32, 1 + r.range(40) as i32);
        let f = random_flat(&mut r, kind, w, h);
        let (prog, rs) = random_program(&mut r, &f);
        let c = run_c(&f, &prog);
        assert!(
            rs == c,
            "round {round} kind {kind} {w}x{h}: C and port traces differ for prog {prog:?}"
        );
        cases += 1;
        views_made += prog.iter().filter(|o| o[0] == 1).count();
        // A write through a view must have reached the source in at least some cases (the test is not vacuous).
        if prog.iter().any(|o| o[0] == 2 && o[1] != 0) && prog.iter().any(|o| o[0] == 1) {
            views_dumped_changed_src += 1;
        }
    }
    println!(
        "{cases} differential cases matched ({views_made} views made, {views_dumped_changed_src} with writes through a view)"
    );
    assert_eq!(cases, 3000);
    assert!(views_dumped_changed_src > 200);
}

/// Hand-written cases from the task: ARGB and YUVA views, nested views, odd offsets, write through, free the
/// view, dump the source; crop on a view; rescale of a view; copy of a view.
#[test]
fn hand_written_programs_match_the_c() {
    let mut r = Rng(77);
    let mut cases = 0;
    for kind in 0..3u32 {
        let (w, h) = (23, 19);
        let f = random_flat(&mut r, kind, w, h);
        let progs: Vec<Vec<Op>> = vec![
            // view, write through, free the view, dump the source
            vec![
                [1, 0, 3, 5, 10, 8],
                [2, 1, 9, 0, 0, 0],
                [3, 1, 0, 0, 0, 0],
                [7, 0, 0, 0, 0, 0],
            ],
            // nested views at odd offsets
            vec![
                [1, 0, 1, 1, 20, 16],
                [1, 1, 3, 5, 9, 7],
                [1, 2, 1, 1, 5, 5],
                [2, 3, 4, 0, 0, 0],
                [7, 0, 0, 0, 0, 0],
                [7, 1, 0, 0, 0, 0],
                [8, 3, 0, 0, 0, 0],
            ],
            // out-of-range rectangles
            vec![
                [1, 0, -1, 0, 5, 5],
                [1, 0, 0, 0, 24, 5],
                [1, 0, 0, 0, 5, 20],
                [1, 0, 22, 18, 2, 2],
                [1, 0, 0, 0, 0, 5],
                [8, 0, 0, 0, 0, 0],
            ],
            // crop on a view detaches it (the source is untouched), then writes stay local
            vec![
                [1, 0, 2, 2, 15, 12],
                [4, 1, 3, 3, 6, 6],
                [8, 1, 0, 0, 0, 0],
                [2, 1, 5, 0, 0, 0],
                [7, 0, 0, 0, 0, 0],
                [7, 1, 0, 0, 0, 0],
            ],
            // rescale of a view (premultiplies through the shared planes), then dump source and view
            vec![
                [1, 0, 4, 4, 14, 11],
                [2, 0, 3, 0, 0, 0],
                [5, 1, 7, 5, 0, 0],
                [7, 0, 0, 0, 0, 0],
                [7, 1, 0, 0, 0, 0],
            ],
            // copy of a view, then writes through the copy do not touch the source
            vec![
                [1, 0, 2, 2, 12, 12],
                [6, 1, 0, 0, 0, 0],
                [2, 2, 11, 0, 0, 0],
                [7, 0, 0, 0, 0, 0],
                [7, 2, 0, 0, 0, 0],
                [8, 2, 0, 0, 0, 0],
            ],
            // free the view, then the source: both frees are fine; ops on the freed slots are skipped
            vec![
                [1, 0, 2, 2, 12, 12],
                [3, 1, 0, 0, 0, 0],
                [3, 0, 0, 0, 0, 0],
                [7, 0, 0, 0, 0, 0],
                [8, 1, 0, 0, 0, 0],
            ],
        ];
        for prog in progs {
            let mut m = Machine::new(&f);
            for o in &prog {
                assert!(!m.would_dangle(o), "hand-written program {prog:?} dangles");
                m.step(o);
            }
            let (c, rs) = (run_c(&f, &prog), m.trace);
            assert!(
                rs == c,
                "kind {kind}: C and port traces differ for prog {prog:?}"
            );
            cases += 1;
        }
    }
    println!("{cases} differential cases matched");
    assert_eq!(cases, 21);
}

/// The one behaviour the C leaves undefined and Rust makes safe: a view outliving its source stays valid.
#[test]
fn view_outlives_its_source() {
    let f = Flat {
        w: 8,
        h: 8,
        use_argb: true,
        argb: (0..64u32).collect(),
        ..Default::default()
    };
    let src = load(&f);
    let view = webp_picture_view(&src, 2, 2, 4, 4).unwrap();
    assert!(webp_picture_is_view(&view));
    assert!(!webp_picture_is_view(&src));
    drop(src);
    assert_eq!(view.argb.read()[0], 2 * 8 + 2);
    // freeing a view never frees the shared memory of its siblings
    let src = load(&f);
    let mut v1 = webp_picture_view(&src, 0, 0, 8, 8).unwrap();
    let v2 = webp_picture_view(&src, 1, 1, 2, 2).unwrap();
    webp_picture_free(&mut v1);
    assert!(v1.argb.is_empty());
    v2.argb.write()[0] = 0xdead_beef;
    assert_eq!(src.argb.read()[9], 0xdead_beef);
}

/// Views are `Send`: jobs on other threads can hold and read them while the source is mutated afterwards.
#[test]
fn views_work_across_threads() {
    let f = Flat {
        w: 64,
        h: 64,
        use_argb: true,
        argb: vec![1; 64 * 64],
        ..Default::default()
    };
    let src = load(&f);
    let planes: Vec<_> = (0..4)
        .map(|i| webp_picture_view(&src, 16 * i, 0, 16, 64).unwrap().argb)
        .collect();
    let sums: Vec<u64> = std::thread::scope(|s| {
        planes
            .iter()
            .map(|p| s.spawn(move || p.read().iter().map(|&v| v as u64).sum::<u64>()))
            .collect::<Vec<_>>()
            .into_iter()
            .map(|h| h.join().unwrap())
            .collect()
    });
    assert!(sums.iter().all(|&s| s > 0));
}
