//! Proofs that a step of several syncs is durable.
//!
//! The types live here so that no other module can write one down: a step
//! has to pass the proofs its own syncs returned. A proof does not say how
//! many files the step should have synced.

use crate::file::{DirSynced, Landed};
use crate::page_guard::Appended;

/// A page mark no longer names the files that were just synced.
#[derive(Debug)]
pub(crate) struct MarkDropped(());

impl MarkDropped {
    /// `_guard` is the directory sync after the mark was removed or replaced.
    pub(crate) fn dir_synced(_guard: DirSynced) -> Self {
        Self(())
    }

    /// There is no mark on disk to drop.
    pub(crate) fn no_mark() -> Self {
        Self(())
    }
}

/// Every live file a mark clear was given is synced, and the mark no longer
/// names them.
#[derive(Debug)]
pub struct MarkCleared(());

impl MarkCleared {
    pub(crate) fn new(_live: &[Landed], _dropped: MarkDropped) -> Self {
        Self(())
    }
}

/// A Class C group is durable and its mark is gone. The tip seal takes this.
#[derive(Debug)]
pub(crate) struct ClassCSynced(());

impl ClassCSynced {
    /// `_clean` is the flush of each table with no page to image. `_cleared`
    /// covers the rest.
    pub(crate) fn new(_clean: &[Landed], _cleared: MarkCleared) -> Self {
        Self(())
    }

    /// No table had a page to image, so there was no mark.
    pub(crate) fn all_clean(_clean: &[Landed]) -> Self {
        Self(())
    }
}

/// No `.mlt` row a head slot can name is still unsynced.
pub(crate) struct ListRowsSynced(());

impl ListRowsSynced {
    pub(crate) fn new(_rows: Appended) -> Self {
        Self(())
    }

    /// Every row handed out so far went through an earlier commit.
    pub(crate) fn nothing_pending() -> Self {
        Self(())
    }
}

/// Every head word a commit wrote is durable. A slab the old word named may
/// go on the free list.
#[derive(Clone, Copy, Debug)]
pub struct HeadsSynced(());

impl HeadsSynced {
    /// The syncs of each kind of head file. A kind the commit wrote no word
    /// of, or that has no file yet, is empty.
    pub(crate) fn new(_main: &[Landed], _ingest: &[Landed], _sealed: &[Landed]) -> Self {
        Self(())
    }

    /// The write left the head word as it was, and that word is durable.
    pub(crate) fn head_unchanged() -> Self {
        Self(())
    }
}
