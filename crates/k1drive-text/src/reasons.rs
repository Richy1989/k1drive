//! Why a change is not uploaded: the sentence of every key of `Reason`.
//!
//! The places of a sentence: `{key}` (the key itself), `{detail}` (what
//! stands behind `<key>: `), `{service}` (the name of the account's service),
//! and `{needs}` and `{free}` (the sizes of `too-big:<needs>:<free>`, as the
//! client writes sizes).
//!
//! The sentences are every service's, naming it by `{service}`; a service
//! whose meaning differs has its own entry of the key ([`own`]).

use k1drive_cloud::CloudService;
use k1drive_reason::key_of;

use crate::Sentence::{Each, Same};
use crate::{fill, Client, Sentence};

/// The words of one key.
#[derive(Debug, Clone, Copy)]
pub struct ReasonText {
    /// The key, as `k1drive-reason` spells it.
    pub key: &'static str,
    /// The sentence of the key alone. `None`: it has no sentence, and the
    /// clients show the reason as the daemon wrote it.
    pub bare: Option<Sentence>,
    /// The sentence of the key with something behind it. `None`: such a
    /// reason is shown as the daemon wrote it.
    pub detailed: Option<Sentence>,
}

const fn bare(key: &'static str, sentence: &'static str) -> ReasonText {
    ReasonText { key, bare: Some(Same(sentence)), detailed: None }
}

const fn detailed(key: &'static str, sentence: &'static str, with_detail: &'static str) -> ReasonText {
    ReasonText { key, bare: Some(Same(sentence)), detailed: Some(Same(with_detail)) }
}

const INCOMPLETE: &str = "K1Drive's record of this change is incomplete ({key}): it stays here until the file is changed again.";

/// Every key of `Reason`, in its order.
pub const REASONS: &[ReasonText] = &[
    bare("open-for-writing", "Open for writing in another program: it goes up once closed."),
    bare("name-characters", "A name {service} refuses (it holds one of \" * : < > ? \\ |): rename it to upload it."),
    bare("name-spaces", "A name that starts or ends with a space, which {service} refuses: rename it to upload it."),
    bare("name-reserved", "A name {service} reserves: rename it to upload it."),
    bare("name-not-utf8", "A name that is not valid UTF-8: rename it to upload it."),
    bare("too-large", "Larger than {service} takes."),
    bare("quota-exceeded", "{service} is full: free some space in {service}."),
    ReasonText {
        key: "forbidden",
        bare: Some(Each {
            desktop: "{service} does not allow this change, for example in a folder shared with you to view only: Sync Now tries it again.",
            command_line: "{service} does not allow this change, for example in a folder shared with you to view only: `sync refresh` tries it again.",
        }),
        detailed: None,
    },
    detailed("refused", "Refused by {service}.", "{service} refused it: {detail}"),
    bare("locked", "Locked in {service} (open for co-authoring): tried again later."),
    bare("not-found", "{service} could not find the item or its destination folder, so K1Drive will check for changes."),
    bare("changed-while-sending", "The local file changed before or during upload, so K1Drive will try again."),
    bare(
        "parent-not-in-onedrive",
        "K1Drive cannot send this change because the destination folder is missing from {service} or is never uploaded; it will be sent once that folder is uploaded.",
    ),
    bare("hash-mismatch", "The file contents in {service} did not match what was sent, so K1Drive will retry the upload from the beginning."),
    bare("paused", "Paused with the account: it goes on when the pause ends."),
    bare("upload-session-open", "Its name in {service} is held by an upload of this folder that has not ended: tried again later."),
    bare("name-held-by-an-upload", "Its name in {service} is held by an unfinished upload (another device, or one abandoned): tried again later."),
    bare("changed in OneDrive again and again", "It keeps changing in {service}: tried again later."),
    bare("the upload session ended twice", "{service} ended the upload twice: tried again later."),
    detailed("not allowed now", "Uploads are not allowed now: it goes on when they are.", "Uploads are not allowed now: it goes on when they are ({detail})."),
    bare("blocked", INCOMPLETE),
    bare("not-read-on-disk", "K1Drive could not read this on disk when it started: nothing of it is uploaded until it can be read at a start."),
    bare("being-checked", "Being checked: K1Drive is asking {service} for the whole folder again, and goes on by itself."),
    bare("quiet-time", "Changed a moment ago: it goes up once it has been left alone for a moment."),
    bare("network", "{service} could not be reached: tried again later."),
    bare("local-error", "The local file could not be read: tried again later."),
    bare("index-error", "K1Drive's local index failed: tried again later."),
    bare("upload-error", "The upload failed: tried again later."),
    ReasonText {
        key: "waiting-for-space",
        // The window says what to do, with its button; the command line only what is waited for.
        bare: Some(Each { desktop: "{service} is full: free up space in {service}, then choose Sync Now.", command_line: "Waiting for space: {service} is full." }),
        detailed: None,
    },
    ReasonText {
        key: "too-big",
        bare: Some(Each {
            desktop: "Too big for the space left in {service}: free up space there, then choose Sync Now.",
            command_line: "Too big for the space left in {service}: free up space there, then `sync refresh`.",
        }),
        detailed: Some(Same("Too big: needs {needs}, {free} free.")),
    },
    bare("shared-read-only", "In a folder shared with you to view only: it goes up if the owner lets you edit."),
    ReasonText {
        key: "not-granted",
        bare: Some(Each {
            desktop: "In a folder shared with you, which K1Drive may not reach yet: Allow Access… on the Account card.",
            command_line: "In a folder shared with you, which K1Drive may not reach yet: allow it with `account consent`.",
        }),
        detailed: None,
    },
    bare("owner-full", "The owner's {service} is full: tried again later."),
    ReasonText {
        key: "removal-not-confirmed",
        bare: Some(Each {
            desktop: "Removed here, in a folder shared with you: it is still in the owner's {service} and waits for your answer.",
            command_line: "The owner's, waiting for your answer: `sync delete-removed` deletes it in the owner's {service} too, `sync restore-removed` brings it back here.",
        }),
        detailed: None,
    },
];

