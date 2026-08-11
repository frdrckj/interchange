use tokio_util::codec::LengthDelimitedCodec;

/// A two byte big endian header giving the length of the message that follows.
/// The header is not counted in its own value, and it is not part of the ISO
/// 8583 message: the codec never sees it.
pub const HEADER_LEN: usize = 2;

/// A u16 header cannot describe more than this, so anything larger is a client
/// bug rather than a size we should try to accommodate.
pub const MAX_FRAME: usize = u16::MAX as usize;

/// Shared by both ends of every acquirer link.
///
/// tokio-util owns the partial read problem here. A message can arrive split
/// across TCP segments or several messages can arrive in one, and getting that
/// wrong by hand is the classic way to desynchronise a payments link.
pub fn codec() -> LengthDelimitedCodec {
    LengthDelimitedCodec::builder()
        .length_field_offset(0)
        .length_field_type::<u16>()
        .length_adjustment(0)
        .num_skip(HEADER_LEN)
        .max_frame_length(MAX_FRAME)
        .new_codec()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
mod tests {
    use super::*;
    use bytes::BytesMut;
    use tokio_util::codec::{Decoder, Encoder};

    #[test]
    fn header_is_two_bytes_big_endian_and_excludes_itself() {
        let mut c = codec();
        let mut out = BytesMut::new();
        c.encode(bytes::Bytes::from_static(b"0800"), &mut out)
            .unwrap();
        assert_eq!(&out[..], b"\x00\x040800");
    }

    #[test]
    fn round_trips() {
        let mut c = codec();
        let mut wire = BytesMut::new();
        c.encode(bytes::Bytes::from_static(b"0800abc"), &mut wire)
            .unwrap();
        let frame = c.decode(&mut wire).unwrap().unwrap();
        assert_eq!(&frame[..], b"0800abc");
        assert!(wire.is_empty());
    }

    #[test]
    fn a_message_split_across_reads_is_reassembled() {
        let mut c = codec();
        let mut buf = BytesMut::new();

        // Header alone: nothing yet.
        buf.extend_from_slice(b"\x00\x07");
        assert!(c.decode(&mut buf).unwrap().is_none());

        // Half the body: still nothing.
        buf.extend_from_slice(b"0800");
        assert!(c.decode(&mut buf).unwrap().is_none());

        // The rest.
        buf.extend_from_slice(b"abc");
        assert_eq!(&c.decode(&mut buf).unwrap().unwrap()[..], b"0800abc");
    }

    #[test]
    fn two_messages_in_one_read_come_out_separately() {
        let mut c = codec();
        let mut buf = BytesMut::new();
        buf.extend_from_slice(b"\x00\x040800\x00\x040810");
        assert_eq!(&c.decode(&mut buf).unwrap().unwrap()[..], b"0800");
        assert_eq!(&c.decode(&mut buf).unwrap().unwrap()[..], b"0810");
        assert!(c.decode(&mut buf).unwrap().is_none());
    }

    #[test]
    fn a_header_claiming_64k_with_no_body_allocates_nothing_and_waits() {
        // The obvious denial of service: promise a large frame, send nothing.
        // The decoder must not return a frame and must not blow up.
        let mut c = codec();
        let mut buf = BytesMut::new();
        buf.extend_from_slice(b"\xff\xff");
        assert!(c.decode(&mut buf).unwrap().is_none());
        buf.extend_from_slice(b"0800");
        assert!(c.decode(&mut buf).unwrap().is_none());
    }

    #[test]
    fn a_zero_length_frame_is_empty_not_an_error() {
        let mut c = codec();
        let mut buf = BytesMut::new();
        buf.extend_from_slice(b"\x00\x00");
        let f = c.decode(&mut buf).unwrap().unwrap();
        assert!(f.is_empty());
    }
}
