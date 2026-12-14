// Generated from the catalogue in crates/konedrive-text (src/files.rs, src/menu.rs, src/service.rs) by src/cpp.rs.
// Do not edit: change the catalogue, then run `KONEDRIVE_UPDATE_GENERATED=1 cargo test -p konedrive-text`.
#pragma once

#include "refusaltext.h"
#include "syncclient.h"

#include <QString>

namespace konedrive
{

/// The plugin's sentence for a call of `operation` refused under the D-Bus
/// error name `errorName`; `file` is the file's name, `detail` the daemon's
/// message. Empty for a name with no sentence of its own, which is told as
/// any failure (failedSentence).
QString refusalSentence(Operation operation, const QString &errorName, const QString &file, const QString &detail);

/// A refusal with no sentence of its own: `detail` is all there is.
QString failedSentence(Operation operation, const QString &file, const QString &detail);

/// "…, so “file” was not <these words>."
QString wasNotWords(Operation operation);

/// The call never reached a running daemon.
QString notRunningSentence(Operation operation, const QString &file);

/// The daemon left the bus while the call waited for it.
QString stoppedSentence(Operation operation, const QString &file);

/// The file was not sent: an earlier call for it has no answer yet.
QString alreadyWaitingSentence(const QString &file);

/// The file was not sent: `count` calls wait already.
QString tooManyWaitingSentence(Operation operation, const QString &file, int count);

/// Why "Free up space" is disabled, in a tooltip's length. Empty when no
/// reason is said.
QString freeUpWhyToolTip(MenuAnswer::FreeUpWhy why);

/// "Open in OneDrive" is disabled.
QString notInOneDriveToolTip();

/// The disabled line of the menu: nobody owns the daemon's name on the bus.
QString serviceNotRunningText();

/// The entry of the menu that starts the service.
QString startServiceText();

/// systemd refused to start the service: `detail` is what it said.
QString serviceNotStartedSentence(const QString &detail);

/// The start of the service failed: `detail` is the result of its job.
QString serviceStoppedAsItStartedSentence(const QString &detail);

} // namespace konedrive
