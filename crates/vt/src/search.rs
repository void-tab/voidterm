//! Search: the terminal's own search over the active area and its scrollback.
//!
//! libghostty-vt owns the matching, so the facade only drives it. A [`Search`] borrows the
//! terminal it was created for and is `!Send` like everything else here: every call that
//! reads the terminal must be serialized with the embedder's own terminal access, which on
//! one thread means "call it from the thread that owns the terminal".
//!
//! The library searches incrementally: [`Search::advance`] does a bounded amount of work per
//! call, so a find bar over a large scrollback stays responsive, while [`Search::run`] is the
//! blocking convenience for one-shot callers.

#![allow(unsafe_code)]

use std::ptr;

use vtsys::{
    GhosttyResult_GHOSTTY_NO_VALUE as NO_VALUE, GhosttyResult_GHOSTTY_OUT_OF_SPACE as OUT_OF_SPACE,
    GhosttySearch, GhosttySearchData,
    GhosttySearchData_GHOSTTY_SEARCH_DATA_MATCHES as DATA_MATCHES,
    GhosttySearchData_GHOSTTY_SEARCH_DATA_SELECTED_INDEX as DATA_SELECTED_INDEX,
    GhosttySearchData_GHOSTTY_SEARCH_DATA_SELECTED_MATCH as DATA_SELECTED_MATCH,
    GhosttySearchData_GHOSTTY_SEARCH_DATA_STATUS as DATA_STATUS,
    GhosttySearchData_GHOSTTY_SEARCH_DATA_TOTAL_MATCHES as DATA_TOTAL,
    GhosttySearchData_GHOSTTY_SEARCH_DATA_VIEWPORT_MATCHES as DATA_VIEWPORT_MATCHES,
    GhosttySearchOption_GHOSTTY_SEARCH_OPT_NEEDLE as OPT_NEEDLE,
    GhosttySearchStatus_GHOSTTY_SEARCH_STATUS_COMPLETE as STATUS_COMPLETE,
    GhosttySearchStatus_GHOSTTY_SEARCH_STATUS_FEED_REQUIRED as STATUS_FEED_REQUIRED,
    GhosttySearchStatus_GHOSTTY_SEARCH_STATUS_RUNNING as STATUS_RUNNING, GhosttySelectionBuffer,
    GhosttyString,
};

use crate::{
    error::{Result, VtError, check},
    handle::Owned,
    selection::{RawSelection, from_raw_selection},
    terminal::Terminal,
    {Selection, Space},
};

/// How far a search has got.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchStatus {
    /// More work is waiting: call [`Search::advance`] again.
    Running,
    /// Caught up with what the terminal held at the last feed; another feed is needed
    /// before the search sees newer output.
    FeedRequired,
    /// Every row the terminal holds has been searched.
    Complete,
}

/// A needle bound to one terminal.
pub struct Search {
    raw: Owned<GhosttySearch>,
    needle: String,
}

impl Search {
    /// A search over `terminal` with no needle. Creating it does not read the terminal.
    pub fn new(terminal: &Terminal) -> Result<Self> {
        let mut raw: GhosttySearch = ptr::null_mut();
        // SAFETY: `raw` is a valid out-pointer, the allocator is NULL for the library's
        // default, and `terminal` is live; the search borrows it and never frees it.
        check(unsafe { vtsys::ghostty_search_new(ptr::null(), &mut raw, terminal.raw()) })?;
        // SAFETY: the constructor succeeded, so `raw` is a live search nothing else owns.
        let raw = unsafe { Owned::new(raw, vtsys::ghostty_search_free) };
        Ok(Self {
            raw,
            needle: String::new(),
        })
    }

    /// The needle this search looks for.
    pub fn needle(&self) -> &str {
        &self.needle
    }

