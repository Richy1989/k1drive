// The context menu plugin as KFileItemActions loads and uses it
// (kio src/widgets/kfileitemactions.cpp), against a stand-in for konedrived
// on a private session bus.

#include "syncclient.h"
#include "testsupport.h"

#include <KAbstractFileItemActionPlugin>
#include <KFileItem>
#include <KFileItemActions>
#include <KFileItemListProperties>
#include <KPluginFactory>
#include <KPluginMetaData>

#include <QAction>
#include <QDBusConnection>
#include <QDBusConnectionInterface>
#include <QElapsedTimer>
#include <QLabel>
#include <QLocale>
#include <QMenu>
#include <QMessageBox>
#include <QPushButton>
#include <QScopeGuard>
#include <QSignalSpy>
#include <QStandardPaths>
#include <QTest>
#include <QTreeWidget>
#include <QWidget>

#include <memory>

#include <sys/stat.h>

using namespace testsupport;

namespace
{
const QString AlwaysKeep = QStringLiteral("konedrive_always_keep");
const QString FreeUp = QStringLiteral("konedrive_free_up_space");
const QString Section = QStringLiteral("konedrive_section");
const QString OpenOnline = QStringLiteral("konedrive_open_online");
const QString RevisionHistory = QStringLiteral("konedrive_revision_history");
const QString SectionEnd = QStringLiteral("konedrive_section_end");
const QString NotRunning = QStringLiteral("konedrive_service_not_running");
const QString StartService = QStringLiteral("konedrive_start_service");
const QString DaemonService = QStringLiteral("org.konedrive.Daemon");
} // namespace

class ActionPluginTest : public QObject
{
    Q_OBJECT

    std::unique_ptr<FakeSync> m_fake;
    /// Takes every address the plugin opens: no test starts a browser.
    std::unique_ptr<UrlCatcher> m_urls;

    bool startFake()
    {
        m_fake = std::make_unique<FakeSync>();
        return m_fake->start();
    }

    /// As KFileItemActions does it.
    KAbstractFileItemActionPlugin *createPlugin()
    {
        const KPluginMetaData metaData(QStringLiteral(KONEDRIVE_ACTIONS_PLUGIN));
        return KPluginFactory::instantiatePlugin<KAbstractFileItemActionPlugin>(metaData, this).plugin;
    }

    static KFileItemListProperties selection(const QStringList &paths)
    {
        KFileItemList items;
        for (const QString &path : paths) {
            items.append(KFileItem(url(path), QStringLiteral("application/octet-stream")));
        }
        return KFileItemListProperties(items);
    }

    static QStringList names(const QList<QAction *> &actions)
    {
        QStringList result;
        for (const QAction *action : actions) {
            result.append(action->objectName());
        }
        return result;
    }

    static QAction *find(const QList<QAction *> &actions, const QString &name)
    {
        for (QAction *action : actions) {
            if (action->objectName() == name) {
                return action;
            }
        }
        return nullptr;
    }

private Q_SLOTS:
    void initTestCase()
    {
        QStandardPaths::setTestModeEnabled(true);
        m_urls = std::make_unique<UrlCatcher>();
        QVERIFY(createPlugin());
    }

    void cleanupTestCase()
    {
        m_urls.reset();
    }

    void cleanup()
    {
        m_fake.reset();
        m_urls->opened.clear();
    }

    void theEntriesAreWhatTheDaemonAnswers_data()
    {
        QTest::addColumn<bool>("taken"); // whether `paths` of the answer holds the selected file
        QTest::addColumn<QString>("alwaysKeep");
        QTest::addColumn<QString>("freeUp");
        QTest::addColumn<QString>("freeUpWhy");
        QTest::addColumn<QString>("openOnline");
        QTest::addColumn<QStringList>("expected");
        QTest::addColumn<bool>("keepChecked");
        QTest::addColumn<bool>("freeUpEnabled");
        QTest::addColumn<QString>("freeUpToolTip");
        QTest::addColumn<bool>("openOnlineEnabled");

        const QString hidden = QStringLiteral("hidden");
        const QString enabled = QStringLiteral("enabled");
        const QString disabled = QStringLiteral("disabled");
        const QString off = QStringLiteral("off");
        const QString none;
        const QStringList keepAndFreeUp{Section, AlwaysKeep, FreeUp, SectionEnd};
        QTest::newRow("nothing") << false << hidden << hidden << none << hidden << QStringList() << false << false << none << false;
        QTest::newRow("always keep, unchecked") << true << off << hidden << none << hidden << QStringList{Section, AlwaysKeep, SectionEnd} << false << false << none << false;
        QTest::newRow("always keep checked, free up, open") << true << QStringLiteral("on") << enabled << none << enabled
                                                            << QStringList{Section, AlwaysKeep, FreeUp, OpenOnline, SectionEnd} << true << true << none << true;
        QTest::newRow("free up: not uploaded") << true << off << disabled << QStringLiteral("not-uploaded") << hidden << keepAndFreeUp << false << false
                                               << QStringLiteral("Not uploaded yet: freeing it up would lose the changes made here.") << false;
        QTest::newRow("free up refused for a reason this plugin does not know")
            << true << off << disabled << QStringLiteral("something-new") << hidden << keepAndFreeUp << false << false << none << false;
        // A reason is for a disabled entry alone.
        QTest::newRow("a reason on an enabled entry") << true << off << enabled << QStringLiteral("not-uploaded") << hidden << keepAndFreeUp << false << true << none << false;
        QTest::newRow("not in OneDrive yet") << true << off << hidden << none << disabled << QStringList{Section, AlwaysKeep, OpenOnline, SectionEnd} << false << false << none
                                             << false;
        QTest::newRow("open in OneDrive alone") << false << hidden << hidden << none << enabled << QStringList{Section, OpenOnline, SectionEnd} << false << false << none << true;
        QTest::newRow("values this plugin does not know") << true << QStringLiteral("sideways") << QStringLiteral("perhaps") << none << QStringLiteral("later") << QStringList()
                                                          << false << false << none << false;
        // Entries with nothing to call the daemon with are not shown.
        QTest::newRow("entries, and no paths for them") << false << QStringLiteral("on") << enabled << none << hidden << QStringList() << false << false << none << false;
    }

    /// When the answer comes the plugin shows what Menu says, each value of
    /// each key, and decides nothing from the marks: the file here is
    /// online-only and carries no pin, whatever the answer says.
    void theEntriesAreWhatTheDaemonAnswers()
    {
        QFETCH(bool, taken);
        QFETCH(QString, alwaysKeep);
        QFETCH(QString, freeUp);
        QFETCH(QString, freeUpWhy);
        QFETCH(QString, openOnline);
        QFETCH(QStringList, expected);
        QFETCH(bool, keepChecked);
        QFETCH(bool, freeUpEnabled);
        QFETCH(QString, freeUpToolTip);
        QFETCH(bool, openOnlineEnabled);

        Tree tree;
        QVERIFY(tree.root(QStringLiteral("OneDrive")));
        QVERIFY(tree.file(QStringLiteral("OneDrive/doc.bin"), "online-only"));
        const QString doc = tree.path(QStringLiteral("OneDrive/doc.bin"));
        QVERIFY(startFake());
        m_fake->menuAnswer = FakeSync::menuOf(taken ? QStringList{doc} : QStringList(), alwaysKeep, freeUp, openOnline, doc, freeUpWhy);

        const QList<QAction *> actions = answered(createPlugin()->actions(selection({doc}), nullptr));
        QCOMPARE(names(actions), expected);
        QCOMPARE(m_fake->menuCalls(), QList<QStringList>{{doc}});
        if (QAction *keep = find(actions, AlwaysKeep)) {
            QCOMPARE(keep->text(), QStringLiteral("Always Keep on This Device"));
            QVERIFY(keep->isCheckable());
            QCOMPARE(keep->isChecked(), keepChecked);
            QVERIFY(keep->isEnabled());
        }
        if (QAction *free = find(actions, FreeUp)) {
            QCOMPARE(free->text(), QStringLiteral("Free Up Space"));
            QCOMPARE(free->isEnabled(), freeUpEnabled);
            // With no reason the plugin knows there are no words of its
            // own: Qt then shows the entry's text.
            QCOMPARE(free->toolTip(), freeUpToolTip.isEmpty() ? QStringLiteral("Free Up Space") : freeUpToolTip);
        }
        if (QAction *online = find(actions, OpenOnline)) {
            QCOMPARE(online->text(), QStringLiteral("Open in OneDrive"));
            QCOMPARE(online->isEnabled(), openOnlineEnabled);
            if (!openOnlineEnabled) {
                QCOMPARE(online->toolTip(), QStringLiteral("Not in OneDrive yet."));
            }
        }
    }

