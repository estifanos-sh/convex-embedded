//! docs/spec/runtime/pack/dat.yaml, Container, Leased

use std::cmp::Ordering;
use std::sync::Arc;

use crate::{Error, Held, Lease, Name, Pack};

/// docs/spec/runtime/pack/dat.yaml, Container
const HEADER: u8 = 32;

/// docs/spec/runtime/pack/dat.yaml, Leased
pub trait Source {
    /// docs/spec/runtime/pack/dat.yaml, Leased
    fn size(&self) -> Result<u64, Error>;

    /// docs/spec/runtime/pack/dat.yaml, Leased
    fn lease(&self, at: u64, length: usize) -> Result<Lease, Error>;
}

/// docs/spec/runtime/pack/dat.yaml, Container
pub struct Dat<S> {
    source: S,
    /// docs/spec/runtime/pack/dat.yaml, Container
    section: String,
    /// docs/spec/runtime/pack/dat.yaml, Container
    package: Vec<u8>,
    /// docs/spec/runtime/pack/dat.yaml, Container
    head: Vec<u8>,
    table: usize,
    count: usize,
    size: u64,
}

impl<S: Source> Dat<S> {
    /// docs/spec/runtime/pack/dat.yaml, Container, Checked
    pub fn open(section: &str, source: S) -> Result<Self, Error> {
        let malformed = || Error::Malformed(format!("the {section} data file"));
        let size = source.size()?;
        let word = |bytes: &[u8], at: usize| Self::offset_in(bytes, at).ok_or_else(malformed);
        let size_of = source.lease(0, 2)?;
        let table = usize::from(u16::from_le_bytes(
            size_of.first_chunk::<2>().copied().ok_or_else(malformed)?,
        ));
        let counted = source.lease(table as u64, 12)?;
        let count = word(&counted, 0)?;
        let first = table
            .checked_add(word(&counted, 8)?)
            .ok_or_else(malformed)?;
        let entries = count
            .checked_mul(8)
            .and_then(|length| length.checked_add(table + 4))
            .ok_or_else(malformed)?;
        if count == 0 || first < entries || first as u64 > size {
            return Err(malformed());
        }
        let head = source.lease(0, first)?.to_vec();
        let mut dat = Self {
            source,
            section: section.to_owned(),
            package: Vec::new(),
            head,
            table,
            count,
            size,
        };
        dat.package = dat
            .entries()
            .first()
            .and_then(|&entry| dat.named(entry))
            .and_then(|name| name.split(|&byte| byte == b'/').next())
            .map(<[u8]>::to_vec)
            .ok_or_else(malformed)?;
        Ok(dat)
    }

    fn offset_in(bytes: &[u8], at: usize) -> Option<usize> {
        usize::try_from(u32::from_le_bytes(*bytes.get(at..)?.first_chunk()?)).ok()
    }

    /// docs/spec/runtime/pack/dat.yaml, Checked
    fn entries(&self) -> &[[u8; 8]] {
        let (entries, _) = self
            .head
            .get(self.table + 4..)
            .unwrap_or_default()
            .as_chunks();
        entries.get(..self.count).unwrap_or_default()
    }

    /// docs/spec/runtime/pack/dat.yaml, Checked
    fn named(&self, entry: [u8; 8]) -> Option<&[u8]> {
        let start = self.table.checked_add(Self::offset_in(&entry, 0)?)?;
        let rest = self.head.get(start..)?;
        Some(rest.split(|&byte| byte == 0).next().unwrap_or_default())
    }

    /// docs/spec/runtime/pack/dat.yaml, Checked
    fn data(&self, at: usize) -> Option<u64> {
        if at == self.count {
            return Some(self.size);
        }
        let entry = self.table + 4 + 8 * at + 4;
        Some(
            self.table
                .checked_add(Self::offset_in(&self.head, entry)?)? as u64,
        )
    }

    /// docs/spec/runtime/pack/dat.yaml, Checked
    fn find(&self, wanted: &[u8]) -> Option<usize> {
        let entries = self.entries();
        entries
            .binary_search_by(|&entry| {
                self.named(entry)
                    .map_or(Ordering::Equal, |name| name.cmp(wanted))
            })
            .ok()
            .filter(|&at| entries.get(at).and_then(|&entry| self.named(entry)) == Some(wanted))
    }
}

impl<S: Source> Pack for Dat<S> {
    fn read(&mut self, name: &Name) -> Result<Lease, Error> {
        let rest = name
            .as_str()
            .strip_prefix(self.section.as_str())
            .and_then(|rest| rest.strip_prefix('/'))
            .ok_or_else(|| Error::Incomplete(format!("entry {name}")))?;
        let mut item = self.package.clone();
        item.push(b'/');
        item.extend_from_slice(rest.as_bytes());
        let absent = || Error::Absent(name.clone());
        let at = self.find(&item).ok_or_else(absent)?;
        let start = self.data(at).ok_or_else(absent)?;
        let end = self.data(at + 1).ok_or_else(absent)?;
        let length = end
            .checked_sub(start)
            .and_then(|length| usize::try_from(length).ok())
            .ok_or_else(|| Error::Malformed(name.to_string()))?;
        self.source.lease(start, length)
    }
}

/// docs/spec/runtime/pack/dat.yaml, Mapped
#[cfg(unix)]
pub struct Mapped {
    map: Arc<Map>,
    /// docs/spec/runtime/pack/dat.yaml, Mapped
    skew: usize,
    length: usize,
}

