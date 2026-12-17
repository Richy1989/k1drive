// Shared by the Dolphin plugin tests: sync folders built from real files and
// real extended attributes, a stand-in for k1drived on the private bus, and
// an inotify watch that reports every open.

#pragma once

#include "syncclient.h"

#include <QAction>
#include <QDBusArgument>
#include <QDBusConnection>
#include <QDBusMetaType>
#include <QDBusContext>
#include <QDBusMessage>
#include <QDBusObjectPath>
#include <QDesktopServices>
#include <QDir>
#include <QFile>
#include <QFileInfo>
#include <QHash>
#include <QMutex>
#include <QMutexLocker>
#include <QObject>
#include <QStringList>
#include <QTemporaryDir>
#include <QTest>
#include <QThread>
#include <QTimer>
#include <QUrl>
#include <QVariantMap>

#include <atomic>
#include <cerrno>
#include <cstring>
#include <optional>

#include <fcntl.h>
#include <sys/inotify.h>
#include <sys/xattr.h>
#include <unistd.h>

namespace k1drive
{
/// A revision into Revisions' a(sxsx), as the stand-in sends it.
inline QDBusArgument &operator<<(QDBusArgument &argument, const FileRevision &revision)
{
    argument.beginStructure();
    argument << revision.id << revision.modifiedAt << revision.modifiedBy << revision.size;
    argument.endStructure();
    return argument;
}
} // namespace k1drive

namespace testsupport
{

inline QByteArray native(const QString &path)
{
    return QFile::encodeName(path);
}

inline bool setAttribute(const QString &path, const char *name, const QByteArray &value)
{
    if (::lsetxattr(native(path).constData(), name, value.constData(), value.size(), 0) != 0) {
        qWarning("setting %s on %s: %s", name, qPrintable(path), std::strerror(errno));
        return false;
    }
    return true;
}

inline bool removeAttribute(const QString &path, const char *name)
{
    if (::lremovexattr(native(path).constData(), name) != 0) {
        qWarning("removing %s from %s: %s", name, qPrintable(path), std::strerror(errno));
        return false;
    }
    return true;
}

/// By path, as `setfattr` would: this opens nothing.
inline bool setState(const QString &path, const QByteArray &state)
{
    return setAttribute(path, "user.k1drive.state", state);
}

/// `user.k1drive.sync`, as the daemon writes it on an item with changes
/// waiting to be uploaded; by path, opening nothing.
inline bool setUploadState(const QString &path, const QByteArray &value)
{
    return setAttribute(path, "user.k1drive.sync", value);
}

/// `user.k1drive.item-id`, as the daemon writes it on what OneDrive has.
inline bool setItemId(const QString &path, const QByteArray &id = QByteArrayLiteral("ITEM1"))
{
    return setAttribute(path, "user.k1drive.item-id", id);
}

inline bool markRoot(const QString &dir)
{
    return setAttribute(dir, "user.k1drive.root", QByteArrayLiteral("1c2e4f5a-0b3c-4d5e-8f60-71829a3b4c5d"));
}

/// "Always keep on this device": `user.k1drive.pin` as the mount answers it
/// on a file or a folder a pin holds for; `partial` on a folder with an
/// exception from the pin below it.
inline bool pin(const QString &path, const QByteArray &value = QByteArrayLiteral("1"))
{
    return setAttribute(path, "user.k1drive.pin", value);
}

inline bool unpin(const QString &path)
{
    return removeAttribute(path, "user.k1drive.pin");
}

inline QUrl url(const QString &path)
{
    return QUrl::fromLocalFile(path);
}

/// Whether the entries the action plugin handed over for a menu still wait
/// for the daemon's answer.
inline bool waiting(const QList<QAction *> &actions)
{
    return !actions.isEmpty() && actions.first()->property(k1drive::WaitingProperty).toBool();
}

/// The entries the action plugin handed over for a menu, once the daemon's
/// answer -- or the lack of one -- has set them: those that are shown, in
/// their order. Runs the event loop until then.
inline QList<QAction *> answered(const QList<QAction *> &actions)
{
    if (!QTest::qWaitFor(
            [&actions]() {
                return !waiting(actions);
            },
            2 * k1drive::SyncClient::MenuAnswerTimeoutMs)) {
        qWarning("the entries were never set from an answer");
        return {};
    }
    QList<QAction *> shown;
    for (QAction *action : actions) {
        if (action->isVisible()) {
            shown.append(action);
        }
    }
    return shown;
}

/// A temporary tree of folders and files, removed with it.
class Tree
{
public:
    bool isValid() const
    {
        return m_dir.isValid();
    }