    /// actions() never waits for the daemon: it hands the entries over at
    /// once, waiting -- the heading and the four of them, shown, disabled,
    /// unchecked -- and a click on one asks the daemon for nothing. The
    /// answer sets them when it comes.
    void theEntriesWaitForTheAnswer()
    {
        Tree tree;
        QVERIFY(tree.root(QStringLiteral("OneDrive")));
        QVERIFY(tree.file(QStringLiteral("OneDrive/doc.bin"), "hydrated"));
        QVERIFY(testsupport::pin(tree.path(QStringLiteral("OneDrive/doc.bin"))));
        const QString doc = tree.path(QStringLiteral("OneDrive/doc.bin"));
        QVERIFY(startFake());
        m_fake->menuDelayMs = 700;
        m_fake->menuAnswer = FakeSync::menuOf({doc}, QStringLiteral("on"), QStringLiteral("enabled"), QStringLiteral("enabled"), doc);

        KAbstractFileItemActionPlugin *plugin = createPlugin();
        QElapsedTimer clock;
        clock.start();
        const QList<QAction *> actions = plugin->actions(selection({doc}), nullptr);
        const qint64 took = clock.elapsed();
        QVERIFY2(took < m_fake->menuDelayMs / 2, qPrintable(QStringLiteral("actions() took %1 ms").arg(took)));

        QCOMPARE(names(actions), (QStringList{Section, AlwaysKeep, FreeUp, OpenOnline, RevisionHistory, SectionEnd}));
        QVERIFY(waiting(actions));
        QVERIFY(actions.first()->isSeparator() && actions.first()->isVisible());
        QCOMPARE(actions.first()->text(), QStringLiteral("OneDrive"));
        for (const QString &name : {AlwaysKeep, FreeUp, OpenOnline, RevisionHistory}) {
            QAction *action = find(actions, name);
            QVERIFY2(action->isVisible() && !action->isEnabled() && !action->isChecked(), qPrintable(name));
            // A click before the answer: on the entry as it is, which is
            // disabled, and its signal all the same -- there is nothing yet
            // to ask the daemon with.
            action->trigger();
            Q_EMIT action->triggered(true);
        }
        QTRY_COMPARE(m_fake->menuCalls(), QList<QStringList>{{doc}});
        QTest::qWait(200);
        QVERIFY(waiting(actions));
        QCOMPARE(m_fake->calls(), QStringList());

        QCOMPARE(names(answered(actions)), (QStringList{Section, AlwaysKeep, FreeUp, OpenOnline, SectionEnd}));
        QVERIFY(find(actions, AlwaysKeep)->isEnabled() && find(actions, AlwaysKeep)->isChecked());
        QVERIFY(find(actions, FreeUp)->isEnabled() && find(actions, OpenOnline)->isEnabled());
        // Setting the entries asked for nothing either.
        QCOMPARE(m_fake->calls(), QStringList());
        find(actions, FreeUp)->trigger();
        QTRY_COMPARE(m_fake->calls(), QStringList{QStringLiteral("FreeUp ") + doc});
    }

    /// The heading, "Open in …" and its tooltip name the service the answer
    /// names; the next menu names it while it waits for its own answer.
    void theEntriesNameTheServiceOfTheAnswer()
    {
        Tree tree;
        QVERIFY(tree.root(QStringLiteral("Google Drive")));
        QVERIFY(tree.file(QStringLiteral("Google Drive/doc.bin"), "online-only"));
        const QString doc = tree.path(QStringLiteral("Google Drive/doc.bin"));
        QVERIFY(startFake());
        QVariantMap answer = FakeSync::menuOf({doc}, QStringLiteral("off"), QStringLiteral("hidden"), QStringLiteral("disabled"), doc);
        answer.insert(QStringLiteral("service"), QStringLiteral("google-drive"));
        m_fake->menuAnswer = answer;

        KAbstractFileItemActionPlugin *plugin = createPlugin();
        const QList<QAction *> actions = answered(plugin->actions(selection({doc}), nullptr));
        QCOMPARE(actions.first()->text(), QStringLiteral("Google Drive"));
        QAction *online = find(actions, OpenOnline);
        QVERIFY(online);
        QCOMPARE(online->text(), QStringLiteral("Open in Google Drive"));
        QCOMPARE(online->toolTip(), QStringLiteral("Not in Google Drive yet."));

        m_fake->menuDelayMs = 300;
        const QList<QAction *> next = plugin->actions(selection({doc}), nullptr);
        QVERIFY(waiting(next));
        QCOMPARE(next.first()->text(), QStringLiteral("Google Drive"));
        QCOMPARE(find(next, OpenOnline)->text(), QStringLiteral("Open in Google Drive"));
        answered(next);
    }

    /// The entries of a menu can be gone before its answer comes -- the
    /// window closed, the next menu built, the plugin unloaded: the answer
    /// then touches nothing, and the next menu is set from its own.
    void anAnswerAfterTheMenuIsGoneTouchesNothing()
    {
        Tree tree;
        QVERIFY(tree.root(QStringLiteral("OneDrive")));
        QVERIFY(tree.file(QStringLiteral("OneDrive/doc.bin"), "online-only"));
        const QString doc = tree.path(QStringLiteral("OneDrive/doc.bin"));
        QVERIFY(startFake());
        m_fake->menuDelayMs = 300;
        const auto afterTheAnswer = [this](int sent) {
            return QTest::qWaitFor([this, sent]() {
                return m_fake->menuAnswersSent == sent;
            }) && (QTest::qWait(200), true);
        };

        // The window the entries were made for is closed.
        KAbstractFileItemActionPlugin *plugin = createPlugin();
        auto window = std::make_unique<QWidget>();
        QPointer<QAction> heading = plugin->actions(selection({doc}), window.get()).first();
        QVERIFY(heading);
        window.reset();
        QVERIFY(!heading);
        QVERIFY(afterTheAnswer(1));

        // The next menu is built before the answer to this one.
        const QList<QAction *> first = plugin->actions(selection({doc}), nullptr);
        heading = first.first();
        const QList<QAction *> second = plugin->actions(selection({doc}), nullptr);
        QVERIFY(!heading);
        QCOMPARE(names(answered(second)), (QStringList{Section, AlwaysKeep, FreeUp, OpenOnline, SectionEnd}));
        QVERIFY(afterTheAnswer(3));
        QVERIFY(find(second, AlwaysKeep)->isEnabled() && !waiting(second));

        // The plugin goes while its menu waits.
        heading = plugin->actions(selection({doc}), nullptr).first();
        delete plugin;
        QVERIFY(!heading);
        QVERIFY(afterTheAnswer(4));
        QCOMPARE(m_fake->calls(), QStringList());
    }

    void noAnswerHidesTheEntries_data()
    {
        QTest::addColumn<QString>("daemon");
        QTest::newRow("never answers") << QStringLiteral("silent");
        QTest::newRow("answers with an error") << QStringLiteral("error");
    }

    /// With the daemon on the bus and no answer from it -- a refusal, none
    /// within two seconds -- KOneDrive's entries are hidden, the section
    /// with them: nothing is decided from the marks instead.
    void noAnswerHidesTheEntries()
    {
        QFETCH(QString, daemon);
        Tree tree;
        QVERIFY(tree.root(QStringLiteral("OneDrive")));
        QVERIFY(tree.file(QStringLiteral("OneDrive/doc.bin"), "hydrated"));
        QVERIFY(testsupport::pin(tree.path(QStringLiteral("OneDrive/doc.bin"))));
        const QString doc = tree.path(QStringLiteral("OneDrive/doc.bin"));
        QVERIFY(startFake());
        m_fake->menuDelayMs = daemon == QLatin1String("silent") ? -1 : 0;
        if (daemon == QLatin1String("error")) {
            m_fake->menuErrorName = QStringLiteral("org.konedrive.Error.Failed");
        }

        KAbstractFileItemActionPlugin *plugin = createPlugin();
        QElapsedTimer clock;
        clock.start();
        const QList<QAction *> actions = plugin->actions(selection({doc}), nullptr);
        QCOMPARE(actions.size(), 6);
        QCOMPARE(names(answered(actions)), QStringList());
        const qint64 took = clock.elapsed();
        for (QAction *action : actions) {
            QVERIFY2(!action->isVisible(), qPrintable(action->objectName()));
            if (!action->isSeparator()) {
                QVERIFY2(!action->isEnabled() && !action->isChecked(), qPrintable(action->objectName()));
                action->trigger();
            }
        }
        if (daemon == QLatin1String("silent")) {
            const int limit = konedrive::SyncClient::MenuAnswerTimeoutMs;
            QVERIFY2(took >= limit - 100 && took < limit + 1000, qPrintable(QStringLiteral("hidden after %1 ms").arg(took)));
        }
        QTRY_COMPARE(m_fake->menuCalls(), QList<QStringList>{{doc}});
        QTest::qWait(100);
        QCOMPARE(m_fake->calls(), QStringList());
    }

