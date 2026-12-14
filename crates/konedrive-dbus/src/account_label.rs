//! The rule of an account's label: what `Account.SetLabel` takes, and every label the daemon
//! gives. Whether another account has the label already is the daemon's configuration to say
//! (`konedrived`'s `config::check_label`), or the window's list of accounts as it shows it.
//! Each of them puts a [`LabelProblem`] into its own words.

/// The most characters a label has.
pub const LABEL_MAX_CHARACTERS: usize = 40;

/// The rule of a label as one sentence that tells a person about it: `konedrivectl` shows it
/// after a refused label, and in the help of a command that takes one. It says
/// [`check_label`]'s rule and the daemon's part, a label no other account has.
pub const LABEL_RULE: &str = "A label has 1 to 40 characters, no \"/\" and no control character, is not 12 \
                              hexadecimal digits (the shape of an account's id), and is not another account's \
                              label, whatever the case";

/// Why a text cannot be an account's label, by the rule alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LabelProblem {
    /// Nothing but white space, or nothing at all.
    Empty,
    /// More than [`LABEL_MAX_CHARACTERS`] characters: how many it has.
    TooLong { characters: usize },
    /// A `/`.
    Slash,
    /// A control character: the first one.
    ControlCharacter(char),
    /// 12 hexadecimal digits, in any case: what an account's id looks like, so that a label is
    /// never taken for an id in `--account`.
    LooksLikeAccountId,
}

/// `text` without the white space around it, when it can be an account's label; otherwise the
/// first problem. Of `/` and a control character, the one that comes first in `text` is named.
/// `@` is allowed: an account's label is commonly its email.
pub fn check_label(text: &str) -> Result<&str, LabelProblem> {
    let label = text.trim();
    let characters = label.chars().count();
    if characters == 0 {
        return Err(LabelProblem::Empty);
    }
    if characters > LABEL_MAX_CHARACTERS {
        return Err(LabelProblem::TooLong { characters });
    }
    match label.chars().find(|&c| c == '/' || c.is_control()) {
        Some('/') => return Err(LabelProblem::Slash),
        Some(c) => return Err(LabelProblem::ControlCharacter(c)),
        None => {}
    }
    if label.len() == 12 && label.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(LabelProblem::LooksLikeAccountId);
    }
    Ok(label)
}

#[cfg(test)]
mod tests;
