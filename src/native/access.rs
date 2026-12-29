//! What one evaluation leaves out: excluded names and, on request, whatever it cannot read.

use super::TreeError;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::DirEntry;
use std::io;
use std::path::PathBuf;

/// What to do when an entry below the root cannot be read.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ErrorPolicy {
    /// Return the first error and no result.
    #[default]
    Fail,
    /// Report the error and continue. An unreadable directory has no children
    /// and an unreadable attribute is absent, so a query that tests for absence,
    /// such as `//directory[not(*)]`, can select a skipped entry. An entry
    /// deleted after it was listed is treated the same way but not reported.
    Skip,
}

#[derive(Default)]
pub(crate) struct Access {
    on_error: ErrorPolicy,
    exclude: Vec<OsString>,
    // Failed listings and metadata are cached, but encoding errors recur on
    // each request. Keep one of each kind per entry, in path order.
    skipped: RefCell<BTreeMap<(PathBuf, &'static str), TreeError>>,
}

impl Access {
    pub(crate) fn new(on_error: ErrorPolicy, exclude: &[OsString]) -> Self {
        Self {
            on_error,
            exclude: exclude.to_vec(),
            skipped: RefCell::default(),
        }
    }

    pub(super) fn excludes(&self, entry: &DirEntry) -> bool {
        !self.exclude.is_empty() && self.exclude.contains(&entry.file_name())
    }

    pub(crate) fn skips_errors(&self) -> bool {
        self.on_error == ErrorPolicy::Skip
    }

    /// Return the error under the strict policy. Otherwise the caller goes on
    /// without the entry's children or attribute.
    pub(crate) fn absorb(&self, error: TreeError) -> Result<(), TreeError> {
        if !self.skips_errors() {
            return Err(error);
        }
        self.report(error);
        Ok(())
    }

    fn report(&self, error: TreeError) {
        if error.io_error().kind() != io::ErrorKind::NotFound {
            let key = (error.path().to_owned(), error.operation());
            self.skipped.borrow_mut().entry(key).or_insert(error);
        }
    }

    /// An unreadable root leaves nothing to query, so it fails under either policy.
    pub(crate) fn absorb_listing(&self, error: TreeError, is_root: bool) -> Result<(), TreeError> {
        if is_root {
            return Err(error);
        }
        self.absorb(error)
    }

    pub(crate) fn into_skipped(self) -> Vec<TreeError> {
        self.skipped.into_inner().into_values().collect()
    }
}

/// Classification and streaming predicates can fail before read_dir finishes.
/// Dropping an incomplete listing discards its provisional diagnostics too.
pub(crate) struct ListingErrors<'a> {
    access: &'a Access,
    pending: Vec<TreeError>,
}

impl<'a> ListingErrors<'a> {
    pub(super) fn new(access: &'a Access) -> Self {
        Self {
            access,
            pending: Vec::new(),
        }
    }

    pub(crate) fn absorb(&mut self, error: TreeError) -> Result<(), TreeError> {
        if !self.access.skips_errors() {
            return Err(error);
        }
        self.pending.push(error);
        Ok(())
    }

    pub(super) fn commit(self) {
        for error in self.pending {
            self.access.report(error);
        }
    }
}
