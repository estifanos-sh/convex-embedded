//! An Android package's stored entries as a pack's files: the package is a zip archive, and an
//! asset its build stored uncompressed is a range of it, mapped where it lies
//! (docs/spec/runtime/pack/placing.yaml, Placed).

use std::fs::File;
use std::os::unix::fs::FileExt as _;

use crate::Error;

/// The end of central directory record's signature, fixed size and the comment it may end with.
const END: u32 = 0x0605_4b50;
const END_SIZE: usize = 22;
const COMMENT: usize = 0xffff;

const CENTRAL: u32 = 0x0201_4b50;
const CENTRAL_SIZE: usize = 46;
const LOCAL: u32 = 0x0403_4b50;
const LOCAL_SIZE: usize = 30;

/// The compression method of an entry stored as it is.
const STORED: u16 = 0;

/// The entries of the archive at `path` under the directory `dir`, each by its name in that
/// directory with the range of the archive its bytes occupy.
pub(crate) struct Archive {
    pub(crate) path: String,
    size: u64,
    entries: Vec<(String, u64, u64)>,
}

impl Archive {
    /// # Errors
    /// [`Error::Incomplete`] for an archive that cannot be read, [`Error::Malformed`] for one that is
    /// no zip archive, a zip64 one, or one whose entry under `dir` is compressed.
    pub(crate) fn open(path: &str, dir: &str) -> Result<Self, Error> {
        let file = File::open(path).map_err(|_| Error::Incomplete(path.to_owned()))?;
        let size = file
            .metadata()
            .map_err(|_| Error::Incomplete(path.to_owned()))?
            .len();
        let tail_at = size.saturating_sub((END_SIZE + COMMENT) as u64);
        let tail = read(&file, size, tail_at, size - tail_at, path)?;
        let end = (0..=tail.len().saturating_sub(END_SIZE))
            .rev()
            .find(|&at| u32_at(&tail, at) == Some(END))
            .ok_or_else(|| malformed(path))?;
        let comment = u16_at(&tail, end + 20).ok_or_else(|| malformed(path))?;
        if usize::from(comment) != tail.len() - end - END_SIZE {
            return Err(malformed(path));
        }
        let count = u16_at(&tail, end + 10).ok_or_else(|| malformed(path))?;
        let length = u32_at(&tail, end + 12).ok_or_else(|| malformed(path))?;
        let at = u32_at(&tail, end + 16).ok_or_else(|| malformed(path))?;
        if count == u16::MAX || length == u32::MAX || at == u32::MAX {
            return Err(malformed(path));
        }
        let central = read(&file, size, u64::from(at), u64::from(length), path)?;
        let prefix = format!("{dir}/");
        let mut entries = Vec::new();
        let mut at: usize = 0;
        for _ in 0..count {
            let header = at
                .checked_add(CENTRAL_SIZE)
                .and_then(|end| central.get(at..end))
                .filter(|header| u32_at(header, 0) == Some(CENTRAL))
                .ok_or_else(|| malformed(path))?;
            let field = |offset| u16_at(header, offset).map(usize::from);
            let (method, stored, named, extra, comment) = (
                u16_at(header, 10),
                u32_at(header, 20),
                field(28),
                field(30),
                field(32),
            );
            let (
                Some(method),
                Some(stored),
                Some(named),
                Some(extra),
                Some(comment),
                Some(local_at),
            ) = (method, stored, named, extra, comment, u32_at(header, 42))
            else {
                return Err(malformed(path));
            };
            let name = central
                .get(at + CENTRAL_SIZE..)
                .and_then(|rest| rest.get(..named))
                .ok_or_else(|| malformed(path))?;
            at += CENTRAL_SIZE + named + extra + comment;
            let Some(file_name) = name.strip_prefix(prefix.as_bytes()) else {
                continue;
            };
            let file_name = std::str::from_utf8(file_name).map_err(|_| malformed(path))?;
            if method != STORED {
                return Err(compressed(dir, file_name));
            }
            if stored == u32::MAX || local_at == u32::MAX || u32_at(header, 24) != Some(stored) {
                return Err(malformed(path));
            }
            let local = read(&file, size, u64::from(local_at), LOCAL_SIZE as u64, path)?;
            let (Some(LOCAL), Some(named), Some(extra)) =
                (u32_at(&local, 0), u16_at(&local, 26), u16_at(&local, 28))
            else {
                return Err(malformed(path));
            };
            let data =
                u64::from(local_at) + LOCAL_SIZE as u64 + u64::from(named) + u64::from(extra);
            if data + u64::from(stored) > size {
                return Err(malformed(path));
            }
            entries.push((file_name.to_owned(), data, u64::from(stored)));
        }
        entries.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        Ok(Self {
            path: path.to_owned(),
            size,
            entries,
        })
    }

    /// Where the entry `file` lies in the archive and its length.
    pub(crate) fn find(&self, file: &str) -> Result<(u64, u64), Error> {
        self.entries
            .binary_search_by(|(name, _, _)| name.as_str().cmp(file))
            .ok()
            .and_then(|at| self.entries.get(at))
            .map(|&(_, at, length)| (at, length))
            .ok_or_else(|| Error::Incomplete(file.to_owned()))
    }

    /// The whole of the entry `file`.
    pub(crate) fn read(&self, file: &str) -> Result<Vec<u8>, Error> {
        let (at, length) = self.find(file)?;
        let opened = File::open(&self.path).map_err(|_| Error::Incomplete(file.to_owned()))?;
        read(&opened, self.size, at, length, &self.path)
    }
}

fn read(file: &File, size: u64, at: u64, length: u64, path: &str) -> Result<Vec<u8>, Error> {
    if at.checked_add(length).is_none_or(|end| end > size) {
        return Err(malformed(path));
    }
    let mut bytes = vec![0; usize::try_from(length).map_err(|_| malformed(path))?];
    file.read_exact_at(&mut bytes, at)
        .map_err(|_| malformed(path))?;
    Ok(bytes)
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(*bytes.get(at..)?.first_chunk()?))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(*bytes.get(at..)?.first_chunk()?))
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn malformed(path: &str) -> Error {
    Error::Malformed(format!("the package {path} is no zip archive this reads"))
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn compressed(dir: &str, file: &str) -> Error {
    Error::Malformed(format!(
        "{dir}/{file} is compressed in the package: the build stores a pack's files uncompressed"
    ))
}
