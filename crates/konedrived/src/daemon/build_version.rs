//! A version of KOneDrive as its builds and releases name it: `X.Y.Z`, with a `v` before it on a
//! tag ([`BuildVersion`]). Between releases a build is `X.Y.99`, below the next release
//! (docs/releasing.md, "The version").
//!
//! **Tested without the rest:**
// test: versions_are_read_and_written_back
// test: versions_are_ordered_by_their_numbers

use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuildVersion {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

/// A number of at most `digits` digits.
fn number(text: &str, digits: usize) -> Option<u32> {
    (!text.is_empty() && text.len() <= digits && text.bytes().all(|byte| byte.is_ascii_digit())).then(|| text.parse().ok()).flatten()
}

impl BuildVersion {
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.strip_prefix('v').unwrap_or(text);
        let mut parts = text.split('.');
        let major = number(parts.next()?, 6)?;
        let minor = number(parts.next()?, 6)?;
        let patch = number(parts.next()?, 6)?;
        if parts.next().is_some() {
            return None;
        }
        Some(Self { major, minor, patch })
    }

    pub fn is_older_than(&self, other: &Self) -> bool {
        (self.major, self.minor, self.patch) < (other.major, other.minor, other.patch)
    }
}

impl fmt::Display for BuildVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

#[cfg(test)]
mod tests;
