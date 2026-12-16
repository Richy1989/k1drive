//! The Dolphin plugin's file: the table behind `refusalText`
//! (`dolphin/src/refusaltext.cpp`), from [`crate::files`]; the menu's entries and tooltips, from
//! [`crate::menu`]; the words about the service, from [`crate::service`]; and the name of each
//! cloud service, from `konedrive_cloud::CloudService`.

use konedrive_cloud::CloudService;

use super::{banner, i18nc, literal};
use crate::files::{ByOperation, Operation, ALREADY_WAITING, FAILED, NOT_RUNNING, REFUSALS, STOPPED, TOO_MANY_WAITING, WAS_NOT};
use crate::menu::{FREE_UP_WHY, NOT_IN_SERVICE, OPEN_ONLINE};
use crate::service;
use crate::Client;

const SOURCES: &str = "src/files.rs, src/menu.rs, src/service.rs";

/// The plugin's name of an operation (`Operation`, `dolphin/src/refusaltext.h`).
fn enumerator(operation: Operation) -> &'static str {
    match operation {
        Operation::Keep => "Operation::AlwaysKeep",
        Operation::Unpin => "Operation::Unpin",
        Operation::FreeUp => "Operation::FreeUpSpace",
        Operation::OpenOnline => "Operation::OpenOnline",
        Operation::RevisionHistory => "Operation::RevisionHistory",
        Operation::RestoreRevision => "Operation::RestoreRevision",
    }
}

/// The C++ expression of a place of a sentence the plugin shows.
fn place(name: &str) -> &'static str {
    match name {
        "file" => "file",
        "detail" => "detail",
        "was not" => "wasNotWords(operation, service)",
        "count" => "count",
        "service" => "service",
        other => panic!("no place {{{other}}} in a sentence of the plugin"),
    }
}

fn info(sentence: &str) -> String {
    i18nc("@info", sentence, &place)
}

fn tooltip(sentence: &str) -> String {
    i18nc("@info:tooltip", sentence, &place)
}

fn in_menu(text: &str) -> String {
    i18nc("@action:inmenu", text, &place)
}

/// The plugin's name of a code of `free-up-why` (`MenuAnswer::FreeUpWhy`,
/// `dolphin/src/syncclient.h`): `not-uploaded` is `NotUploaded`.
fn why_enumerator(why: &str) -> String {
    let name: String = why
        .split('-')
        .map(|word| {
            let mut letters = word.chars();
            letters.next().map(|first| first.to_uppercase().chain(letters).collect::<String>()).unwrap_or_default()
        })
        .collect();
    format!("MenuAnswer::FreeUpWhy::{name}")
}

/// The statements that return the call of `operation`: one `return` when
/// every operation has the same, else a `switch` in which the operations
/// with the same call share it and one with none leaves; then `after`.
fn by_operation(calls: &ByOperation<Option<String>>, indent: &str, after: &str) -> String {
    let all: Vec<(Operation, Option<&String>)> = Operation::ALL.iter().map(|&operation| (operation, calls.of_ref(operation))).collect();
    if let Some(first) = all[0].1 {
        if all.iter().all(|(_, call)| *call == Some(first)) {
            return format!("{indent}return {first};\n");
        }
    }
    let mut distinct: Vec<Option<&String>> = Vec::new();
    for (_, call) in &all {
        if !distinct.contains(call) {
            distinct.push(*call);
        }
    }
    let mut out = format!("{indent}switch (operation) {{\n");
    for call in distinct {
        for (operation, _) in all.iter().filter(|(_, theirs)| *theirs == call) {
            out.push_str(&format!("{indent}case {}:\n", enumerator(*operation)));
        }
        match call {
            Some(call) => out.push_str(&format!("{indent}    return {call};\n")),
            None => out.push_str(&format!("{indent}    break;\n")),
        }
    }
    out.push_str(&format!("{indent}}}\n{indent}{after}\n"));
    out
}

fn each(sentences: &ByOperation<&str>, call: &dyn Fn(&str) -> String) -> ByOperation<Option<String>> {
    ByOperation {
        keep: Some(call(sentences.keep)),
        unpin: Some(call(sentences.unpin)),
        free_up: Some(call(sentences.free_up)),
        open_online: Some(call(sentences.open_online)),
        revision_history: Some(call(sentences.revision_history)),
        restore_revision: Some(call(sentences.restore_revision)),
    }
}

pub(super) fn header() -> String {
    let mut out = banner(SOURCES);
    out.push_str(
        r#"#pragma once

#include "refusaltext.h"
#include "syncclient.h"

#include <QString>

namespace konedrive
{

/// The plugin's sentence for a call of `operation` refused under the D-Bus
/// error name `errorName`; `file` is the file's name, `detail` the daemon's
/// message, `service` the name of the service of the file's account
/// (serviceName). Empty for a name with no sentence of its own, which is told
/// as any failure (failedSentence).
QString refusalSentence(Operation operation, const QString &errorName, const QString &file, const QString &detail, const QString &service);

/// A refusal with no sentence of its own: `detail` is all there is.
QString failedSentence(Operation operation, const QString &file, const QString &detail, const QString &service);

/// "…, so “file” was not <these words>."
QString wasNotWords(Operation operation, const QString &service);

/// The call never reached a running daemon.
QString notRunningSentence(Operation operation, const QString &file, const QString &service);

/// The daemon left the bus while the call waited for it.
QString stoppedSentence(Operation operation, const QString &file, const QString &service);

/// The file was not sent: an earlier call for it has no answer yet.
QString alreadyWaitingSentence(const QString &file);

/// The file was not sent: `count` calls wait already.
QString tooManyWaitingSentence(Operation operation, const QString &file, int count, const QString &service);

/// Why "Free up space" is disabled, in a tooltip's length. Empty when no
/// reason is said.
QString freeUpWhyToolTip(MenuAnswer::FreeUpWhy why);

/// The name of the cloud service `word` names (Files.Menu's `service`):
/// "OneDrive", "Google Drive"; empty for a word this plugin does not know.
QString serviceName(const QString &word);

/// "Open in <service>".
QString openOnlineText(const QString &service);

/// "Open in <service>" is disabled: the item has no page there yet.
QString notInServiceToolTip(const QString &service);

/// The disabled line of the menu: nobody owns the daemon's name on the bus.
QString serviceNotRunningText();

/// The entry of the menu that starts the service.
QString startServiceText();

/// systemd refused to start the service: `detail` is what it said.
QString serviceNotStartedSentence(const QString &detail);

/// The start of the service failed: `detail` is the result of its job.
QString serviceStoppedAsItStartedSentence(const QString &detail);

} // namespace konedrive
"#,
    );
    out
}

