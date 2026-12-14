#include "revisiondialog.h"

#include "filestate.h"
#include "syncclient.h"

#include <KLocalizedString>

#include <QDBusConnection>
#include <QDateTime>
#include <QDialogButtonBox>
#include <QHeaderView>
#include <QLabel>
#include <QLocale>
#include <QMessageBox>
#include <QPushButton>
#include <QTreeWidget>
#include <QVBoxLayout>

namespace konedrive
{

namespace
{
/// The column a row keeps its revision's id in, under Qt::UserRole.
constexpr int IdColumn = 0;
} // namespace

RevisionDialog::RevisionDialog(const QString &path, QWidget *parent)
    : QDialog(parent)
    , m_client(new SyncClient(QDBusConnection::sessionBus(), this))
    , m_path(path)
    , m_status(new QLabel(this))
    , m_list(new QTreeWidget(this))
{
    setAttribute(Qt::WA_DeleteOnClose);
    setObjectName(QStringLiteral("konedrive_revision_dialog"));
    setWindowTitle(i18nc("@title:window", "Version History — %1", fileName(path)));
    resize(640, 360);

    m_status->setObjectName(QStringLiteral("konedrive_revision_status"));
    m_status->setTextFormat(Qt::PlainText);
    m_status->setWordWrap(true);

    m_list->setObjectName(QStringLiteral("konedrive_revisions"));
    m_list->setHeaderLabels({i18nc("@title:column", "Version"), i18nc("@title:column", "Modified"), i18nc("@title:column", "Modified by"), i18nc("@title:column", "Size")});
    m_list->setRootIsDecorated(false);
    m_list->setAlternatingRowColors(true);
    m_list->header()->setSectionResizeMode(QHeaderView::ResizeToContents);
    m_list->header()->setSectionResizeMode(2, QHeaderView::Stretch);
    m_list->header()->setStretchLastSection(false);

    auto *buttons = new QDialogButtonBox(QDialogButtonBox::Close, this);
    m_restore = buttons->addButton(i18nc("@action:button", "Restore"), QDialogButtonBox::ActionRole);
    m_restore->setObjectName(QStringLiteral("konedrive_restore_revision"));
    m_reload = buttons->addButton(i18nc("@action:button", "Reload"), QDialogButtonBox::ActionRole);
    m_reload->setObjectName(QStringLiteral("konedrive_reload_revisions"));
    connect(buttons, &QDialogButtonBox::rejected, this, &QDialog::close);
    connect(m_reload, &QPushButton::clicked, this, [this]() {
        load(QString());
    });
    connect(m_restore, &QPushButton::clicked, this, &RevisionDialog::askToRestore);
    connect(m_list, &QTreeWidget::itemSelectionChanged, this, &RevisionDialog::updateButtons);

    auto *layout = new QVBoxLayout(this);
    layout->addWidget(m_status);
    layout->addWidget(m_list);
    layout->addWidget(buttons);
    load(QString());
}

void RevisionDialog::say(const QString &text)
{
    m_status->setText(text);
    m_status->setVisible(!text.isEmpty());
}

void RevisionDialog::load(const QString &notice)
{
    m_busy = true;
    m_etag.clear();
    m_list->clear();
    updateButtons();
    say(notice.isEmpty() ? i18nc("@info", "Asking OneDrive for the versions of “%1”…", fileName(m_path)) : notice);
    m_client->askRevisions(m_path, this, [this, notice](const std::optional<FileRevisions> &revisions, const QString &why) {
        m_busy = false;
        if (revisions) {
            fill(*revisions, notice);
        } else {
            say(notice.isEmpty() ? why : notice + QLatin1Char('\n') + why);
        }
        updateButtons();
    });
}

void RevisionDialog::fill(const FileRevisions &revisions, const QString &notice)
{
    m_etag = revisions.etag;
    const QLocale locale;
    for (const FileRevision &revision : revisions.revisions) {
        // The first is the file's content now.
        const QString id = m_list->topLevelItemCount() == 0 ? i18nc("@item:intable the version that is the file's content now", "%1 (current)", revision.id) : revision.id;
        const QString modified = revision.modifiedAt > 0 ? locale.toString(QDateTime::fromSecsSinceEpoch(revision.modifiedAt), QLocale::ShortFormat) : QString();
        const QString size = revision.size >= 0 ? locale.formattedDataSize(revision.size) : QString();
        auto *row = new QTreeWidgetItem(m_list, {id, modified, revision.modifiedBy, size});
        row->setData(IdColumn, Qt::UserRole, revision.id);
    }
    if (revisions.revisions.isEmpty()) {
        const QString none = i18nc("@info", "OneDrive keeps no versions of “%1”.", fileName(m_path));
        say(notice.isEmpty() ? none : notice + QLatin1Char('\n') + none);
    } else {
        say(notice);
    }
}

void RevisionDialog::updateButtons()
{
    m_reload->setEnabled(!m_busy);
    const QList<QTreeWidgetItem *> selected = m_list->selectedItems();
    // The current revision is the file's content already.
    m_restore->setEnabled(!m_busy && !m_etag.isEmpty() && !selected.isEmpty() && m_list->indexOfTopLevelItem(selected.first()) > 0);
}

void RevisionDialog::askToRestore()
{
    const QList<QTreeWidgetItem *> selected = m_list->selectedItems();
    if (!m_restore->isEnabled() || selected.isEmpty()) {
        return;
    }
    const QString id = selected.first()->data(IdColumn, Qt::UserRole).toString();
    auto *question = new QMessageBox(QMessageBox::Question,
                                     i18nc("@title:window", "Restore Version"),
                                     i18nc("@info",
                                           "Make version %1 the current content of “%2” in OneDrive? The current content stays among its versions.",
                                           id,
                                           fileName(m_path)),
                                     QMessageBox::Yes | QMessageBox::Cancel,
                                     this);
    question->setTextFormat(Qt::PlainText);
    question->setAttribute(Qt::WA_DeleteOnClose);
    question->setDefaultButton(QMessageBox::Cancel);
    question->button(QMessageBox::Yes)->setText(i18nc("@action:button", "Restore"));
    connect(question, &QMessageBox::finished, this, [this, id](int answer) {
        if (answer == QMessageBox::Yes) {
            restore(id);
        }
    });
    question->open();
}

void RevisionDialog::restore(const QString &revisionId)
{
    m_busy = true;
    updateButtons();
    say(i18nc("@info", "Restoring version %1 in OneDrive…", revisionId));
    m_client->restoreRevision(m_path, m_etag, revisionId, this, [this, revisionId](const QString &why) {
        m_busy = false;
        if (why.isEmpty()) {
            load(i18nc("@info", "Version %1 is now the current content of “%2” in OneDrive. The file here follows at the next sync.", revisionId, fileName(m_path)));
            return;
        }
        say(why);
        updateButtons();
    });
}

} // namespace konedrive
