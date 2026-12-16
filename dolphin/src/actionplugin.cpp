// "Always keep on this device", "Free up space", "Open in OneDrive" or "Open
// in Google Drive", and, for a OneDrive file, "Version History…" in Dolphin's
// context menu, as a section of their own under the service's name as the
// heading. With the service not running the section says so instead, and
// offers to start it.
//
// KFileItemActions creates this once per Dolphin window and calls actions()
// each time a context menu is built (kio src/widgets/kfileitemactions.cpp);
// an `error` it emits is shown in the window's message bar.

#include "filestate.h"
#include "generated/refusaltexts.h"
#include "revisiondialog.h"
#include "serviceunit.h"
#include "syncclient.h"

#include <KAbstractFileItemActionPlugin>
#include <KFileItem>
#include <KFileItemListProperties>
#include <KLocalizedString>
#include <KPluginFactory>

#include <QAction>
#include <QDesktopServices>
#include <QIcon>
#include <QPointer>
#include <QUrl>
#include <QWidget>

#include <optional>

class KonedriveActionPlugin : public KAbstractFileItemActionPlugin
{
    Q_OBJECT

public:
    KonedriveActionPlugin(QObject *parent, const QVariantList &)
        : KAbstractFileItemActionPlugin(parent)
        , m_client(new konedrive::SyncClient(QDBusConnection::sessionBus(), this))
        , m_unit(new konedrive::ServiceUnit(QDBusConnection::sessionBus(), this))
    {
        connect(m_client, &konedrive::SyncClient::failed, this, &KAbstractFileItemActionPlugin::error);
        connect(m_unit, &konedrive::ServiceUnit::failed, this, &KAbstractFileItemActionPlugin::error);
        connect(m_client, &konedrive::SyncClient::webUrlReady, this, [this](const QString &path, const QString &address) {
            // Only an address of the web is handed to the desktop, whatever
            // answered on the bus: never a local file or another scheme.
            const QUrl url(address, QUrl::StrictMode);
            if (!url.isValid() || url.scheme() != QLatin1String("https") || !QDesktopServices::openUrl(url)) {
                Q_EMIT error(i18nc("@info", "The page of “%1” in %2 could not be opened.", konedrive::fileName(path), m_service));
            }
        });
    }

    ~KonedriveActionPlugin() override
    {
        discardPreviousMenu();
    }

