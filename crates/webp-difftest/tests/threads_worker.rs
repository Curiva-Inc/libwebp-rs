//! Unit tests of the worker interface (`webp::utils::thread`, port of thread_utils.c): Launch/Sync ordering,
//! Execute, End, error return, reuse, a custom interface (`WebPSetWorkerInterface`), and checks that the decoder
//! and encoder really go through the installed interface (a counting interface wrapping the default one).
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use webp::dec::buffer::*;
use webp::dec::webp::{webp_decode, webp_get_features};
use webp::types::VP8StatusCode;
use webp::utils::thread::*;
use webp_difftest::{image, Alpha, Kind};
use webp_oracle as oracle;

const D: WebPWorkerInterface = WebPWorkerInterface::DEFAULT;

fn init(w: &mut WebPWorker) {
    D.init(w)
}

#[test]
fn threads_worker_launch_sync_order_and_thread() {
    let log = Arc::new(Mutex::new(Vec::<(usize, std::thread::ThreadId)>::new()));
    let mut w = WebPWorker::new();
    init(&mut w);
    assert_eq!(w.status(), WebPWorkerStatus::NotOk);
    assert!(D.reset(&mut w));
    assert_eq!(w.status(), WebPWorkerStatus::Ok);
    for i in 0..50usize {
        let l = Arc::clone(&log);
        w.hook = Some(Box::new(move || {
            std::thread::sleep(Duration::from_micros(200));
            l.lock().unwrap().push((i, std::thread::current().id()));
            true
        }));
        D.launch(&mut w);
        // the caller keeps running; Sync is the only ordering point
        assert!(D.sync(&mut w));
        assert_eq!(
            log.lock().unwrap().len(),
            i + 1,
            "job {i} must be finished after Sync"
        );
    }
    let l = log.lock().unwrap();
    assert!(l.iter().enumerate().all(|(i, (j, _))| i == *j));
    let me = std::thread::current().id();
    assert!(
        l.iter().all(|(_, t)| *t != me),
        "Launch must run the hook on the worker thread"
    );
    assert!(
        l.iter().all(|(_, t)| *t == l[0].1),
        "one worker = one thread"
    );
    drop(l);
    D.end(&mut w);
    assert_eq!(w.status(), WebPWorkerStatus::NotOk);
}

#[test]
fn threads_worker_launch_is_asynchronous() {
    let flag = Arc::new(AtomicUsize::new(0));
    let f = Arc::clone(&flag);
    let mut w = WebPWorker::new();
    assert!(D.reset(&mut w));
    w.hook = Some(Box::new(move || {
        std::thread::sleep(Duration::from_millis(150));
        f.store(1, Ordering::SeqCst);
        true
    }));
    D.launch(&mut w);
    // Launch returned while the hook is still sleeping
    assert_eq!(flag.load(Ordering::SeqCst), 0);
    assert_eq!(w.status(), WebPWorkerStatus::Work);
    assert!(D.sync(&mut w));
    assert_eq!(flag.load(Ordering::SeqCst), 1);
    assert_eq!(w.status(), WebPWorkerStatus::Ok);
    D.end(&mut w);
}

#[test]
fn threads_worker_execute_runs_on_caller_and_reports_error() {
    let ran = Arc::new(Mutex::new(None));
    let r = Arc::clone(&ran);
    let mut w = WebPWorker::new();
    w.hook = Some(Box::new(move || {
        *r.lock().unwrap() = Some(std::thread::current().id());
        true
    }));
    // Execute works without Reset (no thread): "just do the job right away"
    D.execute(&mut w);
    assert_eq!(*ran.lock().unwrap(), Some(std::thread::current().id()));
    assert!(
        D.sync(&mut w),
        "Sync on a never-reset worker only reports had_error"
    );
    w.hook = Some(Box::new(|| false));
    D.execute(&mut w);
    assert!(w.had_error);
    assert!(!D.sync(&mut w));
    // had_error is sticky until Reset
    w.hook = Some(Box::new(|| true));
    D.execute(&mut w);
    assert!(!D.sync(&mut w));
    assert!(D.reset(&mut w));
    assert!(!w.had_error);
    assert!(D.sync(&mut w));
    D.end(&mut w);
}

