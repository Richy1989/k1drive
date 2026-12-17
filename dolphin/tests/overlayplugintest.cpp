// The overlay plugin as Dolphin loads and uses it: found under
// kf6/overlayicon, instantiated once through QPluginLoader, asked for each
// file's overlays, and listened to for overlaysChanged
// (dolphin src/kitemviews/kfileitemmodelrolesupdater.cpp).

#include "testsupport.h"

#include <KOverlayIconPlugin>
#include <KPluginMetaData>

#include <QDBusConnection>
#include <QDBusConnectionInterface>
#include <QFileInfo>
#include <QIcon>
#include <QImage>
#include <QPluginLoader>
#include <QSignalSpy>
#include <QStandardPaths>
#include <QTest>

using namespace testsupport;

namespace
{
const QStringList Cloud{QStringLiteral(":/k1drive/overlays/online-only.svg")};
const QStringList Syncing{QStringLiteral(":/k1drive/overlays/syncing.svg")};
const QStringList CheckOutline{QStringLiteral(":/k1drive/overlays/locally-available.svg")};
const QStringList CheckFilled{QStringLiteral(":/k1drive/overlays/kept-on-device.svg")};
const QStringList CheckHalf{QStringLiteral(":/k1drive/overlays/partly-kept.svg")};
const QStringList CloudHalf{QStringLiteral(":/k1drive/overlays/partly-kept-online-only.svg")};
const QStringList Error{QStringLiteral(":/k1drive/overlays/upload-blocked.svg")};
} // namespace

class OverlayPluginTest : public QObject
{
    Q_OBJECT

    KOverlayIconPlugin *m_plugin = nullptr;

    QStringList overlays(const QString &path)
    {
        return m_plugin->getOverlays(url(path));
    }

private Q_SLOTS:
    void initTestCase()
    {
        QStandardPaths::setTestModeEnabled(true);
        QPluginLoader loader(QStringLiteral(K1DRIVE_OVERLAY_PLUGIN));
        m_plugin = qobject_cast<KOverlayIconPlugin *>(loader.instance());
        QVERIFY2(m_plugin, qPrintable(loader.errorString()));
    }

    /// Where and how Dolphin looks for overlay plugins.
    void foundWhereDolphinLooks()
    {
        const QList<KPluginMetaData> plugins = KPluginMetaData::findPlugins(QStringLiteral("kf6/overlayicon"), {}, KPluginMetaData::AllowEmptyMetaData);
        const QString built = QFileInfo(QStringLiteral(K1DRIVE_OVERLAY_PLUGIN)).canonicalFilePath();
        KPluginMetaData ours;
        for (const KPluginMetaData &plugin : plugins) {
            if (QFileInfo(plugin.fileName()).canonicalFilePath() == built) {
                ours = plugin;
            }
        }
        QVERIFY2(ours.isValid(), "kf6/overlayicon does not list the built plugin");
        QCOMPARE(ours.pluginId(), QStringLiteral("k1driveoverlay"));
        QCOMPARE(qobject_cast<KOverlayIconPlugin *>(QPluginLoader(ours.fileName()).instance()), m_plugin);
    }

    void badgesRender_data()
    {
        QTest::addColumn<QString>("path");
        QTest::newRow("online-only") << Cloud.first();
        QTest::newRow("locally-available") << CheckOutline.first();
        QTest::newRow("kept-on-device") << CheckFilled.first();
        QTest::newRow("partly-kept") << CheckHalf.first();
        QTest::newRow("partly-kept-online-only") << CloudHalf.first();
        QTest::newRow("syncing") << Syncing.first();
        QTest::newRow("upload-blocked") << Error.first();
    }

    /// Load the embedded artwork as Dolphin does for its overlay sizes.
    void badgesRender()
    {
        QFETCH(QString, path);
        const QIcon icon = QIcon::fromTheme(path);
        for (const int side : {8, 16, 22, 32, 64}) {
            const QSize size(side, side);
            const QImage image = icon.pixmap(size, 1.0).toImage();
            QCOMPARE(image.size(), size);
            QCOMPARE(image.pixelColor(0, 0).alpha(), 0);
            QVERIFY(image.pixelColor(side / 2, side / 2).alpha() >= 224);
        }
    }