    /// With nobody on the bus under the daemon's name, the section says the
    /// service is not running, with the way to start it, at once and for
    /// good: there is nobody to ask, and nothing is awaited. Once the daemon
    /// is back, the next menu asks it as always.
    void aServiceNotRunningIsSaidWithTheWayToStartIt()
    {
        Tree tree;
        QVERIFY(tree.root(QStringLiteral("OneDrive")));
        QVERIFY(tree.file(QStringLiteral("OneDrive/doc.bin"), "hydrated"));
        const QString doc = tree.path(QStringLiteral("OneDrive/doc.bin"));
        QVERIFY(!QDBusConnection::sessionBus().interface()->isServiceRegistered(DaemonService));

        KAbstractFileItemActionPlugin *plugin = createPlugin();
        QElapsedTimer clock;
        clock.start();
        const QList<QAction *> actions = plugin->actions(selection({doc}), nullptr);
        QVERIFY2(clock.elapsed() < 500, qPrintable(QStringLiteral("actions() took %1 ms").arg(clock.elapsed())));
        const auto shownAsBuilt = [&actions]() {
            QCOMPARE(names(actions), (QStringList{Section, NotRunning, StartService, SectionEnd}));
            QVERIFY(!waiting(actions));
            for (QAction *action : actions) {
                QVERIFY2(action->isVisible(), qPrintable(action->objectName()));
            }
            QVERIFY(actions.first()->isSeparator() && actions.last()->isSeparator());
            QCOMPARE(actions.first()->text(), QStringLiteral("OneDrive"));
            QCOMPARE(find(actions, NotRunning)->text(), QStringLiteral("The KOneDrive service is not running"));
            QVERIFY(!find(actions, NotRunning)->isEnabled());
            QCOMPARE(find(actions, StartService)->text(), QStringLiteral("Start KOneDrive Service"));
            QVERIFY(find(actions, StartService)->isEnabled());
        };
        shownAsBuilt();
        QTest::qWait(300);
        shownAsBuilt();
        // Building the menu started nothing.
        QVERIFY(!QDBusConnection::sessionBus().interface()->isServiceRegistered(DaemonService));

        QVERIFY(startFake());
        QCOMPARE(names(answered(plugin->actions(selection({doc}), nullptr))), (QStringList{Section, AlwaysKeep, FreeUp, OpenOnline, SectionEnd}));
        QCOMPARE(m_fake->menuCalls(), QList<QStringList>{{doc}});
    }

    void startServiceStartsTheUnit_data()
    {
        QTest::addColumn<QString>("systemd");
        QTest::addColumn<QString>("said"); // the message shown, empty for none
        QTest::newRow("starts it") << QStringLiteral("done") << QString();
        QTest::newRow("refuses") << QStringLiteral("refuses") << QStringLiteral("The service could not be started: Unit konedrived.service not found.");
        QTest::newRow("starts it, and the start fails") << QStringLiteral("failed") << QStringLiteral("The service stopped as it started (failed).");
        QTest::newRow("says the start failed before answering it")
            << QStringLiteral("failed first") << QStringLiteral("The service stopped as it started (failed).");
    }

    /// "Start KOneDrive Service" starts konedrived.service in the user's
    /// systemd as the window's Start Service does: Subscribe,
    /// ResetFailedUnit, StartUnit(…, "replace"), then the job's end says how
    /// the start went, and the subscription is let go. A start that fails is
    /// said as the plugin's other failures are, in the window's words.
    void startServiceStartsTheUnit()
    {
        QFETCH(QString, systemd);
        QFETCH(QString, said);
        Tree tree;
        QVERIFY(tree.root(QStringLiteral("OneDrive")));
        QVERIFY(tree.file(QStringLiteral("OneDrive/doc.bin"), "hydrated"));
        const QString doc = tree.path(QStringLiteral("OneDrive/doc.bin"));
        FakeSystemd manager;
        QVERIFY(manager.start());
        if (systemd == QLatin1String("refuses")) {
            manager.startErrorName = QStringLiteral("org.freedesktop.systemd1.NoSuchUnit");
            manager.startErrorMessage = QStringLiteral("Unit konedrived.service not found.");
        } else {
            manager.jobResult = systemd.section(QLatin1Char(' '), 0, 0);
            manager.jobEndsFirst = systemd.endsWith(QLatin1String(" first"));
        }

        KAbstractFileItemActionPlugin *plugin = createPlugin();
        QSignalSpy errors(plugin, &KAbstractFileItemActionPlugin::error);
        QAction *start = find(plugin->actions(selection({doc}), nullptr), StartService);
        QVERIFY(start);
        QVERIFY(manager.calls().isEmpty());
        start->trigger();
        const QStringList calls{QStringLiteral("Subscribe"),
                                QStringLiteral("ResetFailedUnit konedrived.service"),
                                QStringLiteral("StartUnit konedrived.service replace"),
                                QStringLiteral("Unsubscribe")};
        QTRY_COMPARE(manager.calls(), calls);
        if (said.isEmpty()) {
            QTest::qWait(100);
            QCOMPARE(errors.count(), 0);
        } else {
            QTRY_COMPARE(errors.count(), 1);
            QCOMPARE(errors.at(0).at(0).toString(), said);
        }
    }

    /// With no systemd on the bus the start is refused by the bus, and that
    /// is said too.
    void startServiceWithoutSystemdSaysSo()
    {
        Tree tree;
        QVERIFY(tree.root(QStringLiteral("OneDrive")));
        QVERIFY(tree.file(QStringLiteral("OneDrive/doc.bin"), "hydrated"));
        KAbstractFileItemActionPlugin *plugin = createPlugin();
        QSignalSpy errors(plugin, &KAbstractFileItemActionPlugin::error);
        find(plugin->actions(selection({tree.path(QStringLiteral("OneDrive/doc.bin"))}), nullptr), StartService)->trigger();
        QTRY_COMPARE(errors.count(), 1);
        const QString text = errors.at(0).at(0).toString();
        QVERIFY2(text.startsWith(QStringLiteral("The service could not be started: ")), qPrintable(text));
    }

    /// With no session bus the call is never sent, so no reply timeout runs
    /// for it: the answer is "offers nothing" all the same -- which is what
    /// hides the entries (noAnswerHidesTheEntries) -- and comes as any other
    /// does, later and on the event loop, not after two seconds. The plugin
    /// takes the session bus itself, so this asks through the client it uses.
    void noSessionBusIsAnsweredWithNothingAtOnce()
    {
        const QDBusConnection noBus(QStringLiteral("konedrive-test-no-such-bus"));
        QVERIFY(!noBus.isConnected());
        konedrive::SyncClient client(noBus);
        QObject context;
        int answers = 0;
        bool offered = true;
        QElapsedTimer clock;
        clock.start();
        client.askMenu({QStringLiteral("/somewhere/doc.bin")}, &context, [&answers, &offered](const std::optional<konedrive::MenuAnswer> &answer) {
            ++answers;
            offered = answer.has_value();
        });
        QCOMPARE(answers, 0);
        QTRY_COMPARE_WITH_TIMEOUT(answers, 1, konedrive::SyncClient::MenuAnswerTimeoutMs / 2);
        QVERIFY(!offered);
        QVERIFY2(clock.elapsed() < konedrive::SyncClient::MenuAnswerTimeoutMs / 2, qPrintable(QStringLiteral("answered after %1 ms").arg(clock.elapsed())));
        QTest::qWait(100);
        QCOMPARE(answers, 1);
    }

    /// With no session bus no other call is sent either, so the bus answers
    /// none of them: each is refused at once, on the event loop, saying why,
    /// and nothing waits for good -- not Version History's Reload or Restore,
    /// and not an entry of the menu.
    void noSessionBusRefusesEveryCallAtOnce()
    {
        const QDBusConnection noBus(QStringLiteral("konedrive-test-no-such-bus"));
        QVERIFY(!noBus.isConnected());
        konedrive::SyncClient client(noBus);
        QSignalSpy failed(&client, &konedrive::SyncClient::failed);
        QObject context;
        const QString file = QStringLiteral("/somewhere/doc.bin");
        int answers = 0;
        bool listed = true;
        QString notListed;
        QString notRestored;
        client.askRevisions(file, &context, [&](const std::optional<konedrive::FileRevisions> &revisions, const QString &why) {
            ++answers;
            listed = revisions.has_value();
            notListed = why;
        });
        client.restoreRevision(file, QStringLiteral("e1"), QStringLiteral("1.0"), &context, [&](const QString &why) {
            ++answers;
            notRestored = why;
        });
        client.start(konedrive::Operation::AlwaysKeep, {file}, QStringLiteral("OneDrive"));
        QCOMPARE(answers, 0);
        QTRY_COMPARE(answers, 2);
        QVERIFY(!listed);
        QCOMPARE(notListed, QStringLiteral("Reading the versions of “doc.bin” failed: there is no session bus, so KOneDrive was not asked"));
        QCOMPARE(notRestored, QStringLiteral("Restoring a version of “doc.bin” failed: there is no session bus, so KOneDrive was not asked"));
        QTRY_COMPARE(failed.size(), 1);
        QCOMPARE(failed.first().first().toString(), QStringLiteral("Keeping “doc.bin” on this device failed: there is no session bus, so KOneDrive was not asked"));
        // The path waits no more: asked again, it is sent again, and refused the same way.
        client.start(konedrive::Operation::AlwaysKeep, {file}, QStringLiteral("OneDrive"));
        QTRY_COMPARE(failed.size(), 2);
        QCOMPARE(failed.last().first().toString(), failed.first().first().toString());
    }

