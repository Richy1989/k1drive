//! What a folder shared with the account is, in words: the access and the state that
//! `Folder.SharedFolders` sends, as the window's "Shared With You" and `k1drivectl sync state`
//! show them (`docs/design/shared-folders.md` §4).

use crate::{fill, Client, CloudService, Sentence};

/// The words of the access `access` as sent: "Can edit", "Can view"; `None` for `unknown` and
/// for any this build does not know, which say nothing.
pub fn access_text(access: &str) -> Option<&'static str> {
    match access {
        "write" => Some("Can edit"),
        "read" => Some("Can view"),
        _ => None,
    }
}

/// The line `client` shows of the state `state` as sent, the account's service being
/// `service`: what keeps the folder from syncing and what to do. `None` for `syncing`, and for a
/// state this build does not know.
pub fn state_text(state: &str, client: Client, service: CloudService) -> Option<String> {
    let sentence = match state {
        "unreachable" => Sentence::Same("It cannot be read: its owner may have stopped sharing it or deleted it. Ask the owner to share it again."),
        "not-granted" => Sentence::Each {
            desktop: "K1Drive may not reach the files shared with this account yet: Allow Access… on the Account card.",
            command_line: "K1Drive may not reach the files shared with this account yet: allow it with `account consent`.",
        },
        "changes-not-listed" => Sentence::Same("The owner's {service} does not list its changes, so it is not synced: open it on the web."),
        _ => return None,
    };
    sentence.of(client).map(|sentence| fill(sentence, &[("service", service.name())]))
}

/// What `k1drivectl sync state` says of an item in a shared folder of `owner` (empty when not
/// read yet) with the access `access` as sent.
pub fn item_text(owner: &str, access: &str) -> String {
    let whose = match owner {
        "" => "In a folder shared with you".to_owned(),
        owner => format!("In a folder {owner} shared with you"),
    };
    match access {
        "write" => format!("{whose}: you can edit it."),
        "read" => format!("{whose} to view only: nothing in it can be changed."),
        _ => format!("{whose}."),
    }
}

#[cfg(test)]
mod tests;
