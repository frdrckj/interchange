use thiserror::Error;

/// Every way decoding can fail.
///
/// Decoding is total: a malformed message produces one of these, never a panic
/// and never an unbounded allocation. This is the switch's only untrusted input
/// boundary, so the variants carry enough detail to debug a bad acquirer without
/// echoing the payload back into a log.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CodecError {
    #[error("buffer too short: need {need} bytes, have {have}")]
    Truncated { need: usize, have: usize },

    #[error("MTI must be four ASCII digits")]
    BadMti,

    #[error("bitmap must be {expected} hex characters")]
    BadBitmap { expected: usize },

    #[error("bitmap sets bit 1 but no secondary bitmap follows")]
    MissingSecondaryBitmap,

    #[error("DE {0} is not in the spec")]
    UnknownField(u8),

    #[error("DE {0} is not a valid data element number")]
    BadFieldNumber(u8),

    #[error("DE {de}: length prefix says {declared} but only {remaining} bytes remain")]
    LengthPrefixExceedsBuffer {
        de: u8,
        declared: usize,
        remaining: usize,
    },

    #[error("DE {de}: length prefix is not {digits} ASCII digits")]
    BadLengthPrefix { de: u8, digits: usize },

    #[error("DE {de}: expected digits only")]
    NonNumeric { de: u8 },

    #[error("DE {de}: expected hex only")]
    NonHex { de: u8 },

    #[error("DE {de}: value is {got} long, limit is {max}")]
    FieldTooLong { de: u8, max: usize, got: usize },

    #[error("DE {de}: fixed field needs exactly {want}, got {got}")]
    FixedLengthMismatch { de: u8, want: usize, got: usize },

    #[error("DE {de}: value type does not match the {format} format")]
    WrongValueType { de: u8, format: &'static str },

    #[error("{0} trailing bytes after the last field")]
    TrailingBytes(usize),

    #[error("spec: {0}")]
    Spec(String),

    #[error("DE 90: {0}")]
    OriginalDataElements(&'static str),
}
