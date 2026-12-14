// "Version History…": the revisions OneDrive keeps of one file, newest
// first, and Restore, which makes an earlier one the file's current content
// in OneDrive once the question is answered. The file here follows at the
// next sync; the dialog changes nothing here. A revision is what OneDrive,
// and every text the dialog shows, calls a version: `version` names a
// version of an item in the daemon's store.
//
// The dialog has a SyncClient of its own, so that its calls go with it and
// never outlive it: it deletes itself when it is closed.

#pragma once

#include <QDialog>

class QLabel;
class QPushButton;
class QTreeWidget;

namespace konedrive
{

class SyncClient;
struct FileRevisions;

class RevisionDialog : public QDialog
{
public:
    RevisionDialog(const QString &path, QWidget *parent);

    const QString &path() const
    {
        return m_path;
    }

private:
    /// Reads the revisions again; `notice` is said above them.
    void load(const QString &notice);
    void fill(const FileRevisions &revisions, const QString &notice);
    void updateButtons();
    void askToRestore();
    void restore(const QString &revisionId);
    void say(const QString &text);

    SyncClient *m_client;
    QString m_path;
    /// What RestoreRevision() names: the eTag the revisions shown were read
    /// with; empty while none are.
    QString m_etag;
    /// A call is under way: Reload and Restore wait for it.
    bool m_busy = false;
    QLabel *m_status;
    QTreeWidget *m_list;
    QPushButton *m_restore;
    QPushButton *m_reload;
};

} // namespace konedrive
