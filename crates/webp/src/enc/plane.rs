// Rust-only (no C counterpart): shared plane storage that lets a WebPPicture view alias its source picture.
// BSD-3-Clause, see LICENSE.libwebp
//! [`Plane`]: a pixel plane held in shared storage (`Arc<RwLock<Vec<T>>>`) plus a start offset.
//!
//! In C a `WebPPicture` holds raw plane pointers and `WebPPictureView` makes a second picture whose pointers
//! point *into* the source's planes. The safe equivalent is a plane that shares its storage with an offset: a
//! view is [`Plane::view`] of the source's plane, so writes through either picture are visible in the other, and
//! dropping one of them never frees memory that the other still uses (C would leave a dangling view when the
//! source is freed first; here the storage simply stays alive, a safe superset of the C contract).
//!
//! Access is through guards: [`Plane::read`] / [`Plane::write`] lock once and then deref to the plane's samples
//! (`&[T]` starting at the plane's first sample), so a stage takes one guard and indexes freely. Rules:
//! * Never hold a [`Plane::write`] guard while taking another guard on a plane that shares the same storage
//!   (a view and its source): that deadlocks. Several `read` guards on one storage are fine.
//! * `Plane` is `Send + Sync` (when `T` is), so threaded jobs can hold an [`Plane::alias`] of a plane.
//! * `Clone` is a *deep* copy (like `Vec::clone`); use [`Plane::alias`] to share storage.
use std::ops::{Deref, DerefMut};
use std::sync::{Arc, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};

/// A pixel plane: shared storage plus the offset (in samples) where this plane starts. An empty plane is the
/// C `NULL` pointer.
pub struct Plane<T> {
    store: Option<Arc<RwLock<Vec<T>>>>,
    off: usize,
    len: usize,
}

impl<T> Default for Plane<T> {
    fn default() -> Self {
        Plane {
            store: None,
            off: 0,
            len: 0,
        }
    }
}

impl<T> Plane<T> {
    /// The empty plane (C: `NULL`).
    pub const fn new() -> Self {
        Plane {
            store: None,
            off: 0,
            len: 0,
        }
    }

    /// Takes ownership of `v` as new storage (an empty `Vec` gives the empty plane).
    pub fn from_vec(v: Vec<T>) -> Self {
        if v.is_empty() {
            return Plane::new();
        }
        let len = v.len();
        Plane {
            store: Some(Arc::new(RwLock::new(v))),
            off: 0,
            len,
        }
    }

    /// Number of samples from the plane's start to the end of the storage (C has no such notion; it is the
    /// extent that the bounds checks of `WebPValidatePicture` use).
    pub fn len(&self) -> usize {
        self.len
    }

    /// True for the empty plane (C: `NULL`).
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// A second handle on the same storage, starting at the same sample (writes are shared).
    pub fn alias(&self) -> Plane<T> {
        Plane {
            store: self.store.clone(),
            off: self.off,
            len: self.len,
        }
    }

    /// A handle on the same storage starting `offset` samples further on (C: `ptr + offset`). `None` when
    /// `offset` is past the end of the plane; an empty plane has no view.
    pub fn view(&self, offset: usize) -> Option<Plane<T>> {
        if self.store.is_none() || offset >= self.len {
            return None;
        }
        Some(Plane {
            store: self.store.clone(),
            off: self.off + offset,
            len: self.len - offset,
        })
    }

    /// True when both planes are non-empty and use the same storage.
    pub fn shares_storage_with(&self, other: &Plane<T>) -> bool {
        match (&self.store, &other.store) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }

    /// Locks the storage for reading; derefs to the plane's samples.
    pub fn read(&self) -> PlaneRead<'_, T> {
        PlaneRead {
            guard: self
                .store
                .as_ref()
                .map(|s| s.read().unwrap_or_else(PoisonError::into_inner)),
            off: self.off,
            len: self.len,
        }
    }

    /// Locks the storage for writing; derefs mutably to the plane's samples. Takes `&self`: aliasing planes
    /// share the storage, so a write through a view is visible in the source (see the module docs for the
    /// deadlock rule).
    pub fn write(&self) -> PlaneWrite<'_, T> {
        PlaneWrite {
            guard: self
                .store
                .as_ref()
                .map(|s| s.write().unwrap_or_else(PoisonError::into_inner)),
            off: self.off,
            len: self.len,
        }
    }
}

impl<T: Clone> Plane<T> {
    /// The plane's samples as a `Vec`: moved out without a copy when this handle is the only one on storage that
    /// starts at this plane's first sample, copied otherwise.
    pub fn into_vec(self) -> Vec<T> {
        let Plane { store, off, len } = self;
        match store {
            None => Vec::new(),
            Some(arc) => match Arc::try_unwrap(arc) {
                Ok(lock) => {
                    let mut v = lock.into_inner().unwrap_or_else(PoisonError::into_inner);
                    if off != 0 {
                        v.drain(..off);
                    }
                    v.truncate(len);
                    v
                }
                Err(arc) => {
                    arc.read().unwrap_or_else(PoisonError::into_inner)[off..off + len].to_vec()
                }
            },
        }
    }

    /// Copy of the plane's samples.
    pub fn to_vec(&self) -> Vec<T> {
        self.read().to_vec()
    }
}

impl<T: Clone> Clone for Plane<T> {
    /// Deep copy into new storage (the clone does not alias `self`); see [`Plane::alias`].
    fn clone(&self) -> Self {
        Plane::from_vec(self.to_vec())
    }
}

impl<T> From<Vec<T>> for Plane<T> {
    fn from(v: Vec<T>) -> Self {
        Plane::from_vec(v)
    }
}

impl<T> std::fmt::Debug for Plane<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Plane")
            .field("off", &self.off)
            .field("len", &self.len)
            .finish()
    }
}

/// Shared-read guard of a [`Plane`].
pub struct PlaneRead<'a, T> {
    guard: Option<RwLockReadGuard<'a, Vec<T>>>,
    off: usize,
    len: usize,
}

impl<T> Deref for PlaneRead<'_, T> {
    type Target = [T];
    fn deref(&self) -> &[T] {
        match &self.guard {
            Some(g) => &g[self.off..self.off + self.len],
            None => &[],
        }
    }
}

/// Exclusive-write guard of a [`Plane`].
pub struct PlaneWrite<'a, T> {
    guard: Option<RwLockWriteGuard<'a, Vec<T>>>,
    off: usize,
    len: usize,
}

impl<T> Deref for PlaneWrite<'_, T> {
    type Target = [T];
    fn deref(&self) -> &[T] {
        match &self.guard {
            Some(g) => &g[self.off..self.off + self.len],
            None => &[],
        }
    }
}

impl<T> DerefMut for PlaneWrite<'_, T> {
    fn deref_mut(&mut self) -> &mut [T] {
        match &mut self.guard {
            Some(g) => &mut g[self.off..self.off + self.len],
            None => &mut [],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn view_aliases_and_clone_is_deep() {
        let p = Plane::from_vec(vec![0u8; 16]);
        let v = p.view(4).unwrap();
        v.write()[0] = 7;
        assert_eq!(p.read()[4], 7);
        assert!(p.shares_storage_with(&v));
        let c = p.clone();
        c.write()[4] = 9;
        assert_eq!(p.read()[4], 7);
        assert!(!p.shares_storage_with(&c));
        assert_eq!(v.len(), 12);
        assert!(p.view(16).is_none());
        drop(p);
        assert_eq!(v.read()[0], 7); // the view outlives its source
    }
}
