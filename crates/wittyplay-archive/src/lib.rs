// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Reads the archives game collections come in, and unpacks them to play.
//!
//! Archives are treated as hostile. Everything that decodes one runs in a short-lived child
//! process ([`worker`]), because the decoders can be made to ask for enormous amounts of memory by a
//! crafted header, and that may not take the server down. Nothing here ever writes beside the
//! archive.
//!
//! A program that uses this calls [`worker_main`] first thing in `main`: that is how the worker is
//! the same program started again.

mod cache;
mod error;
mod formats;
mod list;
mod names;
mod peek;
mod plan;
mod rar;
mod refs;
mod region;
mod unpack;
mod worker;
mod zipsafe;

#[cfg(test)]
pub(crate) mod testutil;

pub use cache::{
    ABANDON_AFTER, Cache, FAILURE_MEMORY, FREE_RESERVE, Lease, MAX_JOBS, Neighbour, STATE_FAILED, STATE_READING, STATE_READY,
    STATE_UNPACKING, STATE_WAITING, Status, free_bytes,
};
pub use error::{
    ArchiveError, ERR_DAMAGED, ERR_ENCRYPTED, ERR_METHOD, ERR_NO_SPACE, ERR_TOO_BIG, ERR_TOO_MANY, ERR_UNAVAILABLE, ERR_UNSAFE, Error,
    Result,
};
pub use list::{Entry, Listing, MAX_ENTRIES, MAX_RATIO, MAX_UNPACKED, RATIO_FLOOR};
pub use names::{base_name, inside_name, is_archive, is_later_volume, is_volume_of};
pub use peek::PEEK_SIZE;
pub use plan::{Plan, Want, altered, choose, choose_entry, holds_game, score};
pub use region::{
    ASIA, AUSTRALIA, BRAZIL, EUROPE, JAPAN, USA, in_library, rank_region, set_library_orders, set_region_order, valid_region_order,
};
pub use unpack::Written;
pub use worker::{Lister, SCAN_BUDGET, WORKER_ARG, list, set_worker_program, unpack, worker_main};