#[test]
fn threads_worker_error_return_and_reuse() {
    let n = Arc::new(AtomicUsize::new(0));
    let mut w = WebPWorker::new();
    assert!(D.reset(&mut w));
    let c = Arc::clone(&n);
    w.hook = Some(Box::new(move || {
        let k = c.fetch_add(1, Ordering::SeqCst);
        k % 7 != 3 // fails once
    }));
    D.launch(&mut w);
    assert!(D.sync(&mut w));
    // the hook is handed back by Sync: relaunching without reinstalling it works
    for _ in 0..2 {
        D.launch(&mut w);
        assert!(D.sync(&mut w));
    }
    D.launch(&mut w); // 4th call -> false
    assert!(!D.sync(&mut w), "a failing hook is reported by Sync");
    assert!(!D.sync(&mut w), "and keeps being reported");
    // Reset re-arms the worker (re-entrant: the thread stays)
    assert!(D.reset(&mut w));
    assert!(D.sync(&mut w));
    for _ in 0..1000 {
        D.launch(&mut w);
    } // back-to-back launches wait for each other
    let _ = D.sync(&mut w);
    assert_eq!(n.load(Ordering::SeqCst), 4 + 1000);
    D.end(&mut w);
    // End then Reset: usable again
    assert!(D.reset(&mut w));
    D.launch(&mut w);
    assert!(D.sync(&mut w) || w.had_error);
    D.end(&mut w);
    D.end(&mut w); // idempotent
}

#[test]
fn threads_worker_end_waits_for_running_job_and_drop_is_safe() {
    let done = Arc::new(AtomicUsize::new(0));
    let d = Arc::clone(&done);
    let mut w = WebPWorker::new();
    assert!(D.reset(&mut w));
    w.hook = Some(Box::new(move || {
        std::thread::sleep(Duration::from_millis(100));
        d.store(1, Ordering::SeqCst);
        true
    }));
    D.launch(&mut w);
    D.end(&mut w); // must wait for the job, then stop the thread
    assert_eq!(done.load(Ordering::SeqCst), 1);
    // dropping a worker that still owns a thread joins it instead of leaking it
    let d2 = Arc::new(AtomicUsize::new(0));
    let dd = Arc::clone(&d2);
    let mut w2 = WebPWorker::new();
    assert!(D.reset(&mut w2));
    w2.hook = Some(Box::new(move || {
        std::thread::sleep(Duration::from_millis(50));
        dd.store(1, Ordering::SeqCst);
        true
    }));
    D.launch(&mut w2);
    drop(w2);
    assert_eq!(d2.load(Ordering::SeqCst), 1);
}

#[test]
fn threads_worker_panic_in_hook_is_reraised_by_sync() {
    let mut w = WebPWorker::new();
    assert!(D.reset(&mut w));
    w.hook = Some(Box::new(|| panic!("boom")));
    D.launch(&mut w);
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| D.sync(&mut w)));
    assert!(
        r.is_err(),
        "the panic must surface on the thread calling Sync, not hang"
    );
    // the worker is still usable afterwards
    assert!(D.reset(&mut w));
    w.hook = Some(Box::new(|| true));
    D.launch(&mut w);
    assert!(D.sync(&mut w));
    D.end(&mut w);
}

#[test]
fn threads_worker_many_workers_concurrently() {
    let total = Arc::new(AtomicUsize::new(0));
    let mut ws: Vec<WebPWorker> = (0..8).map(|_| WebPWorker::new()).collect();
    for w in ws.iter_mut() {
        assert!(D.reset(w));
        let t = Arc::clone(&total);
        w.hook = Some(Box::new(move || {
            for _ in 0..1000 {
                t.fetch_add(1, Ordering::Relaxed);
            }
            true
        }));
    }
    for _ in 0..20 {
        for w in ws.iter_mut() {
            D.launch(w);
        }
        for w in ws.iter_mut() {
            assert!(D.sync(w));
        }
    }
    assert_eq!(total.load(Ordering::Relaxed), 8 * 20 * 1000);
    for w in ws.iter_mut() {
        D.end(w);
    }
}

// ---- global interface (WebPSetWorkerInterface / WebPGetWorkerInterface): serialised, they share a process-wide slot.