    /// By the marks alone, before anything is asked: a selection with
    /// nothing in a sync folder makes no call, and has no entries.
    void aSelectionOutsideEverySyncFolderMakesNoCall()
    {
        Tree tree;
        QVERIFY(tree.root(QStringLiteral("OneDrive")));
        QVERIFY(tree.file(QStringLiteral("OneDrive/doc.bin"), "online-only"));
        QVERIFY(tree.file(QStringLiteral("Elsewhere/f.bin"), "online-only"));
        QVERIFY(tree.dir(QStringLiteral("Elsewhere/folder")));
        // A placeholder outside the sync folder, reached through a symbolic
        // link inside it or through `..`, is not in the folder.
        QVERIFY(tree.symlink(QStringLiteral("Elsewhere"), QStringLiteral("OneDrive/escape")));
        const auto p = [&tree](const char *name) {
            return tree.path(QString::fromLatin1(name));
        };
        QVERIFY(startFake());

        KAbstractFileItemActionPlugin *plugin = createPlugin();
        for (const QStringList &outside : {QStringList{p("Elsewhere/f.bin")},
                                           QStringList{p("Elsewhere/folder")},
                                           QStringList{p("OneDrive/escape/f.bin")},
                                           QStringList{p("OneDrive/../Elsewhere/f.bin")},
                                           QStringList{p("Elsewhere/f.bin"), p("Elsewhere/folder")}}) {
            QCOMPARE(names(answered(plugin->actions(selection(outside), nullptr))), QStringList());
        }
        QCOMPARE(m_fake->menuCalls(), QList<QStringList>());

        // One path in a sync folder is enough, and the daemon is asked about
        // the whole selection, as it was given; so is an account's folder
        // itself.
        const QStringList mixed{p("Elsewhere/f.bin"), p("OneDrive/doc.bin")};
        QVERIFY(!answered(plugin->actions(selection(mixed), nullptr)).isEmpty());
        QVERIFY(!answered(plugin->actions(selection({p("OneDrive")}), nullptr)).isEmpty());
        QCOMPARE(m_fake->menuCalls(), (QList<QStringList>{mixed, {p("OneDrive")}}));
        QCOMPARE(m_fake->calls(), QStringList());
    }

    /// The menu KFileItemActions builds -- the one Dolphin shows -- holds
    /// KOneDrive's entries as one section: the heading, what the daemon
    /// answered, the closing separator.
    void inTheContextMenuKioBuilds_data()
    {
        QTest::addColumn<QStringList>("entries"); // name:mimetype:state, or name/ for a folder
        QTest::addColumn<QStringList>("expected");
        QTest::newRow("one file") << QStringList{QStringLiteral("notes.txt:text/plain:online-only")} << QStringList{Section, AlwaysKeep, FreeUp, OpenOnline, SectionEnd};
        QTest::newRow("files of different types")
            << QStringList{QStringLiteral("notes.txt:text/plain:online-only"),
                           QStringLiteral("photo.jpg:image/jpeg:online-only"),
                           QStringLiteral("report.pdf:application/pdf:hydrated")}
            << QStringList{Section, AlwaysKeep, FreeUp, SectionEnd};
        QTest::newRow("a file and a folder") << QStringList{QStringLiteral("notes.txt:text/plain:online-only"), QStringLiteral("sub/")}
                                             << QStringList{Section, AlwaysKeep, FreeUp, SectionEnd};
        QTest::newRow("a folder alone") << QStringList{QStringLiteral("sub/")} << QStringList{Section, AlwaysKeep, FreeUp, OpenOnline, SectionEnd};
    }

    void inTheContextMenuKioBuilds()
    {
        QFETCH(QStringList, entries);
        QFETCH(QStringList, expected);
        Tree tree;
        QVERIFY(tree.root(QStringLiteral("OneDrive")));
        KFileItemList items;
        for (const QString &entry : std::as_const(entries)) {
            if (entry.endsWith(QLatin1Char('/'))) {
                QVERIFY(tree.dir(QStringLiteral("OneDrive/") + entry));
                items.append(KFileItem(url(tree.path(QStringLiteral("OneDrive/") + entry.chopped(1))), QStringLiteral("inode/directory"), S_IFDIR));
                continue;
            }
            const QStringList parts = entry.split(QLatin1Char(':'));
            QVERIFY(tree.file(QStringLiteral("OneDrive/") + parts.at(0), parts.at(2).toLatin1()));
            items.append(KFileItem(url(tree.path(QStringLiteral("OneDrive/") + parts.at(0))), parts.at(1), S_IFREG));
        }
        // The stand-in takes every path, and offers "Open in OneDrive" for one.
        QVERIFY(startFake());

        // Only the plugins built here, not whatever else is installed.
        const QStringList saved = QCoreApplication::libraryPaths();
        QCoreApplication::setLibraryPaths({QStringLiteral(KONEDRIVE_PLUGIN_DIR)});
        const auto restore = qScopeGuard([&saved]() {
            QCoreApplication::setLibraryPaths(saved);
        });

        KFileItemActions fileItemActions;
        fileItemActions.setItemListProperties(KFileItemListProperties(items));
        QMenu menu;
        fileItemActions.addActionsTo(&menu, KFileItemActions::MenuActionSource::Plugins);
        // In the order the menu shows them: the heading first, the closing
        // separator last, the entries between them -- all of them at once,
        // waiting, and those the answer leaves shown once it has come.
        const QList<QAction *> actions = menu.actions();
        QList<QAction *> ours;
        for (QAction *action : actions) {
            if (action->objectName().startsWith(QLatin1String("konedrive_"))) {
                ours.append(action);
            }
        }
        QCOMPARE(names(ours), (QStringList{Section, AlwaysKeep, FreeUp, OpenOnline, RevisionHistory, SectionEnd}));
        QVERIFY(waiting(ours));
        QCOMPARE(names(answered(ours)), expected);
        QAction *heading = menu.findChild<QAction *>(Section);
        if (!heading) {
            heading = find(actions, Section);
        }
        QVERIFY(heading);
        QVERIFY(heading->isSeparator());
        QCOMPARE(heading->text(), QStringLiteral("OneDrive"));
        QVERIFY(find(actions, SectionEnd)->isSeparator());
    }

    /// "Version History…" is shown for one file as the daemon offers it --
    /// disabled for one OneDrive does not have yet -- and opens the list of
    /// its revisions, the current one first. Restore asks first, is never
    /// offered for the current one, names the eTag the list was read with,
    /// and reads the list again once OneDrive restored it; a refusal is said
    /// in the dialog in the catalogue's words.
    void revisionHistoryListsTheRevisionsAndRestoresOneAfterTheQuestion()
    {
        Tree tree;
        QVERIFY(tree.root(QStringLiteral("OneDrive")));
        QVERIFY(tree.file(QStringLiteral("OneDrive/notes.odt"), "online-only"));
        const QString notes = tree.path(QStringLiteral("OneDrive/notes.odt"));
        QVERIFY(startFake());
        QVariantMap offered = FakeSync::menuOf({notes}, QStringLiteral("off"), QStringLiteral("hidden"));
        offered.insert(QStringLiteral("revision-history"), QStringLiteral("disabled"));
        m_fake->menuAnswer = offered;
        m_fake->revisions = {QStringLiteral("etag-2"),
                             {{QStringLiteral("2.0"), 1772359200, QStringLiteral("Ada"), 2048}, {QStringLiteral("1.0"), 0, QString(), -1}}};

        QWidget window;
        KAbstractFileItemActionPlugin *plugin = createPlugin();
        QAction *history = find(answered(plugin->actions(selection({notes}), &window)), RevisionHistory);
        QVERIFY(history && history->isVisible() && !history->isEnabled());
        QCOMPARE(history->toolTip(), QStringLiteral("Not in OneDrive yet."));

        offered.insert(QStringLiteral("revision-history"), QStringLiteral("enabled"));
        m_fake->menuAnswer = offered;
        const QList<QAction *> actions = answered(plugin->actions(selection({notes}), &window));
        QCOMPARE(names(actions), (QStringList{Section, AlwaysKeep, RevisionHistory, SectionEnd}));
        history = find(actions, RevisionHistory);
        QCOMPARE(history->text(), QStringLiteral("Version History…"));
        QVERIFY(history->isEnabled());
        QCOMPARE(m_fake->calls(), QStringList());
        history->trigger();

        auto *dialog = window.findChild<QDialog *>(QStringLiteral("konedrive_revision_dialog"));
        QVERIFY(dialog && dialog->isVisible());
        QCOMPARE(dialog->windowTitle(), QStringLiteral("Version History — notes.odt"));
        auto *list = dialog->findChild<QTreeWidget *>(QStringLiteral("konedrive_revisions"));
        auto *restore = dialog->findChild<QPushButton *>(QStringLiteral("konedrive_restore_revision"));
        auto *status = dialog->findChild<QLabel *>(QStringLiteral("konedrive_revision_status"));
        QVERIFY(list && restore && status);
        QTRY_COMPARE(list->topLevelItemCount(), 2);
        QCOMPARE(m_fake->calls(), QStringList{QStringLiteral("Revisions ") + notes});
        QCOMPARE(list->topLevelItem(0)->text(0), QStringLiteral("2.0 (current)"));
        QCOMPARE(list->topLevelItem(0)->text(2), QStringLiteral("Ada"));
        QCOMPARE(list->topLevelItem(0)->text(3), QLocale().formattedDataSize(2048));
        QCOMPARE(list->topLevelItem(1)->text(0), QStringLiteral("1.0"));
        QCOMPARE(list->topLevelItem(1)->text(1), QString());
        QCOMPARE(list->topLevelItem(1)->text(3), QString());
        list->setCurrentItem(list->topLevelItem(0));
        QVERIFY(!restore->isEnabled());

        // The same file again: the dialog that is open, not a second one.
        find(answered(plugin->actions(selection({notes}), &window)), RevisionHistory)->trigger();
        QCOMPARE(window.findChildren<QDialog *>(QStringLiteral("konedrive_revision_dialog")).size(), 1);

        list->setCurrentItem(list->topLevelItem(1));
        QVERIFY(restore->isEnabled());
        restore->click();
        auto *question = dialog->findChild<QMessageBox *>();
        QVERIFY(question);
        QCOMPARE(question->text(),
                 QStringLiteral("Make version 1.0 the current content of “notes.odt” in OneDrive? The current content stays among its versions."));
        question->button(QMessageBox::Cancel)->click();
        QTRY_VERIFY(!dialog->findChild<QMessageBox *>());
        QTest::qWait(100);
        QCOMPARE(m_fake->calls().size(), 1);

        m_fake->restoreErrorName = QStringLiteral("org.konedrive.Error.ItemChanged");
        restore->click();
        dialog->findChild<QMessageBox *>()->button(QMessageBox::Yes)->click();
        QTRY_VERIFY(status->text().contains(QStringLiteral("changed in OneDrive after its versions were read")));
        QCOMPARE(m_fake->calls().last(), QStringLiteral("RestoreRevision ") + notes + QStringLiteral(",etag-2,1.0"));
        QVERIFY(restore->isEnabled());

        m_fake->restoreErrorName.clear();
        QTRY_VERIFY(!dialog->findChild<QMessageBox *>());
        restore->click();
        dialog->findChild<QMessageBox *>()->button(QMessageBox::Yes)->click();
        QTRY_VERIFY(status->text().startsWith(QStringLiteral("Version 1.0 is now the current content of “notes.odt” in OneDrive.")));
        QTRY_COMPARE(list->topLevelItemCount(), 2);
        QCOMPARE(m_fake->calls().mid(1),
                 (QStringList{QStringLiteral("RestoreRevision ") + notes + QStringLiteral(",etag-2,1.0"),
                              QStringLiteral("RestoreRevision ") + notes + QStringLiteral(",etag-2,1.0"),
                              QStringLiteral("Revisions ") + notes}));
    }

