use super::UploadRules;
use crate::local::IgnoreList;

/// The rules of an account that ignores `*.tmp` and `cache`.
pub(in crate::mount) fn rules() -> UploadRules {
    UploadRules::new(IgnoreList::new(["*.tmp", "cache"]).shared())
}
