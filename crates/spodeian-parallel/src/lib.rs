#![deny(missing_docs)]
//! Zero-overhead parallel iteration facade with transparent sequential fallback.
//!
//! **Stability: Stable** — semver-guaranteed since v1.0
//!
//! When compiled with `feature = "parallel"` on native desktop and server targets (`cfg(not(target_arch = "wasm32"))`),
//! this crate re-exports the full [Rayon](https://docs.rs/rayon) data-parallel engine (`rayon::prelude::*`).
//!
//! When compiled for WebAssembly (`cfg(target_arch = "wasm32")`) or when the `parallel` feature is disabled,
//! it seamlessly provides zero-cost inline wrappers over standard `core::iter::*` iterators.
//!
//! This enables writing performance-critical loops ONCE across the entire Spodeian ecosystem without
//! scattering repetitive `#[cfg(target_arch = "wasm32")]` blocks.
//!
//! # Examples
//!
//! ```rust
//! use spodeian_parallel::prelude::*;
//!
//! let data = vec![1, 2, 3, 4, 5];
//! let sum: i32 = data.into_par_iter().map(|x| x * 2).sum();
//! assert_eq!(sum, 30);
//! ```

#![cfg_attr(not(feature = "std"), no_std)]

#[cfg(not(feature = "parallel"))]
extern crate alloc;
#[cfg(not(feature = "parallel"))]
use alloc::vec::Vec;

#[cfg(all(feature = "parallel", not(target_arch = "wasm32")))]
pub use rayon::prelude::*;

/// Splits two closures across the Rayon work-stealing thread pool on native targets, or executes
/// them sequentially on WebAssembly or when `feature = "parallel"` is disabled.
#[cfg(all(feature = "parallel", not(target_arch = "wasm32")))]
#[inline]
pub fn join<A, B, RA, RB>(oper_a: A, oper_b: B) -> (RA, RB)
where
    A: FnOnce() -> RA + Send,
    B: FnOnce() -> RB + Send,
    RA: Send,
    RB: Send,
{
    rayon::join(oper_a, oper_b)
}

/// Executes two closures sequentially on WebAssembly or when `feature = "parallel"` is disabled.
#[cfg(any(not(feature = "parallel"), target_arch = "wasm32"))]
#[inline(always)]
pub fn join<A, B, RA, RB>(oper_a: A, oper_b: B) -> (RA, RB)
where
    A: FnOnce() -> RA + Send,
    B: FnOnce() -> RB + Send,
    RA: Send,
    RB: Send,
{
    (oper_a(), oper_b())
}

/// Returns the active Rayon worker thread count on native targets, or `1` on WebAssembly / sequential builds.
#[allow(clippy::missing_const_for_fn)] // Not const in every cfg.
#[inline]
#[must_use]
pub fn current_num_threads() -> usize {
    #[cfg(all(feature = "parallel", not(target_arch = "wasm32")))]
    {
        rayon::current_num_threads()
    }
    #[cfg(any(not(feature = "parallel"), target_arch = "wasm32"))]
    {
        1
    }
}

/// Returns `true` when multi-threaded Rayon execution is compiled and active for this target.
#[inline]
#[must_use]
pub const fn is_hardware_parallel() -> bool {
    cfg!(all(feature = "parallel", not(target_arch = "wasm32")))
}

/// Returns the recommended Rayon worker thread count, respecting `RAYON_NUM_THREADS`
/// and `LOCAL_CI_SLOTS` on native parallel builds (and `1` on WASM / sequential builds).
#[allow(clippy::missing_const_for_fn)] // Not const in every cfg.
#[must_use]
pub fn recommended_threads() -> usize {
    #[cfg(all(feature = "parallel", not(target_arch = "wasm32")))]
    {
        let cpus = std::thread::available_parallelism().map_or(1, usize::from);
        let slots = std::env::var("LOCAL_CI_SLOTS").ok();
        let rayon_threads = std::env::var("RAYON_NUM_THREADS").ok();
        recommended_threads_from(cpus, slots.as_deref(), rayon_threads.as_deref())
    }
    #[cfg(any(not(feature = "parallel"), target_arch = "wasm32"))]
    {
        1
    }
}

#[cfg(any(test, all(feature = "parallel", not(target_arch = "wasm32"))))]
fn recommended_threads_from(
    cpus: usize,
    slots: Option<&str>,
    rayon_threads: Option<&str>,
) -> usize {
    if let Some(n) = rayon_threads.and_then(|s| s.trim().parse::<usize>().ok())
        && n > 0
    {
        return n;
    }
    if let Some(s) = slots.and_then(|v| v.trim().parse::<usize>().ok())
        && s > 1
    {
        return (cpus / s).max(1);
    }
    cpus.max(1)
}

