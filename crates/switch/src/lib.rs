//! The authorization switch.
//!
//! The shape that matters is in handler.rs and, from phase 4, auth.rs: a
//! response is decided and written to the socket before anything touches the
//! chain. See docs/02-latency-budget.md for why.

pub mod authcode;
pub mod clock;
pub mod config;
pub mod frame;
pub mod handler;
pub mod server;
pub mod token;

pub use config::Config;
pub use handler::{Context, ResponseCode};
pub use server::Server;
