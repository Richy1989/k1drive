// Generated from the catalogue in crates/k1drive-text (src/files.rs, src/menu.rs, src/service.rs) by src/cpp.rs.
// Do not edit: change the catalogue, then run `K1DRIVE_UPDATE_GENERATED=1 cargo test -p k1drive-text`.
#include "refusaltexts.h"

#include <KLocalizedString>

namespace k1drive
{

QString refusalSentence(Operation operation, const QString &errorName, const QString &file, const QString &detail, const QString &service)
{
    if (errorName == QLatin1String("io.github.kartas39.K1Drive.Error.Unsupported")) {
        switch (operation) {
        case Operation::AlwaysKeep:
        case Operation::Unpin:
        case Operation::FreeUpSpace:
        case Operation::OpenOnline:
            break;
        case Operation::RevisionHistory:
        case Operation::RestoreRevision:
            return i18nc("@info", "“%1” is a folder: %2 keeps versions of files alone.", file, service);
        }
        return QString();
    }
    if (errorName == QLatin1String("io.github.kartas39.K1Drive.Error.InUse")) {
        switch (operation) {
        case Operation::AlwaysKeep:
        case Operation::Unpin:
        case Operation::FreeUpSpace:
        case Operation::OpenOnline:
            return i18nc("@info", "“%1” is open in another program, so its space cannot be freed right now. Close it there and try again.", file);
        case Operation::RevisionHistory:
            break;
        case Operation::RestoreRevision:
            return i18nc("@info", "“%1” is open for writing in another program, so nothing was restored. Close it there and try again.", file);
        }
        return QString();
    }
    if (errorName == QLatin1String("io.github.kartas39.K1Drive.Error.NoRoot")) {
        return i18nc("@info", "The folder holding “%1” is no longer registered with K1Drive, so nothing was done with it.", file);
    }
    if (errorName == QLatin1String("io.github.kartas39.K1Drive.Error.NotManaged")) {
        switch (operation) {
        case Operation::AlwaysKeep:
            return i18nc("@info", "“%1” is not a %2 file: it is a file of your own in the sync folder, so there is nothing for K1Drive to keep downloaded.", file, service);
        case Operation::Unpin:
            return i18nc("@info", "“%1” is not a %2 file: it is a file of your own in the sync folder, so it was never pinned.", file, service);
        case Operation::FreeUpSpace:
            return i18nc("@info", "“%1” is not a %2 file: it is a file of your own in the sync folder, and K1Drive never frees the space of a file it could not download again.", file, service);
        case Operation::OpenOnline:
            return i18nc("@info", "“%1” is not a %2 file: it is a file of your own in the sync folder, so it has no page in %2.", file, service);
        case Operation::RevisionHistory:
        case Operation::RestoreRevision:
            return i18nc("@info", "“%1” is not a %2 file: it is a file of your own in the sync folder, so %2 keeps no versions of it.", file, service);
        }
        return QString();
    }
    if (errorName == QLatin1String("io.github.kartas39.K1Drive.Error.NotHydrated")) {
        switch (operation) {
        case Operation::AlwaysKeep:
        case Operation::Unpin:
        case Operation::FreeUpSpace:
        case Operation::OpenOnline:
            return i18nc("@info", "“%1” is being downloaded, so its space cannot be freed yet: try again once it is downloaded.", file);
        case Operation::RevisionHistory:
        case Operation::RestoreRevision:
            break;
        }
        return QString();
    }
    if (errorName == QLatin1String("io.github.kartas39.K1Drive.Error.ModifiedLocally")) {
        switch (operation) {
        case Operation::AlwaysKeep:
            return i18nc("@info", "“%1” was changed here and has not been uploaded, so downloading it again would overwrite your edits. It was left exactly as it is.", file);
        case Operation::Unpin:
            return i18nc("@info", "“%1” was changed here and has not been uploaded, so it was left exactly as it is.", file);
        case Operation::FreeUpSpace:
            return i18nc("@info", "“%1” was changed here and has not been uploaded, so freeing its space would lose your edits. It was left exactly as it is.", file);
        case Operation::OpenOnline:
        case Operation::RevisionHistory:
            break;
        case Operation::RestoreRevision:
            return i18nc("@info", "“%1” was changed here and is not uploaded yet, so nothing was restored. Try again once it is uploaded.", file);
        }
        return QString();
    }
    if (errorName == QLatin1String("io.github.kartas39.K1Drive.Error.OutsideRoot")) {
        switch (operation) {
        case Operation::AlwaysKeep:
        case Operation::Unpin:
        case Operation::FreeUpSpace:
            return i18nc("@info", "“%1” is not inside any of K1Drive's folders, so nothing was done with it. Only files and folders inside them can be kept on this device or freed up.", file);
        case Operation::OpenOnline:
            return i18nc("@info", "“%1” is not inside any of K1Drive's folders, so it has no page in %2.", file, service);
        case Operation::RevisionHistory:
        case Operation::RestoreRevision:
            return i18nc("@info", "“%1” is not inside any of K1Drive's folders, so %2 keeps no versions of it.", file, service);
        }
        return QString();
    }
    if (errorName == QLatin1String("io.github.kartas39.K1Drive.Error.NotSignedIn")) {
        switch (operation) {
        case Operation::AlwaysKeep:
        case Operation::Unpin:
        case Operation::FreeUpSpace:
            break;
        case Operation::OpenOnline:
            return i18nc("@info", "The account is not signed in, so %1 cannot be asked for the page of “%2”. Sign in and try again.", service, file);
        case Operation::RevisionHistory:
            return i18nc("@info", "The account is not signed in, so %1 cannot be asked for the versions of “%2”. Sign in and try again.", service, file);
        case Operation::RestoreRevision:
            return i18nc("@info", "The account is not signed in, so nothing was restored. Sign in and try again.");
        }
        return QString();
    }
    if (errorName == QLatin1String("io.github.kartas39.K1Drive.Error.NoSource")) {
        switch (operation) {
        case Operation::AlwaysKeep:
        case Operation::Unpin:
        case Operation::FreeUpSpace:
        case Operation::OpenOnline:
            return i18nc("@info", "The folder is not connected to %1 yet, so “%2” cannot be downloaded. Try again in a moment.", service, file);
        case Operation::RevisionHistory:
        case Operation::RestoreRevision:
            break;
        }
        return QString();
    }
    if (errorName == QLatin1String("io.github.kartas39.K1Drive.Error.NotAllowed")) {
        switch (operation) {
        case Operation::AlwaysKeep:
        case Operation::Unpin:
        case Operation::OpenOnline:
            return i18nc("@info", "Could not change what is kept on this device: %1", detail);
        case Operation::FreeUpSpace:
            return i18nc("@info", "Could not free up space: %1", detail);
        case Operation::RevisionHistory:
            break;
        case Operation::RestoreRevision:
            return i18nc("@info", "“%1” is in a folder shared with you that takes no change here, so nothing was restored. Status says why.", file);
        }
        return QString();
    }
    if (errorName == QLatin1String("io.github.kartas39.K1Drive.Error.NotUploaded")) {
        switch (operation) {
        case Operation::AlwaysKeep:
        case Operation::Unpin:
            break;
        case Operation::FreeUpSpace:
            return i18nc("@info", "“%1” is not uploaded yet, so freeing it up would lose the changes made here. It was left exactly as it is.", file);
        case Operation::OpenOnline:
            return i18nc("@info", "“%1” is not uploaded yet, so it has no page in %2.", file, service);
        case Operation::RevisionHistory:
        case Operation::RestoreRevision:
            return i18nc("@info", "“%1” is not uploaded yet, so %2 keeps no versions of it.", file, service);
        }
        return QString();
    }
    if (errorName == QLatin1String("io.github.kartas39.K1Drive.Error.Unreachable")) {
        return detail.isEmpty() ? i18nc("@info", "%1 could not be reached.", service) : i18nc("@info", "%1 could not be reached: %2", service, detail);
    }
    if (errorName == QLatin1String("io.github.kartas39.K1Drive.Error.ModeNotGranted")) {
        switch (operation) {
        case Operation::AlwaysKeep:
        case Operation::Unpin:
        case Operation::FreeUpSpace:
        case Operation::OpenOnline:
        case Operation::RevisionHistory:
            break;
        case Operation::RestoreRevision:
            return i18nc("@info", "The account is read-only, so nothing was restored. Switch it to read-write and try again.");
        }
        return QString();
    }
    if (errorName == QLatin1String("io.github.kartas39.K1Drive.Error.ItemChanged")) {
        switch (operation) {
        case Operation::AlwaysKeep:
        case Operation::Unpin:
        case Operation::FreeUpSpace:
        case Operation::OpenOnline:
            break;
        case Operation::RevisionHistory:
            return i18nc("@info", "“%1” is not in %2 any more.", file, service);
        case Operation::RestoreRevision:
            return i18nc("@info", "“%1” changed in %2 after its versions were read, so nothing was restored. Reload the versions and choose again.", file, service);
        }
        return QString();
    }
    if (errorName == QLatin1String("io.github.kartas39.K1Drive.Error.Paused")) {
        switch (operation) {
        case Operation::AlwaysKeep:
        case Operation::Unpin:
        case Operation::FreeUpSpace:
        case Operation::OpenOnline:
        case Operation::RevisionHistory:
            break;
        case Operation::RestoreRevision:
            return i18nc("@info", "Syncing is paused, so nothing was restored. Resume syncing, or choose Sync Anyway when it paused by itself (a metered connection, the battery), and try again.");
        }
        return QString();
    }
    if (errorName == QLatin1String("io.github.kartas39.K1Drive.Error.Throttled")) {
        switch (operation) {
        case Operation::AlwaysKeep:
        case Operation::Unpin:
        case Operation::FreeUpSpace:
        case Operation::OpenOnline:
        case Operation::RevisionHistory:
            break;
        case Operation::RestoreRevision:
            return i18nc("@info", "%1 asked K1Drive to wait, so nothing was restored. Try again in a few minutes.", service);
        }
        return QString();
    }
    return QString();
}

QString failedSentence(Operation operation, const QString &file, const QString &detail, const QString &service)
{
    switch (operation) {
    case Operation::AlwaysKeep:
        return i18nc("@info", "Keeping “%1” on this device failed: %2", file, detail);
    case Operation::Unpin:
        return i18nc("@info", "Unpinning “%1” failed: %2", file, detail);
    case Operation::FreeUpSpace:
        return i18nc("@info", "Freeing up “%1” failed: %2", file, detail);
    case Operation::OpenOnline:
        return i18nc("@info", "Opening “%1” in %2 failed: %3", file, service, detail);
    case Operation::RevisionHistory:
        return i18nc("@info", "Reading the versions of “%1” failed: %2", file, detail);
    case Operation::RestoreRevision:
        return i18nc("@info", "Restoring a version of “%1” failed: %2", file, detail);
    }
    return detail;
}

QString wasNotWords(Operation operation, const QString &service)
{
    switch (operation) {
    case Operation::AlwaysKeep:
        return i18nc("@info how a file was not changed", "kept on this device");
    case Operation::Unpin:
        return i18nc("@info how a file was not changed", "unpinned");
    case Operation::FreeUpSpace:
        return i18nc("@info how a file was not changed", "freed up");
    case Operation::OpenOnline:
        return i18nc("@info how a file was not changed", "opened in %1", service);
    case Operation::RevisionHistory:
        return i18nc("@info how a file was not changed", "looked up in %1", service);
    case Operation::RestoreRevision:
        return i18nc("@info how a file was not changed", "restored to an earlier version");
    }
    return QString();
}

QString notRunningSentence(Operation operation, const QString &file, const QString &service)
{
    return i18nc("@info", "K1Drive is not running, so “%1” was not %2. Start it with “systemctl --user start k1drived” and try again.", file, wasNotWords(operation, service));
}

QString stoppedSentence(Operation operation, const QString &file, const QString &service)
{
    switch (operation) {
    case Operation::AlwaysKeep:
        return i18nc("@info", "K1Drive stopped before it finished downloading everything of “%1”. Its emblem shows whether it is fully downloaded yet; if it is not, start K1Drive again (“systemctl --user start k1drived”) and try again.", file);
    case Operation::Unpin:
        return i18nc("@info", "K1Drive stopped before it finished unpinning “%1”. Its emblem shows whether it is still pinned; if it is, start K1Drive again (“systemctl --user start k1drived”) and try again.", file);
    case Operation::FreeUpSpace:
        return i18nc("@info", "K1Drive stopped before it finished freeing up “%1”. Its emblem shows whether it still takes space; if it does, start K1Drive again (“systemctl --user start k1drived”) and try again.", file);
    case Operation::OpenOnline:
        return i18nc("@info", "K1Drive stopped before it found the page of “%1” in %2. Start K1Drive again (“systemctl --user start k1drived”) and try again.", file, service);
    case Operation::RevisionHistory:
        return i18nc("@info", "K1Drive stopped before %1 told the versions of “%2”. Start K1Drive again (“systemctl --user start k1drived”) and try again.", service, file);
    case Operation::RestoreRevision:
        return i18nc("@info", "K1Drive stopped before %1 answered the restore of “%2”, which may have been made all the same. Start K1Drive again (“systemctl --user start k1drived”) and look at its versions.", service, file);
    }
    return QString();
}

QString alreadyWaitingSentence(const QString &file)
{
    return i18nc("@info", "K1Drive has not yet answered an earlier request for “%1”, so it was not asked again.", file);
}

QString tooManyWaitingSentence(Operation operation, const QString &file, int count, const QString &service)
{
    return i18nc("@info", "%1 requests to K1Drive are already waiting for an answer, so “%2” was not %3. Try again once some of them have finished.", count, file, wasNotWords(operation, service));
}

QString freeUpWhyToolTip(MenuAnswer::FreeUpWhy why)
{
    switch (why) {
    case MenuAnswer::FreeUpWhy::NotUploaded:
        return i18nc("@info:tooltip", "Not uploaded yet: freeing it up would lose the changes made here.");
    case MenuAnswer::FreeUpWhy::NotSaid:
        break;
    }
    return QString();
}

QString serviceName(const QString &word)
{
    if (word == QLatin1String("onedrive")) {
        return QStringLiteral("OneDrive");
    }
    if (word == QLatin1String("google-drive")) {
        return QStringLiteral("Google Drive");
    }
    if (word == QLatin1String("nextcloud")) {
        return QStringLiteral("Nextcloud");
    }
    return QString();
}

QString openOnlineText(const QString &service)
{
    return i18nc("@action:inmenu", "Open in %1", service);
}

QString notInServiceToolTip(const QString &service)
{
    return i18nc("@info:tooltip", "Not in %1 yet.", service);
}

QString serviceNotRunningText()
{
    return i18nc("@action:inmenu", "The K1Drive service is not running");
}

QString startServiceText()
{
    return i18nc("@action:inmenu", "Start K1Drive Service");
}

QString serviceNotStartedSentence(const QString &detail)
{
    return i18nc("@info", "The service could not be started: %1", detail);
}

QString serviceStoppedAsItStartedSentence(const QString &detail)
{
    return i18nc("@info", "The service stopped as it started (%1).", detail);
}

} // namespace k1drive
