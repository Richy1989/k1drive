#include "syncclient.h"

#include "generated/refusaltexts.h"

#include <KLocalizedString>

#include <QDBusArgument>
#include <QDBusConnectionInterface>
#include <QDBusError>
#include <QDBusMessage>
#include <QDBusPendingCallWatcher>
#include <QDBusPendingReply>
#include <QDBusReply>
#include <QTimer>

#include <memory>

namespace k1drive
{

namespace
{

/// The path a refusal is about, when it names one among its values: the error's second
/// argument, an `a{sv}`, under `path` (`docs/design/desktop.md` §2.4). Empty otherwise.
QString refusedPath(const QDBusMessage &error)
{
    const QList<QVariant> arguments = error.arguments();
    if (arguments.size() < 2 || arguments.at(1).userType() != qMetaTypeId<QDBusArgument>()) {
        return {};
    }
    const QDBusArgument values = arguments.at(1).value<QDBusArgument>();
    if (values.currentSignature() != QLatin1String("a{sv}")) {
        return {};
    }
    return qdbus_cast<QVariantMap>(values).value(QStringLiteral("path")).toString();
}

} // namespace

const QString SyncClient::ServiceName = QStringLiteral("io.github.kartas39.K1Drive.Daemon");
const QString SyncClient::ObjectPath = QStringLiteral("/io/github/kartas39/K1Drive/Accounts");
const QString SyncClient::InterfaceName = QStringLiteral("io.github.kartas39.K1Drive.Files");

namespace
{
struct Request {
    Operation operation;
    /// The name of the service the refusals name.
    QString service;
    qsizetype unanswered = 0;
    QList<Failure> unreported;
    QTimer *timer = nullptr;
};
} // namespace

SyncClient::SyncClient(const QDBusConnection &bus, QObject *parent)
    : QObject(parent)
    , m_bus(bus)
{
}

namespace
{
MenuAnswer::Offer offerFrom(const QString &value)
{
    if (value == QLatin1String("enabled")) {
        return MenuAnswer::Offer::Enabled;
    }
    if (value == QLatin1String("disabled")) {
        return MenuAnswer::Offer::Disabled;
    }
    return MenuAnswer::Offer::Hidden;
}

/// A value of the map as itself: QtDBus leaves a container inside a variant
/// as a QDBusArgument unless it knows the type.
template<typename T>
T valueOf(const QVariant &value)
{
    return value.userType() == qMetaTypeId<QDBusArgument>() ? qdbus_cast<T>(value.value<QDBusArgument>()) : value.value<T>();
}
} // namespace

MenuAnswer menuAnswerFrom(const QVariantMap &answer)
{
    MenuAnswer result;
    result.paths = valueOf<QStringList>(answer.value(QStringLiteral("paths")));
    if (!result.paths.isEmpty()) {
        const QString keep = answer.value(QStringLiteral("always-keep")).toString();
        if (keep == QLatin1String("off")) {
            result.alwaysKeep = MenuAnswer::AlwaysKeep::Off;
        } else if (keep == QLatin1String("on")) {
            result.alwaysKeep = MenuAnswer::AlwaysKeep::On;
        }
        result.freeUp = offerFrom(answer.value(QStringLiteral("free-up")).toString());
    }
    if (result.freeUp == MenuAnswer::Offer::Disabled) {
        const QString why = answer.value(QStringLiteral("free-up-why")).toString();
        if (why == QLatin1String("not-uploaded")) {
            result.freeUpWhy = MenuAnswer::FreeUpWhy::NotUploaded;
        }
    }
    result.openOnlinePath = answer.value(QStringLiteral("open-online-path")).toString();
    if (!result.openOnlinePath.isEmpty()) {
        result.openOnline = offerFrom(answer.value(QStringLiteral("open-online")).toString());
    }
    // Revisions() is called with the one path of `paths`.
    if (result.paths.size() == 1) {
        result.revisionHistory = offerFrom(answer.value(QStringLiteral("revision-history")).toString());
    }
    result.service = serviceName(answer.value(QStringLiteral("service")).toString());
    return result;
}

const QDBusArgument &operator>>(const QDBusArgument &argument, FileRevision &revision)
{
    argument.beginStructure();
    argument >> revision.id >> revision.modifiedAt >> revision.modifiedBy >> revision.size;
    argument.endStructure();
    return argument;
}

namespace
{
/// `call` sent on `bus` -- or, with no session bus, never sent: then the
/// answer is an error already, which a watcher hands over as any other, on
/// the event loop. A call that was never sent is never answered, and a
/// watcher of it never says it finished: whoever waits for it would wait
/// for good.
QDBusPendingCall sent(const QDBusConnection &bus, const QDBusMessage &call, int timeout)
{
    if (!bus.isConnected()) {
        return QDBusPendingCall::fromError(
            QDBusError(QDBusError::Disconnected, i18nc("@info the reason a call to K1Drive failed", "there is no session bus, so K1Drive was not asked")));
    }
    return bus.asyncCall(call, timeout);
}

/// The answer of Revisions, if it is one: an eTag and a(sxsx).
std::optional<FileRevisions> revisionsFrom(const QDBusMessage &reply)
{
    const QList<QVariant> arguments = reply.arguments();
    if (reply.signature() != QLatin1String("sa(sxsx)") || arguments.size() != 2) {
        return std::nullopt;
    }
    return FileRevisions{arguments.at(0).toString(), qdbus_cast<QList<FileRevision>>(arguments.at(1).value<QDBusArgument>())};
}

/// The service whose versions RevisionDialog shows: OneDrive's alone, since Files.Menu
/// offers "Version History…" for no other.
QString revisionsService()
{
    return serviceName(QStringLiteral("onedrive"));
}
} // namespace

void SyncClient::askRevisions(const QString &path, QObject *context, const std::function<void(const std::optional<FileRevisions> &, const QString &why)> &answered)
{
    QDBusMessage call = QDBusMessage::createMethodCall(ServiceName, ObjectPath, InterfaceName, QStringLiteral("Revisions"));
    call << path;
    auto *watcher = new QDBusPendingCallWatcher(sent(m_bus, call, CallTimeout), context);
    connect(watcher, &QDBusPendingCallWatcher::finished, context, [path, answered](QDBusPendingCallWatcher *finished) {
        finished->deleteLater();
        const QDBusMessage reply = finished->reply();
        if (reply.type() == QDBusMessage::ErrorMessage) {
            answered(std::nullopt, refusalText(Operation::RevisionHistory, {path, reply.errorName(), reply.errorMessage(), revisionsService()}));
            return;
        }
        const std::optional<FileRevisions> revisions = revisionsFrom(reply);
        if (!revisions) {
            const QString signature = reply.signature();
            answered(std::nullopt,
                     refusalText(Operation::RevisionHistory, {path, QStringLiteral("org.freedesktop.DBus.Error.InvalidSignature"), signature, revisionsService()}));
            return;
        }
        answered(revisions, QString());
    });
}

void SyncClient::restoreRevision(const QString &path, const QString &etag, const QString &revisionId, QObject *context, const std::function<void(const QString &why)> &answered)
{
    QDBusMessage call = QDBusMessage::createMethodCall(ServiceName, ObjectPath, InterfaceName, QStringLiteral("RestoreRevision"));
    call << path << etag << revisionId;
    auto *watcher = new QDBusPendingCallWatcher(sent(m_bus, call, CallTimeout), context);
    connect(watcher, &QDBusPendingCallWatcher::finished, context, [path, answered](QDBusPendingCallWatcher *finished) {
        finished->deleteLater();
        const QDBusMessage reply = finished->reply();
        if (reply.type() == QDBusMessage::ErrorMessage) {
            answered(refusalText(Operation::RestoreRevision, {path, reply.errorName(), reply.errorMessage(), revisionsService()}));
        } else {
            answered(QString());
        }
    });
}

bool SyncClient::isDaemonOffTheBus() const
{
    const QDBusConnectionInterface *busDaemon = m_bus.isConnected() ? m_bus.interface() : nullptr;
    if (!busDaemon) {
        return false;
    }
    // NameHasOwner: answered by the bus itself, and it starts nothing.
    const QDBusReply<bool> owned = busDaemon->isServiceRegistered(ServiceName);
    return owned.isValid() && !owned.value();
}

void SyncClient::askMenu(const QStringList &paths, QObject *context, const std::function<void(const std::optional<MenuAnswer> &)> &answered)
{
    QDBusMessage call = QDBusMessage::createMethodCall(ServiceName, ObjectPath, InterfaceName, QStringLiteral("Menu"));
    call << paths;
    // A right click is not a request for the daemon: it is never started for it.
    call.setAutoStartService(false);
    // A call that was never sent is never answered, and no reply timeout runs
    // for it: with no session bus the pending call is empty, and it says it is
    // an error. (So does one the bus has refused already.) Either way the
    // answer is "offers nothing", handed over as any other answer is: later,
    // on the event loop, and only while the context lives.
    if (m_bus.isConnected()) {
        const QDBusPendingCall pending = m_bus.asyncCall(call, MenuAnswerTimeoutMs);
        if (!pending.isError()) {
            // The watcher is the context's: it goes with it, and with it the answer.
            auto *watcher = new QDBusPendingCallWatcher(pending, context);
            connect(watcher, &QDBusPendingCallWatcher::finished, context, [answered](QDBusPendingCallWatcher *finished) {
                finished->deleteLater();
                const QDBusPendingReply<QVariantMap> reply = *finished;
                if (reply.isError()) {
                    answered(std::nullopt);
                } else {
                    answered(menuAnswerFrom(reply.value()));
                }
            });
            return;
        }
    }
    QTimer::singleShot(0, context, [answered]() {
        answered(std::nullopt);
    });
}

void SyncClient::start(Operation operation, const QStringList &paths, const QString &service)
{
    // RevisionDialog's calls are askRevisions() and restoreRevision().
    if (paths.isEmpty() || operation == Operation::RevisionHistory || operation == Operation::RestoreRevision) {
        return;
    }

    // WebUrl takes one path; "Open in <service>" is never offered for more.
    const QStringList asked = operation == Operation::OpenOnline ? paths.mid(0, 1) : paths;
    QStringList toSend;
    QSet<QString> sending;
    QList<Failure> notSent;
    for (const QString &path : asked) {
        if (m_waiting.contains(path) || sending.contains(path)) {
            notSent.append({path, QString::fromLatin1(AlreadyWaitingError), QString(), service});
        } else if (m_waiting.size() + toSend.size() >= MaxCallsInFlight) {
            notSent.append({path, QString::fromLatin1(TooManyWaitingError), QString(), service});
        } else {
            toSend.append(path);
            sending.insert(path);
        }
    }

    auto request = std::make_shared<Request>();
    request->operation = operation;
    request->service = service;
    request->unanswered = toSend.size();
    request->unreported = notSent;
    request->timer = new QTimer(this);
    request->timer->setSingleShot(true);
    request->timer->setInterval(ReportDelayMs);

    const auto report = [this, request]() {
        request->timer->stop();
        if (request->unreported.isEmpty()) {
            return;
        }
        const QString message = failureSummary(request->operation, request->unreported);
        request->unreported.clear();
        Q_EMIT failed(message);
    };
    connect(request->timer, &QTimer::timeout, this, report);

    if (toSend.isEmpty()) {
        report();
        request->timer->deleteLater();
        return;
    }
    if (!notSent.isEmpty()) {
        request->timer->start();
    }

    // One call for the whole batch: Pin(as), Unpin(as) and FreeUp(as) each
    // answer with one aggregate result, not one per path.
    QString method;
    switch (operation) {
    case Operation::AlwaysKeep:
        method = QStringLiteral("Pin");
        break;
    case Operation::Unpin:
        method = QStringLiteral("Unpin");
        break;
    case Operation::FreeUpSpace:
        method = QStringLiteral("FreeUp");
        break;
    case Operation::OpenOnline:
        method = QStringLiteral("WebUrl");
        break;
    case Operation::RevisionHistory:
    case Operation::RestoreRevision:
        // Not made here: left above.
        return;
    }
    QDBusMessage call = QDBusMessage::createMethodCall(ServiceName, ObjectPath, InterfaceName, method);
    if (operation == Operation::OpenOnline) {
        call << toSend.first();
    } else {
        call << toSend;
    }
    for (const QString &path : std::as_const(toSend)) {
        m_waiting.insert(path);
    }
    auto *watcher = new QDBusPendingCallWatcher(sent(m_bus, call, CallTimeout), this);
    connect(watcher, &QDBusPendingCallWatcher::finished, this, [this, request, report, toSend, operation](QDBusPendingCallWatcher *finished) {
        finished->deleteLater();
        for (const QString &path : toSend) {
            m_waiting.remove(path);
        }
        const QDBusPendingReply<> reply = *finished;
        request->unanswered -= toSend.size();
        if (reply.isError()) {
            // The file the refusal names goes first: the summary words a reason for the
            // first file it happened to.
            QStringList refused = toSend;
            const QString named = refusedPath(finished->reply());
            if (refused.removeOne(named)) {
                refused.prepend(named);
            }
            for (const QString &path : std::as_const(refused)) {
                request->unreported.append({path, reply.error().name(), reply.error().message(), request->service});
            }
            // Reported soon -- but not before the not-sent refusals above,
            // which is why the timer is only started if it is not already.
            if (!request->timer->isActive()) {
                request->timer->start();
            }
        } else if (operation == Operation::OpenOnline) {
            const QDBusPendingReply<QString> urlReply = *finished;
            Q_EMIT webUrlReady(toSend.first(), urlReply.argumentAt<0>());
        }
        if (request->unanswered == 0) {
            report();
            request->timer->deleteLater();
        }
    });
}

} // namespace k1drive