pub(super) fn source() -> String {
    let mut out = banner(SOURCES);
    out.push_str(
        r#"#include "refusaltexts.h"

#include <KLocalizedString>

namespace konedrive
{

QString refusalSentence(Operation operation, const QString &errorName, const QString &file, const QString &detail, const QString &service)
{
"#,
    );
    for entry in &REFUSALS {
        // As `files::text` decides: whether the operation has a sentence first, and only
        // then what is said instead of it without the daemon's message.
        let calls = entry.sentence.map(|sentence| {
            let call = info(sentence.and_then(|sentence| sentence.of(Client::Desktop))?);
            Some(match entry.without_detail {
                Some(bare) => format!("detail.isEmpty() ? {} : {call}", info(bare)),
                None => call,
            })
        });
        if Operation::ALL.iter().all(|&operation| calls.of_ref(operation).is_none()) {
            continue;
        }
        let name = entry.refusal.known_name().expect("an entry is a name this build knows");
        out.push_str(&format!("    if (errorName == QLatin1String({})) {{\n", literal(name)));
        out.push_str(&by_operation(&calls, "        ", "return QString();"));
        out.push_str("    }\n");
    }
    out.push_str(
        r#"    return QString();
}

QString failedSentence(Operation operation, const QString &file, const QString &detail, const QString &service)
{
"#,
    );
    out.push_str(&by_operation(&each(&FAILED, &info), "    ", "return detail;"));
    out.push_str("}\n\nQString wasNotWords(Operation operation, const QString &service)\n{\n");
    let words = |words: &str| i18nc("@info how a file was not changed", words, &place);
    out.push_str(&by_operation(&each(&WAS_NOT, &words), "    ", "return QString();"));
    out.push_str("}\n\nQString notRunningSentence(Operation operation, const QString &file, const QString &service)\n{\n");
    out.push_str(&format!("    return {};\n", info(NOT_RUNNING)));
    out.push_str("}\n\nQString stoppedSentence(Operation operation, const QString &file, const QString &service)\n{\n");
    out.push_str(&by_operation(&each(&STOPPED, &info), "    ", "return QString();"));
    out.push_str("}\n\nQString alreadyWaitingSentence(const QString &file)\n{\n");
    out.push_str(&format!("    return {};\n", info(ALREADY_WAITING)));
    out.push_str("}\n\nQString tooManyWaitingSentence(Operation operation, const QString &file, int count, const QString &service)\n{\n");
    out.push_str(&format!("    return {};\n", info(TOO_MANY_WAITING)));
    out.push_str("}\n\nQString freeUpWhyToolTip(MenuAnswer::FreeUpWhy why)\n{\n    switch (why) {\n");
    for text in &FREE_UP_WHY {
        out.push_str(&format!("    case {}:\n        return {};\n", why_enumerator(text.why), tooltip(text.tooltip)));
    }
    out.push_str("    case MenuAnswer::FreeUpWhy::NotSaid:\n        break;\n    }\n    return QString();\n");
    out.push_str("}\n\nQString serviceName(const QString &word)\n{\n");
    // A name is the service's own, as a product's is: not given to translators.
    for service in CloudService::ALL {
        out.push_str(&format!("    if (word == QLatin1String({})) {{\n        return QStringLiteral({});\n    }}\n", literal(service.as_str()), literal(service.name())));
    }
    out.push_str("    return QString();\n");
    out.push_str("}\n\nQString openOnlineText(const QString &service)\n{\n");
    out.push_str(&format!("    return {};\n", in_menu(OPEN_ONLINE)));
    out.push_str("}\n\nQString notInServiceToolTip(const QString &service)\n{\n");
    out.push_str(&format!("    return {};\n", tooltip(NOT_IN_SERVICE)));
    out.push_str("}\n\nQString serviceNotRunningText()\n{\n");
    out.push_str(&format!("    return {};\n", in_menu(service::NOT_RUNNING)));
    out.push_str("}\n\nQString startServiceText()\n{\n");
    out.push_str(&format!("    return {};\n", in_menu(service::START)));
    out.push_str("}\n\nQString serviceNotStartedSentence(const QString &detail)\n{\n");
    out.push_str(&format!("    return {};\n", info(service::NOT_STARTED)));
    out.push_str("}\n\nQString serviceStoppedAsItStartedSentence(const QString &detail)\n{\n");
    out.push_str(&format!("    return {};\n", info(service::STOPPED_AS_IT_STARTED)));
    out.push_str("}\n\n} // namespace konedrive\n");
    out
}
