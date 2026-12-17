// What to tell a person when the daemon did not do what they asked for.
//
// Matches the D-Bus error *name*, never the message, and says what happened
// to their file and what they can do. The sentences are not written here:
// they are the catalogue's (crates/k1drive-text, src/files.rs), which
// `k1drivectl` reads too, generated into generated/refusaltexts.cpp. What
// is here is which sentence a failure gets, and how several are summed up.

#pragma once

#include <QList>
#include <QString>

namespace k1drive
{

enum class Operation {
    /// "Always keep on this device", checking it: calls Pin(paths).
    AlwaysKeep,
    /// "Always keep on this device", unchecking it: calls Unpin(paths).
    /// Windows-like -- this only unpins, and never frees space on its own.
    Unpin,
    /// "Free up space": calls FreeUp(paths).
    FreeUpSpace,
    /// "Open in <service>": calls WebUrl(path) for the one path, and the
    /// answer is the address to open.
    OpenOnline,
    /// "Version History…": calls Revisions(path) for the one file, and the
    /// answer is its revisions (RevisionDialog).
    RevisionHistory,
    /// Restore in that dialog: calls RestoreRevision(path, etag, revision id).
    RestoreRevision,
};

/// Not D-Bus errors: the names under which a file that was not sent at all
/// is reported -- one still waiting for an earlier answer, or one past the
/// cap on calls waiting at once.
inline constexpr char AlreadyWaitingError[] = "io.github.kartas39.K1Drive.Dolphin.AlreadyWaiting";
inline constexpr char TooManyWaitingError[] = "io.github.kartas39.K1Drive.Dolphin.TooManyWaiting";

struct Failure {
    QString path;
    QString errorName;
    QString message;
    /// The name of the service of the file's account (serviceName()), which
    /// the sentence names.
    QString service;
};

/// One file's refusal, as a sentence naming the file.
QString refusalText(Operation operation, const Failure &failure);

/// One message for any number of failures: each different reason once,
/// explained for the first file it happened to, with a count of the others.
QString failureSummary(Operation operation, const QList<Failure> &failures);

} // namespace k1drive