    QString path(const QString &relative) const
    {
        return m_dir.filePath(relative);
    }

    bool dir(const QString &relative)
    {
        return QDir().mkpath(path(relative));
    }

    /// A sync root: a folder carrying `user.k1drive.root`.
    bool root(const QString &relative)
    {
        return dir(relative) && markRoot(path(relative));
    }

    /// An empty regular file, with `user.k1drive.state` set to `state`
    /// unless it is empty. Creating it opens it -- only ever done before
    /// anything watches for opens.
    bool file(const QString &relative, const QByteArray &state = {})
    {
        const QString full = path(relative);
        if (!QDir().mkpath(QFileInfo(full).path())) {
            return false;
        }
        const int fd = ::open(native(full).constData(), O_CREAT | O_WRONLY | O_CLOEXEC, 0644);
        if (fd < 0) {
            qWarning("creating %s: %s", qPrintable(full), std::strerror(errno));
            return false;
        }
        ::close(fd);
        return state.isEmpty() || setState(full, state);
    }

    bool symlink(const QString &target, const QString &relative)
    {
        return ::symlink(native(path(target)).constData(), native(path(relative)).constData()) == 0;
    }

private:
    QTemporaryDir m_dir;
};

/// Stands in for k1drived's `io.github.kartas39.K1Drive.Files` at
/// `/io/github/kartas39/K1Drive/Accounts` on the private session bus, on a connection of
/// its own -- so calls to it really cross the bus -- and on a thread of its
/// own, as the daemon is a process of its own: it answers whether or not the
/// test's event loop runs.
///
/// Pin(as), Unpin(as) and FreeUp(as) each take the whole batch of paths in one call and
/// answer with one aggregate result, not one per path, so there is one
/// `defaultAnswer` for whatever the next call gets -- not one per path, the
/// way the old per-file Hydrate/Dehydrate stand-in needed.
///
/// What a test sets (`defaultAnswer`, `webUrl`, `menuAnswer`, ...) it sets
/// while no call is under way; what the calls leave behind is read through
/// calls() and menuCalls().
class FakeSync : public QObject, protected QDBusContext
{
    Q_OBJECT
    Q_CLASSINFO("D-Bus Interface", "io.github.kartas39.K1Drive.Files")

public:
    struct Answer {
        QString errorName;
        QString message;
        int delayMs = 0;
        /// Pin's `queued`.
        uint queued = 0;
        /// Unpin's `unpinned`.
        uint unpinned = 0;
        /// FreeUp's `files`, `bytes`, `skipped_pinned`.
        uint files = 0;
        qulonglong bytes = 0;
        uint skippedPinned = 0;
        /// A refusal's `path` value: when set, the refusal carries it after its message,
        /// as the daemon's does (`docs/design/desktop.md` §2.4).
        QString refusedPath;
    };

    /// How the next call to Pin or FreeUp is answered; succeeds at once
    /// unless set otherwise. A negative delay never answers at all.
    Answer defaultAnswer;
    /// Delayed answers sent so far.
    std::atomic<int> delayedAnswersSent = 0;
    /// WebUrl's `url`, when `defaultAnswer` is not a refusal.
    QString webUrl = QStringLiteral("https://onedrive.example/item");
    /// Menu's answer. Unset, the stand-in takes every path it is given:
    /// "Always keep" unchecked, "Free up space" enabled, and "Open in
    /// OneDrive" enabled when it is given one path.
    std::optional<QVariantMap> menuAnswer;
    /// Menu answers with this error instead, when it is not empty.
    QString menuErrorName;
    /// How long Menu takes to answer; negative, it never does.
    int menuDelayMs = 0;
    /// Answers of Menu sent so far, delayed or not.
    std::atomic<int> menuAnswersSent = 0;
    /// Revisions' answer, when `defaultAnswer` is not a refusal.
    k1drive::FileRevisions revisions;
    /// RestoreRevision answers with this error instead, when it is not
    /// empty; it is otherwise answered as `defaultAnswer` says.
    QString restoreErrorName;

