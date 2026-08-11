use crate::spec::{FieldDef, Format, LengthRule};
use serde::{Deserialize, Serialize};

/// What a run of bytes in a message is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SegmentKind {
    LengthHeader,
    Mti,
    PrimaryBitmap,
    SecondaryBitmap,
    Field,
}

impl SegmentKind {
    pub fn as_str(self) -> &'static str {
        match self {
            SegmentKind::LengthHeader => "length_header",
            SegmentKind::Mti => "mti",
            SegmentKind::PrimaryBitmap => "primary_bitmap",
            SegmentKind::SecondaryBitmap => "secondary_bitmap",
            SegmentKind::Field => "field",
        }
    }
}

/// One run of bytes and what it means.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Segment {
    pub kind: SegmentKind,
    pub offset: usize,
    pub length: usize,
    pub de: Option<u8>,
}

/// Where every byte of a message went.
///
/// This exists so the explainer can point at a run of hex and say what it is.
/// It is demo-only: `decode` never builds one, and the authorization path never
/// calls the traced variant.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trace {
    pub segments: Vec<Segment>,
}

impl Trace {
    /// Contiguous, exhaustive, in order, and covering exactly `total` bytes.
    ///
    /// A trace that fails this would let the explainer render bytes with no
    /// explanation, or claim a byte belongs to two fields at once, both of which
    /// are worse than showing nothing.
    pub fn is_exhaustive(&self, total: usize) -> bool {
        let mut at = 0usize;
        for s in &self.segments {
            if s.offset != at {
                return false;
            }
            let Some(end) = s.offset.checked_add(s.length) else {
                return false;
            };
            at = end;
        }
        at == total
    }

    /// Explains why it is not exhaustive, for a test that should say what broke.
    pub fn coverage_error(&self, total: usize) -> Option<String> {
        let mut at = 0usize;
        for (i, s) in self.segments.iter().enumerate() {
            if s.offset < at {
                return Some(format!(
                    "segment {i} ({:?}) overlaps: starts at {} but {at} is already covered",
                    s.kind, s.offset
                ));
            }
            if s.offset > at {
                return Some(format!(
                    "gap of {} bytes before segment {i} ({:?}) at offset {}",
                    s.offset - at,
                    s.kind,
                    s.offset
                ));
            }
            at = s.offset.saturating_add(s.length);
        }
        if at != total {
            return Some(format!("covers {at} bytes of {total}"));
        }
        None
    }

    /// Shift everything right and put the framing header in front.
    ///
    /// The codec never sees the two byte length header, because framing belongs
    /// to the transport. The explainer shows the whole thing as it appeared on
    /// the wire, so the header is added here rather than smuggled into the
    /// decoder.
    pub fn with_length_header(mut self, header_len: usize) -> Self {
        for s in &mut self.segments {
            s.offset = s.offset.saturating_add(header_len);
        }
        self.segments.insert(
            0,
            Segment {
                kind: SegmentKind::LengthHeader,
                offset: 0,
                length: header_len,
                de: None,
            },
        );
        self
    }

    pub fn field(&self, de: u8) -> Option<&Segment> {
        self.segments
            .iter()
            .find(|s| s.kind == SegmentKind::Field && s.de == Some(de))
    }
}

/// How a field's format reads in the explainer, for example `LLVAR n..19`.
pub fn format_label(def: &FieldDef) -> String {
    let ty = match def.format {
        Format::N => "n",
        Format::An => "an",
        Format::Ans => "ans",
        Format::B => "b",
    };
    match def.length {
        LengthRule::Fixed => format!("{ty}{}", def.size),
        LengthRule::LlVar => format!("LLVAR {ty}..{}", def.size),
        LengthRule::LllVar => format!("LLLVAR {ty}..{}", def.size),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
mod tests {
    use super::*;

    fn seg(kind: SegmentKind, offset: usize, length: usize) -> Segment {
        Segment {
            kind,
            offset,
            length,
            de: None,
        }
    }

    #[test]
    fn a_contiguous_trace_is_exhaustive() {
        let t = Trace {
            segments: vec![
                seg(SegmentKind::Mti, 0, 4),
                seg(SegmentKind::PrimaryBitmap, 4, 16),
                seg(SegmentKind::Field, 20, 6),
            ],
        };
        assert!(t.is_exhaustive(26));
        assert_eq!(t.coverage_error(26), None);
    }

    #[test]
    fn a_gap_is_caught_and_named() {
        let t = Trace {
            segments: vec![seg(SegmentKind::Mti, 0, 4), seg(SegmentKind::Field, 6, 4)],
        };
        assert!(!t.is_exhaustive(10));
        let e = t.coverage_error(10).unwrap();
        assert!(e.contains("gap of 2"), "{e}");
    }

    #[test]
    fn an_overlap_is_caught_and_named() {
        let t = Trace {
            segments: vec![seg(SegmentKind::Mti, 0, 4), seg(SegmentKind::Field, 2, 4)],
        };
        assert!(!t.is_exhaustive(6));
        let e = t.coverage_error(6).unwrap();
        assert!(e.contains("overlaps"), "{e}");
    }

    #[test]
    fn stopping_short_of_the_buffer_is_caught() {
        let t = Trace {
            segments: vec![seg(SegmentKind::Mti, 0, 4)],
        };
        let e = t.coverage_error(10).unwrap();
        assert!(e.contains("covers 4 bytes of 10"), "{e}");
    }

    #[test]
    fn the_length_header_shifts_everything_and_stays_exhaustive() {
        let t = Trace {
            segments: vec![
                seg(SegmentKind::Mti, 0, 4),
                seg(SegmentKind::PrimaryBitmap, 4, 16),
            ],
        }
        .with_length_header(2);

        assert_eq!(t.segments[0].kind, SegmentKind::LengthHeader);
        assert_eq!(t.segments[0].offset, 0);
        assert_eq!(t.segments[1].offset, 2, "MTI moved right by the header");
        assert_eq!(t.segments[2].offset, 6);
        assert!(t.is_exhaustive(22));
    }

    #[test]
    fn an_empty_trace_covers_an_empty_buffer_only() {
        let t = Trace::default();
        assert!(t.is_exhaustive(0));
        assert!(!t.is_exhaustive(1));
    }
}