    /// Look for `needle` instead. An empty needle clears the search and returns it to idle.
    ///
    /// Matching is byte-exact except ASCII letters, which compare case-insensitively. A
    /// needle equal to the current one keeps the results already found.
    pub fn set_needle(&mut self, needle: &str) -> Result<()> {
        let value = GhosttyString {
            ptr: needle.as_ptr(),
            len: needle.len(),
        };
        // SAFETY: the handle is live, `OPT_NEEDLE` documents a `GhosttyString` value, and
        // `value` outlives the call; the library copies the bytes.
        check(unsafe {
            vtsys::ghostty_search_set(self.raw.raw(), OPT_NEEDLE, ptr::from_ref(&value).cast())
        })?;
        self.needle.clear();
        self.needle.push_str(needle);
        Ok(())
    }

    /// The status as of the last tick or feed.
    pub fn status(&self) -> Result<SearchStatus> {
        let mut raw = STATUS_COMPLETE;
        // SAFETY: the handle is live, `DATA_STATUS` documents a `GhosttySearchStatus` value,
        // and `raw` is a writable one.
        check(unsafe {
            vtsys::ghostty_search_get(self.raw.raw(), DATA_STATUS, ptr::from_mut(&mut raw).cast())
        })?;
        Ok(match raw {
            STATUS_RUNNING => SearchStatus::Running,
            STATUS_FEED_REQUIRED => SearchStatus::FeedRequired,
            _ => SearchStatus::Complete,
        })
    }

    /// Read the terminal and make at most `ticks` units of progress on what was read.
    ///
    /// A find bar calls this on its own timer: each call does bounded work, so a large
    /// scrollback is searched without stalling the frame.
    pub fn advance(&mut self, ticks: usize) -> Result<SearchStatus> {
        self.feed()?;
        let mut status = self.status()?;
        let mut budget = ticks.max(1);
        while status == SearchStatus::Running && budget > 0 {
            status = self.tick()?;
            budget -= 1;
        }
        Ok(status)
    }

    /// Feed and tick until the search has seen everything the terminal holds.
    pub fn run(&mut self) -> Result<()> {
        // A search that never reports completion would hang the caller; the library bounds
        // its own work per call, so this cap only stops a pathological loop.
        const MAX_ROUNDS: usize = 1 << 20;
        for _ in 0..MAX_ROUNDS {
            self.feed()?;
            let mut status = self.status()?;
            while status == SearchStatus::Running {
                status = self.tick()?;
            }
            if status == SearchStatus::Complete {
                return Ok(());
            }
        }
        Err(VtError::LimitExceeded)
    }

    /// Select the next match, toward older content, wrapping at the oldest. `false` when
    /// there is nothing to select.
    ///
    /// The viewport scrolls to the selected match when it is off screen.
    pub fn select_next(&mut self) -> Result<bool> {
        // SAFETY: the handle is live; the call reads the terminal, which this thread owns.
        let result = unsafe { vtsys::ghostty_search_select_next(self.raw.raw()) };
        self.selected(result)
    }

    /// Select the previous match, toward newer content, wrapping at the newest.
    pub fn select_previous(&mut self) -> Result<bool> {
        // SAFETY: as in `select_next`.
        let result = unsafe { vtsys::ghostty_search_select_prev(self.raw.raw()) };
        self.selected(result)
    }

    /// How many matches the active screen holds so far.
    pub fn total_matches(&self) -> Result<usize> {
        self.get::<usize>(DATA_TOTAL)
            .map(|total| total.unwrap_or(0))
    }

    /// The selected match's index into [`Search::matches`], newest first; `None` when
    /// nothing is selected.
    pub fn selected_index(&self) -> Result<Option<usize>> {
        self.get::<usize>(DATA_SELECTED_INDEX)
    }

    /// The selected match, in screen space, so it survives a scroll.
    pub fn selected_match(&self, terminal: &Terminal) -> Result<Option<Selection>> {
        let mut raw = RawSelection::default();
        // SAFETY: the handle is live, `DATA_SELECTED_MATCH` documents a `GhosttySelection`
        // value, and `raw` is a writable one.
        let result = unsafe {
            vtsys::ghostty_search_get(
                self.raw.raw(),
                DATA_SELECTED_MATCH,
                ptr::from_mut(&mut raw.0).cast(),
            )
        };
        match optional(result, raw)? {
            Some(raw) => Ok(Some(from_raw_selection(terminal, raw, Space::Screen)?)),
            None => Ok(None),
        }
    }