    /// The account's folder itself, as the daemon answers about it: the
    /// heading, "Open in OneDrive" and the closing separator, nothing else.
    /// A click asks for the path the answer named.
    void theAccountsFolderItselfOpensInOneDrive()
    {
        Tree tree;
        QVERIFY(tree.root(QStringLiteral("OneDrive")));
        const QString root = tree.path(QStringLiteral("OneDrive"));
        const KFileItem folder(url(root), QStringLiteral("inode/directory"), S_IFDIR);
        QVERIFY(startFake());
        m_fake->webUrl = QStringLiteral("https://onedrive.example/root");
        m_fake->menuAnswer = FakeSync::menuOf({}, QStringLiteral("hidden"), QStringLiteral("hidden"), QStringLiteral("enabled"), root);

        KAbstractFileItemActionPlugin *plugin = createPlugin();
        const QList<QAction *> actions = answered(plugin->actions(KFileItemListProperties({folder}), nullptr));
        QCOMPARE(names(actions), (QStringList{Section, OpenOnline, SectionEnd}));
        QVERIFY(find(actions, OpenOnline)->isEnabled());
        find(actions, OpenOnline)->trigger();
        QTRY_COMPARE(m_urls->opened, QList<QUrl>{QUrl(QStringLiteral("https://onedrive.example/root"))});
        QCOMPARE(m_fake->calls(), QStringList{QStringLiteral("WebUrl ") + root});
    }

    /// A click makes one WebUrl call with the path, and the address that
    /// comes back is opened -- here, handed to the test's own handler.
    void openInOneDriveOpensTheAddressTheDaemonAnswers()
    {
        Tree tree;
        QVERIFY(tree.root(QStringLiteral("OneDrive")));
        QVERIFY(tree.file(QStringLiteral("OneDrive/doc.bin"), "online-only"));
        const QString doc = tree.path(QStringLiteral("OneDrive/doc.bin"));
        QVERIFY(setItemId(doc));
        QVERIFY(startFake());
        m_fake->webUrl = QStringLiteral("https://onedrive.example/doc?id=1");

        KAbstractFileItemActionPlugin *plugin = createPlugin();
        QSignalSpy errors(plugin, &KAbstractFileItemActionPlugin::error);
        find(answered(plugin->actions(selection({doc}), nullptr)), OpenOnline)->trigger();
        QTRY_COMPARE(m_urls->opened, QList<QUrl>{QUrl(QStringLiteral("https://onedrive.example/doc?id=1"))});
        QCOMPARE(m_fake->calls(), QStringList{QStringLiteral("WebUrl ") + doc});
        QTest::qWait(konedrive::SyncClient::ReportDelayMs + 200);
        QCOMPARE(errors.count(), 0);

        // An answer that is not an address of the web is opened by nothing.
        m_fake->webUrl = QStringLiteral("file:///etc/passwd");
        find(answered(plugin->actions(selection({doc}), nullptr)), OpenOnline)->trigger();
        QTRY_COMPARE(errors.count(), 1);
        QVERIFY2(errors.at(0).at(0).toString().contains(QStringLiteral("The page of “doc.bin” in OneDrive could not be opened")), qPrintable(errors.at(0).at(0).toString()));
        QCOMPARE(m_urls->opened.size(), 1);
    }

    void openInOneDriveRefusalIsExplained_data()
    {
        QTest::addColumn<QString>("errorName");
        QTest::addColumn<QString>("message");
        QTest::addColumn<QString>("expected");
        const QString decoy = QStringLiteral("DAEMON-OWN-WORDS");
        const auto named = [](const char *name) {
            return QStringLiteral("org.konedrive.Error.") + QLatin1String(name);
        };
        QTest::newRow("NotUploaded") << named("NotUploaded") << decoy << QStringLiteral("“doc.bin” is not uploaded yet, so it has no page in OneDrive.");
        QTest::newRow("Unreachable, with the cause") << named("Unreachable") << QStringLiteral("the secret storage is locked")
                                                     << QStringLiteral("OneDrive could not be reached: the secret storage is locked");
        QTest::newRow("Unreachable, no message") << named("Unreachable") << QString() << QStringLiteral("OneDrive could not be reached.");
        QTest::newRow("NotSignedIn") << named("NotSignedIn") << decoy
                                     << QStringLiteral("The account is not signed in, so OneDrive cannot be asked for the page of “doc.bin”. Sign in and try again.");
        QTest::newRow("OutsideRoot") << named("OutsideRoot") << decoy << QStringLiteral("“doc.bin” is not inside any of KOneDrive's folders, so it has no page in OneDrive.");
        QTest::newRow("NotManaged") << named("NotManaged") << decoy
                                    << QStringLiteral("“doc.bin” is not a OneDrive file: it is a file of your own in the sync folder, so it has no page in OneDrive.");
        QTest::newRow("NoRoot") << named("NoRoot") << decoy << QStringLiteral("The folder holding “doc.bin” is no longer registered with KOneDrive, so nothing was done with it.");
        QTest::newRow("Failed") << named("Failed") << QStringLiteral("doc.bin is not in OneDrive any more")
                                << QStringLiteral("Opening “doc.bin” in OneDrive failed: doc.bin is not in OneDrive any more");
    }

    /// Each refusal of WebUrl is explained by its name, and nothing is opened.
    void openInOneDriveRefusalIsExplained()
    {
        QFETCH(QString, errorName);
        QFETCH(QString, message);
        QFETCH(QString, expected);
        Tree tree;
        QVERIFY(tree.root(QStringLiteral("OneDrive")));
        QVERIFY(tree.file(QStringLiteral("OneDrive/doc.bin"), "hydrated"));
        const QString doc = tree.path(QStringLiteral("OneDrive/doc.bin"));
        QVERIFY(setItemId(doc));
        QVERIFY(startFake());
        m_fake->defaultAnswer = {errorName, message, 0, 0, 0, 0, 0, 0};

        KAbstractFileItemActionPlugin *plugin = createPlugin();
        QSignalSpy errors(plugin, &KAbstractFileItemActionPlugin::error);
        find(answered(plugin->actions(selection({doc}), nullptr)), OpenOnline)->trigger();
        QTRY_COMPARE(errors.count(), 1);
        QCOMPARE(errors.at(0).at(0).toString(), expected);
        QVERIFY(m_urls->opened.isEmpty());
    }