    QList<QAction *> actions(const KFileItemListProperties &fileItemInfos, QWidget *parentWidget) override
    {
        // The previous menu is gone by now; its actions would otherwise live
        // as long as the window they are parented to, and its answer, if it
        // is still to come, is nobody's.
        discardPreviousMenu();

        QStringList paths;
        const KFileItemList items = fileItemInfos.items();
        for (const KFileItem &item : items) {
            const QString path = item.localPath();
            if (!path.isEmpty()) {
                paths.append(path);
            }
        }
        // By the marks alone: a right click outside every sync folder costs
        // no call. Everything else is the daemon's answer, and nothing is
        // decided here from the marks instead.
        if (!konedrive::anyInSyncFolder(paths)) {
            return {};
        }

        auto *menu = new Menu(this);
        m_menu = menu;
        menu->service = m_service;

        // A section of the menu itself, not a submenu: a separator that
        // carries the heading (drawn where the widget style draws a
        // separator's text), the entries, and a closing separator.
        menu->heading = new QAction(parentWidget);
        menu->heading->setSeparator(true);
        // The service's name, as the last answer said it; this menu's answer says it again.
        menu->heading->setText(menu->service);
        menu->heading->setObjectName(QStringLiteral("konedrive_section"));
        menu->end = new QAction(parentWidget);
        menu->end->setSeparator(true);
        menu->end->setObjectName(QStringLiteral("konedrive_section_end"));

        // The bus itself says the daemon is not running, at once: there is
        // nobody to ask, and the section says so, with the way to start it.
        // Building the menu starts nothing; only the click does.
        if (m_client->isDaemonOffTheBus()) {
            menu->notRunning = new QAction(konedrive::serviceNotRunningText(), parentWidget);
            menu->notRunning->setObjectName(QStringLiteral("konedrive_service_not_running"));
            menu->notRunning->setEnabled(false);
            menu->startService = new QAction(QIcon::fromTheme(QString::fromLatin1(konedrive::StartServiceIcon)), konedrive::startServiceText(), parentWidget);
            menu->startService->setObjectName(QStringLiteral("konedrive_start_service"));
            connect(menu->startService, &QAction::triggered, menu, [this]() {
                m_unit->start();
            });
            return {menu->heading, menu->notRunning, menu->startService, menu->end};
        }

        // The menu is never held up for the daemon: the entries are handed
        // over at once, waiting -- shown, disabled, unchecked, with nothing
        // to ask the daemon for -- and are set when the answer comes. An
        // entry the answer hides is taken out of the open menu, which gets
        // shorter: QMenu lays itself out again on every change of an action.
        menu->heading->setProperty(konedrive::WaitingProperty, true);

        menu->alwaysKeep = new QAction(QIcon::fromTheme(QString::fromLatin1(konedrive::AlwaysKeepIcon)), i18nc("@action:inmenu", "Always Keep on This Device"), parentWidget);
        menu->alwaysKeep->setObjectName(QStringLiteral("konedrive_always_keep"));
        menu->alwaysKeep->setCheckable(true);
        menu->alwaysKeep->setEnabled(false);
        // The calls are the menu's own: with the menu discarded they are
        // not made, and before the answer there are no paths to make them with.
        connect(menu->alwaysKeep, &QAction::triggered, menu, [this, menu](bool checked) {
            // Windows-like (D-A): unchecking it only unpins -- it never
            // frees space on its own, "Free up space" does that.
            m_client->start(checked ? konedrive::Operation::AlwaysKeep : konedrive::Operation::Unpin, menu->paths, menu->service);
        });

        menu->freeUp = new QAction(QIcon::fromTheme(QString::fromLatin1(konedrive::FreeUpSpaceIcon)), i18nc("@action:inmenu", "Free Up Space"), parentWidget);
        menu->freeUp->setObjectName(QStringLiteral("konedrive_free_up_space"));
        menu->freeUp->setEnabled(false);
        connect(menu->freeUp, &QAction::triggered, menu, [this, menu]() {
            m_client->start(konedrive::Operation::FreeUpSpace, menu->paths, menu->service);
        });

        menu->openOnline = new QAction(QIcon::fromTheme(QString::fromLatin1(konedrive::OpenOnlineIcon)), konedrive::openOnlineText(menu->service), parentWidget);
        menu->openOnline->setObjectName(QStringLiteral("konedrive_open_online"));
        menu->openOnline->setEnabled(false);
        connect(menu->openOnline, &QAction::triggered, menu, [this, menu]() {
            if (!menu->openOnlinePath.isEmpty()) {
                m_client->start(konedrive::Operation::OpenOnline, {menu->openOnlinePath}, menu->service);
            }
        });

        menu->revisionHistory = new QAction(QIcon::fromTheme(QString::fromLatin1(konedrive::RevisionHistoryIcon)), i18nc("@action:inmenu", "Version History…"), parentWidget);
        menu->revisionHistory->setObjectName(QStringLiteral("konedrive_revision_history"));
        menu->revisionHistory->setEnabled(false);
        connect(menu->revisionHistory, &QAction::triggered, menu, [this, menu, window = QPointer<QWidget>(parentWidget)]() {
            if (!menu->revisionHistoryPath.isEmpty()) {
                showRevisions(menu->revisionHistoryPath, window.data());
            }
        });

        // The answer is the menu's too: it is dropped with it.
        m_client->askMenu(paths, menu, [this, menu](const std::optional<konedrive::MenuAnswer> &answer) {
            if (answer && !answer->service.isEmpty()) {
                m_service = answer->service;
            }
            // No answer -- no daemon, an error, none in time -- is an answer
            // that offers nothing.
            menu->show(answer.value_or(konedrive::MenuAnswer()));
        });

        return {menu->heading, menu->alwaysKeep, menu->freeUp, menu->openOnline, menu->revisionHistory, menu->end};
    }

private:
    /// One dialog at a time: the one of `path` is raised if it is open,
    /// another one is closed.
    void showRevisions(const QString &path, QWidget *window)
    {
        if (m_revisions && m_revisions->path() == path) {
            m_revisions->raise();
            m_revisions->activateWindow();
            return;
        }
        if (m_revisions) {
            m_revisions->close();
        }
        m_revisions = new konedrive::RevisionDialog(path, window);
        m_revisions->show();
    }

    /// The entries handed over for one menu, and what they ask the daemon
    /// for once it has answered.
    ///
    /// The actions belong to the widget they were made for, which can go at
    /// any time -- the window closed while the answer was on its way -- so
    /// each is looked at through a guarded pointer, and one that is gone is
    /// not touched.
    class Menu : public QObject
    {
    public:
        using QObject::QObject;

