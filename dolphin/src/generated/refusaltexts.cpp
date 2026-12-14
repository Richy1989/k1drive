// Generated from the catalogue in crates/konedrive-text (src/files.rs, src/menu.rs, src/service.rs) by src/cpp.rs.
// Do not edit: change the catalogue, then run `KONEDRIVE_UPDATE_GENERATED=1 cargo test -p konedrive-text`.
#include "refusaltexts.h"

#include <KLocalizedString>

namespace konedrive
{

QString refusalSentence(Operation operation, const QString &errorName, const QString &file, const QString &detail)
{
    if (errorName == QLatin1String("org.konedrive.Error.Unsupported")) {
        switch (operation) {
        case Operation::AlwaysKeep:
        case Operation::Unpin:
        case Operation::FreeUpSpace:
        case Operation::OpenOnline:
            break;
        case Operation::RevisionHistory:
        case Operation::RestoreRevision:
            return i18nc("@info", "“%1” is a folder: OneDrive keeps versions of files alone.", file);
        }
        return QString();
    }
    if (errorName == QLatin1String("org.konedrive.Error.InUse")) {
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
    if (errorName == QLatin1String("org.konedrive.Error.NoRoot")) {
        return i18nc("@info", "The folder holding “%1” is no longer registered with KOneDrive, so nothing was done with it.", file);
    }
    if (errorName == QLatin1String("org.konedrive.Error.NotManaged")) {
        switch (operation) {
        case Operation::AlwaysKeep:
            return i18nc("@info", "“%1” is not a OneDrive file: it is a file of your own in the sync folder, so there is nothing for KOneDrive to keep downloaded.", file);
        case Operation::Unpin:
            return i18nc("@info", "“%1” is not a OneDrive file: it is a file of your own in the sync folder, so it was never pinned.", file);
        case Operation::FreeUpSpace:
            return i18nc("@info", "“%1” is not a OneDrive file: it is a file of your own in the sync folder, and KOneDrive never frees the space of a file it could not download again.", file);
        case Operation::OpenOnline:
            return i18nc("@info", "“%1” is not a OneDrive file: it is a file of your own in the sync folder, so it has no page in OneDrive.", file);
        case Operation::RevisionHistory:
        case Operation::RestoreRevision:
            return i18nc("@info", "“%1” is not a OneDrive file: it is a file of your own in the sync folder, so OneDrive keeps no versions of it.", file);
        }
        return QString();
    }
    if (errorName == QLatin1String("org.konedrive.Error.NotHydrated")) {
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
    if (errorName == QLatin1String("org.konedrive.Error.ModifiedLocally")) {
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
    if (errorName == QLatin1String("org.konedrive.Error.OutsideRoot")) {
        switch (operation) {
        case Operation::AlwaysKeep:
        case Operation::Unpin:
        case Operation::FreeUpSpace:
            return i18nc("@info", "“%1” is not inside any of KOneDrive's folders, so nothing was done with it. Only files and folders inside them can be kept on this device or freed up.", file);
        case Operation::OpenOnline:
            return i18nc("@info", "“%1” is not inside any of KOneDrive's folders, so it has no page in OneDrive.", file);
        case Operation::RevisionHistory:
        case Operation::RestoreRevision:
            return i18nc("@info", "“%1” is not inside any of KOneDrive's folders, so OneDrive keeps no versions of it.", file);
        }
        return QString();
    }
    if (errorName == QLatin1String("org.konedrive.Error.NotSignedIn")) {
        switch (operation) {
        case Operation::AlwaysKeep:
        case Operation::Unpin:
        case Operation::FreeUpSpace:
            break;
        case Operation::OpenOnline:
            return i18nc("@info", "The account is not signed in, so OneDrive cannot be asked for the page of “%1”. Sign in and try again.", file);
        case Operation::RevisionHistory:
            return i18nc("@info", "The account is not signed in, so OneDrive cannot be asked for the versions of “%1”. Sign in and try again.", file);
        case Operation::RestoreRevision:
            return i18nc("@info", "The account is not signed in, so nothing was restored. Sign in and try again.");
        }
        return QString();
    }
    if (errorName == QLatin1String("org.konedrive.Error.NoSource")) {
        switch (operation) {
        case Operation::AlwaysKeep:
        case Operation::Unpin:
        case Operation::FreeUpSpace:
        case Operation::OpenOnline:
            return i18nc("@info", "The folder is not connected to OneDrive yet, so “%1” cannot be downloaded. Try again in a moment.", file);
        case Operation::RevisionHistory:
        case Operation::RestoreRevision:
            break;
        }
        return QString();
    }
    if (errorName == QLatin1String("org.konedrive.Error.NotAllowed")) {
        switch (operation) {
        case Operation::AlwaysKeep:
        case Operation::Unpin:
        case Operation::OpenOnline:
            return i18nc("@info", "Could not change what is kept on this device: %1", detail);
        case Operation::FreeUpSpace:
            return i18nc("@info", "Could not free up space: %1", detail);
        case Operation::RevisionHistory:
        case Operation::RestoreRevision:
            break;
        }
        return QString();
    }
    if (errorName == QLatin1String("org.konedrive.Error.NotUploaded")) {
        switch (operation) {
        case Operation::AlwaysKeep:
        case Operation::Unpin:
            break;
        case Operation::FreeUpSpace:
            return i18nc("@info", "“%1” is not uploaded yet, so freeing it up would lose the changes made here. It was left exactly as it is.", file);
        case Operation::OpenOnline:
            return i18nc("@info", "“%1” is not uploaded yet, so it has no page in OneDrive.", file);
        case Operation::RevisionHistory:
        case Operation::RestoreRevision:
            return i18nc("@info", "“%1” is not uploaded yet, so OneDrive keeps no versions of it.", file);
        }
        return QString();
    }
    if (errorName == QLatin1String("org.konedrive.Error.Unreachable")) {
        return detail.isEmpty() ? i18nc("@info", "OneDrive could not be reached.") : i18nc("@info", "OneDrive could not be reached: %1", detail);
    }
    if (errorName == QLatin1String("org.konedrive.Error.ModeNotGranted")) {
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
    if (errorName == QLatin1String("org.konedrive.Error.ItemChanged")) {
        switch (operation) {
        case Operation::AlwaysKeep:
        case Operation::Unpin:
        case Operation::FreeUpSpace:
        case Operation::OpenOnline:
            break;
        case Operation::RevisionHistory:
            return i18nc("@info", "“%1” is not in OneDrive any more.", file);
        case Operation::RestoreRevision:
            return i18nc("@info", "“%1” changed in OneDrive after its versions were read, so nothing was restored. Reload the versions and choose again.", file);
        }
        return QString();
    }
    if (errorName == QLatin1String("org.konedrive.Error.Paused")) {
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
    if (errorName == QLatin1String("org.konedrive.Error.Throttled")) {
        switch (operation) {
        case Operation::AlwaysKeep:
        case Operation::Unpin:
        case Operation::FreeUpSpace:
        case Operation::OpenOnline:
        case Operation::RevisionHistory:
            break;
        case Operation::RestoreRevision:
            return i18nc("@info", "OneDrive asked KOneDrive to wait, so nothing was restored. Try again in a few minutes.");
        }
        return QString();
    }
    return QString();
}

QString failedSentence(Operation operation, const QString &file, const QString &detail)
{
    switch (operation) {
    case Operation::AlwaysKeep:
        return i18nc("@info", "Keeping “%1” on this device failed: %2", file, detail);
    case Operation::Unpin:
        return i18nc("@info", "Unpinning “%1” failed: %2", file, detail);
    case Operation::FreeUpSpace:
        return i18nc("@info", "Freeing up “%1” failed: %2", file, detail);
    case Operation::OpenOnline:
        return i18nc("@info", "Opening “%1” in OneDrive failed: %2", file, detail);
    case Operation::RevisionHistory:
        return i18nc("@info", "Reading the versions of “%1” failed: %2", file, detail);
    case Operation::RestoreRevision:
        return i18nc("@info", "Restoring a version of “%1” failed: %2", file, detail);
    }
    return detail;
}

QString wasNotWords(Operation operation)
{
    switch (operation) {
    case Operation::AlwaysKeep:
        return i18nc("@info how a file was not changed", "kept on this device");
    case Operation::Unpin:
        return i18nc("@info how a file was not changed", "unpinned");
    case Operation::FreeUpSpace:
        return i18nc("@info how a file was not changed", "freed up");
    case Operation::OpenOnline:
        return i18nc("@info how a file was not changed", "opened in OneDrive");
    case Operation::RevisionHistory:
        return i18nc("@info how a file was not changed", "looked up in OneDrive");
    case Operation::RestoreRevision:
        return i18nc("@info how a file was not changed", "restored to an earlier version");
    }
    return QString();
}

QString notRunningSentence(Operation operation, const QString &file)
{
    return i18nc("@info", "KOneDrive is not running, so “%1” was not %2. Start it with “systemctl --user start konedrived” and try again.", file, wasNotWords(operation));
}

QString stoppedSentence(Operation operation, const QString &file)
{
    switch (operation) {
    case Operation::AlwaysKeep:
        return i18nc("@info", "KOneDrive stopped before it finished downloading everything of “%1”. Its emblem shows whether it is fully downloaded yet; if it is not, start KOneDrive again (“systemctl --user start konedrived”) and try again.", file);
    case Operation::Unpin:
        return i18nc("@info", "KOneDrive stopped before it finished unpinning “%1”. Its emblem shows whether it is still pinned; if it is, start KOneDrive again (“systemctl --user start konedrived”) and try again.", file);
    case Operation::FreeUpSpace:
        return i18nc("@info", "KOneDrive stopped before it finished freeing up “%1”. Its emblem shows whether it still takes space; if it does, start KOneDrive again (“systemctl --user start konedrived”) and try again.", file);
    case Operation::OpenOnline:
        return i18nc("@info", "KOneDrive stopped before it found the page of “%1” in OneDrive. Start KOneDrive again (“systemctl --user start konedrived”) and try again.", file);
    case Operation::RevisionHistory:
        return i18nc("@info", "KOneDrive stopped before OneDrive told the versions of “%1”. Start KOneDrive again (“systemctl --user start konedrived”) and try again.", file);
    case Operation::RestoreRevision:
        return i18nc("@info", "KOneDrive stopped before OneDrive answered the restore of “%1”, which may have been made all the same. Start KOneDrive again (“systemctl --user start konedrived”) and look at its versions.", file);
    }
    return QString();
}

QString alreadyWaitingSentence(const QString &file)
{
    return i18nc("@info", "KOneDrive has not yet answered an earlier request for “%1”, so it was not asked again.", file);
}

QString tooManyWaitingSentence(Operation operation, const QString &file, int count)
{
    return i18nc("@info", "%1 requests to KOneDrive are already waiting for an answer, so “%2” was not %3. Try again once some of them have finished.", count, file, wasNotWords(operation));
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

QString notInOneDriveToolTip()
{
    return i18nc("@info:tooltip", "Not in OneDrive yet.");
}

QString serviceNotRunningText()
{
    return i18nc("@action:inmenu", "The KOneDrive service is not running");
}

QString startServiceText()
{
    return i18nc("@action:inmenu", "Start KOneDrive Service");
}

QString serviceNotStartedSentence(const QString &detail)
{
    return i18nc("@info", "The service could not be started: %1", detail);
}

QString serviceStoppedAsItStartedSentence(const QString &detail)
{
    return i18nc("@info", "The service stopped as it started (%1).", detail);
}

} // namespace konedrive
