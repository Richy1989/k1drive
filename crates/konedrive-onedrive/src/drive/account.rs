//! Who the account is (`GET /me`): the name and the address the account page and a sign-in
//! show, asked with the client's own token.

use serde::Deserialize;

use super::{DriveClient, DriveError};

/// Who the token is of: the name Microsoft shows, and the address — the mail, else the
/// sign-in name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Profile {
    pub(crate) display_name: String,
    pub(crate) email: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MeBody {
    #[serde(default)]
    display_name: Option<String>,
    #[serde(default)]
    mail: Option<String>,
    #[serde(default)]
    user_principal_name: Option<String>,
}

impl DriveClient {
    /// Who the client's own tokens are for: a token Graph rejects is renewed once, as for any
    /// request of the drive.
    pub(crate) async fn me(&self) -> Result<Profile, DriveError> {
        let me: MeBody = self.get_json(self.route("me")?).await?;
        Ok(Profile {
            display_name: me.display_name.unwrap_or_default(),
            email: me.mail.filter(|mail| !mail.is_empty()).or(me.user_principal_name).unwrap_or_default(),
        })
    }
}

#[cfg(test)]
mod tests;
