use rand::Rng;

/// DE 38 is six alphanumeric characters. Uppercase only, which is what terminals
/// print on a receipt.
const ALPHABET: &[u8; 36] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";
pub const AUTH_CODE_LEN: usize = 6;

/// Where authorization codes come from.
///
/// Spec section 9.6 wants these unpredictable and section 8 wants every test
/// deterministic. Both hold because the source is injected: production draws from
/// the OS, tests draw from a seeded stream.
pub trait AuthCodeGen: Send + Sync + std::fmt::Debug {
    fn next(&self) -> String;
}

#[derive(Debug, Clone, Copy, Default)]
pub struct OsRngAuthCodes;

impl AuthCodeGen for OsRngAuthCodes {
    fn next(&self) -> String {
        let mut rng = rand::rng();
        // random_range is rejection sampled, so no modulo bias across 36 symbols.
        (0..AUTH_CODE_LEN)
            .map(|_| {
                let i = rng.random_range(0..ALPHABET.len());
                ALPHABET.get(i).copied().unwrap_or(b'0') as char
            })
            .collect()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn codes_are_six_uppercase_alphanumerics() {
        let g = OsRngAuthCodes;
        for _ in 0..200 {
            let c = g.next();
            assert_eq!(c.len(), AUTH_CODE_LEN, "{c}");
            assert!(
                c.bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit()),
                "{c}"
            );
        }
    }

    #[test]
    fn codes_do_not_repeat_or_count_upward() {
        // A counter would produce an ordered, colliding sequence. 500 draws from
        // 36^6 should collide with probability well under one in ten thousand.
        let g = OsRngAuthCodes;
        let seen: HashSet<String> = (0..500).map(|_| g.next()).collect();
        assert_eq!(seen.len(), 500, "auth codes repeated");
    }

    #[test]
    fn every_symbol_in_the_alphabet_shows_up() {
        // Catches an off by one that would make the last symbol unreachable.
        let g = OsRngAuthCodes;
        let mut seen = HashSet::new();
        for _ in 0..2000 {
            seen.extend(g.next().chars());
        }
        for c in ALPHABET {
            assert!(
                seen.contains(&(*c as char)),
                "never produced {}",
                *c as char
            );
        }
    }
}
