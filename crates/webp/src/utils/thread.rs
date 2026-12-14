// Port of libwebp src/utils/thread_utils.c (and thread_utils.h): the WebPWorker interface.
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! Multi-threaded worker: `std::thread` + `Mutex`/`Condvar`, no unsafe code.
//!
//! DEVIATIONS from the C (all forced by safe Rust):
//! * C's `hook` + `data1` + `data2` triple (a function pointer and two opaque pointers) is one owned closure,
//!   [`WebPWorkerHook`] (`FnMut() -> bool + Send + 'static`). It must own whatever it touches.
//! * The closure is moved into the worker while a job runs (between `Launch` and the next `Sync`) and handed back
//!   by `Sync`, so the worker can be launched again (reuse) without the caller re-installing it.
//! * `status` is a method (the authoritative value lives behind the mutex once a thread exists).
//! * A panic inside a hook is caught on the worker thread and re-raised on the thread that calls `Sync`, instead
//!   of leaving the caller waiting forever.
//! * The hook runs with the mutex released (C runs it holding the mutex); observable ordering is identical because
//!   the caller can only wait for the status to return to `OK`.
//! * The `WebPWorkerInterface` function pointers are `Option`s so that `WebPSetWorkerInterface`'s "invalid
//!   method" check (NULL) keeps its meaning.
use std::any::Any;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;

/// C: `WebPWorkerStatus`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum WebPWorkerStatus {
    /// object is unusable
    NotOk = 0,
    /// ready to work
    Ok = 1,
    /// busy finishing the current task
    Work = 2,
}

/// C: `WebPWorkerHook` + `data1` + `data2`. Returns false in case of error.
pub type WebPWorkerHook = Box<dyn FnMut() -> bool + Send + 'static>;

struct State {
    status: WebPWorkerStatus,
    /// the job's hook, owned by the worker thread while `status == Work`
    hook: Option<WebPWorkerHook>,
    had_error: bool,
    /// a job ran to completion since the caller last collected its results
    finished: bool,
    panic: Option<Box<dyn Any + Send>>,
}

struct Shared {
    state: Mutex<State>,
    condition: Condvar,
}

fn lock(shared: &Shared) -> MutexGuard<'_, State> {
    shared.state.lock().unwrap_or_else(|e| e.into_inner())
}

/// C: `WebPWorkerImpl`.
struct WebPWorkerImpl {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

/// C: `WebPWorker` (synchronization object used to launch a job in the worker thread).
pub struct WebPWorker {
    imp: Option<WebPWorkerImpl>,
    local_status: WebPWorkerStatus,
    /// hook to call (None = C's NULL hook, which does nothing)
    pub hook: Option<WebPWorkerHook>,
    /// true if the hook returned false at least once since the last `Reset`
    pub had_error: bool,
}

impl Default for WebPWorker {
    fn default() -> Self {
        WebPWorker::new()
    }
}

impl WebPWorker {
    /// C: `Init` (zeroed worker, `status = NOT_OK`).
    pub fn new() -> WebPWorker {
        WebPWorker {
            imp: None,
            local_status: WebPWorkerStatus::NotOk,
            hook: None,
            had_error: false,
        }
    }

