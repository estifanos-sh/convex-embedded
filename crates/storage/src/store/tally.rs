//! docs/spec/runtime/dispatch.yaml, Metered

use value::Limits;

use super::StorageError;

/// docs/spec/runtime/dispatch.yaml, Metered; docs/spec/files/storage.yaml, Counted
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Metric {
    DocumentsRead,
    BytesRead,
    DatabaseQueries,
    DocumentsWritten,
    BytesWritten,
    FunctionsScheduled,
    ScheduledFunctionArgsBytes,
    FilesWritten,
    FileWriteBytes,
    FilesRead,
    FileReadBytes,
}

/// docs/spec/runtime/dispatch.yaml, Metered
pub const COUNT: usize = 11;

pub const METRICS: [Metric; COUNT] = [
    Metric::DocumentsRead,
    Metric::BytesRead,
    Metric::DatabaseQueries,
    Metric::DocumentsWritten,
    Metric::BytesWritten,
    Metric::FunctionsScheduled,
    Metric::ScheduledFunctionArgsBytes,
    Metric::FilesWritten,
    Metric::FileWriteBytes,
    Metric::FilesRead,
    Metric::FileReadBytes,
];

const HELP: &str = ". Consider using smaller limits in your queries, paginating your queries, or using indexed queries with a selective index range expressions.";

/// docs/spec/runtime/dispatch.yaml, Metered
const TABLE: [(&str, usize, &str, &str, &str); COUNT] = [
    (
        "documentsRead",
        Limits::DOCUMENTS_READ,
        "Too many documents read in a single function execution",
        "",
        HELP,
    ),
    (
        "bytesRead",
        Limits::BYTES_READ,
        "Too many bytes read in a single function execution",
        " bytes",
        HELP,
    ),
    (
        "databaseQueries",
        Limits::INDEX_RANGES,
        "Too many reads in a single function execution",
        "",
        HELP,
    ),
    (
        "documentsWritten",
        Limits::DOCUMENTS_WRITTEN,
        "Too many writes in a single function execution",
        "",
        "",
    ),
    (
        "bytesWritten",
        Limits::BYTES_WRITTEN,
        "Too many bytes written in a single function execution",
        "",
        "",
    ),
    (
        "functionsScheduled",
        Limits::FUNCTIONS_SCHEDULED,
        "Too many functions scheduled by this mutation",
        "",
        "",
    ),
    (
        "scheduledFunctionArgsBytes",
        Limits::SCHEDULED_ARGUMENT_BYTES,
        "Too large total size of the arguments of scheduled functions from this mutation",
        " bytes",
        "",
    ),
    (
        "filesWritten",
        Limits::FILES_WRITTEN,
        "Too many files stored by this mutation",
        "",
        "",
    ),
    (
        "fileWriteBytes",
        Limits::FILE_WRITE_BYTES,
        "Too large total size of the files stored by this mutation",
        " bytes",
        "",
    ),
    (
        "filesRead",
        Limits::FILES_READ,
        "Too many files read by this mutation",
        "",
        "",
    ),
    (
        "fileReadBytes",
        Limits::FILE_READ_BYTES,
        "Too large total size of the files read by this mutation",
        " bytes",
        "",
    ),
];

impl Metric {
    #[must_use]
    pub const fn at(self) -> usize {
        self as usize
    }

    #[must_use]
    pub const fn limit(self) -> u64 {
        TABLE[self.at()].1 as u64
    }

    /// docs/spec/runtime/dispatch.yaml, Metered
    #[must_use]
    pub const fn name(self) -> &'static str {
        TABLE[self.at()].0
    }

    /// docs/spec/runtime/dispatch.yaml, Metered
    #[must_use]
    pub fn named(message: &str) -> Option<Self> {
        METRICS
            .into_iter()
            .find(|metric| message.contains(&metric.text(metric.limit())))
    }

    /// docs/spec/runtime/dispatch.yaml, Metered
    #[must_use]
    pub fn text(self, limit: u64) -> String {
        let (_, _, said, unit, help) = TABLE[self.at()];
        let shown = if self == Self::BytesWritten {
            bytes(limit)
        } else {
            limit.to_string()
        };
        format!("{said} (limit: {shown}{unit}){help}")
    }

    /// docs/spec/runtime/dispatch.yaml, Metered
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    #[must_use]
    pub fn refused(self, limit: u64) -> StorageError {
        StorageError::Exceeded(self.text(limit))
    }
}

