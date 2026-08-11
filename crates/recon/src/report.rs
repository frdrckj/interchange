use crate::breaks::{Break, BreakCode};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// What reconciliation found, in a form somebody can act on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    pub matched: usize,
    pub breaks: Vec<Break>,
}

impl Report {
    pub fn new(matched: usize, breaks: Vec<Break>) -> Self {
        Report { matched, breaks }
    }

    pub fn clean(&self) -> bool {
        self.breaks.is_empty()
    }

    pub fn counts(&self) -> BTreeMap<BreakCode, usize> {
        let mut m = BTreeMap::new();
        for b in &self.breaks {
            *m.entry(b.code).or_insert(0) += 1;
        }
        m
    }

    pub fn has(&self, code: BreakCode) -> bool {
        self.breaks.iter().any(|b| b.code == code)
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_else(|e| format!("{{\"error\":\"{e}\"}}"))
    }

    /// Plain text, because the first reader of a break report is usually a
    /// person at the end of a day who wants to know what to chase.
    pub fn to_text(&self) -> String {
        let mut s = String::new();
        s.push_str("interchange reconciliation\n");
        s.push_str(&format!(
            "{} transactions matched across three views\n",
            self.matched
        ));

        if self.clean() {
            s.push_str("\nno breaks\n");
            return s;
        }

        let counts = self.counts();
        s.push_str(&format!("{} breaks\n\n", self.breaks.len()));
        for (code, n) in &counts {
            s.push_str(&format!("  {code}  {n:>4}  {}\n", code.meaning()));
        }
        s.push('\n');

        for b in &self.breaks {
            s.push_str(&format!("{}  {}\n        {}\n", b.code, b.key, b.detail));
        }
        s
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
mod tests {
    use super::*;

    fn brk(code: BreakCode, key: &str) -> Break {
        Break {
            code,
            key: key.into(),
            detail: "something".into(),
            amount_minor: 1234,
            currency: 840,
        }
    }

    #[test]
    fn a_clean_report_says_so_plainly() {
        let r = Report::new(12, vec![]);
        assert!(r.clean());
        assert!(r.to_text().contains("no breaks"), "{}", r.to_text());
        assert!(r.to_text().contains("12 transactions matched"));
    }

    #[test]
    fn the_text_report_explains_each_code_rather_than_only_naming_it() {
        let r = Report::new(3, vec![brk(BreakCode::B08, "RRN1")]);
        let t = r.to_text();
        assert!(t.contains("B08"), "{t}");
        assert!(t.contains("never backed onchain"), "{t}");
        assert!(t.contains("RRN1"), "{t}");
    }

    #[test]
    fn counts_group_by_code() {
        let r = Report::new(
            5,
            vec![
                brk(BreakCode::B03, "a"),
                brk(BreakCode::B03, "b"),
                brk(BreakCode::B06, "c"),
            ],
        );
        let c = r.counts();
        assert_eq!(c.get(&BreakCode::B03), Some(&2));
        assert_eq!(c.get(&BreakCode::B06), Some(&1));
        assert!(r.has(BreakCode::B03));
        assert!(!r.has(BreakCode::B01));
    }

    #[test]
    fn the_json_report_round_trips() {
        let r = Report::new(2, vec![brk(BreakCode::B01, "RRN9")]);
        let back: Report = serde_json::from_str(&r.to_json()).unwrap();
        assert_eq!(back, r);
    }

    #[test]
    fn every_code_has_a_meaning_worth_reading() {
        for c in BreakCode::ALL {
            let m = c.meaning();
            assert!(m.len() > 15, "{c} has no useful explanation: {m}");
            assert!(!m.contains("mismatch"), "{c}: say what actually happened");
        }
    }
}
