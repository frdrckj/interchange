//! ISO 8583 codec. See docs/01-domain-primer.md.
//!
//! The field table, currency exponents and MCC tolerances all load from TOML
//! under config/. They live in this crate because each one is the meaning of a
//! data element: DE 18 is an MCC, DE 49 is an ISO 4217 code, and both the switch
//! and the reconciler need to read them the same way.

pub mod bitmap;
pub mod currency;
pub mod de90;
pub mod error;
pub mod field;
pub mod mcc;
pub mod message;
pub mod mti;
pub mod packager;
pub mod spec;
pub mod trace;

pub use bitmap::Bitmap;
pub use currency::Currencies;
pub use de90::OriginalDataElements;
pub use error::CodecError;
pub use field::FieldValue;
pub use mcc::MccTable;
pub use message::Message;
pub use mti::Mti;
pub use packager::{AsciiPackager, Packager};
pub use spec::{FieldDef, Format, LengthRule, Spec};
pub use trace::{Segment, SegmentKind, Trace};
