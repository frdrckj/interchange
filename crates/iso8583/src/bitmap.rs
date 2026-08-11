use crate::error::CodecError;

/// Which data elements a message carries.
///
/// DE n is bit n counting from the most significant bit of the primary bitmap,
/// so DE 1 is the top bit of a 128 bit word. DE 1 is not a data element: setting
/// it says a secondary bitmap follows covering DE 65 to 128.
///
/// On the wire we send bitmaps as hex ASCII, 16 characters per 64 bits, rather
/// than raw binary. Real switches do both. Hex is the readable choice and it
/// keeps the whole message printable, which matters more here than the 8 bytes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Bitmap {
    bits: u128,
}

const SECONDARY_FLAG: u128 = 1u128 << 127;
const HEX_PER_BITMAP: usize = 16;

impl Bitmap {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_set(&self, de: u8) -> bool {
        match Self::mask(de) {
            Some(m) => self.bits & m != 0,
            None => false,
        }
    }

    pub fn set(&mut self, de: u8) -> Result<(), CodecError> {
        let m = Self::mask(de).ok_or(CodecError::BadFieldNumber(de))?;
        self.bits |= m;
        Ok(())
    }

    /// Data elements present, ascending. DE 1 is skipped: it is a flag, not data.
    pub fn iter(&self) -> impl Iterator<Item = u8> + '_ {
        (2u8..=128).filter(move |de| self.is_set(*de))
    }

    pub fn is_empty(&self) -> bool {
        self.bits & !SECONDARY_FLAG == 0
    }

    fn mask(de: u8) -> Option<u128> {
        if de == 0 || de > 128 {
            return None;
        }
        Some(1u128 << (128 - de as u32))
    }

    fn needs_secondary(&self) -> bool {
        // Anything above DE 64 lives in the low 64 bits of our word.
        self.bits & u64::MAX as u128 != 0
    }

    /// Hex ASCII, 16 or 32 characters. Bit 1 is recomputed here rather than
    /// trusted, so a caller cannot emit a bitmap that lies about its own shape.
    pub fn to_hex(&self) -> String {
        let secondary = self.needs_secondary();
        let bits = if secondary {
            self.bits | SECONDARY_FLAG
        } else {
            self.bits & !SECONDARY_FLAG
        };
        let hi = (bits >> 64) as u64;
        if secondary {
            let lo = bits as u64;
            format!("{hi:016X}{lo:016X}")
        } else {
            format!("{hi:016X}")
        }
    }

    /// Returns the bitmap and how many bytes it consumed.
    pub fn parse(buf: &[u8]) -> Result<(Self, usize), CodecError> {
        let primary = read_hex64(buf.get(..HEX_PER_BITMAP).ok_or(CodecError::BadBitmap {
            expected: HEX_PER_BITMAP,
        })?)?;

        let mut bits = (primary as u128) << 64;
        let mut consumed = HEX_PER_BITMAP;

        if bits & SECONDARY_FLAG != 0 {
            let start = HEX_PER_BITMAP;
            let end = HEX_PER_BITMAP * 2;
            let raw = buf
                .get(start..end)
                .ok_or(CodecError::MissingSecondaryBitmap)?;
            bits |= read_hex64(raw)? as u128;
            consumed = end;
        }

        Ok((Bitmap { bits }, consumed))
    }
}

fn read_hex64(raw: &[u8]) -> Result<u64, CodecError> {
    let mut out = 0u64;
    for b in raw {
        let nibble = (*b as char).to_digit(16).ok_or(CodecError::BadBitmap {
            expected: HEX_PER_BITMAP,
        })?;
        out = (out << 4) | nibble as u64;
    }
    Ok(out)
}

