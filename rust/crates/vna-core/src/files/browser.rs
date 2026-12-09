//! File browser traversal in the order supplied by FatFs.

use super::{Entry, FileSystem, FsError, Kind, Open, OpenFile};

fn matches(entry: &Entry, kind: Kind) -> bool {
    if entry.directory {
        return false;
    }
    let Some((_, [b'.', a, b, c])) = entry.name().split_last_chunk::<4>() else {
        return false;
    };
    [*a, *b, *c].eq_ignore_ascii_case(kind.extension())
}

/// Returns the number of matching files examined. For a known total the C
/// browser stops at the end of the page. A first pass counts the whole list.
pub fn page(
    fs: &mut dyn FileSystem,
    kind: Kind,
    first: usize,
    capacity: usize,
    count_known: bool,
    receive: &mut dyn FnMut(usize, &Entry),
) -> Result<usize, FsError> {
    fs.mount()?;
    let mut count = 0;
    let end = first.saturating_add(capacity);
    fs.walk_browser_dir(&mut |entry| {
        if matches(entry, kind) {
            if count >= first && count < end {
                receive(count - first, entry);
            }
            count += 1;
        }
        !count_known || count != end
    })?;
    Ok(count)
}

pub fn select(
    fs: &mut dyn FileSystem,
    kind: Kind,
    index: usize,
    selected: &mut Entry,
) -> Result<(), FsError> {
    fs.mount()?;
    let mut left = index;
    let mut found = false;
    fs.walk_browser_dir(&mut |entry| {
        if matches(entry, kind) {
            if left == 0 {
                *selected = *entry;
                found = true;
                return false;
            }
            left -= 1;
        }
        true
    })?;
    if found { Ok(()) } else { Err(FsError::NoFile) }
}

pub fn delete(fs: &mut dyn FileSystem, kind: Kind, index: usize) -> Result<(), FsError> {
    let mut entry = Entry::empty();
    select(fs, kind, index, &mut entry)?;
    fs.unlink(entry.name())
}

/// State transitions after close, when the shared file workspace is safe to release.
pub trait Recovery {
    fn display_domain(&self) -> u8;
    fn capture_is_frozen(&self) -> bool;
    fn restore_calibration(&mut self, display_domain: u8) -> bool;
    fn remeasure(&mut self, preserve_frozen: bool);
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LoadStatus {
    Loaded,
    StaleChecksum,
    Remeasured,
    SlotRestored,
    Uncalibrated,
    Failed(super::Error),
}

impl LoadStatus {
    pub fn message(self) -> Option<&'static [u8]> {
        use super::Error;
        match self {
            Self::Loaded => None,
            Self::StaleChecksum => Some(b"Bad CRC! Loaded"),
            Self::Remeasured => Some(b"Read err: remeasured"),
            Self::SlotRestored => Some(b"Read err: slot restored"),
            Self::Uncalibrated => Some(b"Read err: uncalibrated"),
            Self::Failed(Error::Format) => Some(b"Format err"),
            Self::Failed(Error::TraceUnavailable) => Some(b"Trace unavailable"),
            Self::Failed(_) => Some(b"Read err"),
        }
    }
}

#[derive(Clone, Copy)]
pub struct LoadReport {
    pub status: LoadStatus,
    pub close_failed: bool,
    /// The file loader has finished, but the grid still needs to be reacquired.
    pub trace_unavailable: bool,
}

impl LoadReport {
    pub fn message(&self) -> Option<&'static [u8]> {
        match self.status {
            LoadStatus::Loaded if self.close_failed => Some(b"File loaded"),
            LoadStatus::Loaded if self.trace_unavailable => Some(b"CAL loaded"),
            LoadStatus::Remeasured if self.trace_unavailable => Some(b"Read err"),
            status => status.message(),
        }
    }
}

/// The callback uses the already-open file and returns whether a CAL image
/// had a stale checksum. Reacquisition always runs after closing/detaching.
pub fn load(
    fs: &mut dyn FileSystem,
    kind: Kind,
    index: usize,
    reader: &mut dyn FnMut(&mut dyn OpenFile, &Entry) -> Result<bool, super::Error>,
    recovery: &mut dyn Recovery,
) -> Result<LoadReport, FsError> {
    use super::Error;
    let mut entry = Entry::empty();
    select(fs, kind, index, &mut entry)?;
    let cal = kind == Kind::Cal;
    let mut stale = false;
    let mut display_domain = 0;
    let mut frozen = false;
    let closed = fs.with_file(entry.name(), Open::Read, &mut |file, _| {
        display_domain = recovery.display_domain();
        frozen = !cal && recovery.capture_is_frozen();
        stale = reader(file, &entry)?;
        Ok(())
    })?;
    let close_failed = closed.close.is_err();
    let loaded = closed.io;
    let status = match loaded {
        Ok(()) => {
            if cal {
                recovery.remeasure(false);
            }
            if stale {
                LoadStatus::StaleChecksum
            } else {
                LoadStatus::Loaded
            }
        }
        Err(Error::PartialImport) => {
            let outcome = if cal {
                if recovery.restore_calibration(display_domain) {
                    LoadStatus::SlotRestored
                } else {
                    LoadStatus::Uncalibrated
                }
            } else {
                LoadStatus::Remeasured
            };
            recovery.remeasure(frozen);
            outcome
        }
        Err(error) => LoadStatus::Failed(error),
    };
    Ok(LoadReport {
        status,
        close_failed,
        trace_unavailable: false,
    })
}