    FakeSync()
    {
        qDBusRegisterMetaType<k1drive::FileRevision>();
        qDBusRegisterMetaType<QList<k1drive::FileRevision>>();
        moveToThread(&m_thread);
        m_thread.start();
    }

    ~FakeSync() override
    {
        stop();
        m_thread.quit();
        m_thread.wait();
    }

    /// An answer of Menu, key by key.
    static QVariantMap menuOf(const QStringList &paths,
                              const QString &alwaysKeep,
                              const QString &freeUp,
                              const QString &openOnline = QStringLiteral("hidden"),
                              const QString &openOnlinePath = QString(),
                              const QString &freeUpWhy = QString())
    {
        return {{QStringLiteral("paths"), paths},
                {QStringLiteral("always-keep"), alwaysKeep},
                {QStringLiteral("free-up"), freeUp},
                {QStringLiteral("free-up-why"), freeUpWhy},
                {QStringLiteral("open-online"), openOnline},
                {QStringLiteral("open-online-path"), openOnlinePath}};
    }

    /// "Pin a.bin,b.bin" or "FreeUp a.bin,b.bin", in the order calls
    /// arrived. Menu's calls are not among them.
    QStringList calls() const
    {
        const QMutexLocker lock(&m_mutex);
        return m_calls;
    }

    /// The paths each Menu call was given, in the order they arrived.
    QList<QStringList> menuCalls() const
    {
        const QMutexLocker lock(&m_mutex);
        return m_menuCalls;
    }

    static QString connectionName()
    {
        return QStringLiteral("fake-k1drived");
    }

    bool start()
    {
        QDBusConnection bus = QDBusConnection::connectToBus(QDBusConnection::SessionBus, connectionName());
        return bus.isConnected()
            && bus.registerObject(QStringLiteral("/io/github/kartas39/K1Drive/Accounts"), this, QDBusConnection::ExportAllSlots)
            && bus.registerService(QStringLiteral("io.github.kartas39.K1Drive.Daemon"));
    }

    /// Leaves the bus as a daemon that stops does: a call still waiting for
    /// an answer is then answered NoReply by the bus.
    void stop()
    {
        if (!m_stopped.exchange(true)) {
            QDBusConnection::disconnectFromBus(connectionName());
        }
    }

public Q_SLOTS:
    void Pin(const QStringList &paths, const QDBusMessage &message)
    {
        answer(QStringLiteral("Pin"), paths, message, {QVariant::fromValue(defaultAnswer.queued)});
    }

    void Unpin(const QStringList &paths, const QDBusMessage &message)
    {
        answer(QStringLiteral("Unpin"), paths, message, {QVariant::fromValue(defaultAnswer.unpinned)});
    }

    void FreeUp(const QStringList &paths, const QDBusMessage &message)
    {
        answer(QStringLiteral("FreeUp"),
               paths,
               message,
               {QVariant::fromValue(defaultAnswer.files), QVariant::fromValue(defaultAnswer.bytes), QVariant::fromValue(defaultAnswer.skippedPinned)});
    }

    void WebUrl(const QString &path, const QDBusMessage &message)
    {
        answer(QStringLiteral("WebUrl"), {path}, message, {QVariant::fromValue(webUrl)});
    }

    void Revisions(const QString &path, const QDBusMessage &message)
    {
        answer(QStringLiteral("Revisions"), {path}, message, {QVariant::fromValue(revisions.etag), QVariant::fromValue(revisions.revisions)});
    }

    /// Recorded as "RestoreRevision path,etag,id".
    void RestoreRevision(const QString &path, const QString &etag, const QString &revisionId, const QDBusMessage &message)
    {
        if (restoreErrorName.isEmpty()) {
            answer(QStringLiteral("RestoreRevision"), {path, etag, revisionId}, message, {});
            return;
        }
        {
            const QMutexLocker lock(&m_mutex);
            m_calls.append(QStringLiteral("RestoreRevision ") + QStringList{path, etag, revisionId}.join(QLatin1Char(',')));
        }
        message.setDelayedReply(true);
        send(message.createErrorReply(restoreErrorName, QStringLiteral("refused")), 0);
    }