static IFACE_LOCK: Mutex<()> = Mutex::new(());
static LAUNCHES: AtomicUsize = AtomicUsize::new(0);
static EXECUTES: AtomicUsize = AtomicUsize::new(0);
static RESETS: AtomicUsize = AtomicUsize::new(0);

fn counting_launch(w: &mut WebPWorker) {
    LAUNCHES.fetch_add(1, Ordering::SeqCst);
    (D.launch.unwrap())(w)
}
fn counting_execute(w: &mut WebPWorker) {
    EXECUTES.fetch_add(1, Ordering::SeqCst);
    (D.execute.unwrap())(w)
}
fn counting_reset(w: &mut WebPWorker) -> bool {
    RESETS.fetch_add(1, Ordering::SeqCst);
    (D.reset.unwrap())(w)
}
// A "no threads" interface: Reset succeeds without a thread, Launch runs the job inline.
fn inline_launch(w: &mut WebPWorker) {
    (D.execute.unwrap())(w)
}
fn inline_reset(w: &mut WebPWorker) -> bool {
    w.had_error = false;
    true
}
fn failing_reset(_w: &mut WebPWorker) -> bool {
    false
}

fn counting() -> WebPWorkerInterface {
    WebPWorkerInterface {
        launch: Some(counting_launch),
        execute: Some(counting_execute),
        reset: Some(counting_reset),
        ..D
    }
}

fn rs_decode(data: &[u8], threads: i32) -> (VP8StatusCode, Vec<u8>) {
    let mut c = WebPDecoderConfig::default();
    assert_eq!(webp_get_features(data, &mut c.input), VP8StatusCode::Ok);
    c.options.use_threads = threads;
    c.output.colorspace = MODE_RGBA;
    let st = webp_decode(data, &mut c);
    let b = &c.output.rgba;
    let n = c.output.width as usize * 4;
    let mut out = Vec::new();
    if st == VP8StatusCode::Ok {
        for y in 0..c.output.height as usize {
            out.extend_from_slice(&b.rgba[b.offset + y * b.stride as usize..][..n]);
        }
    }
    (st, out)
}

#[test]
fn threads_worker_set_interface_validation() {
    let _g = IFACE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut bad = D;
    bad.sync = None;
    assert!(
        !webp_set_worker_interface(&bad),
        "a missing method is rejected"
    );
    bad = D;
    bad.init = None;
    assert!(!webp_set_worker_interface(&bad));
    // the rejected interfaces were not installed
    assert!(webp_get_worker_interface().sync.is_some());
    assert!(webp_set_worker_interface(&counting()));
    assert!(webp_get_worker_interface().launch.is_some());
    assert!(webp_set_worker_interface(&D));
}