/// Google's own words: the storage that is full is the Google account's, which Google Drive,
/// Gmail and Google Photos share, not Google Drive's alone.
const GOOGLE_DRIVE: &[ReasonText] = &[
    bare("quota-exceeded", "The Google account's storage is full (Google Drive, Gmail and Google Photos share it): free some space in it."),
    ReasonText {
        key: "waiting-for-space",
        bare: Some(Each {
            desktop: "The Google account's storage is full: free up space in it, then choose Sync Now.",
            command_line: "Waiting for space: the Google account's storage is full.",
        }),
        detailed: None,
    },
    ReasonText {
        key: "too-big",
        bare: Some(Each {
            desktop: "Too big for the space left in the Google account's storage: free up space there, then choose Sync Now.",
            command_line: "Too big for the space left in the Google account's storage: free up space there, then `sync refresh`.",
        }),
        detailed: Some(Same("Too big: needs {needs}, {free} free.")),
    },
];

/// The entries of `service` that differ from [`REASONS`].
pub fn own(service: CloudService) -> &'static [ReasonText] {
    match service {
        CloudService::OneDrive | CloudService::Nextcloud => &[],
        CloudService::GoogleDrive => GOOGLE_DRIVE,
    }
}

/// The entry of a key for an account of `service`: its own, or the one of every service.
pub fn entry(key: &str, service: CloudService) -> Option<&'static ReasonText> {
    own(service).iter().chain(REASONS).find(|entry| entry.key == key)
}

/// The key a stored reason is listed under (`k1drive-reason`'s [`key_of`])
/// and what stands behind it: after `<key>: `, or the sizes after `too-big:`.
pub fn split(stored: &str) -> (&str, Option<&str>) {
    let key = key_of(stored);
    let detail = stored.strip_prefix(key).filter(|rest| !rest.is_empty()).and_then(|rest| rest.strip_prefix(": ").or_else(|| rest.strip_prefix(':')));
    (key, detail)
}

/// `(needs, free)` of the detail of a `too-big` reason, in bytes.
pub fn sizes(detail: &str) -> Option<(u64, u64)> {
    let (needs, free) = detail.split_once(':')?;
    Some((needs.parse().ok()?, free.parse().ok()?))
}

/// Whether a sentence has a place for sizes, which only `too-big:<needs>:<free>` fills.
pub fn takes_sizes(sentence: &str) -> bool {
    sentence.contains("{needs}") || sentence.contains("{free}")
}

/// What a reason as the daemon sent it — a row's, an `upload-failed`
/// event's, a `NotUploaded()` one, or the key a summary lists it under —
/// means to a person, as `client` says it of an account of `service`; `size`
/// writes a number of bytes as the client does. A reason with no sentence is
/// given back as it came.
pub fn text(stored: &str, client: Client, service: CloudService, size: &dyn Fn(u64) -> String) -> String {
    let (key, detail) = split(stored);
    let Some(entry) = entry(key, service) else { return stored.to_owned() };
    let sentence = match detail {
        None => entry.bare,
        Some(_) => entry.detailed,
    };
    let Some(sentence) = sentence.and_then(|sentence| sentence.of(client)) else { return stored.to_owned() };
    let detail = detail.unwrap_or_default();
    if takes_sizes(sentence) {
        return match sizes(detail) {
            Some((needs, free)) => fill(sentence, &[("needs", &size(needs)), ("free", &size(free))]),
            None => stored.to_owned(),
        };
    }
    fill(sentence, &[("key", key), ("detail", detail), ("service", service.name())])
}
