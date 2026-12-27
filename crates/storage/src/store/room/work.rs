#[cfg(feature = "counters")]
pub static WORK: [std::sync::atomic::AtomicU64; 11] =
    [const { std::sync::atomic::AtomicU64::new(0) }; 11];

#[cfg(feature = "counters")]
pub(super) fn count(at: usize, by: usize) {
    if let Some(counter) = WORK.get(at) {
        counter.fetch_add(
            u64::try_from(by).unwrap_or(u64::MAX),
            std::sync::atomic::Ordering::Relaxed,
        );
    }
}

#[cfg(not(feature = "counters"))]
pub(super) const fn count(_: usize, _: usize) {}

pub(super) const TAKEN: usize = 0;
pub(super) const LOOKED: usize = 1;
pub(super) const PLACED: usize = 2;
pub(super) const UNPLACED: usize = 3;
pub(super) const WALKED: usize = 4;
pub(super) const FENCES: usize = 5;
pub(super) const CONVICTED: usize = 6;
pub(super) const SCANNED: usize = 7;
pub(super) const FLOORED: usize = 8;
pub(super) const VISITED: usize = 9;
pub(super) const REPORTED: usize = 10;
