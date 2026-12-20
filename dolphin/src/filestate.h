// What a file or a folder in the sync folder is, read from its extended attributes alone.
//
// Everything here answers by path, with lstat(2), lgetxattr(2) and getxattr(2).
// None of them opens anything: reading a file that is not on this computer
// downloads it, so a plugin that opened files to decide what to draw could
// download every file Dolphin shows.

#pragma once

#include <QString>
#include <QStringList>

#include <functional>
#include <optional>

namespace k1drive
{

/// The attribute names, as `crates/k1drive-fs/src/placeholder.rs` defines them.
inline constexpr char StateAttribute[] = "user.k1drive.state";
inline constexpr char RootAttribute[] = "user.k1drive.root";
/// "Always keep on this device": the mount answers it on every item a pin
/// holds for -- the pinned file or folder and everything below it, but an
/// item excepted from a folder's pin (`docs/design/pinning.md`): `1`, and
/// `partial` on a folder with such an exception below it. The item's own
/// answer is the whole of it: nothing above or below the item is read.
inline constexpr char PinAttribute[] = "user.k1drive.pin";
/// Written by the daemon on an item with changes waiting to be uploaded
/// (an unsent change, `docs/design/writes.md` §7): "pending", "uploading" or "blocked";
/// removed once the upload is committed.
inline constexpr char SyncAttribute[] = "user.k1drive.sync";
/// Answered by the mount on a shortcut's directory, a folder shared with the
/// account (`docs/design/shared-folders.md` §4): "write", "read", or
/// "unknown" until the access is read.
inline constexpr char SharedAttribute[] = "user.k1drive.shared";

/// What `user.k1drive.state` says. A folder's says what is below it, at any
/// depth: `hydrating` while a file below it is being downloaded, else
/// `online-only` while a file below it is not on disk, else `hydrated`
/// (`docs/design/desktop.md` §11.1).
enum class ItemState {
    /// A regular file or a directory with no `user.k1drive.state`: not in
    /// OneDrive (yet).
    Unmanaged,
    OnlineOnly,
    Hydrating,
    Hydrated,
    /// The attribute holds a value this plugin does not know.
    Unrecognised,
    /// A symbolic link, anything else that is neither a regular file nor a
    /// directory, or nothing at all.
    NotAnItem,
};

/// What `user.k1drive.sync` says.
enum class UploadState {
    /// No attribute, or a value this plugin does not know: the item's other
    /// attributes decide its emblem.
    None,
    Pending,
    Uploading,
    /// The upload cannot go on until something changes (a name OneDrive
    /// refuses, a full OneDrive, ...).
    Blocked,
};

/// What `user.k1drive.shared` says.
enum class Share {
    /// No attribute: not a folder shared with the account.
    None,
    /// Shared with the account, which may edit it, or whose access is not known.
    Shared,
    /// Shared with the account to view only.
    ViewOnly,
};

/// What `user.k1drive.pin` says.
enum class Pin {
    /// No attribute: no pin holds for the item.
    None,
    /// A pin holds for the item and, for a folder, for everything below it.
    Whole,
    /// A pin holds for the folder, and something below it is excepted from it.
    Partial,
};

/// Following the design (`docs/design/desktop.md` §11.1): the shape says
/// whether everything is on disk -- a check -- or not -- a cloud --, and the
/// green fill whether a pin holds: whole, or with something below excepted.
/// The syncing glyph for an item moving between states, for one pinned but
/// not yet downloaded and for one waiting to be uploaded; an error sign for
/// one whose upload is blocked. A folder shows the same by what is below it.
enum class Emblem {
    None,
    Cloud,
    Syncing,
    CheckOutline,
    CheckFilled,
    /// A folder alone: a pin with something below excepted, all on disk.
    CheckHalf,
    /// A folder alone: a pin with something below excepted, and not on disk.
    CloudHalf,
    Error,
};

/// `path`'s state, a file's or a folder's, from lstat(2) and lgetxattr(2).
/// Never opens `path`, and never follows a symbolic link: a link does not
/// borrow its target's state.
ItemState readItemState(const QString &path);

/// `path`'s upload state, from lgetxattr(2) alone: never opens `path`, and
/// never follows a symbolic link. Read on files and folders alike.
UploadState readUploadState(const QString &path);

/// Whether `dir` itself carries `user.k1drive.root`. Does not follow a
/// symbolic link: links are resolved beforehand (physicalDirectory), so a
/// link to the root counts through that one mechanism only.
bool hasRootMark(const QString &dir);

using RootMarkReader = std::function<bool(const QString &dir)>;

/// The nearest directory at or above `dir` that carries the root mark,
/// walking `dir` as spelled: give it a physical path (below).
std::optional<QString> findRoot(const QString &dir, const RootMarkReader &hasMark = hasRootMark);

/// `dir` with every symbolic link and `.`/`..` in it resolved, as
/// realpath(3) would -- but by lstat(2) and readlink(2) on each component
/// alone, never opening anything. Empty if it cannot be resolved: a
/// component is missing, or there are more than 40 links.
QString physicalDirectory(const QString &dir);

/// The sync root the directory `dir` physically lies in. A symbolic link to
/// the root counts as inside it; a link inside the root that points out of
/// it does not.
std::optional<QString> rootOf(const QString &dir, const RootMarkReader &hasMark = hasRootMark);

/// What `user.k1drive.pin` on `path` itself -- a file or a folder, never
/// following a symbolic link -- says. Any value but `partial` is a whole pin.
Pin readPin(const QString &path);

using PinReader = std::function<Pin(const QString &path)>;

/// A file's emblem by `state`, following `pinned` (whether a pin holds for
/// it) for the two hydrated cases and for an online-only file the sweep has
/// queued.
Emblem emblemFor(ItemState state, bool pinned);

/// Whether `path`, by lstat(2) without following it, is a directory.
bool isDirectory(const QString &path);

/// The emblem for an item that may be a directory. An upload waiting or
/// under way shows the syncing glyph and a blocked one the error sign,
/// whatever else holds; for a folder, an upload below it does too. Otherwise
/// a directory shows the syncing glyph while a file below it is being
/// downloaded. Then, while a file below it is not on disk: the cloud without
/// a pin, the half-green cloud with a partial one, and the syncing glyph with
/// a whole one, which downloads it. With every file below on disk: the
/// outline check without a pin, the half-filled check with a partial one and
/// the filled check with a whole one. One with no state shows a check by its
/// pin alone, and nothing without one. A file follows `emblemFor`.
Emblem emblemForItem(ItemState state, bool isDir, Pin pin, UploadState upload = UploadState::None);

/// `path`'s emblem, from its own attributes alone: its upload state first,
/// and only without one its state and pin.
Emblem itemEmblem(const QString &path, const PinReader &readPin = k1drive::readPin);

/// The overlay icon names Dolphin draws for `emblem`; empty for `Emblem::None`.
QStringList overlayNames(Emblem emblem);

/// What `user.k1drive.shared` on the directory `path` itself says, by
/// lgetxattr(2): never opens it and never follows a symbolic link.
Share readShare(const QString &path);

/// The theme's emblems Dolphin draws beside the state's for `share`:
/// `emblem-shared` on a folder shared with the account, and `emblem-readonly`
/// too on one shared to view only; empty for `Share::None`.
QStringList shareOverlayNames(Share share);

/// Every overlay `path` gets: its emblem's (`itemEmblem`), and on a directory
/// its share's.
QStringList itemOverlayNames(const QString &path, const PinReader &readPin = k1drive::readPin);

/// The icon of "Always keep on this device"; "Free up space" keeps the cloud
/// icon it always had.
inline constexpr char AlwaysKeepIcon[] = "window-pin";
inline constexpr char FreeUpSpaceIcon[] = "cloudstatus";
inline constexpr char OpenOnlineIcon[] = "internet-services";
inline constexpr char RevisionHistoryIcon[] = "view-history";
inline constexpr char StartServiceIcon[] = "media-playback-start";

/// `/a/b` for `/a/b/c`, `/` for `/a`, empty for `/` or a relative name.
QString parentDirectory(const QString &path);
/// The last component of `path`, empty if there is none.
QString fileName(const QString &path);
QString joinPath(const QString &dir, const QString &name);

/// Whether any of `paths` lies in a sync folder, or is one, by the marks
/// alone: the nearest directory at or above it carries the root mark
/// (rootOf). The context menu asks the daemon only then, so a right click
/// anywhere else costs no call; everything else about the menu is the
/// daemon's answer (SyncClient::menu).
bool anyInSyncFolder(const QStringList &paths, const RootMarkReader &hasRoot = hasRootMark);

} // namespace k1drive