        QPointer<QAction> heading;
        QPointer<QAction> alwaysKeep;
        QPointer<QAction> freeUp;
        QPointer<QAction> openOnline;
        QPointer<QAction> revisionHistory;
        /// With the service not running, in place of the four above.
        QPointer<QAction> notRunning;
        QPointer<QAction> startService;
        QPointer<QAction> end;
        /// What Pin(), Unpin() or FreeUp() is called with: empty until the
        /// daemon has answered, so that a waiting entry asks for nothing.
        QStringList paths;
        /// What WebUrl() is called with; empty until then, too.
        QString openOnlinePath;
        /// What Revisions() is called with; empty until then, too.
        QString revisionHistoryPath;
        /// The name of the service the entries and the refusals name: the
        /// answer's, once it has named one.
        QString service;

        /// Sets every entry that is still there from `answer`.
        void show(const konedrive::MenuAnswer &answer)
        {
            using Keep = konedrive::MenuAnswer::AlwaysKeep;
            using Offer = konedrive::MenuAnswer::Offer;
            using Why = konedrive::MenuAnswer::FreeUpWhy;
            paths = answer.paths;
            openOnlinePath = answer.openOnlinePath;
            if (!answer.service.isEmpty()) {
                service = answer.service;
            }
            if (heading) {
                heading->setText(service);
            }
            if (openOnline) {
                openOnline->setText(konedrive::openOnlineText(service));
            }
            revisionHistoryPath = answer.revisionHistory == Offer::Enabled ? answer.paths.first() : QString();

            if (alwaysKeep) {
                alwaysKeep->setVisible(answer.alwaysKeep != Keep::Hidden);
                alwaysKeep->setChecked(answer.alwaysKeep == Keep::On);
                alwaysKeep->setEnabled(answer.alwaysKeep != Keep::Hidden);
            }
            if (freeUp) {
                freeUp->setVisible(answer.freeUp != Offer::Hidden);
                freeUp->setEnabled(answer.freeUp == Offer::Enabled);
                // Why FreeUp() would be refused, in a tooltip's length: the
                // catalogue's words (crates/konedrive-text, src/menu.rs),
                // beside those of the refusal itself.
                const QString why = konedrive::freeUpWhyToolTip(answer.freeUp == Offer::Disabled ? answer.freeUpWhy : Why::NotSaid);
                if (!why.isEmpty()) {
                    freeUp->setToolTip(why);
                }
            }
            if (openOnline) {
                openOnline->setVisible(answer.openOnline != Offer::Hidden);
                openOnline->setEnabled(answer.openOnline == Offer::Enabled);
                if (answer.openOnline == Offer::Disabled) {
                    openOnline->setToolTip(konedrive::notInServiceToolTip(service));
                }
            }
            if (revisionHistory) {
                revisionHistory->setVisible(answer.revisionHistory != Offer::Hidden);
                revisionHistory->setEnabled(answer.revisionHistory == Offer::Enabled);
                if (answer.revisionHistory == Offer::Disabled) {
                    revisionHistory->setToolTip(konedrive::notInServiceToolTip(service));
                }
            }
            // With nothing offered the section goes too.
            const bool any = answer.alwaysKeep != Keep::Hidden || answer.freeUp != Offer::Hidden || answer.openOnline != Offer::Hidden
                || answer.revisionHistory != Offer::Hidden;
            if (end) {
                end->setVisible(any);
            }
            if (heading) {
                heading->setVisible(any);
                heading->setProperty(konedrive::WaitingProperty, false);
            }
        }

        /// The actions go with the menu they were made for.
        ~Menu() override
        {
            for (const QPointer<QAction> &action : {heading, alwaysKeep, freeUp, openOnline, revisionHistory, notRunning, startService, end}) {
                delete action.data();
            }
        }
    };

    void discardPreviousMenu()
    {
        delete m_menu.data();
    }

    konedrive::SyncClient *m_client;
    konedrive::ServiceUnit *m_unit;
    QPointer<Menu> m_menu;
    QPointer<konedrive::RevisionDialog> m_revisions;
    /// The name of the service the last answer of Menu named: a menu waiting
    /// for its answer names it, so that the entries of a person whose
    /// accounts are of one service never change their words as it comes.
    QString m_service = konedrive::serviceName(QStringLiteral("onedrive"));
};

K_PLUGIN_CLASS_WITH_JSON(KonedriveActionPlugin, "konedriveactions.json")

#include "actionplugin.moc"
