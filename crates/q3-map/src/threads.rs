//! Replacement for `common/threads.c`: a worker pool handing out work
//! indices from a shared counter (`GetThreadWork`), with the optional
//! `0...1...2...` pacifier.
//!
//! The C pool is Win32-only (other builds run single-threaded); this one
//! uses `std::thread::scope`. Work items are dispatched in increasing order
//! but finish in any order, as in C.

use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

/// `MAX_THREADS`.
pub const MAX_THREADS: usize = 64;

/// The thread count (`numthreads`, the tools' `-threads N`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Threads {
    numthreads: usize,
}

impl Default for Threads {
    /// `ThreadSetDefault`: one thread per available CPU.
    fn default() -> Self {
        let n = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1);
        Threads {
            numthreads: n.clamp(1, MAX_THREADS),
        }
    }
}

/// `oldf`/`dispatch` state behind `ThreadLock`.
struct Dispatch {
    dispatch: usize,
    oldf: i64,
}

impl Threads {
    /// `numthreads = n` (clamped to `1..=MAX_THREADS`).
    pub fn new(n: usize) -> Self {
        Threads {
            numthreads: n.clamp(1, MAX_THREADS),
        }
    }

    /// `-threads N` from a command line value; `0` or less means default.
    pub fn from_arg(n: i32) -> Self {
        if n <= 0 {
            Self::default()
        } else {
            Self::new(n as usize)
        }
    }

    /// `numthreads`.
    pub fn count(&self) -> usize {
        self.numthreads
    }

    /// `ThreadSetDefault`'s message (`qprintf("%i threads\n")`).
    pub fn announce(&self) {
        crate::qprintf!("{} threads\n", self.numthreads);
    }

    /// `RunThreadsOnIndividual`: calls `func(i)` exactly once for each
    /// `i in 0..workcnt`, on `numthreads` workers pulling indices from a
    /// shared counter. With `showpacifier`, prints `f...` each time the
    /// dispatched tenth `f = 10*dispatch/workcnt` changes, and ` (secs)\n`
    /// at the end.
    pub fn run_on_individual<F>(&self, workcnt: usize, showpacifier: bool, func: F)
    where
        F: Fn(usize) + Sync,
    {
        let start = crate::cmdlib::float_time() as i64;
        let state = Mutex::new(Dispatch {
            dispatch: 0,
            oldf: -1,
        });
        // GetThreadWork
        let get_work = || -> Option<usize> {
            let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
            if s.dispatch == workcnt {
                return None;
            }
            let f = (10 * s.dispatch / workcnt) as i64;
            if f != s.oldf {
                s.oldf = f;
                if showpacifier {
                    crate::printf!("{}...", f);
                }
            }
            let r = s.dispatch;
            s.dispatch += 1;
            Some(r)
        };
        let worker = || {
            while let Some(work) = get_work() {
                func(work);
            }
        };
        if self.numthreads == 1 || workcnt <= 1 {
            worker();
        } else {
            std::thread::scope(|scope| {
                for _ in 0..self.numthreads.min(workcnt) {
                    scope.spawn(worker);
                }
            });
        }
        let end = crate::cmdlib::float_time() as i64;
        if showpacifier {
            crate::printf!(" ({})\n", end - start);
        }
    }

    /// `RunThreadsOn`: calls `func(threadnum)` once on each of `numthreads`
    /// threads (the C callers pull their own work, e.g. with a shared
    /// [`WorkCounter`]). Single-threaded, it is `func(0)`.
    pub fn run_on<F>(&self, showpacifier: bool, func: F)
    where
        F: Fn(usize) + Sync,
    {
        let start = crate::cmdlib::float_time() as i64;
        if self.numthreads == 1 {
            func(0);
        } else {
            let func = &func;
            std::thread::scope(|scope| {
                for i in 0..self.numthreads {
                    scope.spawn(move || func(i));
                }
            });
        }
        let end = crate::cmdlib::float_time() as i64;
        if showpacifier {
            crate::printf!(" ({})\n", end - start);
        }
    }
}

/// A lock-free work counter for callers that run their own loops inside
/// [`Threads::run_on`] (the `GetThreadWork` pattern without the pacifier).
#[derive(Debug, Default)]
pub struct WorkCounter {
    next: AtomicUsize,
    count: usize,
}

impl WorkCounter {
    pub fn new(count: usize) -> Self {
        WorkCounter {
            next: AtomicUsize::new(0),
            count,
        }
    }

    /// The next index, or `None` when all `count` have been handed out.
    pub fn next(&self) -> Option<usize> {
        let i = self.next.fetch_add(1, Ordering::Relaxed);
        (i < self.count).then_some(i)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU32;

    #[test]
    fn every_index_once() {
        for threads in [1, 3, 8] {
            for workcnt in [0usize, 1, 7, 1000] {
                let hits: Vec<AtomicU32> = (0..workcnt).map(|_| AtomicU32::new(0)).collect();
                Threads::new(threads).run_on_individual(workcnt, false, |i| {
                    hits[i].fetch_add(1, Ordering::Relaxed);
                });
                assert!(hits.iter().all(|h| h.load(Ordering::Relaxed) == 1));
            }
        }
    }

    #[test]
    fn run_on_and_counter() {
        let t = Threads::new(4);
        let counter = WorkCounter::new(500);
        let total = AtomicUsize::new(0);
        let seen = AtomicU32::new(0);
        t.run_on(false, |_thread| {
            seen.fetch_add(1, Ordering::Relaxed);
            while let Some(i) = counter.next() {
                total.fetch_add(i, Ordering::Relaxed);
            }
        });
        assert_eq!(seen.load(Ordering::Relaxed), 4);
        assert_eq!(total.load(Ordering::Relaxed), 499 * 500 / 2);
        assert!(Threads::default().count() >= 1);
        assert_eq!(Threads::from_arg(0), Threads::default());
    }
}