    void Menu(const QStringList &paths, const QDBusMessage &message)
    {
        {
            const QMutexLocker lock(&m_mutex);
            m_menuCalls.append(paths);
        }
        message.setDelayedReply(true);
        if (menuDelayMs < 0) {
            return;
        }
        const bool one = paths.size() == 1;
        const QVariantMap said = menuAnswer
            ? *menuAnswer
            : menuOf(paths, QStringLiteral("off"), QStringLiteral("enabled"), one ? QStringLiteral("enabled") : QStringLiteral("hidden"), one ? paths.first() : QString());
        const QDBusMessage reply = menuErrorName.isEmpty() ? message.createReply(QVariant(said)) : message.createErrorReply(menuErrorName, QStringLiteral("refused"));
        if (menuDelayMs == 0) {
            QDBusConnection(connectionName()).send(reply);
            ++menuAnswersSent;
            return;
        }
        QTimer::singleShot(menuDelayMs, this, [this, reply]() {
            if (!m_stopped) {
                QDBusConnection(connectionName()).send(reply);
                ++menuAnswersSent;
            }
        });
    }

private:
    void answer(const QString &method, const QStringList &paths, const QDBusMessage &message, const QVariantList &results)
    {
        {
            const QMutexLocker lock(&m_mutex);
            m_calls.append(method + QLatin1Char(' ') + paths.join(QLatin1Char(',')));
        }
        const Answer a = defaultAnswer;
        message.setDelayedReply(true);
        if (a.delayMs < 0) {
            return;
        }
        QDBusMessage reply = a.errorName.isEmpty() ? message.createReply(results) : message.createErrorReply(a.errorName, a.message);
        if (!a.errorName.isEmpty() && !a.refusedPath.isEmpty()) {
            reply << QVariant(QVariantMap{{QStringLiteral("path"), a.refusedPath}});
        }
        send(reply, a.delayMs);
    }

    void send(const QDBusMessage &reply, int delayMs)
    {
        if (delayMs == 0) {
            QDBusConnection(connectionName()).send(reply);
            return;
        }
        QTimer::singleShot(delayMs, this, [this, reply]() {
            if (!m_stopped) {
                QDBusConnection(connectionName()).send(reply);
                ++delayedAnswersSent;
            }
        });
    }

    QThread m_thread;
    mutable QMutex m_mutex;
    QStringList m_calls;
    QList<QStringList> m_menuCalls;
    std::atomic<bool> m_stopped = false;
};

/// Just enough of systemd's manager, on the private bus: StartUnit answers
/// with a job, which then ends with `jobResult` -- or is refused with
/// `startErrorName`.
class FakeSystemd : public QObject, protected QDBusContext
{
    Q_OBJECT
    Q_CLASSINFO("D-Bus Interface", "org.freedesktop.systemd1.Manager")

public:
    /// StartUnit is refused with this error when it is not empty.
    QString startErrorName;
    QString startErrorMessage;
    /// What JobRemoved says of the start's job.
    QString jobResult = QStringLiteral("done");
    /// The job ends before StartUnit is answered, not after it as systemd's do.
    bool jobEndsFirst = false;

    FakeSystemd()
    {
        moveToThread(&m_thread);
        m_thread.start();
    }

    ~FakeSystemd() override
    {
        QDBusConnection::disconnectFromBus(connectionName());
        m_thread.quit();
        m_thread.wait();
    }

    static QString connectionName()
    {
        return QStringLiteral("fake-systemd");
    }

    bool start()
    {
        QDBusConnection bus = QDBusConnection::connectToBus(QDBusConnection::SessionBus, connectionName());
        return bus.isConnected() && bus.registerObject(QStringLiteral("/org/freedesktop/systemd1"), this, QDBusConnection::ExportAllSlots)
            && bus.registerService(QStringLiteral("org.freedesktop.systemd1"));
    }

    /// "Subscribe", "ResetFailedUnit k1drived.service",
    /// "StartUnit k1drived.service replace", "Unsubscribe", in the order
    /// they arrived.
    QStringList calls() const
    {
        const QMutexLocker lock(&m_mutex);
        return m_calls;
    }

public Q_SLOTS:
    void Subscribe()
    {
        record(QStringLiteral("Subscribe"));
    }

    void Unsubscribe()
    {
        record(QStringLiteral("Unsubscribe"));
    }

    void ResetFailedUnit(const QString &unit)
    {
        record(QStringLiteral("ResetFailedUnit ") + unit);
    }