/// Initializes the global Rayon thread pool using [`recommended_threads`] (if not already
/// initialized) and returns [`current_num_threads`].
#[must_use]
pub fn init_pool_for_env() -> usize {
    #[cfg(all(feature = "parallel", not(target_arch = "wasm32")))]
    {
        let _ = rayon::ThreadPoolBuilder::new()
            .num_threads(recommended_threads())
            .build_global();
    }
    current_num_threads()
}

/// Maps `f` over `items`, using Rayon only when `items.len() >= min_len` on native parallel builds.
#[must_use]
pub fn par_map_min<T, R, F>(items: &[T], min_len: usize, f: F) -> Vec<R>
where
    T: Sync,
    R: Send,
    F: Fn(&T) -> R + Sync + Send,
{
    #[cfg(all(feature = "parallel", not(target_arch = "wasm32")))]
    if items.len() >= min_len {
        use rayon::prelude::*;
        return items.par_iter().map(f).collect();
    }
    #[cfg(any(not(feature = "parallel"), target_arch = "wasm32"))]
    let _ = min_len;
    items.iter().map(f).collect()
}

/// Runs `f` on each item of `items`, using Rayon only when `items.len() >= min_len` on native parallel builds.
pub fn par_for_each_min<T, F>(items: &[T], min_len: usize, f: F)
where
    T: Sync,
    F: Fn(&T) + Sync + Send,
{
    #[cfg(all(feature = "parallel", not(target_arch = "wasm32")))]
    if items.len() >= min_len {
        use rayon::prelude::*;
        items.par_iter().for_each(f);
        return;
    }
    #[cfg(any(not(feature = "parallel"), target_arch = "wasm32"))]
    let _ = min_len;
    items.iter().for_each(f);
}

#[cfg(all(feature = "parallel", not(target_arch = "wasm32")))]
pub mod prelude {
    //! Re-exports Rayon prelude and runtime helpers on native targets with `feature = "parallel"`.
    pub use crate::{
        current_num_threads, init_pool_for_env, is_hardware_parallel, join, par_for_each_min,
        par_map_min, recommended_threads,
    };
    pub use rayon::prelude::*;
}

#[cfg(any(not(feature = "parallel"), target_arch = "wasm32"))]
pub use fallback::*;

#[cfg(any(not(feature = "parallel"), target_arch = "wasm32"))]
pub mod prelude {
    //! Re-exports zero-cost sequential fallback traits and helpers on WASM or when parallel is disabled.
    pub use crate::fallback::*;
    pub use crate::{
        current_num_threads, init_pool_for_env, is_hardware_parallel, join, par_for_each_min,
        par_map_min, recommended_threads,
    };
}

#[cfg(any(not(feature = "parallel"), target_arch = "wasm32"))]
mod fallback {
    /// Trait for converting a collection into a parallel iterator (sequential on WASM).
    pub trait IntoParallelIterator {
        /// Element yielded.
        type Item;
        /// The sequential iterator standing in for a parallel one.
        type Iter: Iterator<Item = Self::Item>;

        /// Converts `self` into an iterator.
        fn into_par_iter(self) -> Self::Iter;
    }

    impl<I: IntoIterator> IntoParallelIterator for I {
        type Item = I::Item;
        type Iter = I::IntoIter;

        #[inline(always)]
        fn into_par_iter(self) -> Self::Iter {
            self.into_iter()
        }
    }

    /// Trait for converting a reference to a collection into a parallel iterator (sequential on WASM).
    pub trait IntoParallelRefIterator<'data> {
        /// Element yielded.
        type Item;
        /// The sequential iterator standing in for a parallel one.
        type Iter: Iterator<Item = Self::Item>;

        /// Creates a borrowed iterator over `self`.
        fn par_iter(&'data self) -> Self::Iter;
    }

    impl<'data, I: ?Sized + 'data> IntoParallelRefIterator<'data> for I
    where
        &'data I: IntoIterator,
    {
        type Item = <&'data I as IntoIterator>::Item;
        type Iter = <&'data I as IntoIterator>::IntoIter;

        #[inline(always)]
        fn par_iter(&'data self) -> Self::Iter {
            self.into_iter()
        }
    }