    void emblemForEachState_data()
    {
        QTest::addColumn<QByteArray>("state");
        // "none"; "own": the mount answers the pin on the file, as on every item a pin holds
        // for; "excepted": only the folder above carries it, as for a file excepted from
        // the folder's pin.
        QTest::addColumn<QString>("pin");
        QTest::addColumn<QStringList>("expected");
        QTest::newRow("online-only, not pinned: cloud") << QByteArray("online-only") << QStringLiteral("none") << Cloud;
        QTest::newRow("online-only, pinned: syncing (the sweep will fill it)") << QByteArray("online-only") << QStringLiteral("own") << Syncing;
        QTest::newRow("online-only, excepted from the folder's pin: cloud") << QByteArray("online-only") << QStringLiteral("excepted") << Cloud;
        QTest::newRow("hydrating: syncing") << QByteArray("hydrating") << QStringLiteral("none") << Syncing;
        QTest::newRow("hydrated, not pinned: outline check") << QByteArray("hydrated") << QStringLiteral("none") << CheckOutline;
        QTest::newRow("hydrated, pinned: filled check") << QByteArray("hydrated") << QStringLiteral("own") << CheckFilled;
        QTest::newRow("hydrated, excepted from the folder's pin: outline check") << QByteArray("hydrated") << QStringLiteral("excepted") << CheckOutline;
        QTest::newRow("no attribute: none") << QByteArray() << QStringLiteral("none") << QStringList();
        QTest::newRow("a value we do not know: none") << QByteArray("downloaded") << QStringLiteral("none") << QStringList();
    }

    void emblemForEachState()
    {
        QFETCH(QByteArray, state);
        QFETCH(QString, pin);
        QFETCH(QStringList, expected);
        Tree tree;
        QVERIFY(tree.root(QStringLiteral("OneDrive")));
        QVERIFY(tree.file(QStringLiteral("OneDrive/doc.bin"), state));
        if (pin == QLatin1String("own")) {
            QVERIFY(testsupport::pin(tree.path(QStringLiteral("OneDrive/doc.bin"))));
        }
        if (pin != QLatin1String("none")) {
            QVERIFY(testsupport::pin(tree.path(QStringLiteral("OneDrive"))));
        }
        QCOMPARE(overlays(tree.path(QStringLiteral("OneDrive/doc.bin"))), expected);
    }

    void emblemWhileWaitingToUpload_data()
    {
        QTest::addColumn<QByteArray>("state"); // "folder" makes a folder
        QTest::addColumn<QByteArray>("upload");
        QTest::addColumn<QStringList>("expected");
        QTest::newRow("changed here, pending: syncing") << QByteArray("hydrated") << QByteArray("pending") << Syncing;
        QTest::newRow("changed here, uploading: syncing") << QByteArray("hydrated") << QByteArray("uploading") << Syncing;
        QTest::newRow("changed here, blocked: error") << QByteArray("hydrated") << QByteArray("blocked") << Error;
        QTest::newRow("new here, no state yet, pending: syncing") << QByteArray() << QByteArray("pending") << Syncing;
        QTest::newRow("a new folder, pending: syncing") << QByteArray("folder") << QByteArray("pending") << Syncing;
        QTest::newRow("an upload value we do not know: the state's emblem") << QByteArray("hydrated") << QByteArray("later") << CheckFilled;
    }

    /// `user.k1drive.sync` wins over the state and the pin (every item
    /// here is pinned) while it is there.
    void emblemWhileWaitingToUpload()
    {
        QFETCH(QByteArray, state);
        QFETCH(QByteArray, upload);
        QFETCH(QStringList, expected);
        Tree tree;
        QVERIFY(tree.root(QStringLiteral("OneDrive")));
        const QString item = tree.path(QStringLiteral("OneDrive/item"));
        QVERIFY(state == "folder" ? tree.dir(QStringLiteral("OneDrive/item")) : tree.file(QStringLiteral("OneDrive/item"), state));
        QVERIFY(testsupport::pin(item));
        QVERIFY(setUploadState(item, upload));
        QCOMPARE(overlays(item), expected);
    }

