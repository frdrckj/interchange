use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::Path;

/// One presentment as it appears in the acquirer's batch.
///
/// The spec describes a clearing file without saying what is in it, so this is
/// the definition. Newline delimited JSON, one presentment per line: the
/// reconciler has to parse it, and a fixed width flat file would add a second
/// parser with no teaching value. Amounts stay in the transaction currency's own
/// minor units, exactly as DE 4 carried them, so nothing is converted twice.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClearingLine {
    pub rrn: String,
    pub stan: String,
    pub acquirer_id: String,
    /// The MTI the acquirer presented under, normally 0220.
    pub mti: String,
    pub amount_minor: i64,
    pub currency: u16,
    pub mcc: u16,
    pub local_date: String,
    pub local_time: String,
    pub terminal_id: String,
}

/// Collects presentments and writes the batch.
#[derive(Debug, Default)]
pub struct ClearingFile {
    lines: Vec<ClearingLine>,
}

impl ClearingFile {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, line: ClearingLine) {
        self.lines.push(line);
    }

    pub fn lines(&self) -> &[ClearingLine] {
        &self.lines
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    pub fn write(&self, path: impl AsRef<Path>) -> Result<()> {
        let path = path.as_ref();
        if let Some(dir) = path.parent() {
            if !dir.as_os_str().is_empty() {
                std::fs::create_dir_all(dir)?;
            }
        }
        let mut f = std::fs::File::create(path)?;
        for line in &self.lines {
            writeln!(f, "{}", serde_json::to_string(line)?)?;
        }
        Ok(())
    }

    pub fn read(path: impl AsRef<Path>) -> Result<Vec<ClearingLine>> {
        let raw = std::fs::read_to_string(path)?;
        let mut out = Vec::new();
        for (n, line) in raw.lines().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            out.push(
                serde_json::from_str(line)
                    .map_err(|e| anyhow::anyhow!("clearing file line {}: {e}", n + 1))?,
            );
        }
        Ok(out)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
mod tests {
    use super::*;

    fn line(rrn: &str, amount: i64) -> ClearingLine {
        ClearingLine {
            rrn: rrn.into(),
            stan: "000900".into(),
            acquirer_id: "12345678901".into(),
            mti: "0220".into(),
            amount_minor: amount,
            currency: 840,
            mcc: 5812,
            local_date: "0811".into(),
            local_time: "120000".into(),
            terminal_id: "TERM0001".into(),
        }
    }

    #[test]
    fn a_batch_round_trips_through_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("batch/clearing.ndjson");

        let mut f = ClearingFile::new();
        f.push(line("RRN000000001", 1234));
        f.push(line("RRN000000002", 5678));
        f.write(&path).unwrap();

        let back = ClearingFile::read(&path).unwrap();
        assert_eq!(back, f.lines());
    }

    #[test]
    fn an_empty_batch_writes_an_empty_file_rather_than_failing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("empty.ndjson");
        ClearingFile::new().write(&path).unwrap();
        assert!(ClearingFile::read(&path).unwrap().is_empty());
    }

    #[test]
    fn blank_lines_are_skipped_but_bad_json_is_not_swallowed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mixed.ndjson");
        std::fs::write(&path, "\n{\"nope\":1}\n").unwrap();
        let err = ClearingFile::read(&path).unwrap_err();
        assert!(err.to_string().contains("line 2"), "{err}");
    }

    #[test]
    fn amounts_stay_in_the_transaction_currency() {
        // Converting here and again in the reconciler would be two chances to
        // apply the wrong exponent.
        let l = line("RRN1", 1234);
        let json = serde_json::to_string(&l).unwrap();
        assert!(json.contains("\"amount_minor\":1234"), "{json}");
        assert!(json.contains("\"currency\":840"), "{json}");
    }
}
