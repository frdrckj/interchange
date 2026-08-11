//! The protocol explainer's back end.
//!
//! Everything here is gated on `--demo`. Without the flag the HTTP server does
//! not bind, no events are produced, and `decode_traced` is never called. This
//! mode emits internal state and exposes control endpoints, so it must never
//! run against anything real.

pub mod bus;
pub mod events;
pub mod server;
pub mod wire;

pub use bus::EventBus;
