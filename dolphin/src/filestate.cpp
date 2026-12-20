#include "filestate.h"

#include <QFile>
#include <QHash>

#include <cerrno>
#include <climits>
#include <string_view>

#include <sys/stat.h>
#include <sys/xattr.h>
#include <unistd.h>

namespace k1drive
{

ItemState readItemState(const QString &path)
{
    const QByteArray native = QFile::encodeName(path);
    struct stat info {
    };
    if (::lstat(native.constData(), &info) != 0 || !(S_ISREG(info.st_mode) || S_ISDIR(info.st_mode))) {
        return ItemState::NotAnItem;
    }

    // The longest value is "online-only"; anything that does not fit is not
    // a state this plugin knows.
    char value[32];
    const ssize_t size = ::lgetxattr(native.constData(), StateAttribute, value, sizeof value);
    if (size < 0) {
        // ENODATA: no attribute. ENOTSUP: a filesystem without extended
        // attributes, where nothing can be ours either.
        return errno == ERANGE ? ItemState::Unrecognised : ItemState::Unmanaged;
    }

    const std::string_view state(value, static_cast<size_t>(size));
    if (state == "online-only") {
        return ItemState::OnlineOnly;
    }
    if (state == "hydrating") {
        return ItemState::Hydrating;
    }
    if (state == "hydrated") {
        return ItemState::Hydrated;
    }
    return ItemState::Unrecognised;
}

UploadState readUploadState(const QString &path)
{
    const QByteArray native = QFile::encodeName(path);
    // The longest value is "uploading"; anything that does not fit is not
    // one this plugin knows.
    char value[16];
    const ssize_t size = ::lgetxattr(native.constData(), SyncAttribute, value, sizeof value);
    if (size < 0) {
        return UploadState::None;
    }
    const std::string_view state(value, static_cast<size_t>(size));
    if (state == "pending") {
        return UploadState::Pending;
    }
    if (state == "uploading") {
        return UploadState::Uploading;
    }
    if (state == "blocked") {
        return UploadState::Blocked;
    }
    return UploadState::None;
}

Share readShare(const QString &path)
{
    const QByteArray native = QFile::encodeName(path);
    // The longest value is "unknown"; anything that does not fit is not one
    // this plugin knows, and still says the folder is shared.
    char value[16];
    const ssize_t size = ::lgetxattr(native.constData(), SharedAttribute, value, sizeof value);
    if (size < 0) {
        return errno == ERANGE ? Share::Shared : Share::None;
    }
    return std::string_view(value, static_cast<size_t>(size)) == "read" ? Share::ViewOnly : Share::Shared;
}

QStringList shareOverlayNames(Share share)
{
    switch (share) {
    case Share::Shared:
        return {QStringLiteral("emblem-shared")};
    case Share::ViewOnly:
        return {QStringLiteral("emblem-shared"), QStringLiteral("emblem-readonly")};
    case Share::None:
        break;
    }
    return {};
}

bool hasRootMark(const QString &dir)
{
    const QByteArray native = QFile::encodeName(dir);
    return ::lgetxattr(native.constData(), RootAttribute, nullptr, 0) >= 0;
}

Pin readPin(const QString &path)
{
    const QByteArray native = QFile::encodeName(path);
    // The longest value is "partial"; a longer one is a pin all the same.
    char value[16];
    const ssize_t size = ::lgetxattr(native.constData(), PinAttribute, value, sizeof value);
    if (size < 0) {
        return errno == ERANGE ? Pin::Whole : Pin::None;
    }
    return std::string_view(value, static_cast<size_t>(size)) == "partial" ? Pin::Partial : Pin::Whole;
}

std::optional<QString> findRoot(const QString &dir, const RootMarkReader &hasMark)
{
    for (QString current = dir; !current.isEmpty(); current = parentDirectory(current)) {
        if (hasMark(current)) {
            return current;
        }
    }
    return std::nullopt;
}

QString physicalDirectory(const QString &dir)
{
    constexpr int MaxLinks = 40; // Linux's own limit when it resolves a path
    if (!dir.startsWith(QLatin1Char('/'))) {
        return {};
    }
    QStringList resolved; // physical components, none of them a link
    QStringList pending = dir.split(QLatin1Char('/'), Qt::SkipEmptyParts);
    int links = 0;
    while (!pending.isEmpty()) {
        const QString part = pending.takeFirst();
        if (part == QLatin1String(".")) {
            continue;
        }
        if (part == QLatin1String("..")) {
            if (!resolved.isEmpty()) {
                resolved.removeLast();
            }
            continue;
        }
        const QByteArray candidate = QFile::encodeName(QLatin1Char('/') + (resolved + QStringList{part}).join(QLatin1Char('/')));
        struct stat info {
        };
        if (::lstat(candidate.constData(), &info) != 0) {
            return {};
        }
        if (!S_ISLNK(info.st_mode)) {
            resolved.append(part);
            continue;
        }
        if (++links > MaxLinks) {
            return {};
        }
        char target[PATH_MAX];
        const ssize_t length = ::readlink(candidate.constData(), target, sizeof target);
        if (length <= 0 || length == static_cast<ssize_t>(sizeof target)) {
            return {};
        }
        const QString link = QFile::decodeName(QByteArray(target, length));
        if (link.startsWith(QLatin1Char('/'))) {
            resolved.clear();
        }
        pending = link.split(QLatin1Char('/'), Qt::SkipEmptyParts) + pending;
    }
    return QLatin1Char('/') + resolved.join(QLatin1Char('/'));
}

std::optional<QString> rootOf(const QString &dir, const RootMarkReader &hasMark)
{
    const QString physical = physicalDirectory(dir);
    if (physical.isEmpty()) {
        return std::nullopt;
    }
    return findRoot(physical, hasMark);
}

Emblem emblemFor(ItemState state, bool pinned)
{
    switch (state) {
    case ItemState::OnlineOnly:
        // The sweep queues a pinned online-only file for hydration; until
        // that finishes it looks exactly like a file already downloading.
        return pinned ? Emblem::Syncing : Emblem::Cloud;
    case ItemState::Hydrating:
        return Emblem::Syncing;
    case ItemState::Hydrated:
        return pinned ? Emblem::CheckFilled : Emblem::CheckOutline;
    case ItemState::Unmanaged:
    case ItemState::Unrecognised:
    case ItemState::NotAnItem:
        break;
    }
    return Emblem::None;
}

namespace
{
/// A folder's emblem by its state, which says what is below it, and its pin.
Emblem folderEmblem(ItemState state, Pin pin)
{
    /// By its pin: none, partial, whole.
    auto byPin = [pin](Emblem none, Emblem partial, Emblem whole) {
        switch (pin) {
        case Pin::None:
            return none;
        case Pin::Partial:
            return partial;
        case Pin::Whole:
            break;
        }
        return whole;
    };
    switch (state) {
    case ItemState::Hydrating:
        return Emblem::Syncing;
    case ItemState::OnlineOnly:
        // A whole pin downloads what is below: the sweep has it queued.
        return byPin(Emblem::Cloud, Emblem::CloudHalf, Emblem::Syncing);
    case ItemState::Hydrated:
        return byPin(Emblem::CheckOutline, Emblem::CheckHalf, Emblem::CheckFilled);
    case ItemState::Unmanaged:
        return byPin(Emblem::None, Emblem::CheckHalf, Emblem::CheckFilled);
    case ItemState::Unrecognised:
    case ItemState::NotAnItem:
        break;
    }
    return Emblem::None;
}
} // namespace

QStringList overlayNames(Emblem emblem)
{
    // Dolphin accepts absolute Qt resource paths through QIcon::fromTheme().
    // The overlay plugin embeds all seven badges.
    switch (emblem) {
    case Emblem::Cloud:
        return {QStringLiteral(":/k1drive/overlays/online-only.svg")};
    case Emblem::Syncing:
        return {QStringLiteral(":/k1drive/overlays/syncing.svg")};
    case Emblem::CheckOutline:
        return {QStringLiteral(":/k1drive/overlays/locally-available.svg")};
    case Emblem::CheckFilled:
        return {QStringLiteral(":/k1drive/overlays/kept-on-device.svg")};
    case Emblem::CheckHalf:
        return {QStringLiteral(":/k1drive/overlays/partly-kept.svg")};
    case Emblem::CloudHalf:
        return {QStringLiteral(":/k1drive/overlays/partly-kept-online-only.svg")};
    case Emblem::Error:
        return {QStringLiteral(":/k1drive/overlays/upload-blocked.svg")};
    case Emblem::None:
        break;
    }
    return {};
}

namespace
{
QString withoutTrailingSlashes(const QString &path)
{
    QString result = path;
    while (result.size() > 1 && result.endsWith(QLatin1Char('/'))) {
        result.chop(1);
    }
    return result;
}
} // namespace

QString parentDirectory(const QString &path)
{
    const QString trimmed = withoutTrailingSlashes(path);
    const qsizetype slash = trimmed.lastIndexOf(QLatin1Char('/'));
    if (slash < 0 || trimmed == QLatin1String("/")) {
        return {};
    }
    if (slash == 0) {
        return QStringLiteral("/");
    }
    return trimmed.left(slash);
}

QString fileName(const QString &path)
{
    const QString trimmed = withoutTrailingSlashes(path);
    if (trimmed == QLatin1String("/")) {
        return {};
    }
    return trimmed.mid(trimmed.lastIndexOf(QLatin1Char('/')) + 1);
}

QString joinPath(const QString &dir, const QString &name)
{
    return dir.endsWith(QLatin1Char('/')) ? QString(dir + name) : QString(dir + QLatin1Char('/') + name);
}

bool isDirectory(const QString &path)
{
    const QByteArray native = QFile::encodeName(path);
    struct stat info {
    };
    return ::lstat(native.constData(), &info) == 0 && S_ISDIR(info.st_mode);
}

Emblem emblemForItem(ItemState state, bool isDir, Pin pin, UploadState upload)
{
    switch (upload) {
    case UploadState::Pending:
    case UploadState::Uploading:
        return Emblem::Syncing;
    case UploadState::Blocked:
        return Emblem::Error;
    case UploadState::None:
        break;
    }
    return isDir ? folderEmblem(state, pin) : emblemFor(state, pin != Pin::None);
}

Emblem itemEmblem(const QString &path, const PinReader &readPin)
{
    // An item with changes waiting to be uploaded needs nothing else read.
    const UploadState upload = readUploadState(path);
    if (upload != UploadState::None) {
        return emblemForItem(ItemState::NotAnItem, false, Pin::None, upload);
    }
    return emblemForItem(readItemState(path), isDirectory(path), readPin(path));
}

QStringList itemOverlayNames(const QString &path, const PinReader &readPin)
{
    QStringList names = overlayNames(itemEmblem(path, readPin));
    // A folder shared with the account says so beside its state; a file is never one.
    if (isDirectory(path)) {
        names += shareOverlayNames(readShare(path));
    }
    return names;
}

bool anyInSyncFolder(const QStringList &paths, const RootMarkReader &hasRoot)
{
    // A root is looked up once per directory, for the duration of this call
    // only: a selection is usually many items of one folder.
    QHash<QString, bool> known;
    for (const QString &path : paths) {
        // An account's folder itself counts: it is asked about too.
        const QString dir = isDirectory(path) ? path : parentDirectory(path);
        if (dir.isEmpty()) {
            continue;
        }
        auto found = known.find(dir);
        if (found == known.end()) {
            found = known.insert(dir, rootOf(dir, hasRoot).has_value());
        }
        if (found.value()) {
            return true;
        }
    }
    return false;
}

} // namespace k1drive
