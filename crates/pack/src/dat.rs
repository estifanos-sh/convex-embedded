//! A device's ICU data: one file, the common data file Convex's runtime hands V8 (`icudtl.dat`),
//! whose items are the pack's entries `icu/<name>`. The host installs the file beside the engine
//! and the pack reads from it the range of an item, at the item's first use and never before, so
//! an engine that never touches `Intl` holds none of it.

#[cfg(unix)]
use std::sync::Arc;

#[cfg(unix)]
use crate::Held;
use crate::{Error, Lease, Name, Pack};

/// The installed file's bytes by range: mapped natively, read from the origin-private file system's
/// synchronous access handle in the browser's worker.
pub trait Source {
    /// The file's length.
    fn size(&self) -> Result<u64, Error>;

    /// The `length` bytes at `at`, 16-byte aligned when `at` is a multiple of 16.
    fn lease(&self, at: u64, length: usize) -> Result<Lease, Error>;
}

/// The items of a common data file (`udata.cpp`'s offset-table format, little-endian): a header
/// whose first `u16` is its size, then at that offset the item count, each item's name and data
/// offsets (both from the table), the names, and the items, each running to the next one's offset.
pub struct Dat<S> {
    source: S,
    /// The file up to its first item: the header, the table and the names.
    head: Vec<u8>,
    table: usize,
    count: usize,
    size: u64,
}

impl<S: Source> Dat<S> {
    /// The data file `source` holds, or why it is none.
    pub fn open(source: S) -> Result<Self, Error> {
        let malformed = || Error::Malformed("the ICU data file".to_owned());
        let size = source.size()?;
        let word = |bytes: &[u8], at: usize| Self::offset_in(bytes, at).ok_or_else(malformed);
        let size_of = source.lease(0, 2)?;
        let table = usize::from(u16::from_le_bytes(
            size_of.first_chunk::<2>().copied().ok_or_else(malformed)?,
        ));
        let counted = source.lease(table as u64, 12)?;
        let count = word(&counted, 0)?;
        let first = table + word(&counted, 8)?;
        let entries = count
            .checked_mul(8)
            .and_then(|length| length.checked_add(table + 4))
            .ok_or_else(malformed)?;
        if count == 0 || first < entries || first as u64 > size {
            return Err(malformed());
        }
        let head = source.lease(0, first)?.to_vec();
        Ok(Self {
            source,
            head,
            table,
            count,
            size,
        })
    }

    fn offset_in(bytes: &[u8], at: usize) -> Option<usize> {
        let word = bytes.get(at..at + 4)?;
        usize::try_from(u32::from_le_bytes(word.try_into().ok()?)).ok()
    }

    /// The `at`th item's name.
    fn name(&self, at: usize) -> Option<&[u8]> {
        let entry = self.table + 4 + 8 * at;
        let start = self.table + Self::offset_in(&self.head, entry)?;
        let rest = self.head.get(start..)?;
        Some(rest.split(|&byte| byte == 0).next().unwrap_or_default())
    }

    /// The `at`th item's data offset from the file's start.
    fn data(&self, at: usize) -> Option<u64> {
        if at == self.count {
            return Some(self.size);
        }
        let entry = self.table + 4 + 8 * at + 4;
        Some((self.table + Self::offset_in(&self.head, entry)?) as u64)
    }

    /// The index of the item `wanted` names, by the table's order (`strcmp`'s).
    fn find(&self, wanted: &[u8]) -> Option<usize> {
        let (mut low, mut high) = (0, self.count);
        while low < high {
            let middle = low + (high - low) / 2;
            match self.name(middle)?.cmp(wanted) {
                std::cmp::Ordering::Equal => return Some(middle),
                std::cmp::Ordering::Less => low = middle + 1,
                std::cmp::Ordering::Greater => high = middle,
            }
        }
        None
    }

    /// The package name the items sit under (`icudt77l`).
    fn package(&self) -> Option<&[u8]> {
        self.name(0)?.split(|&byte| byte == b'/').next()
    }
}