    /// A placeholder carried out of the sync folder keeps its attribute, and
    /// gets no emblem there; the same attribute inside the folder does.
    void noEmblemOutsideRoot()
    {
        Tree tree;
        QVERIFY(tree.root(QStringLiteral("OneDrive")));
        QVERIFY(tree.dir(QStringLiteral("Documents")));
        QVERIFY(tree.file(QStringLiteral("Documents/moved-out.bin"), "online-only"));
        QVERIFY(tree.file(QStringLiteral("OneDrive/inside.bin"), "online-only"));
        QCOMPARE(overlays(tree.path(QStringLiteral("Documents/moved-out.bin"))), QStringList());
        QCOMPARE(overlays(tree.path(QStringLiteral("OneDrive/inside.bin"))), Cloud);
    }

    void rootFoundAboveTheFile_data()
    {
        QTest::addColumn<QString>("shownAs");
        QTest::newRow("directly in the root") << QStringLiteral("OneDrive/doc.bin");
        QTest::newRow("three folders down") << QStringLiteral("OneDrive/a/b/c/doc.bin");
        QTest::newRow("through a symbolic link to the root") << QStringLiteral("link/a/b/c/doc.bin");
    }

    void rootFoundAboveTheFile()
    {
        QFETCH(QString, shownAs);
        Tree tree;
        QVERIFY(tree.root(QStringLiteral("OneDrive")));
        QVERIFY(tree.file(QStringLiteral("OneDrive/doc.bin"), "hydrated"));
        QVERIFY(tree.file(QStringLiteral("OneDrive/a/b/c/doc.bin"), "hydrated"));
        QVERIFY(tree.symlink(QStringLiteral("OneDrive"), QStringLiteral("link")));
        QCOMPARE(overlays(tree.path(shownAs)), CheckOutline);
    }

    void linkOutOfTheRootLeadsOutside_data()
    {
        QTest::addColumn<QString>("shownAs");
        QTest::newRow("through a link in the root to a folder outside") << QStringLiteral("OneDrive/escape/f.bin");
        QTest::newRow("through .. out of the root") << QStringLiteral("OneDrive/../Elsewhere/f.bin");
    }

    /// What counts is where a file physically is, not how its path is
    /// spelled: a symbolic link inside the sync folder that points out of it
    /// does not bring the folder it points to inside.
    void linkOutOfTheRootLeadsOutside()
    {
        QFETCH(QString, shownAs);
        Tree tree;
        QVERIFY(tree.root(QStringLiteral("OneDrive")));
        QVERIFY(tree.file(QStringLiteral("Elsewhere/f.bin"), "online-only"));
        QVERIFY(tree.symlink(QStringLiteral("Elsewhere"), QStringLiteral("OneDrive/escape")));
        QVERIFY(tree.file(QStringLiteral("OneDrive/inside.bin"), "online-only"));
        QCOMPARE(overlays(tree.path(shownAs)), QStringList());
        QCOMPARE(overlays(tree.path(QStringLiteral("OneDrive/inside.bin"))), Cloud);
    }

    void emblemForEachFolderState_data()
    {
        QTest::addColumn<QByteArray>("state"); // what the mount answers by what is below the folder
        QTest::addColumn<QByteArray>("pin"); // empty: none
        QTest::addColumn<QStringList>("expected");
        const QByteArray whole("1"), partial("partial");
        QTest::newRow("a file below is being downloaded: syncing") << QByteArray("hydrating") << QByteArray() << Syncing;
        QTest::newRow("a file below is being downloaded, pinned: syncing") << QByteArray("hydrating") << whole << Syncing;
        QTest::newRow("a file below is being downloaded, pinned in part: syncing") << QByteArray("hydrating") << partial << Syncing;
        QTest::newRow("a file below is not on disk: cloud") << QByteArray("online-only") << QByteArray() << Cloud;
        QTest::newRow("a file below is not on disk, pinned: syncing (the sweep will fill it)") << QByteArray("online-only") << whole << Syncing;
        QTest::newRow("a file below is not on disk, pinned in part: half-green cloud") << QByteArray("online-only") << partial << CloudHalf;
        QTest::newRow("every file below is on disk: outline check") << QByteArray("hydrated") << QByteArray() << CheckOutline;
        QTest::newRow("every file below is on disk, pinned: filled check") << QByteArray("hydrated") << whole << CheckFilled;
        QTest::newRow("every file below is on disk, pinned in part: half-filled check") << QByteArray("hydrated") << partial << CheckHalf;
        QTest::newRow("a pin of a value we do not know: whole") << QByteArray("hydrated") << QByteArray("kept") << CheckFilled;
        QTest::newRow("no state: none") << QByteArray() << QByteArray() << QStringList();
        QTest::newRow("no state, pinned: filled check") << QByteArray() << whole << CheckFilled;
        QTest::newRow("a value we do not know: none") << QByteArray("downloaded") << QByteArray() << QStringList();
    }