#[test]
fn threads_worker_decoder_and_encoder_use_the_installed_interface() {
    let _g = IFACE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    // lossy + alpha, 640x70 -> 5 macroblock rows
    let img = image(Kind::Photo, Alpha::Smooth, 640, 70, 3);
    let webp_bytes = oracle::encode(
        &img,
        640,
        70,
        640 * 4,
        0,
        &[0, 7500, 4, -1, -1, -1, -1, -1, -1, -1, 1],
    )
    .unwrap();
    let base = rs_decode(&webp_bytes, 0);
    assert_eq!(base.0, VP8StatusCode::Ok);

    assert!(webp_set_worker_interface(&counting()));
    let (l0, r0) = (
        LAUNCHES.load(Ordering::SeqCst),
        RESETS.load(Ordering::SeqCst),
    );
    let single = rs_decode(&webp_bytes, 0);
    assert_eq!(
        LAUNCHES.load(Ordering::SeqCst),
        l0,
        "use_threads = 0 must not launch anything"
    );
    let thr = rs_decode(&webp_bytes, 1);
    assert_eq!(
        LAUNCHES.load(Ordering::SeqCst) - l0,
        5,
        "one Launch per macroblock row"
    );
    assert_eq!(
        RESETS.load(Ordering::SeqCst) - r0,
        1,
        "one Reset (one worker thread) per decode"
    );
    assert_eq!(single, base);
    assert_eq!(thr, base);
    // narrow images never use threads
    let narrow = oracle::encode(
        &image(Kind::Photo, Alpha::Opaque, 300, 64, 1),
        300,
        64,
        1200,
        0,
        &[0, 7500, 4],
    )
    .unwrap();
    let l1 = LAUNCHES.load(Ordering::SeqCst);
    let _ = rs_decode(&narrow, 1);
    assert_eq!(LAUNCHES.load(Ordering::SeqCst), l1);

    // encoder: thread_level 1 launches the alpha job and the analysis side job
    let l2 = LAUNCHES.load(Ordering::SeqCst);
    let img2 = image(Kind::Photo, Alpha::Smooth, 100, 75, 4);
    let p0 = webp::enc::webp::encode(&img2, 100, 75, 400, 0, &[0, 7500, 4, -1, -1, -1, 4]).unwrap();
    assert_eq!(
        LAUNCHES.load(Ordering::SeqCst),
        l2,
        "thread_level = 0 launches nothing"
    );
    let mut p = vec![0, 7500, 4, -1, -1, -1, 4];
    p.resize(21, -1);
    p[20] = 1;
    let p1 = webp::enc::webp::encode(&img2, 100, 75, 400, 0, &p).unwrap();
    assert_eq!(
        LAUNCHES.load(Ordering::SeqCst) - l2,
        2,
        "alpha job + analysis side job"
    );
    assert_eq!(p0, p1);
    // lossless with several crunch configs: side thread
    let l3 = LAUNCHES.load(Ordering::SeqCst);
    let img3 = image(Kind::Palette200, Alpha::Opaque, 128, 96, 5);
    let q0 = webp::enc::webp::encode(&img3, 128, 96, 512, 0, &[1, 10000, 6]).unwrap();
    assert_eq!(LAUNCHES.load(Ordering::SeqCst), l3);
    let mut p = vec![1, 10000, 6];
    p.resize(21, -1);
    p[20] = 1;
    let q1 = webp::enc::webp::encode(&img3, 128, 96, 512, 0, &p).unwrap();
    assert!(
        LAUNCHES.load(Ordering::SeqCst) > l3,
        "lossless side-thread crunch job"
    );
    assert_eq!(q0, q1);
    assert!(webp_set_worker_interface(&D));
}

#[test]
fn threads_worker_custom_inline_interface_gives_same_output() {
    let _g = IFACE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let img = image(Kind::Photo, Alpha::Binary, 600, 50, 8);
    let data = oracle::encode(
        &img,
        600,
        50,
        2400,
        0,
        &[0, 6000, 4, -1, -1, -1, -1, -1, 40],
    )
    .unwrap();
    let base = rs_decode(&data, 0);
    let inline = WebPWorkerInterface {
        launch: Some(inline_launch),
        reset: Some(inline_reset),
        ..D
    };
    assert!(webp_set_worker_interface(&inline));
    let a = rs_decode(&data, 1);
    let img2 = image(Kind::Palette200, Alpha::Opaque, 128, 96, 5);
    let mut p = vec![1, 10000, 6];
    p.resize(21, -1);
    p[20] = 1;
    let e1 = webp::enc::webp::encode(&img2, 128, 96, 512, 0, &p);
    // Reset failing = "thread initialization failed" (decoder: OUT_OF_MEMORY; encoder: error code)
    let failing = WebPWorkerInterface {
        reset: Some(failing_reset),
        ..D
    };
    assert!(webp_set_worker_interface(&failing));
    let b = rs_decode(&data, 1);
    let e2 = webp::enc::webp::encode(&img2, 128, 96, 512, 0, &p);
    assert!(webp_set_worker_interface(&D));
    assert_eq!(a, base, "inline worker interface: same pixels");
    assert_eq!(
        b.0,
        VP8StatusCode::OutOfMemory,
        "worker Reset failure is an out-of-memory status"
    );
    assert!(e1.is_ok());
    assert!(
        e2.is_err(),
        "Reset failure in the lossless encoder is an error (C: OUT_OF_MEMORY)"
    );
    let e0 = webp::enc::webp::encode(&img2, 128, 96, 512, 0, &{
        let mut q = p.clone();
        q[20] = 0;
        q
    });
    assert_eq!(e1, e0);
}
