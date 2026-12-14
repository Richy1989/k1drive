//! A version of KOneDrive as its builds and releases name it: `X.Y.Z`, `X.Y.Z-dev` or
//! `X.Y.Z-dev.N`, with a `v` before it on a tag ([`BuildVersion`]).
//!
//! **Tested without the rest:**
// test: versions_are_read_and_written_back
// test: the_builds_on_the_way_come_before_the_release

use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuildVersion {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
    /// A build on the way to X.Y.Z, not the release.
    pub development: bool,
    /// Its number; 0 for a plain `-dev`.
    pub development_number: u32,
}

/// A number of at most `digits` digits.
fn number(text: &str, digits: usize) -> Option<u32> {
    (!text.is_empty() && text.len() <= digits && text.bytes().all(|byte| byte.is_ascii_digit())).then(|| text.parse().ok()).flatten()
}

impl BuildVersion {
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.strip_prefix('v').unwrap_or(text);
        let (release, development) = match text.split_once('-') {
            Some((release, rest)) => (release, Some(rest)),
            None => (text, None),
        };
        let mut parts = release.split('.');
        let major = number(parts.next()?, 6)?;
        let minor = number(parts.next()?, 6)?;
        let patch = number(parts.next()?, 6)?;
        if parts.next().is_some() {
            return None;
        }
        let development_number = match development {
            None => 0,
            Some("dev") => 0,
            Some(rest) => number(rest.strip_prefix("dev.")?, 9)?,
        };
        Some(Self { major, minor, patch, development: development.is_some(), development_number })
    }

    /// Within one X.Y.Z: the builds on the way to it, by their number, then the release.
    pub fn is_older_than(&self, other: &Self) -> bool {
        (self.major, self.minor, self.patch, !self.development, self.development_number)
            < (other.major, other.minor, other.patch, !other.development, other.development_number)
    }
}

impl fmt::Display for BuildVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)?;
        if self.development {
            write!(f, "-dev")?;
            if self.development_number > 0 {
                write!(f, ".{}", self.development_number)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
