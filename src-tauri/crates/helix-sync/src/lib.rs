//! The HelixNotes WebDAV sync engine, free of any GUI toolkit so the app and a headless CLI can
//! share it. Not a published library: only `sync` is the supported entry point; `types` and
//! `vault` hold the few helpers the engine and the app both need.

#[doc(hidden)]
pub mod types;
#[doc(hidden)]
pub mod vault;

pub mod sync;
