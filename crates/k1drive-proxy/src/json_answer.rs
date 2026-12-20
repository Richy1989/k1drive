//! The JSON of an answer, read as a type ([`read_json`]); and of one that cannot be read, what
//! could not be: the log of a person whose account answers something new has to say it, for
//! nobody else can ask their account.
//!
//! **State owned:** none.
//!
//! **What is told of an answer** ([`UnreadableAnswer`]) is the path of the field, the type that was
//! expected there, what was found and its line and column, or why the body did not come whole.
//! Never the address, whose query may carry a token, and never the body. Of a string that does not
//! fit, its length alone: it may be a link with a token in it, or a name.
//!
//! **Tested without the rest:**
// test: a_value_that_does_not_fit_is_told_with_its_field_and_place
// test: a_string_that_does_not_fit_is_told_by_its_length_alone
// test: what_is_no_json_is_told_with_its_place_alone
// test: a_body_cut_short_is_told_with_its_cause_and_without_the_address

use std::error::Error;

use serde::de::DeserializeOwned;

/// Why the JSON of an answer could not be read, as the log says it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnreadableAnswer(String);

impl std::fmt::Display for UnreadableAnswer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl Error for UnreadableAnswer {}

/// The body of `response`, read whole as a `T`.
pub async fn read_json<T: DeserializeOwned>(response: reqwest::Response) -> Result<T, UnreadableAnswer> {
    let body = response.bytes().await.map_err(|error| UnreadableAnswer(describe_with_causes(&error.without_url())))?;
    let mut json = serde_json::Deserializer::from_slice(&body);
    let answer = serde_path_to_error::deserialize(&mut json).map_err(|error| UnreadableAnswer(describe_misfit(&error)))?;
    json.end().map_err(|error| UnreadableAnswer(error.to_string()))?;
    Ok(answer)
}

/// What did not fit and where: `value[17].size: invalid type: string of 4 characters, expected i64 at
/// line 1 column 136`. Text that is no JSON is told in `serde_json`'s own words, which quote
/// nothing of it, and without the path: a field's name is the text's own there, and may be a link
/// with a token in it. A value that does not fit is in a field of the type, whose name is the type's.
fn describe_misfit(error: &serde_path_to_error::Error<serde_json::Error>) -> String {
    let json = error.inner();
    if !json.is_data() {
        return json.to_string();
    }
    let text = json.to_string();
    let place = format!(" at line {} column {}", json.line(), json.column());
    let told = describe_found(text.strip_suffix(&place).unwrap_or(&text));
    // The body itself has no path.
    match error.path().iter().len() {
        0 => format!("{told}{place}"),
        _ => format!("{}: {told}{place}", error.path()),
    }
}

/// `misfit`, `serde`'s words for a value that does not fit its type, without the value where it is
/// a string. What is not one of the forms known here is told as a misfit and no more, for such
/// words may quote the answer: an unknown variant is, and a type's own check says what it likes.
fn describe_found(misfit: &str) -> String {
    const UNTOLD: &str = "a value that does not fit";
    // The field is the type's, not the answer's.
    if misfit.starts_with("missing field `") || misfit.starts_with("duplicate field `") {
        return misfit.to_owned();
    }
    let Some((kind, found_and_expected)) = misfit.split_once(": ").filter(|(kind, _)| matches!(*kind, "invalid type" | "invalid value")) else { return UNTOLD.to_owned() };
    // The last one: a string that was found may have these words in it.
    let Some((found, expected)) = found_and_expected.rsplit_once(", expected ") else { return UNTOLD.to_owned() };
    let found = match found.strip_prefix("string \"").and_then(|found| found.strip_suffix('"')) {
        Some(written) => format!("string of {} characters", count_characters(written)),
        None if ["integer `", "floating point `", "boolean `", "null", "sequence", "map"].iter().any(|told| found.starts_with(told)) => found.to_owned(),
        None => "another value".to_owned(),
    };
    format!("{kind}: {found}, expected {expected}")
}

/// How many characters the string is long that `{:?}` wrote as `written` between its quotes: one that
/// it escaped is `\n`, `\"` or `\u{200b}` there.
fn count_characters(written: &str) -> usize {
    let mut characters = written.chars();
    let mut count = 0;
    while let Some(character) = characters.next() {
        count += 1;
        if character == '\\' && characters.next() == Some('u') {
            characters.by_ref().find(|character| *character == '}');
        }
    }
    count
}

/// `error` and what caused it, each after the one it caused: `reqwest` says a body cut short,
/// one that timed out and a connection reset in the same words, and the reason in a cause.
fn describe_with_causes(error: &dyn Error) -> String {
    let mut text = error.to_string();
    let mut cause = error.source();
    while let Some(error) = cause {
        text.push_str(": ");
        text.push_str(&error.to_string());
        cause = error.source();
    }
    text
}

#[cfg(test)]
mod tests;