    /// C: `worker->status`.
    pub fn status(&self) -> WebPWorkerStatus {
        match &self.imp {
            Some(imp) => lock(&imp.shared).status,
            None => self.local_status,
        }
    }
}

impl Drop for WebPWorker {
    fn drop(&mut self) {
        // A worker that owns a thread must not leak it (C leaks unless End() is called).
        worker_end(self);
    }
}

// C: src/utils/thread_utils.c:ThreadLoop
#[cfg_attr(all(target_arch = "wasm32", not(target_feature = "atomics")), allow(dead_code))]
fn thread_loop(shared: Arc<Shared>) {
    let mut g = lock(&shared);
    loop {
        while g.status == WebPWorkerStatus::Ok {
            // wait in idling mode
            g = shared.condition.wait(g).unwrap_or_else(|e| e.into_inner());
        }
        let mut done = false;
        if g.status == WebPWorkerStatus::Work {
            let mut hook = g.hook.take();
            drop(g);
            let result = catch_unwind(AssertUnwindSafe(|| match hook.as_mut() {
                Some(h) => h(),
                None => true,
            }));
            g = lock(&shared);
            match result {
                Ok(ok) => g.had_error |= !ok,
                Err(p) => {
                    g.had_error = true;
                    g.panic = Some(p);
                }
            }
            g.hook = hook;
            g.finished = true;
            g.status = WebPWorkerStatus::Ok;
        } else if g.status == WebPWorkerStatus::NotOk {
            // finish the worker
            done = true;
        }
        // signal to the main thread that we're done (for Sync())
        shared.condition.notify_all();
        if done {
            return;
        }
    }
}

// C: src/utils/thread_utils.c:ChangeState (main thread state control)
fn change_state(worker: &mut WebPWorker, new_status: WebPWorkerStatus) {
    // No-op when attempting to change state on a thread that didn't come up.
    let Some(imp) = &worker.imp else { return };
    let shared = Arc::clone(&imp.shared);
    let mut g = lock(&shared);
    if g.status >= WebPWorkerStatus::Ok {
        // wait for the worker to finish
        while g.status != WebPWorkerStatus::Ok {
            g = shared.condition.wait(g).unwrap_or_else(|e| e.into_inner());
        }
        // take back the finished job's hook and error state
        if g.finished {
            g.finished = false;
            if worker.hook.is_none() {
                worker.hook = g.hook.take();
            } else {
                g.hook = None;
            }
            worker.had_error = g.had_error;
            if let Some(p) = g.panic.take() {
                drop(g);
                std::panic::resume_unwind(p);
            }
        }
        // assign new status and release the working thread if needed
        if new_status != WebPWorkerStatus::Ok {
            if new_status == WebPWorkerStatus::Work {
                g.hook = worker.hook.take();
                g.had_error = worker.had_error;
            }
            g.status = new_status;
            drop(g);
            shared.condition.notify_all();
        }
    }
}

// C: src/utils/thread_utils.c:Init
fn worker_init(worker: &mut WebPWorker) {
    *worker = WebPWorker::new();
}

// C: src/utils/thread_utils.c:Sync
fn worker_sync(worker: &mut WebPWorker) -> bool {
    change_state(worker, WebPWorkerStatus::Ok);
    debug_assert!(worker.status() <= WebPWorkerStatus::Ok);
    !worker.had_error
}

// C: src/utils/thread_utils.c:Reset (the WEBP_USE_THREAD-off variant)
// DEVIATION: wasm32 without the `atomics` feature has no threads (`std::thread::spawn` always fails). Behave like
// the C build with WEBP_USE_THREAD off (how upstream builds webp.js): Reset only marks the worker usable, and
// Launch runs the hook inline.
#[cfg(all(target_arch = "wasm32", not(target_feature = "atomics")))]
fn worker_reset(worker: &mut WebPWorker) -> bool {
    worker.had_error = false;
    if worker.local_status < WebPWorkerStatus::Ok {
        worker.local_status = WebPWorkerStatus::Ok;
    }
    true
}

// C: src/utils/thread_utils.c:Reset
#[cfg(not(all(target_arch = "wasm32", not(target_feature = "atomics"))))]
fn worker_reset(worker: &mut WebPWorker) -> bool {
    let mut ok = true;
    worker.had_error = false;
    if worker.status() < WebPWorkerStatus::Ok {
        // `worker.imp` is None here (End() joins and clears it).
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                status: WebPWorkerStatus::Ok,
                hook: None,
                had_error: false,
                finished: false,
                panic: None,
            }),
            condition: Condvar::new(),
        });
        let sh = Arc::clone(&shared);
        match std::thread::Builder::new().spawn(move || thread_loop(sh)) {
            Ok(handle) => {
                worker.imp = Some(WebPWorkerImpl {
                    shared,
                    thread: Some(handle),
                });
            }
            Err(_) => return false,
        }
    } else if worker.status() > WebPWorkerStatus::Ok {
        ok = worker_sync(worker);
    }
    debug_assert!(!ok || worker.status() == WebPWorkerStatus::Ok);
    ok
}

// C: src/utils/thread_utils.c:Execute
fn worker_execute(worker: &mut WebPWorker) {
    if let Some(h) = worker.hook.as_mut() {
        worker.had_error |= !h();
    }
}

