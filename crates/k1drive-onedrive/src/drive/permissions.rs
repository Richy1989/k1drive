//! Who may do what with an item (`GET /items/{id}/permissions`): each permission's roles, and
//! the addresses and names of the people it names (`docs/design/shared-folders.md` §1.8, items 4
//! and 5).
//!
//! Graph names a person in four places of a permission, by its kind of share: `grantedToV2` and
//! `grantedTo` for one person, `grantedToIdentitiesV2` and `grantedToIdentities` for a link sent
//! to some; each as a `user` or a `siteUser`. A link anyone may open names nobody.

use serde::Deserialize;
use serde_json::Value;

use super::{DriveClient, DriveError};

/// One permission of an item: its roles (`read`, `write`, `owner`), and the addresses and the
/// names (`displayName`) of the people it names, as Graph spells them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Permission {
    pub roles: Vec<String>,
    pub addresses: Vec<String>,
    pub names: Vec<String>,
}

#[derive(Deserialize)]
struct PermissionsBody {
    #[serde(default)]
    value: Vec<Value>,
}

impl DriveClient {
    /// The permissions of the item `id`, as the signed-in person is shown them.
    pub async fn permissions(&self, id: &str) -> Result<Vec<Permission>, DriveError> {
        let body: PermissionsBody = self.get_json(self.item_url(id, Some("permissions"))?).await?;
        Ok(body.value.iter().map(permission_of).collect())
    }
}

/// The roles, addresses and names one entry of the answer gives.
fn permission_of(entry: &Value) -> Permission {
    let roles = entry.get("roles").and_then(Value::as_array).map(|roles| roles.iter().filter_map(Value::as_str).map(str::to_owned).collect()).unwrap_or_default();
    Permission { roles, addresses: list_named(entry, "email"), names: list_named(entry, "displayName") }
}

/// The field `field` of every person `entry` names, in every place Graph names one, each once.
fn list_named(entry: &Value, field: &str) -> Vec<String> {
    let identity = |set: &Value| ["user", "siteUser"].into_iter().filter_map(|kind| set.get(kind)?.get(field)?.as_str()).map(str::to_owned).collect::<Vec<_>>();
    let mut named = Vec::new();
    for one in ["grantedToV2", "grantedTo"] {
        named.extend(entry.get(one).map(identity).unwrap_or_default());
    }
    for some in ["grantedToIdentitiesV2", "grantedToIdentities"] {
        named.extend(entry.get(some).and_then(Value::as_array).into_iter().flatten().flat_map(identity));
    }
    named.retain(|one| !one.is_empty());
    named.sort_unstable();
    named.dedup();
    named
}

#[cfg(test)]
mod tests;
