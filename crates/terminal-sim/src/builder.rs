use crate::pans::Card;
use anyhow::Result;
use chrono::{DateTime, Datelike, Timelike, Utc};
use iso8583::{FieldValue, Message, Mti};

/// What a terminal knows about the sale it is about to send.
#[derive(Debug, Clone)]
pub struct Sale {
    pub card: Card,
    pub amount_minor: u64,
    pub currency: u16,
    pub mcc: u16,
    /// 00 purchase, 01 cash withdrawal, 20 refund. Spec section 4.3.
    pub processing_code: &'static str,
    /// 051 chip, 071 contactless.
    pub pos_entry: &'static str,
    pub terminal_id: &'static str,
    pub merchant_id: &'static str,
    pub merchant_name: &'static str,
}

impl Default for Sale {
    fn default() -> Self {
        Sale {
            card: Card::Visa,
            amount_minor: 1234,
            currency: 840,
            mcc: 5812,
            processing_code: "000000",
            pos_entry: "051",
            terminal_id: "TERM0001",
            merchant_id: "MERCHANT0000001",
            merchant_name: "CAFE ON MAIN          JAKARTA  ID",
        }
    }
}

/// DE 37. The usual acquirer layout, which lands on exactly twelve characters:
/// last digit of the year, day of year, hour, then the STAN.
pub fn rrn(stan: &str, at: DateTime<Utc>) -> String {
    let n: u32 = stan.parse().unwrap_or(0);
    format!(
        "{:01}{:03}{:02}{:06}",
        at.year() % 10,
        at.ordinal(),
        at.hour(),
        n % 1_000_000
    )
}

pub fn auth_request(sale: &Sale, stan: &str, rrn: &str, at: DateTime<Utc>) -> Result<Message> {
    let mut m = Message::new(Mti::AUTH_REQUEST);
    m.set(2, FieldValue::text(sale.card.pan()))?;
    m.set(3, FieldValue::text(sale.processing_code))?;
    m.set(4, FieldValue::text(format!("{:012}", sale.amount_minor)))?;
    m.set(7, FieldValue::text(de7(at)))?;
    m.set(11, FieldValue::text(stan))?;
    m.set(12, FieldValue::text(de12(at)))?;
    m.set(13, FieldValue::text(de13(at)))?;
    m.set(14, FieldValue::text(sale.card.expiry()))?;
    m.set(18, FieldValue::text(format!("{:04}", sale.mcc)))?;
    m.set(22, FieldValue::text(sale.pos_entry))?;
    m.set(37, FieldValue::text(rrn))?;
    m.set(41, FieldValue::text(sale.terminal_id))?;
    m.set(42, FieldValue::text(sale.merchant_id))?;
    m.set(43, FieldValue::text(sale.merchant_name))?;
    m.set(49, FieldValue::text(format!("{:03}", sale.currency)))?;
    Ok(m)
}

pub fn network_echo(stan: &str, at: DateTime<Utc>) -> Result<Message> {
    let mut m = Message::new(Mti::NETWORK_REQUEST);
    m.set(7, FieldValue::text(de7(at)))?;
    m.set(11, FieldValue::text(stan))?;
    Ok(m)
}

pub fn de7(t: DateTime<Utc>) -> String {
    format!(
        "{:02}{:02}{:02}{:02}{:02}",
        t.month(),
        t.day(),
        t.hour(),
        t.minute(),
        t.second()
    )
}

pub fn de12(t: DateTime<Utc>) -> String {
    format!("{:02}{:02}{:02}", t.hour(), t.minute(), t.second())
}

pub fn de13(t: DateTime<Utc>) -> String {
    format!("{:02}{:02}", t.month(), t.day())
}

/// A 0220 presenting a previously authorized transaction for clearing.
///
/// It carries its own STAN because it is a new message on the link. The RRN is
/// what ties it back to the authorization, which is why that is the key
/// everything downstream matches on.
pub fn presentment(
    sale: &Sale,
    stan: &str,
    rrn: &str,
    amount_minor: u64,
    at: DateTime<Utc>,
) -> Result<Message> {
    let mut m = Message::new(Mti::PRESENTMENT);
    m.set(2, FieldValue::text(sale.card.pan()))?;
    m.set(3, FieldValue::text(sale.processing_code))?;
    m.set(4, FieldValue::text(format!("{amount_minor:012}")))?;
    m.set(7, FieldValue::text(de7(at)))?;
    m.set(11, FieldValue::text(stan))?;
    m.set(18, FieldValue::text(format!("{:04}", sale.mcc)))?;
    m.set(37, FieldValue::text(rrn))?;
    m.set(41, FieldValue::text(sale.terminal_id))?;
    m.set(49, FieldValue::text(format!("{:03}", sale.currency)))?;
    Ok(m)
}

/// The batch line for a presentment, so the online message and the clearing file
/// cannot drift apart.
pub fn clearing_line(
    sale: &Sale,
    stan: &str,
    rrn: &str,
    amount_minor: i64,
    acquirer_id: &str,
    at: DateTime<Utc>,
) -> crate::clearing_file::ClearingLine {
    crate::clearing_file::ClearingLine {
        rrn: rrn.to_string(),
        stan: stan.to_string(),
        acquirer_id: acquirer_id.to_string(),
        mti: "0220".into(),
        amount_minor,
        currency: sale.currency,
        mcc: sale.mcc,
        local_date: de13(at),
        local_time: de12(at),
        terminal_id: sale.terminal_id.to_string(),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
mod tests {
    use super::*;
    use iso8583::Spec;

    fn spec() -> Spec {
        Spec::load(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../config/spec-ascii.toml"
        ))
        .unwrap()
    }

    fn at() -> DateTime<Utc> {
        DateTime::from_timestamp(1786451696, 0).unwrap_or_default()
    }

    #[test]
    fn an_auth_request_encodes_against_the_real_spec() {
        // DE 43 is ans40 and the merchant name is shorter, so what comes back is
        // the padded form. The invariant is that the bytes are stable, not that
        // the struct is unchanged.
        let m = auth_request(&Sale::default(), "000042", "RRN000000042", at()).unwrap();
        let wire = m.encode(&spec()).unwrap();
        let back = iso8583::Message::decode(&wire, &spec()).unwrap();
        assert_eq!(back.encode(&spec()).unwrap(), wire);
        assert_eq!(back.text(43).map(str::trim_end), m.text(43));
    }

    #[test]
    fn the_rrn_is_twelve_characters() {
        assert_eq!(rrn("000042", at()).len(), 12);
        assert_eq!(rrn("1", at()).len(), 12);
    }

    #[test]
    fn amount_is_left_padded_to_twelve_digits() {
        let m = auth_request(&Sale::default(), "000042", "RRN000000042", at()).unwrap();
        assert_eq!(m.text(4), Some("000000001234"));
    }

    #[test]
    fn only_test_cards_ever_reach_de_2() {
        for card in [Card::Visa, Card::Mastercard, Card::Amex] {
            let sale = Sale {
                card,
                ..Sale::default()
            };
            let m = auth_request(&sale, "000001", "RRN000000001", at()).unwrap();
            let pan = m.text(2).unwrap();
            assert!(crate::pans::TEST_PANS.contains(&pan), "{pan}");
        }
    }
}