#[cfg(unix)]
struct Map {
    base: *const u8,
    length: usize,
}

// SAFETY: docs/spec/runtime/pack/dat.yaml, Mapped
#[cfg(unix)]
unsafe impl Send for Map {}
// SAFETY: docs/spec/runtime/pack/dat.yaml, Mapped
#[cfg(unix)]
unsafe impl Sync for Map {}

#[cfg(unix)]
impl Drop for Map {
    fn drop(&mut self) {
        // SAFETY: docs/spec/runtime/pack/dat.yaml, Mapped
        unsafe { libc::munmap(self.base.cast_mut().cast(), self.length) };
    }
}

#[cfg(unix)]
struct Range {
    map: Arc<Map>,
    at: usize,
    length: usize,
}

#[cfg(unix)]
impl Held for Range {
    fn bytes(&self) -> &[u8] {
        // SAFETY: docs/spec/runtime/pack/dat.yaml, Mapped
        unsafe { std::slice::from_raw_parts(self.map.base.add(self.at), self.length) }
    }
}

#[cfg(unix)]
impl Mapped {
    /// docs/spec/runtime/pack/dat.yaml, Mapped
    pub fn open(path: &str, offset: u64, length: u64) -> Result<Self, Error> {
        use std::os::fd::AsRawFd;
        let malformed = || Error::Malformed(path.to_owned());
        let file = std::fs::File::open(path).map_err(|_| malformed())?;
        let end = offset.checked_add(length).ok_or_else(malformed)?;
        if length == 0 || file.metadata().map_err(|_| malformed())?.len() < end {
            return Err(malformed());
        }
        // SAFETY: docs/spec/runtime/pack/dat.yaml, Mapped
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
        // SAFETY: docs/spec/runtime/pack/dat.yaml, Mapped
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
            map: Arc::new(Map {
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
            .ok_or_else(|| Error::Malformed("a range past the mapped data file".to_owned()))?;
        Ok(Lease::new(Range {
            map: Arc::clone(&self.map),
            at: self.skew + range,
            length,
        }))
    }
}

/// docs/spec/runtime/pack/dat.yaml, Leased
pub struct Memory(Arc<Image>);

/// docs/spec/runtime/pack/dat.yaml, Leased
struct Image(Vec<u8>);

impl Memory {
    #[must_use]
    pub fn new(bytes: Vec<u8>) -> Self {
        Self(Arc::new(Image(bytes)))
    }
}

struct Span {
    image: Arc<Image>,
    at: usize,
    length: usize,
}

impl Held for Span {
    fn bytes(&self) -> &[u8] {
        self.image
            .0
            .get(self.at..self.at + self.length)
            .unwrap_or_default()
    }
}

impl Source for Memory {
    fn size(&self) -> Result<u64, Error> {
        Ok(self.0.0.len() as u64)
    }

    fn lease(&self, at: u64, length: usize) -> Result<Lease, Error> {
        let at = usize::try_from(at)
            .ok()
            .filter(|at| {
                at.checked_add(length)
                    .is_some_and(|end| end <= self.0.0.len())
            })
            .ok_or_else(|| Error::Malformed("a range past the data file".to_owned()))?;
        Ok(Lease::new(Span {
            image: Arc::clone(&self.0),
            at,
            length,
        }))
    }
}

/// docs/spec/runtime/pack/dat.yaml, Encoded
pub fn encode(section: &str, mut items: Vec<(String, Vec<u8>)>) -> Result<Vec<u8>, Error> {
    let malformed = || Error::Malformed(format!("the {section} data file"));
    items.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    let names: Vec<String> = items
        .iter()
        .map(|(name, _)| format!("{section}/{name}"))
        .collect();
    if names.is_empty() {
        return Err(malformed());
    }
    for (at, name) in names.iter().enumerate() {
        let twice = at > 0 && names[at - 1] >= *name;
        if twice || Name::decode(name).is_none() {
            return Err(Error::Malformed(name.clone()));
        }
    }
    let count = u32::try_from(items.len()).map_err(|_| malformed())?;
    let header = usize::from(HEADER);
    let offset = |at: usize| u32::try_from(at - header).map_err(|_| malformed());
    let mut out = Vec::new();
    out.extend_from_slice(&[HEADER, 0, 0xda, 0x27]);
    // docs/spec/runtime/pack/dat.yaml, Container
    out.extend_from_slice(&[20, 0, 0, 0, 0, 0, 2, 0]);
    out.extend_from_slice(b"CmnD");
    out.extend_from_slice(&[1, 0, 0, 0, 1, 0, 0, 0]);
    out.resize(header, 0);
    out.extend_from_slice(&count.to_le_bytes());
    let mut name_at = header + 4 + 8 * items.len();
    let names_end = name_at + names.iter().map(|name| name.len() + 1).sum::<usize>();
    let mut data_at = names_end;
    for (name, (_, bytes)) in names.iter().zip(&items) {
        out.extend_from_slice(&offset(name_at)?.to_le_bytes());
        out.extend_from_slice(&offset(data_at)?.to_le_bytes());
        name_at += name.len() + 1;
        data_at += bytes.len();
    }
    for name in &names {
        out.extend_from_slice(name.as_bytes());
        out.push(0);
    }
    for (_, bytes) in &items {
        out.extend_from_slice(bytes);
    }
    offset(out.len())?;
    Ok(out)
}
