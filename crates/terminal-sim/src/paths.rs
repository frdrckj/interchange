use anyhow::{anyhow, Result};
use std::path::PathBuf;

/// Find a file under config/, starting at the working directory and walking up.
///
/// The scenarios need the field table and it lives at the repo root, so a
/// relative path only works if you happen to be standing there. Walking up means
/// `terminal-sim` behaves the same from a crate directory, from a test harness,
/// or from the root.
pub fn config(name: &str) -> Result<PathBuf> {
    let mut dir = std::env::current_dir()?;
    loop {
        let candidate = dir.join("config").join(name);
        if candidate.is_file() {
            return Ok(candidate);
        }
        if !dir.pop() {
            return Err(anyhow!(
                "could not find config/{name} in any parent of the working directory"
            ));
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn it_finds_the_field_table_from_the_crate_directory() {
        // Tests run with the crate as the working directory, which is exactly
        // the case a bare relative path gets wrong.
        let p = config("spec-ascii.toml").unwrap();
        assert!(p.is_file(), "{}", p.display());
        assert!(p.ends_with("config/spec-ascii.toml"), "{}", p.display());
    }

    #[test]
    fn a_missing_file_says_so_rather_than_returning_a_bad_path() {
        let err = config("no-such-file.toml").unwrap_err();
        assert!(err.to_string().contains("no-such-file.toml"), "{err}");
    }
}