    /// Every match on the active screen, in screen space, newest first.
    pub fn matches(&self, terminal: &Terminal) -> Result<Vec<Selection>> {
        self.selections(DATA_MATCHES)?
            .into_iter()
            .map(|raw| from_raw_selection(terminal, raw, Space::Screen))
            .collect()
    }

    /// The matches on the rows around the viewport, in viewport space, for painting.
    ///
    /// A match the library lists but that lies outside the viewport cannot be converted and
    /// is left out, so a caller can paint what it gets without clipping.
    pub fn viewport_matches(&self, terminal: &Terminal) -> Result<Vec<Selection>> {
        Ok(self
            .selections(DATA_VIEWPORT_MATCHES)?
            .into_iter()
            .filter_map(|raw| from_raw_selection(terminal, raw, Space::Viewport).ok())
            .collect())
    }

    fn feed(&mut self) -> Result<()> {
        // SAFETY: the handle is live; the call reads the terminal, which this thread owns.
        check(unsafe { vtsys::ghostty_search_feed(self.raw.raw()) })
    }

    fn tick(&mut self) -> Result<SearchStatus> {
        let mut raw = STATUS_COMPLETE;
        // SAFETY: the handle is live and `raw` is a writable status.
        check(unsafe { vtsys::ghostty_search_tick(self.raw.raw(), &mut raw) })?;
        Ok(match raw {
            STATUS_RUNNING => SearchStatus::Running,
            STATUS_FEED_REQUIRED => SearchStatus::FeedRequired,
            _ => SearchStatus::Complete,
        })
    }

    fn selected(&self, result: vtsys::GhosttyResult) -> Result<bool> {
        match result {
            NO_VALUE => Ok(false),
            result => {
                check(result)?;
                Ok(true)
            }
        }
    }

    /// Read a scalar field: `Ok(None)` when the library has no value for it.
    fn get<T: Copy + Default>(&self, data: GhosttySearchData) -> Result<Option<T>> {
        let mut value = T::default();
        // SAFETY: the handle is live, `data` documents a value of type `T`, and `value` is a
        // writable `T`.
        let result = unsafe {
            vtsys::ghostty_search_get(self.raw.raw(), data, ptr::from_mut(&mut value).cast())
        };
        match result {
            NO_VALUE => Ok(None),
            result => {
                check(result)?;
                Ok(Some(value))
            }
        }
    }

    /// Read a selection list, asking for the capacity first.
    fn selections(&self, data: GhosttySearchData) -> Result<Vec<RawSelection>> {
        let mut buffer = GhosttySelectionBuffer {
            ptr: ptr::null_mut(),
            cap: 0,
            len: 0,
        };
        // SAFETY: the handle is live, `data` documents a `GhosttySelectionBuffer`, and
        // `buffer` is a writable one; a NULL `ptr` with a zero capacity is the documented
        // way to ask for the required capacity.
        let first = unsafe {
            vtsys::ghostty_search_get(self.raw.raw(), data, ptr::from_mut(&mut buffer).cast())
        };
        match first {
            NO_VALUE => return Ok(Vec::new()),
            OUT_OF_SPACE => {}
            result => {
                check(result)?;
                return Ok(Vec::new());
            }
        }
        let mut storage = vec![RawSelection::default(); buffer.len];
        let mut buffer = GhosttySelectionBuffer {
            ptr: storage.as_mut_ptr().cast(),
            cap: storage.len(),
            len: 0,
        };
        // SAFETY: `storage` holds `cap` selections and outlives the call.
        check(unsafe {
            vtsys::ghostty_search_get(self.raw.raw(), data, ptr::from_mut(&mut buffer).cast())
        })?;
        storage.truncate(buffer.len.min(storage.len()));
        Ok(storage)
    }
}

/// Treat the library's "nothing selected" result as `None`.
fn optional(result: vtsys::GhosttyResult, raw: RawSelection) -> Result<Option<RawSelection>> {
    match result {
        NO_VALUE => Ok(None),
        result => {
            check(result)?;
            Ok(Some(raw))
        }
    }
}