/// docs/spec/runtime/dispatch.yaml, Metered
fn bytes(count: u64) -> String {
    const UNITS: [(u64, &str); 6] = [
        (1 << 30, "GiB"),
        (1_000_000_000, "GB"),
        (1 << 20, "MiB"),
        (1_000_000, "MB"),
        (1 << 10, "KiB"),
        (1_000, "KB"),
    ];
    let whole = |&(unit, name): &(u64, &str)| {
        (count >= unit && (count * 10).is_multiple_of(unit)).then(|| {
            let tenths = count * 10 / unit % 10;
            if count.is_multiple_of(unit) {
                format!("{} {name}", count / unit)
            } else {
                format!("{}.{tenths} {name}", count / unit)
            }
        })
    };
    let shown = UNITS.iter().filter(|_| count > 0).find_map(whole);
    shown.unwrap_or_else(|| format!("{count} bytes"))
}

/// docs/spec/runtime/dispatch.yaml, Metered
pub type Cost = [u64; COUNT];

/// docs/spec/runtime/limits/transactions.yaml, Query
#[derive(Clone, Copy)]
pub enum Account {
    Handler,
    Page,
}

/// docs/spec/runtime/dispatch.yaml, Metered
pub struct Tally {
    /// docs/spec/runtime/meta.yaml, Nested
    pub used: Cost,
    /// docs/spec/runtime/dispatch.yaml, Foreseen
    pub foreseen: Cost,
    /// docs/spec/runtime/limits/transactions.yaml, Query
    pub paged: Cost,
    pub limits: Cost,
    /// docs/spec/runtime/meta.yaml, Nested
    pub handed: Cost,
}

impl Tally {
    #[must_use]
    pub const fn new(limits: Cost) -> Self {
        Self {
            used: [0; COUNT],
            foreseen: [0; COUNT],
            paged: [0; COUNT],
            limits,
            handed: [u64::MAX; COUNT],
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Metered
    #[inline]
    pub fn add(totals: &mut Cost, cost: &[(Metric, usize)]) {
        for &(metric, added) in cost {
            let total = &mut totals[metric.at()];
            *total = total.saturating_add(added as u64);
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Foreseen
    #[inline]
    pub fn take(totals: &mut Cost, cost: &[(Metric, usize)]) {
        for &(metric, taken) in cost {
            let total = &mut totals[metric.at()];
            *total = total.saturating_sub(taken as u64);
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Metered; docs/spec/runtime/meta.yaml, Nested
    #[inline]
    pub fn charge(&mut self, cost: &[(Metric, usize)]) -> Result<(), StorageError> {
        Self::add(&mut self.used, cost);
        self.check(cost, &self.handed)
    }

    /// docs/spec/runtime/dispatch.yaml, Metered
    #[inline]
    pub fn read(&mut self, account: Account, rows: usize, size: usize) -> Result<(), StorageError> {
        let cost = [(Metric::DocumentsRead, rows), (Metric::BytesRead, size)];
        if let Account::Page = account {
            Self::take(&mut self.paged, &cost);
        }
        self.charge(&cost)
    }

    /// docs/spec/runtime/dispatch.yaml, Metered
    #[inline]
    pub fn check(&self, cost: &[(Metric, usize)], handed: &Cost) -> Result<(), StorageError> {
        for &(metric, _) in cost {
            let (at, used) = (metric.at(), self.used[metric.at()]);
            if used > handed[at] {
                return Err(metric.refused(handed[at]));
            }
            if self.spent(at) > self.limits[at] {
                return Err(metric.refused(self.limits[at]));
            }
        }
        Ok(())
    }

    /// docs/spec/runtime/limits/transactions.yaml, Query
    #[inline]
    #[must_use]
    pub fn spent(&self, at: usize) -> u64 {
        self.used[at]
            .saturating_add(self.foreseen[at])
            .saturating_add(self.paged[at])
    }
}