// C: src/utils/thread_utils.c:Launch
fn worker_launch(worker: &mut WebPWorker) {
    if worker.imp.is_some() {
        change_state(worker, WebPWorkerStatus::Work);
    } else {
        // DEVIATION: C's WEBP_USE_THREAD build calls ChangeState (a no-op without a thread); the non-threaded build
        // calls Execute. A worker that was never Reset runs the job inline, which is the only useful behaviour.
        worker_execute(worker);
    }
}

// C: src/utils/thread_utils.c:End
fn worker_end(worker: &mut WebPWorker) {
    if worker.imp.is_some() {
        change_state(worker, WebPWorkerStatus::NotOk);
        if let Some(mut imp) = worker.imp.take() {
            if let Some(t) = imp.thread.take() {
                let _ = t.join();
            }
        }
    }
    worker.local_status = WebPWorkerStatus::NotOk;
    debug_assert!(worker.status() == WebPWorkerStatus::NotOk);
}

/// C: `WebPWorkerInterface`. All the methods must be set (`WebPSetWorkerInterface` rejects `None`).
#[derive(Clone, Copy, Debug)]
pub struct WebPWorkerInterface {
    /// Must be called first, before any other method.
    pub init: Option<fn(&mut WebPWorker)>,
    /// Initializes the object and spawns the thread. Re-entrant. Returns false in case of error.
    pub reset: Option<fn(&mut WebPWorker) -> bool>,
    /// Makes sure the previous work is finished. Returns true if `had_error` was not set.
    pub sync: Option<fn(&mut WebPWorker) -> bool>,
    /// Triggers the thread to call the hook.
    pub launch: Option<fn(&mut WebPWorker)>,
    /// Like `launch` but calls the hook directly on this thread. `sync` must still be called afterwards.
    pub execute: Option<fn(&mut WebPWorker)>,
    /// Kills the thread and terminates the object. `reset` must be called to use it again.
    pub end: Option<fn(&mut WebPWorker)>,
}

impl WebPWorkerInterface {
    /// The built-in implementation (C: `g_worker_interface`'s initializer).
    pub const DEFAULT: WebPWorkerInterface = WebPWorkerInterface {
        init: Some(worker_init),
        reset: Some(worker_reset),
        sync: Some(worker_sync),
        launch: Some(worker_launch),
        execute: Some(worker_execute),
        end: Some(worker_end),
    };

    fn is_valid(&self) -> bool {
        self.init.is_some()
            && self.reset.is_some()
            && self.sync.is_some()
            && self.launch.is_some()
            && self.execute.is_some()
            && self.end.is_some()
    }

    // The installed interface is always valid (WebPSetWorkerInterface checks), so these `expect`s cannot fire.
    /// `winterface->Init(worker)`
    pub fn init(&self, w: &mut WebPWorker) {
        (self.init.expect("validated"))(w)
    }
    /// `winterface->Reset(worker)`
    pub fn reset(&self, w: &mut WebPWorker) -> bool {
        (self.reset.expect("validated"))(w)
    }
    /// `winterface->Sync(worker)`
    pub fn sync(&self, w: &mut WebPWorker) -> bool {
        (self.sync.expect("validated"))(w)
    }
    /// `winterface->Launch(worker)`
    pub fn launch(&self, w: &mut WebPWorker) {
        (self.launch.expect("validated"))(w)
    }
    /// `winterface->Execute(worker)`
    pub fn execute(&self, w: &mut WebPWorker) {
        (self.execute.expect("validated"))(w)
    }
    /// `winterface->End(worker)`
    pub fn end(&self, w: &mut WebPWorker) {
        (self.end.expect("validated"))(w)
    }
}

static G_WORKER_INTERFACE: Mutex<WebPWorkerInterface> = Mutex::new(WebPWorkerInterface::DEFAULT);

/// C: `WebPSetWorkerInterface`. Installs a new set of threading functions, overriding the defaults. Do this before
/// any worker is started. Returns false if a method is missing.
#[must_use]
pub fn webp_set_worker_interface(winterface: &WebPWorkerInterface) -> bool {
    if !winterface.is_valid() {
        return false;
    }
    *G_WORKER_INTERFACE.lock().unwrap_or_else(|e| e.into_inner()) = *winterface;
    true
}

/// C: `WebPGetWorkerInterface` (returned by value: the struct only holds function pointers).
pub fn webp_get_worker_interface() -> WebPWorkerInterface {
    *G_WORKER_INTERFACE.lock().unwrap_or_else(|e| e.into_inner())
}