    /// With no daemon, and with one that stops before answering, "Open in
    /// OneDrive" says so as the other entries do; a path still waiting is
    /// not asked again.
    void openInOneDriveFollowsTheRulesOfTheOtherCalls()
    {
        Tree tree;
        QVERIFY(tree.root(QStringLiteral("OneDrive")));
        QVERIFY(tree.file(QStringLiteral("OneDrive/doc.bin"), "hydrated"));
        const QString doc = tree.path(QStringLiteral("OneDrive/doc.bin"));
        QVERIFY(setItemId(doc));

        KAbstractFileItemActionPlugin *plugin = createPlugin();
        QSignalSpy errors(plugin, &KAbstractFileItemActionPlugin::error);
        // The menu was built while the daemon ran; it is gone by the click.
        QVERIFY(startFake());
        QAction *open = find(answered(plugin->actions(selection({doc}), nullptr)), OpenOnline);
        QVERIFY(open);
        m_fake.reset();
        open->trigger();
        QTRY_COMPARE(errors.count(), 1);
        QVERIFY2(errors.at(0).at(0).toString().startsWith(QStringLiteral("KOneDrive is not running, so “doc.bin” was not opened in OneDrive.")),
                 qPrintable(errors.at(0).at(0).toString()));

        QVERIFY(startFake());
        m_fake->defaultAnswer.delayMs = -1;
        find(answered(plugin->actions(selection({doc}), nullptr)), OpenOnline)->trigger();
        QTRY_COMPARE(m_fake->calls().size(), 1);
        find(answered(plugin->actions(selection({doc}), nullptr)), OpenOnline)->trigger();
        QTRY_COMPARE(errors.count(), 2);
        QVERIFY2(errors.at(1).at(0).toString().startsWith(QStringLiteral("KOneDrive has not yet answered an earlier request for “doc.bin”")),
                 qPrintable(errors.at(1).at(0).toString()));
        QCOMPARE(m_fake->calls().size(), 1);

        m_fake->stop();
        QTRY_COMPARE(errors.count(), 3);
        QVERIFY2(errors.at(2).at(0).toString().startsWith(QStringLiteral("KOneDrive stopped before it found the page of “doc.bin” in OneDrive.")),
                 qPrintable(errors.at(2).at(0).toString()));
        QVERIFY(m_urls->opened.isEmpty());
    }

    /// Triggering an action calls Pin or FreeUp with the paths the daemon
    /// answered -- those it takes, not the selection: one path it refuses
    /// must not make it refuse the whole batch.
    void triggeringCallsPinOrFreeUpWithThePathsOfTheAnswer()
    {
        Tree tree;
        QVERIFY(tree.root(QStringLiteral("OneDrive")));
        QVERIFY(tree.file(QStringLiteral("OneDrive/a.bin"), "online-only"));
        QVERIFY(tree.file(QStringLiteral("OneDrive/b.bin"), "hydrated"));
        QVERIFY(tree.file(QStringLiteral("OneDrive/mine.txt")));
        QVERIFY(tree.file(QStringLiteral("Elsewhere/c.bin"), "online-only"));
        const auto p = [&tree](const char *name) {
            return tree.path(QString::fromLatin1(name));
        };
        QVERIFY(startFake());
        const QStringList taken{p("OneDrive/a.bin"), p("OneDrive/b.bin")};
        m_fake->menuAnswer = FakeSync::menuOf(taken, QStringLiteral("off"), QStringLiteral("enabled"));

        KAbstractFileItemActionPlugin *plugin = createPlugin();
        const QStringList all{p("OneDrive/a.bin"), p("OneDrive/mine.txt"), p("OneDrive/b.bin"), p("Elsewhere/c.bin")};
        find(answered(plugin->actions(selection(all), nullptr)), AlwaysKeep)->trigger();
        QTRY_COMPARE(m_fake->calls(), QStringList{QStringLiteral("Pin ") + taken.join(QLatin1Char(','))});

        find(answered(plugin->actions(selection(all), nullptr)), FreeUp)->trigger();
        QTRY_COMPARE(m_fake->calls().size(), 2);
        QCOMPARE(m_fake->calls().at(1), QStringLiteral("FreeUp ") + taken.join(QLatin1Char(',')));
        QCOMPARE(m_fake->menuCalls(), (QList<QStringList>{all, all}));
    }

    /// D-A: unchecking an already-checked "Always keep on this device"
    /// calls Unpin, never FreeUp -- the files stay downloaded, as on
    /// Windows.
    void uncheckingAlwaysKeepCallsUnpinNotFreeUp()
    {
        Tree tree;
        QVERIFY(tree.root(QStringLiteral("OneDrive")));
        QVERIFY(tree.file(QStringLiteral("OneDrive/a.bin"), "hydrated"));
        QVERIFY(testsupport::pin(tree.path(QStringLiteral("OneDrive/a.bin"))));
        const QString a = tree.path(QStringLiteral("OneDrive/a.bin"));
        QVERIFY(startFake());
        m_fake->menuAnswer = FakeSync::menuOf({a}, QStringLiteral("on"), QStringLiteral("enabled"));

        KAbstractFileItemActionPlugin *plugin = createPlugin();
        QAction *alwaysKeep = find(answered(plugin->actions(selection({a}), nullptr)), AlwaysKeep);
        QVERIFY(alwaysKeep);
        QVERIFY(alwaysKeep->isChecked());
        alwaysKeep->trigger();
        QVERIFY(!alwaysKeep->isChecked());
        QTRY_COMPARE(m_fake->calls(), QStringList{QStringLiteral("Unpin ") + a});
    }

    /// Choosing an action returns at once; the daemon's answer, however long
    /// it takes, arrives later on the event loop.
    void callsDoNotBlock()
    {
        Tree tree;
        QVERIFY(tree.root(QStringLiteral("OneDrive")));
        QVERIFY(tree.file(QStringLiteral("OneDrive/doc.bin"), "online-only"));
        const QString doc = tree.path(QStringLiteral("OneDrive/doc.bin"));
        QVERIFY(startFake());
        m_fake->defaultAnswer.delayMs = 2000;

        KAbstractFileItemActionPlugin *plugin = createPlugin();
        QSignalSpy errors(plugin, &KAbstractFileItemActionPlugin::error);
        QAction *alwaysKeep = find(answered(plugin->actions(selection({doc}), nullptr)), AlwaysKeep);
        QVERIFY(alwaysKeep);

        QElapsedTimer clock;
        clock.start();
        alwaysKeep->trigger();
        const qint64 took = clock.elapsed();
        QVERIFY2(took < 500, qPrintable(QStringLiteral("trigger() took %1 ms").arg(took)));

        QTRY_COMPARE(m_fake->calls(), QStringList{QStringLiteral("Pin ") + doc});
        QCOMPARE(m_fake->delayedAnswersSent, 0);
        QTRY_COMPARE_WITH_TIMEOUT(m_fake->delayedAnswersSent, 1, 5000);
        QTest::qWait(konedrive::SyncClient::ReportDelayMs + 200);
        QCOMPARE(errors.count(), 0);
    }

    void refusalIsExplained_data()
    {
        QTest::addColumn<bool>("alwaysKeep");
        QTest::addColumn<QString>("errorName");
        QTest::addColumn<QString>("message");
        QTest::addColumn<QString>("expected");
        QTest::addColumn<bool>("daemonWordsShown");
        // False only for NotAllowed: the message is the daemon's own words
        // alone, naming the actual refused path -- not a file name of ours
        // in front of it, which could be the wrong path in the batch
        // (review #18).
        QTest::addColumn<bool>("fileNameShown");

        const QString decoy = QStringLiteral("DAEMON-OWN-WORDS");
        const auto named = [](const char *name) {
            return QStringLiteral("org.konedrive.Error.") + QLatin1String(name);
        };
        QTest::newRow("Always keep: NoRoot") << true << named("NoRoot") << decoy << QStringLiteral("is no longer registered with KOneDrive") << false << true;
        QTest::newRow("Always keep: OutsideRoot") << true << named("OutsideRoot") << decoy << QStringLiteral("is not inside any of KOneDrive's folders") << false << true;
        QTest::newRow("Always keep: NotManaged") << true << named("NotManaged") << decoy << QStringLiteral("nothing for KOneDrive to keep downloaded") << false << true;
        QTest::newRow("Always keep: ModifiedLocally") << true << named("ModifiedLocally") << decoy << QStringLiteral("downloading it again would overwrite your edits") << false << true;
        QTest::newRow("Always keep: Failed") << true << named("Failed") << QStringLiteral("disk full") << QStringLiteral("Keeping “doc.bin” on this device failed: disk full") << true << true;
        QTest::newRow("Always keep: a name that is not ours")
            << true << QStringLiteral("org.freedesktop.DBus.Error.InUse") << QStringLiteral("something else entirely")
            << QStringLiteral("Keeping “doc.bin” on this device failed: something else entirely") << true << true;
        QTest::newRow("Free up: NoRoot") << false << named("NoRoot") << decoy << QStringLiteral("is no longer registered with KOneDrive") << false << true;
        QTest::newRow("Free up: OutsideRoot") << false << named("OutsideRoot") << decoy << QStringLiteral("is not inside any of KOneDrive's folders") << false << true;
        QTest::newRow("Free up: NotManaged") << false << named("NotManaged") << decoy << QStringLiteral("never frees the space of a file it could not download again") << false << true;
        QTest::newRow("Free up: NotHydrated") << false << named("NotHydrated") << decoy << QStringLiteral("is being downloaded, so its space cannot be freed yet") << false << true;
        QTest::newRow("Free up: ModifiedLocally") << false << named("ModifiedLocally") << decoy << QStringLiteral("freeing its space would lose your edits") << false << true;
        QTest::newRow("Free up: InUse") << false << named("InUse") << decoy << QStringLiteral("is open in another program, so its space cannot be freed") << false << true;
        QTest::newRow("Free up: NotUploaded") << false << named("NotUploaded") << decoy << QStringLiteral("is not uploaded yet, so freeing it up would lose the changes made here") << false << true;
        // The daemon's message is shown as it is: it names the refused
        // path, which may not be "doc.bin".
        QTest::newRow("Free up: NotAllowed") << false << named("NotAllowed") << QStringLiteral("OneDrive/sub/other.bin is pinned: unpin it first")
                                             << QStringLiteral("Could not free up space: OneDrive/sub/other.bin is pinned: unpin it first") << true << false;
        QTest::newRow("Free up: Failed") << false << named("Failed") << QStringLiteral("disk full") << QStringLiteral("Freeing up “doc.bin” failed: disk full") << true << true;
    }

