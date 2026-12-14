// The KOneDrive service's unit, konedrived.service, in the user's systemd:
// starting it from the menu, as the window's Start Service does
// (crates/konedrive-window/src/service_unit.rs).
//
// A start is four calls to systemd's manager on the session bus, sent in
// order without waiting for each other: Subscribe, so that systemd says how
// jobs end; ResetFailedUnit, so that a unit that failed before may start
// again (a unit that did not fail refuses it, which changes nothing);
// StartUnit(unit, "replace"), which answers with the start's job; and, once
// that job's JobRemoved has come, Unsubscribe -- only when this Subscribe
// was the one that subscribed Dolphin, so nothing is left behind and no one
// else's subscription is taken away. JobRemoved's result "done" is the
// service on the bus (Type=dbus); any other is a start that failed. With no
// word from systemd within StartLimitMs the start is taken as ended, as the
// window takes it.
//
// Nothing here waits: Dolphin is never held up for systemd.

#pragma once

#include <QDBusConnection>
#include <QDBusObjectPath>
#include <QHash>
#include <QObject>
#include <QString>
#include <QTimer>

namespace konedrive
{

class ServiceUnit : public QObject
{
    Q_OBJECT

public:
    static const QString Unit;
    static const QString SystemdService;
    static const QString ManagerPath;
    static const QString ManagerInterface;
    /// How long a start is waited for before it is taken as ended.
    static constexpr int StartLimitMs = 60000;

    explicit ServiceUnit(const QDBusConnection &bus, QObject *parent = nullptr);
    ~ServiceUnit() override;

    /// Starts the service, unless a start is under way already. failed()
    /// says it when the start fails.
    void start();

Q_SIGNALS:
    /// A message for the user: the start failed, and why.
    void failed(const QString &message);

private Q_SLOTS:
    void jobRemoved(uint id, const QDBusObjectPath &job, const QString &unit, const QString &result);

private:
    /// The start is over: `failure` is the message, empty when it did not fail.
    void end(const QString &failure);
    /// Lets go of the subscription Subscribe made.
    void unsubscribe();
    /// The message for a job of the unit that ended with `result`; empty for "done".
    static QString failureOf(const QString &result);

    QDBusConnection m_bus;
    /// Whether a start is under way.
    bool m_starting = false;
    /// The number of the latest start: an answer to the calls of an earlier
    /// one carries another and is dropped.
    quint64 m_attempt = 0;
    /// Whether a Subscribe of a start subscribed Dolphin, and the start
    /// under way is to let go of it.
    bool m_subscribed = false;
    /// The start's job, once StartUnit has answered; empty before.
    QString m_job;
    /// The results of the unit's jobs that ended before StartUnit answered,
    /// by job.
    QHash<QString, QString> m_endedEarly;
    QTimer m_limit;
};

} // namespace konedrive