    /// A folder's state and pin say what is below it; no file below is read.
    void emblemForEachFolderState()
    {
        QFETCH(QByteArray, state);
        QFETCH(QByteArray, pin);
        QFETCH(QStringList, expected);
        Tree tree;
        QVERIFY(tree.root(QStringLiteral("OneDrive")));
        QVERIFY(tree.dir(QStringLiteral("OneDrive/folder")));
        const QString folder = tree.path(QStringLiteral("OneDrive/folder"));
        if (!state.isEmpty()) {
            QVERIFY(setState(folder, state));
        }
        if (!pin.isEmpty()) {
            QVERIFY(testsupport::pin(folder, pin));
        }
        QCOMPARE(overlays(folder), expected);
    }

    /// A folder with something below it waiting to be uploaded shows it, as
    /// a file does: the upload state wins over the state below it.
    void folderWithUploadBelowShowsIt()
    {
        Tree tree;
        QVERIFY(tree.root(QStringLiteral("OneDrive")));
        QVERIFY(tree.dir(QStringLiteral("OneDrive/folder")));
        const QString folder = tree.path(QStringLiteral("OneDrive/folder"));
        QVERIFY(setState(folder, "online-only"));
        QVERIFY(setUploadState(folder, "pending"));
        QCOMPARE(overlays(folder), Syncing);
        QVERIFY(setUploadState(folder, "blocked"));
        QCOMPARE(overlays(folder), Error);
    }

    /// A symbolic link never gets an emblem -- it does not borrow the state
    /// or the pin of the placeholder or the folder it points to.
    void noEmblemOnSymlink()
    {
        Tree tree;
        QVERIFY(tree.root(QStringLiteral("OneDrive")));
        QVERIFY(tree.dir(QStringLiteral("OneDrive/folder")));
        QVERIFY(setState(tree.path(QStringLiteral("OneDrive/folder")), "online-only"));
        QVERIFY(tree.file(QStringLiteral("OneDrive/doc.bin"), "online-only"));
        QVERIFY(tree.symlink(QStringLiteral("OneDrive/doc.bin"), QStringLiteral("OneDrive/link.bin")));
        QVERIFY(tree.symlink(QStringLiteral("OneDrive/folder"), QStringLiteral("OneDrive/link")));
        QCOMPARE(overlays(tree.path(QStringLiteral("OneDrive/link.bin"))), QStringList());
        QCOMPARE(overlays(tree.path(QStringLiteral("OneDrive/link"))), QStringList());
        QCOMPARE(overlays(tree.path(QStringLiteral("OneDrive/folder"))), Cloud);
        QCOMPARE(overlays(tree.path(QStringLiteral("OneDrive/doc.bin"))), Cloud);
    }

    /// A folder a pin holds for gets the filled check, same as a pinned
    /// hydrated file (review #5); one excepted from the pin of the folder
    /// above it gets none, though that folder is pinned.
    void pinnedFolderGetsTheFilledCheck()
    {
        Tree tree;
        QVERIFY(tree.root(QStringLiteral("OneDrive")));
        QVERIFY(tree.dir(QStringLiteral("OneDrive/pinned/sub")));
        QVERIFY(testsupport::pin(tree.path(QStringLiteral("OneDrive/pinned"))));
        QVERIFY(tree.dir(QStringLiteral("OneDrive/pinned/excepted")));
        QVERIFY(testsupport::pin(tree.path(QStringLiteral("OneDrive/pinned/sub"))));
        QCOMPARE(overlays(tree.path(QStringLiteral("OneDrive/pinned"))), CheckFilled);
        QCOMPARE(overlays(tree.path(QStringLiteral("OneDrive/pinned/sub"))), CheckFilled);
        QCOMPARE(overlays(tree.path(QStringLiteral("OneDrive/pinned/excepted"))), QStringList());
    }