impl FromIterator<u8> for Bitmap {
    fn from_iter<I: IntoIterator<Item = u8>>(iter: I) -> Self {
        let mut b = Bitmap::new();
        for de in iter {
            let _ = b.set(de);
        }
        b
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn de_2_is_the_second_highest_bit() {
        let mut b = Bitmap::new();
        b.set(2).unwrap();
        // 0100 0000 ... => 0x4000...
        assert_eq!(b.to_hex(), "4000000000000000");
    }

    #[test]
    fn de_64_is_the_last_bit_of_the_primary() {
        let mut b = Bitmap::new();
        b.set(64).unwrap();
        assert_eq!(b.to_hex(), "0000000000000001");
    }

    #[test]
    fn a_field_above_64_forces_a_secondary_bitmap() {
        let mut b = Bitmap::new();
        b.set(90).unwrap();
        let hex = b.to_hex();
        assert_eq!(hex.len(), 32, "should be two bitmaps");
        assert!(hex.starts_with('8'), "bit 1 must be set: {hex}");

        let (parsed, consumed) = Bitmap::parse(hex.as_bytes()).unwrap();
        assert_eq!(consumed, 32);
        assert!(parsed.is_set(90));
        assert_eq!(parsed.iter().collect::<Vec<_>>(), vec![90]);
    }

    #[test]
    fn primary_only_stays_16_characters() {
        let b: Bitmap = [2u8, 3, 4, 11].into_iter().collect();
        assert_eq!(b.to_hex().len(), 16);
        let (parsed, consumed) = Bitmap::parse(b.to_hex().as_bytes()).unwrap();
        assert_eq!(consumed, 16);
        assert_eq!(parsed.iter().collect::<Vec<_>>(), vec![2, 3, 4, 11]);
    }

    #[test]
    fn bit_1_never_shows_up_as_a_data_element() {
        let (b, _) = Bitmap::parse(b"80000000000000000000000000000001").unwrap();
        let des = b.iter().collect::<Vec<_>>();
        assert_eq!(des, vec![128], "DE 1 is the secondary flag, not data");
    }

    #[test]
    fn caller_cannot_forge_the_secondary_flag() {
        // Set DE 1 by hand with nothing above 64. Rendering must drop the flag,
        // otherwise we would advertise a bitmap we do not send.
        let mut b = Bitmap::new();
        b.set(1).unwrap();
        b.set(3).unwrap();
        assert_eq!(b.to_hex(), "2000000000000000");
    }

    #[test]
    fn rejects_bad_input() {
        assert_eq!(
            Bitmap::parse(b"ZZZZZZZZZZZZZZZZ"),
            Err(CodecError::BadBitmap { expected: 16 })
        );
        assert_eq!(
            Bitmap::parse(b"000000000000000"),
            Err(CodecError::BadBitmap { expected: 16 })
        );
        assert_eq!(
            Bitmap::parse(b""),
            Err(CodecError::BadBitmap { expected: 16 })
        );
    }

    #[test]
    fn secondary_flag_set_but_no_secondary_present() {
        assert_eq!(
            Bitmap::parse(b"8000000000000000"),
            Err(CodecError::MissingSecondaryBitmap)
        );
        assert_eq!(
            Bitmap::parse(b"80000000000000000000"),
            Err(CodecError::MissingSecondaryBitmap)
        );
    }

    #[test]
    fn rejects_out_of_range_field_numbers() {
        let mut b = Bitmap::new();
        assert_eq!(b.set(0), Err(CodecError::BadFieldNumber(0)));
        assert_eq!(b.set(129), Err(CodecError::BadFieldNumber(129)));
        assert!(!b.is_set(0));
        assert!(!b.is_set(200));
    }

    #[test]
    fn round_trips_every_single_field() {
        for de in 2u8..=128 {
            let b: Bitmap = [de].into_iter().collect();
            let hex = b.to_hex();
            let (parsed, consumed) = Bitmap::parse(hex.as_bytes()).unwrap();
            assert_eq!(consumed, hex.len(), "DE {de}");
            assert_eq!(parsed.iter().collect::<Vec<_>>(), vec![de], "DE {de}");
        }
    }
}
