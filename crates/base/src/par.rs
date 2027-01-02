//! Data-parallel loops over std threads. Work is handed out by an atomic
//! counter; callers must not let results depend on which thread ran an item.
//!
//! Loops may be started inside of others. Those that work on an outer one share
//! the threads that there are, so a few large jobs are split further and many
//! small ones are not.

use std::cell::Cell;
use std::sync::atomic::{AtomicIsize, AtomicUsize, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::thread::Scope;

static LIMIT: AtomicUsize = AtomicUsize::new(0);
/// Hardware threads. To ask the system takes longer than some loops do.
static THERE: OnceLock<usize> = OnceLock::new();

thread_local! {
    /// How many threads this one may work with, if it is one of several that
    /// work on a loop.
    static SHARE: Cell<Option<usize>> = const { Cell::new(None) };
}

/// Cap the number of worker threads (0 = one per hardware thread).
pub fn set_threads(n: usize) {
    LIMIT.store(n, Relaxed);
}

/// How many threads a loop that starts here will have.
pub fn threads() -> usize {
    SHARE.get().unwrap_or_else(|| match LIMIT.load(Relaxed) {
        0 => *THERE.get_or_init(|| std::thread::available_parallelism().map_or(1, |n| n.get())),
        n => n,
    })
}

/// Run `f` with so many threads for the loops in it.
fn sharing<T>(threads: usize, f: impl FnOnce() -> T) -> T {
    struct Back(Option<usize>);
    impl Drop for Back {
        fn drop(&mut self) {
            SHARE.set(self.0);
        }
    }
    let _back = Back(SHARE.replace(Some(threads)));
    f()
}

/// Those who work on a loop. Starting a thread takes as long as many a short
/// loop, so whoever joins first starts two others if there is something left to
/// do: that way all are soon at work on a long loop, and a short one is over
/// before many have been called.
struct Crew<'a> {
    next: &'a AtomicUsize,
    n: usize,
    /// Threads that may still be started; less than none if somebody asked in
    /// vain.
    spare: AtomicIsize,
    work: &'a (dyn Fn() + Sync),
}

impl Crew<'_> {
    fn join<'s>(&'s self, scope: &'s Scope<'s, '_>) {
        for _ in 0..2 {
            let more = self.next.load(Relaxed) < self.n;
            if more && self.spare.fetch_sub(1, Relaxed) > 0 {
                scope.spawn(|| self.join(scope));
            }
        }
        (self.work)();
    }
}

/// Run `work` on up to `n` worker threads, each drawing item indices from `next`.
#[inline(never)]
fn run(n: usize, work: &(dyn Fn(&AtomicUsize) + Sync)) {
    let all = threads();
    let workers = all.min(n);
    let next = AtomicUsize::new(0);
    if workers <= 1 {
        work(&next);
        return;
    }
    let job = || sharing(all / workers, || work(&next));
    let crew = Crew { next: &next, n, spare: AtomicIsize::new(workers as isize - 1), work: &job };
    std::thread::scope(|scope| crew.join(scope));
}

/// Run `f(state, i)` for every `i < n`. `init` builds one scratch state per thread.
pub fn for_each_init<S>(n: usize, init: impl Fn() -> S + Sync, f: impl Fn(&mut S, usize) + Sync) {
    run(n, &|next| {
        let mut s = init();
        loop {
            let i = next.fetch_add(1, Relaxed);
            if i >= n {
                break;
            }
            f(&mut s, i);
        }
    });
}

#[inline(never)]
fn for_each_dyn(n: usize, f: &(dyn Fn(usize) + Sync)) {
    run(n, &|next| loop {
        let i = next.fetch_add(1, Relaxed);
        if i >= n {
            break;
        }
        f(i);
    });
}

pub fn for_each(n: usize, f: impl Fn(usize) + Sync) {
    for_each_dyn(n, &f);
}

/// Parallel map preserving order.
pub fn map<T: Send>(n: usize, f: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let out: Vec<Mutex<Option<T>>> = (0..n).map(|_| Mutex::new(None)).collect();
    for_each(n, |i| *out[i].lock().unwrap() = Some(f(i)));
    out.into_iter().map(|m| m.into_inner().unwrap().unwrap()).collect()
}

/// The same for an array.
pub fn array<T: Send, const N: usize>(f: impl Fn(usize) -> T + Sync) -> [T; N] {
    let mut all = map(N, f).into_iter();
    std::array::from_fn(|_| all.next().expect("as many as asked for"))
}

/// Parallel map that hands the items over, with their numbers.
pub fn map_into<A: Send, B: Send>(items: Vec<A>, f: impl Fn(usize, A) -> B + Sync) -> Vec<B> {
    let items: Vec<Mutex<Option<A>>> = items.into_iter().map(|a| Mutex::new(Some(a))).collect();
    map(items.len(), |i| f(i, items[i].lock().unwrap().take().expect("each item is taken once")))
}

/// Split `data` into chunks of `size` and process each with its chunk index.
pub fn chunks_mut<T: Send>(data: &mut [T], size: usize, f: impl Fn(usize, &mut [T]) + Sync) {
    let parts: Vec<Mutex<&mut [T]>> = data.chunks_mut(size).map(Mutex::new).collect();
    for_each(parts.len(), |i| f(i, &mut parts[i].lock().unwrap()));
}

/// Run two closures, the second on another thread when one is free. Loops in
/// either have all threads: one may be done long before the other.
pub fn join<A: Send, B: Send>(a: impl FnOnce() -> A + Send, b: impl FnOnce() -> B + Send) -> (A, B) {
    let all = threads();
    if all <= 1 {
        return (a(), b());
    }
    std::thread::scope(|s| {
        let h = s.spawn(move || sharing(all, b));
        let ra = a();
        (ra, h.join().expect("worker panicked"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU32;

    /// Every item gets its turn once, in loops long and short, within others or
    /// not, and no loop has more threads than it may.
    #[test]
    fn everything_is_done_once() {
        for n in [0usize, 1, 2, 7, 100, 5000] {
            let (done, states) = ((0..n).map(|_| AtomicU32::new(0)).collect::<Vec<_>>(), AtomicUsize::new(0));
            for_each_init(n, || states.fetch_add(1, Relaxed), |_, i| {
                for_each(3, |_| {
                    done[i].fetch_add(1, Relaxed);
                });
            });
            assert!(done.iter().all(|d| d.load(Relaxed) == 3), "{n}");
            assert!(states.load(Relaxed) <= threads().min(n).max(1), "{n}");
            assert_eq!(map(n, |i| i * i), (0..n).map(|i| i * i).collect::<Vec<_>>());
        }
    }

    /// Who comes late is still needed: all of them meet in a loop that is long
    /// enough.
    #[test]
    fn all_threads_come_to_a_long_loop() {
        let all = threads();
        let there = AtomicUsize::new(0);
        for_each(all, |_| {
            there.fetch_add(1, Relaxed);
            let since = std::time::Instant::now();
            while there.load(Relaxed) < all && since.elapsed().as_secs() < 20 {
                std::thread::yield_now();
            }
        });
        assert_eq!(there.load(Relaxed), all);
    }
}