    /// Emblems come from the file's attribute, not from the daemon: with no
    /// k1drived on the bus at all, they are still drawn.
    void emblemsNeedNoDaemon()
    {
        QVERIFY(!QDBusConnection::sessionBus().interface()->isServiceRegistered(QStringLiteral("io.github.kartas39.K1Drive.Daemon")));
        Tree tree;
        QVERIFY(tree.root(QStringLiteral("OneDrive")));
        QVERIFY(tree.file(QStringLiteral("OneDrive/doc.bin"), "online-only"));
        QCOMPARE(overlays(tree.path(QStringLiteral("OneDrive/doc.bin"))), Cloud);
    }

    /// A download or a free-up changes the emblem without a reload: the
    /// daemon writes the state through a descriptor it holds, and the plugin
    /// announces the new overlays.
    void emblemFollowsStateChanges()
    {
        Tree tree;
        QVERIFY(tree.root(QStringLiteral("OneDrive")));
        QVERIFY(tree.file(QStringLiteral("OneDrive/sub/doc.bin"), "online-only"));
        const QString doc = tree.path(QStringLiteral("OneDrive/sub/doc.bin"));
        QCOMPARE(overlays(doc), Cloud);

        QSignalSpy changed(m_plugin, &KOverlayIconPlugin::overlaysChanged);
        QVERIFY(setState(doc, "hydrating"));
        QTRY_COMPARE(changed.count(), 1);
        QCOMPARE(changed.at(0).at(0).toUrl(), url(doc));
        QCOMPARE(changed.at(0).at(1).toStringList(), Syncing);

        // As the daemon does it: fsetxattr on its own descriptor.
        const int fd = ::open(native(doc).constData(), O_RDONLY | O_CLOEXEC);
        QVERIFY(fd >= 0);
        QCOMPARE(::fsetxattr(fd, "user.k1drive.state", "hydrated", 8, 0), 0);
        ::close(fd);
        QTRY_COMPARE(changed.count(), 2);
        QCOMPARE(changed.at(1).at(1).toStringList(), CheckOutline);

        QVERIFY(removeAttribute(doc, "user.k1drive.state"));
        QTRY_COMPARE(changed.count(), 3);
        QCOMPARE(changed.at(2).at(1).toStringList(), QStringList());
    }

    /// A folder Dolphin already asked about while it was ordinary, emptied
    /// and then registered as the sync folder: the files that appear in it
    /// get emblems, rather than the stale "not in a root".
    void folderRegisteredLaterGetsEmblems()
    {
        Tree tree;
        QVERIFY(tree.dir(QStringLiteral("OneDrive")));
        QVERIFY(tree.file(QStringLiteral("OneDrive/old.txt")));
        QCOMPARE(overlays(tree.path(QStringLiteral("OneDrive/old.txt"))), QStringList());

        QVERIFY(QFile::remove(tree.path(QStringLiteral("OneDrive/old.txt"))));
        QVERIFY(markRoot(tree.path(QStringLiteral("OneDrive"))));
        QVERIFY(tree.file(QStringLiteral("OneDrive/new.bin"), "online-only"));
        QTRY_COMPARE(overlays(tree.path(QStringLiteral("OneDrive/new.bin"))), Cloud);
    }

    /// A folder that stops being a sync root takes its files' emblems with it.
    void rootLosingItsMarkClearsEmblems()
    {
        Tree tree;
        QVERIFY(tree.root(QStringLiteral("OneDrive")));
        QVERIFY(tree.file(QStringLiteral("OneDrive/sub/doc.bin"), "online-only"));
        const QString doc = tree.path(QStringLiteral("OneDrive/sub/doc.bin"));
        QCOMPARE(overlays(doc), Cloud);

        QSignalSpy changed(m_plugin, &KOverlayIconPlugin::overlaysChanged);
        QVERIFY(removeAttribute(tree.path(QStringLiteral("OneDrive")), "user.k1drive.root"));
        QTRY_COMPARE(changed.count(), 1);
        QCOMPARE(changed.at(0).at(0).toUrl(), url(doc));
        QCOMPARE(changed.at(0).at(1).toStringList(), QStringList());
        QCOMPARE(overlays(doc), QStringList());
    }
};

QTEST_MAIN(OverlayPluginTest)

#include "overlayplugintest.moc"