    /// Trait for converting a mutable reference to a collection into a parallel iterator (sequential on WASM).
    pub trait IntoParallelRefMutIterator<'data> {
        /// Element yielded.
        type Item;
        /// The sequential iterator standing in for a parallel one.
        type Iter: Iterator<Item = Self::Item>;

        /// Creates a mutable borrowed iterator over `self`.
        fn par_iter_mut(&'data mut self) -> Self::Iter;
    }

    impl<'data, I: ?Sized + 'data> IntoParallelRefMutIterator<'data> for I
    where
        &'data mut I: IntoIterator,
    {
        type Item = <&'data mut I as IntoIterator>::Item;
        type Iter = <&'data mut I as IntoIterator>::IntoIter;

        #[inline(always)]
        fn par_iter_mut(&'data mut self) -> Self::Iter {
            self.into_iter()
        }
    }

    /// Parallel slice operations (sequential on WASM).
    pub trait ParallelSlice<T> {
        /// Returns parallel chunks of `chunk_size` elements (sequential on WASM).
        fn par_chunks(&self, chunk_size: usize) -> core::slice::Chunks<'_, T>;

        /// Returns parallel sliding windows of `window_size` elements (sequential on WASM).
        fn par_windows(&self, window_size: usize) -> core::slice::Windows<'_, T>;
    }

    impl<T: Sync> ParallelSlice<T> for [T] {
        #[inline(always)]
        fn par_chunks(&self, chunk_size: usize) -> core::slice::Chunks<'_, T> {
            self.chunks(chunk_size)
        }

