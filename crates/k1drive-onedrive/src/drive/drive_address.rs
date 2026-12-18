//! How Graph's client names the drive it asks (`docs/design/account-drives.md` §2.1): the
//! account's own, `me/drive`, or one its token reaches by the drive's id, `drives/{id}`.
//!
//! **State owned:** none; a value the client is made with.
//!
//! **Tested without the rest:** the address of each case under Graph's base, its path and its
//! query, and an id that holds `!` kept one path segment.
// test: each_address_names_its_drive_under_graphs_base

use k1drive_cloud::DriveId;
use url::Url;

/// The drive Graph's client asks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DriveAddress {
    /// The signed-in account's own drive: `me/drive`.
    Own,
    /// A drive the account's token reaches, by its id: `drives/{id}`.
    ById(DriveId),
}

impl DriveAddress {
    /// `base` (Graph's root, ending in `/`), then the drive, then `segments`, each one path
    /// segment whatever it holds, then `query` as it is given (`$select=id`).
    pub(crate) fn url(&self, base: &Url, segments: &[&str], query: Option<&str>) -> Result<Url, String> {
        let mut url = base.clone();
        {
            let mut path = url.path_segments_mut().map_err(|()| "the Graph base URL cannot take a path".to_owned())?;
            path.pop_if_empty();
            match self {
                Self::Own => path.extend(["me", "drive"]),
                Self::ById(id) => path.extend(["drives", id.as_str()]),
            };
            path.extend(segments);
        }
        url.set_query(query);
        Ok(url)
    }
}

#[cfg(test)]
mod tests;
