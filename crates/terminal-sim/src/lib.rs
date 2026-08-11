//! Traffic generator. Scripted scenarios, including the ones designed to break
//! things, plus the batch clearing file the reconciler reads.

pub mod builder;
pub mod clearing_file;
pub mod client;
pub mod pans;
pub mod paths;
pub mod record;
pub mod scenarios;

pub use client::Terminal;
