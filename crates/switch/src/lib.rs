//! The authorization switch.
//!
//! The shape that matters is in handler.rs and, from phase 4, auth.rs: a
//! response is decided and written to the socket before anything touches the
//! chain. See docs/02-latency-budget.md for why.

pub mod auth;
pub mod authcode;
pub mod cache;
pub mod clearing;
pub mod clock;
pub mod config;
pub mod demo;
pub mod exposure;
pub mod frame;
pub mod handler;
pub mod holds;
pub mod policy;
pub mod reversal;
pub mod server;
pub mod settle;
pub mod token;
pub mod watcher;

pub use config::Config;
pub use handler::{AfterResponse, Context, Outcome, ResponseCode};
pub use server::Server;