    void StartUnit(const QString &unit, const QString &mode, const QDBusMessage &message)
    {
        record(QStringLiteral("StartUnit ") + unit + QLatin1Char(' ') + mode);
        message.setDelayedReply(true);
        QDBusConnection bus(connectionName());
        if (!startErrorName.isEmpty()) {
            bus.send(message.createErrorReply(startErrorName, startErrorMessage));
            return;
        }
        const QDBusObjectPath job(QStringLiteral("/org/freedesktop/systemd1/job/7"));
        QDBusMessage removed =
            QDBusMessage::createSignal(QStringLiteral("/org/freedesktop/systemd1"), QStringLiteral("org.freedesktop.systemd1.Manager"), QStringLiteral("JobRemoved"));
        removed << 7u << QVariant::fromValue(job) << unit << jobResult;
        const QDBusMessage reply = message.createReply(QVariant::fromValue(job));
        if (jobEndsFirst) {
            bus.send(removed);
            bus.send(reply);
            return;
        }
        bus.send(reply);
        // The job ends after the start is answered, as systemd's does.
        QTimer::singleShot(50, this, [removed]() {
            QDBusConnection(connectionName()).send(removed);
        });
    }

private:
    void record(const QString &call)
    {
        const QMutexLocker lock(&m_mutex);
        m_calls.append(call);
    }

    QThread m_thread;
    mutable QMutex m_mutex;
    QStringList m_calls;
};

/// Takes the `https` scheme for as long as it lives: an address the plugin
/// opens lands in `opened`, and no browser is started. Made before anything
/// that could open an address.
class UrlCatcher : public QObject
{
    Q_OBJECT

public:
    QList<QUrl> opened;

    UrlCatcher()
    {
        QDesktopServices::setUrlHandler(QStringLiteral("https"), this, "open");
        QDesktopServices::setUrlHandler(QStringLiteral("http"), this, "open");
    }

    ~UrlCatcher() override
    {
        QDesktopServices::unsetUrlHandler(QStringLiteral("https"));
        QDesktopServices::unsetUrlHandler(QStringLiteral("http"));
    }

public Q_SLOTS:
    void open(const QUrl &url)
    {
        opened.append(url);
    }
};

/// Every open(2) and read(2) of anything directly inside the watched
/// directories, the directories themselves included. IN_OPEN and IN_ACCESS
/// need no privilege.
class OpenWatch
{
public:
    explicit OpenWatch(const QStringList &dirs)
        : m_fd(::inotify_init1(IN_NONBLOCK | IN_CLOEXEC))
    {
        for (const QString &dir : dirs) {
            const int wd = ::inotify_add_watch(m_fd, native(dir).constData(), IN_OPEN | IN_ACCESS | IN_ONLYDIR);
            if (wd < 0) {
                qWarning("watching %s: %s", qPrintable(dir), std::strerror(errno));
                m_valid = false;
            }
            m_dirs.insert(wd, dir);
        }
    }

    ~OpenWatch()
    {
        ::close(m_fd);
    }

    bool isValid() const
    {
        return m_fd >= 0 && m_valid;
    }

    int fd() const
    {
        return m_fd;
    }

    /// What was opened or read since the last call, as paths.
    QStringList take()
    {
        QStringList seen;
        alignas(inotify_event) char buffer[16384];
        for (;;) {
            const ssize_t length = ::read(m_fd, buffer, sizeof buffer);
            if (length <= 0) {
                break;
            }
            for (const char *cursor = buffer; cursor < buffer + length;) {
                const auto *event = reinterpret_cast<const inotify_event *>(cursor);
                cursor += sizeof(inotify_event) + event->len;
                const QString dir = m_dirs.value(event->wd);
                const QString what = event->len ? dir + QLatin1Char('/') + QFile::decodeName(event->name) : dir;
                if (event->mask & IN_OPEN) {
                    seen.append(QStringLiteral("opened ") + what);
                }
                if (event->mask & IN_ACCESS) {
                    seen.append(QStringLiteral("read ") + what);
                }
                if (event->mask & IN_Q_OVERFLOW) {
                    seen.append(QStringLiteral("events lost"));
                }
            }
        }
        return seen;
    }

private:
    int m_fd;
    bool m_valid = true;
    QHash<int, QString> m_dirs;
};

} // namespace testsupport
