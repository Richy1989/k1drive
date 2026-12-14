#include "serviceunit.h"

#include "generated/refusaltexts.h"

#include <QDBusError>
#include <QDBusMessage>
#include <QDBusPendingCallWatcher>
#include <QDBusPendingReply>

namespace konedrive
{

const QString ServiceUnit::Unit = QStringLiteral("konedrived.service");
const QString ServiceUnit::SystemdService = QStringLiteral("org.freedesktop.systemd1");
const QString ServiceUnit::ManagerPath = QStringLiteral("/org/freedesktop/systemd1");
const QString ServiceUnit::ManagerInterface = QStringLiteral("org.freedesktop.systemd1.Manager");

namespace
{
/// What a refused call said: its message, or its name when it has none.
QString detailOf(const QDBusError &error)
{
    return error.message().isEmpty() ? error.name() : error.message();
}
} // namespace

ServiceUnit::ServiceUnit(const QDBusConnection &bus, QObject *parent)
    : QObject(parent)
    , m_bus(bus)
{
    m_limit.setSingleShot(true);
    connect(&m_limit, &QTimer::timeout, this, [this]() {
        end(QString());
    });
}

ServiceUnit::~ServiceUnit()
{
    if (m_subscribed) {
        unsubscribe();
    }
}

void ServiceUnit::start()
{
    if (m_starting) {
        return;
    }
    // A call on a bus that is not there is never sent and never answered:
    // what Qt says of the bus is the reason.
    if (!m_bus.isConnected()) {
        Q_EMIT failed(serviceNotStartedSentence(detailOf(m_bus.lastError())));
        return;
    }
    m_starting = true;
    const quint64 attempt = ++m_attempt;
    // Before StartUnit is sent, so that no end of its job goes by unheard.
    m_bus.connect(SystemdService,
                  ManagerPath,
                  ManagerInterface,
                  QStringLiteral("JobRemoved"),
                  this,
                  SLOT(jobRemoved(uint, QDBusObjectPath, QString, QString)));

    auto *subscribe =
        new QDBusPendingCallWatcher(m_bus.asyncCall(QDBusMessage::createMethodCall(SystemdService, ManagerPath, ManagerInterface, QStringLiteral("Subscribe"))), this);
    connect(subscribe, &QDBusPendingCallWatcher::finished, this, [this](QDBusPendingCallWatcher *finished) {
        finished->deleteLater();
        if (finished->isError()) {
            return;
        }
        // Dolphin is subscribed now: the start under way lets it go at its
        // end, and with none under way any more -- systemd answered after
        // the limit -- it is let go at once.
        if (m_starting) {
            m_subscribed = true;
        } else {
            unsubscribe();
        }
    });
    QDBusMessage reset = QDBusMessage::createMethodCall(SystemdService, ManagerPath, ManagerInterface, QStringLiteral("ResetFailedUnit"));
    reset << Unit;
    m_bus.asyncCall(reset);

    QDBusMessage startUnit = QDBusMessage::createMethodCall(SystemdService, ManagerPath, ManagerInterface, QStringLiteral("StartUnit"));
    startUnit << Unit << QStringLiteral("replace");
    auto *started = new QDBusPendingCallWatcher(m_bus.asyncCall(startUnit), this);
    connect(started, &QDBusPendingCallWatcher::finished, this, [this, attempt](QDBusPendingCallWatcher *finished) {
        finished->deleteLater();
        if (attempt != m_attempt || !m_starting) {
            return;
        }
        const QDBusPendingReply<QDBusObjectPath> reply = *finished;
        if (reply.isError()) {
            end(serviceNotStartedSentence(detailOf(reply.error())));
            return;
        }
        m_job = reply.value().path();
        const auto early = m_endedEarly.constFind(m_job);
        if (early != m_endedEarly.constEnd()) {
            end(failureOf(early.value()));
        }
    });
    m_limit.start(StartLimitMs);
}

void ServiceUnit::jobRemoved(uint, const QDBusObjectPath &job, const QString &unit, const QString &result)
{
    if (!m_starting || unit != Unit) {
        return;
    }
    if (m_job.isEmpty()) {
        m_endedEarly.insert(job.path(), result);
    } else if (job.path() == m_job) {
        end(failureOf(result));
    }
}

void ServiceUnit::end(const QString &failure)
{
    m_limit.stop();
    m_bus.disconnect(SystemdService,
                     ManagerPath,
                     ManagerInterface,
                     QStringLiteral("JobRemoved"),
                     this,
                     SLOT(jobRemoved(uint, QDBusObjectPath, QString, QString)));
    if (m_subscribed) {
        unsubscribe();
    }
    m_starting = false;
    m_subscribed = false;
    m_job.clear();
    m_endedEarly.clear();
    if (!failure.isEmpty()) {
        Q_EMIT failed(failure);
    }
}

void ServiceUnit::unsubscribe()
{
    m_bus.asyncCall(QDBusMessage::createMethodCall(SystemdService, ManagerPath, ManagerInterface, QStringLiteral("Unsubscribe")));
}

QString ServiceUnit::failureOf(const QString &result)
{
    return result == QLatin1String("done") ? QString() : serviceStoppedAsItStartedSentence(result);
}

} // namespace konedrive
