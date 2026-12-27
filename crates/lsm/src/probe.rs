//! docs/spec/storage/lsm.yaml, Counted

use std::ops::Range;

use crate::NONCE;
use crate::engine::Visit;

#[derive(Default)]
pub(crate) struct Probe {
    #[cfg(feature = "counters")]
    cache: u64,
    /// docs/spec/storage/segments.md, Admission
    #[cfg(feature = "counters")]
    write: std::cell::Cell<Option<std::num::NonZeroU64>>,
}

pub(crate) struct Phased {
    #[cfg(feature = "counters")]
    _phase: crate::counted::Phase,
}

#[cfg_attr(
    not(feature = "counters"),
    expect(
        unused_variables,
        clippy::unused_self,
        reason = "docs/engineering/shape.yaml, Types"
    )
)]
impl Probe {
    pub(crate) fn of_cache() -> Self {
        Self {
            #[cfg(feature = "counters")]
            cache: crate::counted::SPANS.cache(),
            #[cfg(feature = "counters")]
            write: std::cell::Cell::new(None),
        }
    }

    pub(crate) fn phase(label: &'static str) -> Phased {
        Phased {
            #[cfg(feature = "counters")]
            _phase: crate::counted::Phase::enter(label),
        }
    }

    pub(crate) fn reach(&self, segment: u64, block: usize) {
        #[cfg(feature = "counters")]
        crate::counted::SPANS.reach(self.cache, segment, block as u64);
    }

    pub(crate) fn reach_part(&self, segment: u64, part: usize) {
        #[cfg(feature = "counters")]
        crate::counted::SPANS.reach(self.cache, segment, crate::counted::PARTITION | part as u64);
    }

    pub(crate) fn reach_filter(&self, segment: u64, part: usize) {
        #[cfg(feature = "counters")]
        crate::counted::SPANS.reach(self.cache, segment, crate::counted::FILTER | part as u64);
    }

    pub(crate) fn reach_table(&self, segment: u64) {
        #[cfg(feature = "counters")]
        {
            crate::counted::SPANS.reach(self.cache, segment, crate::counted::TABLE);
            crate::counted::SPANS.reach(self.cache, segment, crate::counted::TABLE + 1);
        }
    }

    /// docs/spec/storage/segments.md, Admission
    pub(crate) fn begun(&self) {
        #[cfg(feature = "counters")]
        self.write
            .set(std::num::NonZeroU64::new(crate::counted::SPANS.write()));
    }

    /// docs/spec/storage/segments.md, Admission
    pub(crate) fn ended(&self) {
        #[cfg(feature = "counters")]
        self.write.set(None);
    }

    /// docs/spec/storage/segments.md, Admission
    pub(crate) fn fetch(
        &self,
        pass: bool,
        stepping: impl FnOnce() -> bool,
        segment: u64,
        blocks: Range<usize>,
    ) {
        #[cfg(feature = "counters")]
        {
            let write = self.write.get().filter(|_| !stepping());
            for block in blocks {
                let unit = (segment, block as u64);
                if pass {
                    crate::counted::SPANS.fetch(self.cache, unit.0, unit.1);
                }
                if let Some(write) = write {
                    crate::counted::SPANS.hold_fetched((self.cache, write.get()), unit);
                }
            }
        }
    }

    /// docs/spec/storage/segments.md, Admission
    pub(crate) fn holding(
        &self,
        stepping: impl FnOnce() -> bool,
        segment: u64,
        block: usize,
        scanned: usize,
    ) {
        #[cfg(feature = "counters")]
        if scanned < crate::counted::SCANNED
            && let Some(write) = self.write.get()
            && !stepping()
        {
            crate::counted::SPANS.hold((self.cache, write.get()), (segment, block as u64));
        }
    }

    pub(crate) fn held(bytes: usize) {
        #[cfg(feature = "counters")]
        crate::counted::HELD.fetch_max(bytes as u64, std::sync::atomic::Ordering::Relaxed);
    }

    pub(crate) fn cold() {
        #[cfg(feature = "counters")]
        crate::counted::COLD.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    pub(crate) fn written(bytes: usize) {
        #[cfg(feature = "counters")]
        crate::counted::WRITTEN.fetch_max(bytes as u64, std::sync::atomic::Ordering::Relaxed);
    }

    pub(crate) fn unpacked(packed: usize, size: usize) {
        #[cfg(feature = "counters")]
        {
            use std::sync::atomic::Ordering::Relaxed;
            let [blocks, from, to] = &crate::counted::UNPACKED;
            blocks.fetch_add(1, Relaxed);
            from.fetch_add(packed as u64, Relaxed);
            to.fetch_add(size as u64, Relaxed);
        }
    }

    pub(crate) fn seal(nonce: &[u8; NONCE]) {
        #[cfg(feature = "counters")]
        crate::counted::AEAD.seal(nonce);
    }

    pub(crate) fn open() {
        #[cfg(feature = "counters")]
        crate::counted::AEAD.open();
    }

    pub(crate) fn read(key: &[u8]) {
        #[cfg(feature = "counters")]
        crate::counted::TOUCHED.touch(crate::counted::Touch::Read, key);
    }

    pub(crate) fn write(key: &[u8]) {
        #[cfg(feature = "counters")]
        crate::counted::TOUCHED.touch(crate::counted::Touch::Write, key);
    }

    pub(crate) fn scan<T>(
        from: std::ops::Bound<&[u8]>,
        visit: &mut Visit<'_>,
        scan: impl FnOnce(&mut Visit<'_>) -> T,
    ) -> T {
        #[cfg(feature = "counters")]
        {
            use crate::counted::{TOUCHED, Touch};
            use std::ops::Bound;
            TOUCHED.touch(
                Touch::Scan,
                match from {
                    Bound::Included(key) | Bound::Excluded(key) => key,
                    Bound::Unbounded => &[],
                },
            );
            scan(&mut |key, value| {
                TOUCHED.touch(Touch::Visited, key);
                visit(key, value)
            })
        }
        #[cfg(not(feature = "counters"))]
        scan(visit)
    }
}