impl<S: Source> Pack for Dat<S> {
    fn read(&mut self, name: &Name) -> Result<Lease, Error> {
        let missing = || Error::Missing(name.clone());
        let rest = name.as_str().strip_prefix("icu/").ok_or_else(missing)?;
        let mut item = self.package().ok_or_else(missing)?.to_vec();
        item.push(b'/');
        item.extend_from_slice(rest.as_bytes());
        let at = self.find(&item).ok_or_else(missing)?;
        let start = self.data(at).ok_or_else(missing)?;
        let end = self.data(at + 1).ok_or_else(missing)?;
        let length = end
            .checked_sub(start)
            .and_then(|length| usize::try_from(length).ok())
            .ok_or_else(|| Error::Malformed(name.to_string()))?;
        self.source.lease(start, length)
    }
}

/// A range of a file mapped read-only into memory: a lease is a range of the mapping, which stays
/// mapped until the pack and every lease are dropped. The installed file is immutable: one that
/// shrinks under the mapping is a packaging bug that faults the process.
#[cfg(unix)]
pub struct Mapped {
    map: Arc<Mapping>,
    /// The range's first byte within the mapping, which starts on a page.
    skew: usize,
    length: usize,
}

#[cfg(unix)]
struct Mapping {
    base: *const u8,
    length: usize,
}

// SAFETY: the mapping is read-only and never remapped, so shared references to its bytes are sound
// from any thread.
#[cfg(unix)]
unsafe impl Send for Mapping {}
// SAFETY: as for `Send`.
#[cfg(unix)]
unsafe impl Sync for Mapping {}

#[cfg(unix)]
impl Drop for Mapping {
    fn drop(&mut self) {
        // SAFETY: `base` and `length` are what `mmap` answered, unmapped once.
        unsafe { libc::munmap(self.base.cast_mut().cast(), self.length) };
    }
}

#[cfg(unix)]
struct Range {
    map: Arc<Mapping>,
    at: usize,
    length: usize,
}

#[cfg(unix)]
impl Held for Range {
    fn bytes(&self) -> &[u8] {
        // SAFETY: `lease` checked the range lies inside the mapping, which this holds mapped.
        unsafe { std::slice::from_raw_parts(self.map.base.add(self.at), self.length) }
    }
}

#[cfg(unix)]
impl Mapped {
    /// The `length` bytes at `offset` of the file at `path`, mapped. An Android asset is such a
    /// range of the application's package.
    pub fn open(path: &str, offset: u64, length: u64) -> Result<Self, Error> {
        use std::os::fd::AsRawFd;
        let malformed = || Error::Malformed(path.to_owned());
        let file = std::fs::File::open(path).map_err(|_| malformed())?;
        let end = offset.checked_add(length).ok_or_else(malformed)?;
        if length == 0 || file.metadata().map_err(|_| malformed())?.len() < end {
            return Err(malformed());
        }
        // SAFETY: `sysconf` reads a constant.
        let page = u64::try_from(unsafe { libc::sysconf(libc::_SC_PAGESIZE) })
            .ok()
            .filter(|page| *page > 0)
            .ok_or_else(malformed)?;
        let skew = offset % page;
        let (from, length, mapped) = (
            libc::off_t::try_from(offset - skew).map_err(|_| malformed())?,
            usize::try_from(length).map_err(|_| malformed())?,
            usize::try_from(end - offset + skew).map_err(|_| malformed())?,
        );
        // SAFETY: a read-only private mapping of a file this holds open, whose range the file
        // holds; the answer is checked.
        let base = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                mapped,
                libc::PROT_READ,
                libc::MAP_PRIVATE,
                file.as_raw_fd(),
                from,
            )
        };
        if base == libc::MAP_FAILED {
            return Err(malformed());
        }
        Ok(Self {
            map: Arc::new(Mapping {
                base: base.cast_const().cast(),
                length: mapped,
            }),
            skew: usize::try_from(skew).map_err(|_| malformed())?,
            length,
        })
    }
}

#[cfg(unix)]
impl Source for Mapped {
    fn size(&self) -> Result<u64, Error> {
        Ok(self.length as u64)
    }

    fn lease(&self, at: u64, length: usize) -> Result<Lease, Error> {
        let range = usize::try_from(at)
            .ok()
            .filter(|at| at.checked_add(length).is_some_and(|end| end <= self.length))
            .ok_or_else(|| Error::Malformed("a range past the ICU data file".to_owned()))?;
        Ok(Lease::new(Range {
            map: Arc::clone(&self.map),
            at: self.skew + range,
            length,
        }))
    }
}