    /// Each refusal is explained by its name, in words about the user's file.
    void refusalIsExplained()
    {
        QFETCH(bool, alwaysKeep);
        QFETCH(QString, errorName);
        QFETCH(QString, message);
        QFETCH(QString, expected);
        QFETCH(bool, daemonWordsShown);
        QFETCH(bool, fileNameShown);
        Tree tree;
        QVERIFY(tree.root(QStringLiteral("OneDrive")));
        QVERIFY(tree.file(QStringLiteral("OneDrive/doc.bin"), alwaysKeep ? "online-only" : "hydrated"));
        const QString doc = tree.path(QStringLiteral("OneDrive/doc.bin"));
        QVERIFY(startFake());
        m_fake->defaultAnswer = {errorName, message, 0, 0, 0, 0, 0, 0};

        KAbstractFileItemActionPlugin *plugin = createPlugin();
        QSignalSpy errors(plugin, &KAbstractFileItemActionPlugin::error);
        QAction *action = find(answered(plugin->actions(selection({doc}), nullptr)), alwaysKeep ? AlwaysKeep : FreeUp);
        QVERIFY(action);
        action->trigger();
        QTRY_COMPARE(errors.count(), 1);
        const QString text = errors.at(0).at(0).toString();
        QVERIFY2(text.contains(expected), qPrintable(text));
        QCOMPARE(text.contains(QStringLiteral("“doc.bin”")), fileNameShown);
        QCOMPARE(text.contains(message), daemonWordsShown);
    }

    void daemonNotRunning_data()
    {
        QTest::addColumn<bool>("alwaysKeep");
        QTest::newRow("Always keep") << true;
        QTest::newRow("Free up space") << false;
    }

    /// With no daemon on the bus by the time an entry is chosen, the action
    /// says so, plainly.
    void daemonNotRunning()
    {
        QFETCH(bool, alwaysKeep);
        Tree tree;
        QVERIFY(tree.root(QStringLiteral("OneDrive")));
        QVERIFY(tree.file(QStringLiteral("OneDrive/doc.bin"), alwaysKeep ? "online-only" : "hydrated"));

        KAbstractFileItemActionPlugin *plugin = createPlugin();
        QSignalSpy errors(plugin, &KAbstractFileItemActionPlugin::error);
        // The menu was built while the daemon ran; it is gone by the click.
        QVERIFY(startFake());
        QAction *action = find(answered(plugin->actions(selection({tree.path(QStringLiteral("OneDrive/doc.bin"))}), nullptr)), alwaysKeep ? AlwaysKeep : FreeUp);
        QVERIFY(action);
        m_fake.reset();
        QVERIFY(!QDBusConnection::sessionBus().interface()->isServiceRegistered(DaemonService));
        action->trigger();
        QTRY_COMPARE(errors.count(), 1);
        const QString text = errors.at(0).at(0).toString();
        QVERIFY2(text.startsWith(QStringLiteral("KOneDrive is not running, so ")), qPrintable(text));
        QVERIFY2(text.contains(QStringLiteral("“doc.bin”")), qPrintable(text));
        QVERIFY2(text.contains(QStringLiteral("systemctl --user start konedrived")), qPrintable(text));
    }

    /// The daemon can be started on demand, but starting it fails: that is
    /// the daemon not running too, not an unexplained bus error.
    void daemonFailsToStart()
    {
        if (qEnvironmentVariableIsEmpty("KONEDRIVE_TEST_ACTIVATING_BUS")) {
            QSKIP("needs a bus where the daemon is activatable; ctest runs it as actionplugintest_activation");
        }
        QVERIFY(QDBusConnection::sessionBus().interface()->activatableServiceNames().value().contains(DaemonService));
        const QDBusMessage probe = QDBusConnection::sessionBus().call(
            QDBusMessage::createMethodCall(DaemonService, QStringLiteral("/org/konedrive/Accounts"), QStringLiteral("org.konedrive.Files"), QStringLiteral("Pin"))
            << QStringList{QStringLiteral("/nonexistent")});
        qInfo("the bus answers a failed start with %s", qPrintable(probe.errorName()));

        Tree tree;
        QVERIFY(tree.root(QStringLiteral("OneDrive")));
        QVERIFY(tree.file(QStringLiteral("OneDrive/doc.bin"), "online-only"));
        KAbstractFileItemActionPlugin *plugin = createPlugin();
        QSignalSpy errors(plugin, &KAbstractFileItemActionPlugin::error);
        // Building a menu never starts the daemon: with none running the
        // menu says so, and nothing was asked to start.
        const QString doc = tree.path(QStringLiteral("OneDrive/doc.bin"));
        QCOMPARE(names(answered(plugin->actions(selection({doc}), nullptr))), (QStringList{Section, NotRunning, StartService, SectionEnd}));
        QVERIFY(!QDBusConnection::sessionBus().interface()->isServiceRegistered(DaemonService));
        // Choosing an entry of a menu built while it ran does ask for it.
        QVERIFY(startFake());
        QAction *alwaysKeep = find(answered(plugin->actions(selection({doc}), nullptr)), AlwaysKeep);
        QVERIFY(alwaysKeep);
        m_fake.reset();
        alwaysKeep->trigger();
        QTRY_COMPARE(errors.count(), 1);
        const QString text = errors.at(0).at(0).toString();
        QVERIFY2(text.startsWith(QStringLiteral("KOneDrive is not running, so “doc.bin” was not kept on this device")), qPrintable(text));
    }

    /// The daemon leaves the bus while a call waits for it.
    void daemonStopsBeforeAnswering()
    {
        Tree tree;
        QVERIFY(tree.root(QStringLiteral("OneDrive")));
        QVERIFY(tree.file(QStringLiteral("OneDrive/doc.bin"), "online-only"));
        const QString doc = tree.path(QStringLiteral("OneDrive/doc.bin"));
        QVERIFY(startFake());
        m_fake->defaultAnswer.delayMs = 60000;

        KAbstractFileItemActionPlugin *plugin = createPlugin();
        QSignalSpy errors(plugin, &KAbstractFileItemActionPlugin::error);
        find(answered(plugin->actions(selection({doc}), nullptr)), AlwaysKeep)->trigger();
        QTRY_COMPARE(m_fake->calls().size(), 1);
        m_fake->stop();
        QTRY_COMPARE(errors.count(), 1);
        const QString text = errors.at(0).at(0).toString();
        QVERIFY2(text.startsWith(QStringLiteral("KOneDrive stopped before it finished downloading everything of “doc.bin”")), qPrintable(text));
    }

    /// Three files refused together (one call, one reason) make one
    /// message, not three.
    void oneMessageForSeveralFiles()
    {
        Tree tree;
        QVERIFY(tree.root(QStringLiteral("OneDrive")));
        QStringList paths;
        for (const char *name : {"a.bin", "b.bin", "c.bin"}) {
            QVERIFY(tree.file(QStringLiteral("OneDrive/") + QLatin1String(name), "online-only"));
            paths.append(tree.path(QStringLiteral("OneDrive/") + QLatin1String(name)));
        }
        KAbstractFileItemActionPlugin *plugin = createPlugin();
        QSignalSpy errors(plugin, &KAbstractFileItemActionPlugin::error);
        // The menu was built while the daemon ran; it is gone by the click.
        QVERIFY(startFake());
        QAction *alwaysKeep = find(answered(plugin->actions(selection(paths), nullptr)), AlwaysKeep);
        QVERIFY(alwaysKeep);
        m_fake.reset();
        alwaysKeep->trigger();
        QTRY_COMPARE(errors.count(), 1);
        QTest::qWait(3 * konedrive::SyncClient::ReportDelayMs);
        QCOMPARE(errors.count(), 1);
        const QString text = errors.at(0).at(0).toString();
        QVERIFY2(text.startsWith(QStringLiteral("KOneDrive is not running, so “a.bin” was not kept on this device")), qPrintable(text));
        QVERIFY2(text.contains(QStringLiteral("2 more files were not kept on this device for the same reason.")), qPrintable(text));
    }