        #[inline(always)]
        fn par_windows(&self, window_size: usize) -> core::slice::Windows<'_, T> {
            self.windows(window_size)
        }
    }

    /// Mutable parallel slice operations (sequential on WASM).
    pub trait ParallelSliceMut<T> {
        /// Returns parallel mutable chunks of `chunk_size` elements (sequential on WASM).
        fn par_chunks_mut(&mut self, chunk_size: usize) -> core::slice::ChunksMut<'_, T>;

        /// Sorts the slice in-place (unstable, sequential on WASM).
        fn par_sort_unstable(&mut self)
        where
            T: Ord;

        /// Sorts the slice in-place with a comparator (unstable, sequential on WASM).
        fn par_sort_unstable_by<F>(&mut self, compare: F)
        where
            F: Fn(&T, &T) -> core::cmp::Ordering + Sync;

        /// Sorts the slice in-place with a key extraction function (unstable, sequential on WASM).
        fn par_sort_unstable_by_key<K, F>(&mut self, f: F)
        where
            K: Ord,
            F: Fn(&T) -> K + Sync;

        /// Sorts the slice in-place (stable, sequential on WASM).
        fn par_sort(&mut self)
        where
            T: Ord;

        /// Sorts the slice in-place with a comparator (stable, sequential on WASM).
        fn par_sort_by<F>(&mut self, compare: F)
        where
            F: Fn(&T, &T) -> core::cmp::Ordering + Sync;
    }

    impl<T: Send> ParallelSliceMut<T> for [T] {
        #[inline(always)]
        fn par_chunks_mut(&mut self, chunk_size: usize) -> core::slice::ChunksMut<'_, T> {
            self.chunks_mut(chunk_size)
        }

        #[inline(always)]
        fn par_sort_unstable(&mut self)
        where
            T: Ord,
        {
            self.sort_unstable();
        }

        #[inline(always)]
        fn par_sort_unstable_by<F>(&mut self, compare: F)
        where
            F: Fn(&T, &T) -> core::cmp::Ordering + Sync,
        {
            self.sort_unstable_by(compare);
        }

        #[inline(always)]
        fn par_sort_unstable_by_key<K, F>(&mut self, f: F)
        where
            K: Ord,
            F: Fn(&T) -> K + Sync,
        {
            self.sort_unstable_by_key(f);
        }

        #[inline(always)]
        fn par_sort(&mut self)
        where
            T: Ord,
        {
            self.sort();
        }

        #[inline(always)]
        fn par_sort_by<F>(&mut self, compare: F)
        where
            F: Fn(&T, &T) -> core::cmp::Ordering + Sync,
        {
            self.sort_by(compare);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::prelude::*;

    #[cfg(not(feature = "parallel"))]
    use alloc::{vec, vec::Vec};

    #[test]
    fn test_into_par_iter() {
        let v = vec![1, 2, 3, 4, 5];
        let doubled: Vec<i32> = v.into_par_iter().map(|x| x * 2).collect();
        assert_eq!(doubled, vec![2, 4, 6, 8, 10]);
    }

    #[test]
    fn test_par_iter() {
        let v = vec![10, 20, 30];
        let sum: i32 = v.par_iter().sum();
        assert_eq!(sum, 60);

        let slice: &[i32] = v.as_slice();
        let doubled: Vec<i32> = slice.par_iter().map(|&x| x * 2).collect();
        assert_eq!(doubled, vec![20, 40, 60]);
    }

    #[test]
    fn test_par_iter_mut() {
        let mut v = vec![1, 2, 3];
        v.par_iter_mut().for_each(|x| *x += 10);
        assert_eq!(v, vec![11, 12, 13]);
    }

    #[test]
    fn test_par_chunks() {
        let data = [1.0f32, 2.0, 3.0, 4.0, 5.0, 6.0];
        let sums: Vec<f32> = data.par_chunks(2).map(|chunk| chunk.iter().sum()).collect();
        assert_eq!(sums, vec![3.0, 7.0, 11.0]);
    }

    #[test]
    fn test_par_chunks_mut() {
        let mut data = vec![1.0f32, 2.0, 3.0, 4.0];
        data.par_chunks_mut(2).for_each(|chunk| {
            for val in chunk.iter_mut() {
                *val *= 2.0;
            }
        });
        assert_eq!(data, vec![2.0, 4.0, 6.0, 8.0]);
    }

    #[test]
    fn test_par_sort_unstable() {
        let mut data = vec![5, 1, 4, 2, 3];
        data.par_sort_unstable();
        assert_eq!(data, vec![1, 2, 3, 4, 5]);
    }

    #[test]
    fn test_join_and_thread_introspection() {
        let (a, b) = join(|| 21 * 2, || "spodeian");
        assert_eq!(a, 42);
        assert_eq!(b, "spodeian");
        assert!(current_num_threads() >= 1);
        #[cfg(all(feature = "parallel", not(target_arch = "wasm32")))]
        assert!(is_hardware_parallel());
        #[cfg(any(not(feature = "parallel"), target_arch = "wasm32"))]
        assert!(!is_hardware_parallel());
    }

    #[test]
    fn test_par_sort_is_stable() {
        let mut pairs = vec![(2, 0), (1, 0), (2, 1), (1, 1), (2, 2), (1, 2)];
        pairs.par_sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(pairs, vec![(1, 0), (1, 1), (1, 2), (2, 0), (2, 1), (2, 2)]);

        #[derive(Debug, PartialEq, Eq, Clone)]
        struct Item(u8, u8);
        impl Ord for Item {
            fn cmp(&self, other: &Self) -> core::cmp::Ordering {
                self.0.cmp(&other.0)
            }
        }
        impl PartialOrd for Item {
            fn partial_cmp(&self, other: &Self) -> Option<core::cmp::Ordering> {
                Some(self.cmp(other))
            }
        }
        let mut items = vec![Item(2, 0), Item(1, 0), Item(2, 1), Item(1, 1)];
        items.par_sort();
        assert_eq!(items, vec![Item(1, 0), Item(1, 1), Item(2, 0), Item(2, 1)]);
    }

    #[test]
    fn test_par_map_min_and_for_each_min() {
        let items: Vec<i32> = (0..12).collect();
        let below = par_map_min(&items[..4], 8, |x| x * 2);
        let above = par_map_min(&items, 8, |x| x * 2);
        assert_eq!(below, vec![0, 2, 4, 6]);
        assert_eq!(above, (0..12).map(|x| x * 2).collect::<Vec<_>>());

        let sum = core::sync::atomic::AtomicI32::new(0);
        par_for_each_min(&items[..3], 8, |x| {
            sum.fetch_add(*x, core::sync::atomic::Ordering::Relaxed);
        });
        par_for_each_min(&items, 8, |x| {
            sum.fetch_add(*x, core::sync::atomic::Ordering::Relaxed);
        });
        assert_eq!(sum.load(core::sync::atomic::Ordering::Relaxed), 3 + 66);
    }

    #[test]
    fn test_recommended_threads_from() {
        assert_eq!(crate::recommended_threads_from(16, None, None), 16);
        assert_eq!(crate::recommended_threads_from(16, Some("4"), None), 4);
        assert_eq!(crate::recommended_threads_from(2, Some("4"), None), 1);
        assert_eq!(crate::recommended_threads_from(16, Some("4"), Some("6")), 6);
        assert_eq!(crate::recommended_threads_from(16, Some("bad"), None), 16);
        assert!(init_pool_for_env() >= 1);
    }
}