    /// The daemon's own message rarely ends a sentence; the count that
    /// follows it still starts one.
    void countAfterTheDaemonsWordsStartsASentence()
    {
        Tree tree;
        QVERIFY(tree.root(QStringLiteral("OneDrive")));
        QVERIFY(tree.file(QStringLiteral("OneDrive/a.bin"), "online-only"));
        QVERIFY(tree.file(QStringLiteral("OneDrive/b.bin"), "online-only"));
        const QStringList paths{tree.path(QStringLiteral("OneDrive/a.bin")), tree.path(QStringLiteral("OneDrive/b.bin"))};
        QVERIFY(startFake());
        m_fake->defaultAnswer = {QStringLiteral("org.konedrive.Error.Failed"), QStringLiteral("disk full"), 0, 0, 0, 0, 0, 0};

        KAbstractFileItemActionPlugin *plugin = createPlugin();
        QSignalSpy errors(plugin, &KAbstractFileItemActionPlugin::error);
        find(answered(plugin->actions(selection(paths), nullptr)), AlwaysKeep)->trigger();
        QTRY_COMPARE(errors.count(), 1);
        QCOMPARE(errors.at(0).at(0).toString(),
                 QStringLiteral("Keeping “a.bin” on this device failed: disk full. One more file was not kept on this device for the same reason."));
    }

    void aRefusalIsSaidOfTheFileItNames_data()
    {
        QTest::addColumn<QString>("errorName");
        QTest::addColumn<QString>("message");
        QTest::addColumn<QString>("expected");
        QTest::newRow("NotUploaded") << QStringLiteral("org.konedrive.Error.NotUploaded") << QStringLiteral("DAEMON-OWN-WORDS")
                                     << QStringLiteral("“b.bin” is not uploaded yet, so freeing it up would lose the changes made here");
        // The daemon's message is still the error's message, with the values after it.
        QTest::newRow("Failed") << QStringLiteral("org.konedrive.Error.Failed") << QStringLiteral("disk full") << QStringLiteral("Freeing up “b.bin” failed: disk full.");
    }

    /// A call on several files is refused for the one its refusal names, and the message
    /// says so of that file -- not of the first one chosen.
    void aRefusalIsSaidOfTheFileItNames()
    {
        QFETCH(QString, errorName);
        QFETCH(QString, message);
        QFETCH(QString, expected);
        Tree tree;
        QVERIFY(tree.root(QStringLiteral("OneDrive")));
        QVERIFY(tree.file(QStringLiteral("OneDrive/a.bin"), "hydrated"));
        QVERIFY(tree.file(QStringLiteral("OneDrive/b.bin"), "hydrated"));
        const QStringList paths{tree.path(QStringLiteral("OneDrive/a.bin")), tree.path(QStringLiteral("OneDrive/b.bin"))};
        QVERIFY(startFake());
        m_fake->defaultAnswer = {errorName, message, 0, 0, 0, 0, 0, 0, paths.at(1)};

        KAbstractFileItemActionPlugin *plugin = createPlugin();
        QSignalSpy errors(plugin, &KAbstractFileItemActionPlugin::error);
        find(answered(plugin->actions(selection(paths), nullptr)), FreeUp)->trigger();
        QTRY_COMPARE(errors.count(), 1);
        const QString text = errors.at(0).at(0).toString();
        QVERIFY2(text.startsWith(expected), qPrintable(text));
        QVERIFY2(!text.contains(QStringLiteral("“a.bin”")), qPrintable(text));
    }

    /// A path whose call the daemon has not answered yet is not asked for
    /// again -- repeated clicks on a daemon that hangs would otherwise pile
    /// up calls in Dolphin -- and the user is told why nothing happened.
    void pathAlreadyWaitingIsNotAskedAgain()
    {
        Tree tree;
        QVERIFY(tree.root(QStringLiteral("OneDrive")));
        QVERIFY(tree.file(QStringLiteral("OneDrive/doc.bin"), "online-only"));
        QVERIFY(tree.file(QStringLiteral("OneDrive/new.bin"), "online-only"));
        const QString doc = tree.path(QStringLiteral("OneDrive/doc.bin"));
        const QString fresh = tree.path(QStringLiteral("OneDrive/new.bin"));
        QVERIFY(startFake());
        m_fake->defaultAnswer.delayMs = -1;

        KAbstractFileItemActionPlugin *plugin = createPlugin();
        QSignalSpy errors(plugin, &KAbstractFileItemActionPlugin::error);
        find(answered(plugin->actions(selection({doc}), nullptr)), AlwaysKeep)->trigger();
        QTRY_COMPARE(m_fake->calls(), QStringList{QStringLiteral("Pin ") + doc});

        find(answered(plugin->actions(selection({doc}), nullptr)), AlwaysKeep)->trigger();
        QTest::qWait(konedrive::SyncClient::ReportDelayMs + 200);
        QCOMPARE(m_fake->calls().size(), 1);
        QTRY_COMPARE(errors.count(), 1);
        QVERIFY2(errors.at(0).at(0).toString().startsWith(QStringLiteral("KOneDrive has not yet answered an earlier request for “doc.bin”, so it was not asked again.")),
                 qPrintable(errors.at(0).at(0).toString()));

        // With a path not asked for yet: that one is sent, the other is not.
        find(answered(plugin->actions(selection({doc, fresh}), nullptr)), AlwaysKeep)->trigger();
        QTRY_COMPARE(errors.count(), 2);
        QVERIFY2(!errors.at(1).at(0).toString().contains(QStringLiteral("“new.bin”")), qPrintable(errors.at(1).at(0).toString()));
        QTest::qWait(konedrive::SyncClient::ReportDelayMs + 200);
        QCOMPARE(m_fake->calls().size(), 2);
        QCOMPARE(m_fake->calls().at(1), QStringLiteral("Pin ") + fresh);
    }

    /// However many paths are chosen, no more than MaxCallsInFlight wait for
    /// the daemon at once: they cost Dolphin memory, and on a dbus-daemon
    /// bus they share Dolphin's own budget of pending replies. The rest are
    /// refused with a message that says so, and are not part of the one
    /// call that is made.
    void callsInFlightAreCapped()
    {
        const int cap = konedrive::SyncClient::MaxCallsInFlight;
        Tree tree;
        QVERIFY(tree.root(QStringLiteral("OneDrive")));
        QStringList paths;
        for (int i = 0; i <= cap; ++i) {
            const QString name = QStringLiteral("OneDrive/f%1.bin").arg(i, 5, 10, QLatin1Char('0'));
            QVERIFY(tree.file(name, "online-only"));
            paths.append(tree.path(name));
        }
        QVERIFY(startFake());
        m_fake->defaultAnswer.delayMs = -1;

        KAbstractFileItemActionPlugin *plugin = createPlugin();
        QSignalSpy errors(plugin, &KAbstractFileItemActionPlugin::error);
        find(answered(plugin->actions(selection(paths), nullptr)), AlwaysKeep)->trigger();
        QTRY_COMPARE(m_fake->calls().size(), 1);
        const QStringList sent = m_fake->calls().first().mid(QStringLiteral("Pin ").size()).split(QLatin1Char(','));
        QCOMPARE(sent.size(), cap);
        QVERIFY(!sent.contains(paths.last()));
        QTRY_COMPARE(errors.count(), 1);
        const QString text = errors.at(0).at(0).toString();
        // The count is written the locale's way ("1,000" here).
        QVERIFY2(QString(text).remove(QLatin1Char(',')).startsWith(QString::number(cap) + QLatin1Char(' ')), qPrintable(text));
        QVERIFY2(text.contains(QStringLiteral(" requests to KOneDrive are already waiting for an answer, so “f%1.bin” was not kept on this device.")
                                   .arg(cap, 5, 10, QLatin1Char('0'))),
                 qPrintable(text));
    }

    /// Freeing up (or keeping) something that takes longer than D-Bus's
    /// default 25-second reply timeout is not reported as a failure.
    void keepingOnThisDeviceLongerThanTheDefaultTimeoutIsNotAFailure()
    {
        if (qEnvironmentVariableIsEmpty("KONEDRIVE_TEST_SLOW")) {
            QSKIP("takes 30 s; ctest runs it as actionplugintest_slow");
        }
        Tree tree;
        QVERIFY(tree.root(QStringLiteral("OneDrive")));
        QVERIFY(tree.file(QStringLiteral("OneDrive/doc.bin"), "online-only"));
        const QString doc = tree.path(QStringLiteral("OneDrive/doc.bin"));
        QVERIFY(startFake());
        m_fake->defaultAnswer.delayMs = 30000;

        KAbstractFileItemActionPlugin *plugin = createPlugin();
        QSignalSpy errors(plugin, &KAbstractFileItemActionPlugin::error);
        find(answered(plugin->actions(selection({doc}), nullptr)), AlwaysKeep)->trigger();
        QTRY_COMPARE_WITH_TIMEOUT(m_fake->delayedAnswersSent, 1, 40000);
        QTest::qWait(konedrive::SyncClient::ReportDelayMs + 500);
        QVERIFY2(errors.isEmpty(), errors.isEmpty() ? "" : qPrintable(errors.at(0).at(0).toString()));
    }
};

QTEST_MAIN(ActionPluginTest)

#include "actionplugintest.moc"
