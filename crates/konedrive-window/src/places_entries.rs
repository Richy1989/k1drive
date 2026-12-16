//! Each account's folder in the file manager's places, named "OneDrive — `label`" or "Google
//! Drive — `label`" by the account's service ([`PlacesEntries`]): in KDE's `user-places.xbel` (Dolphin, KDE's file dialogs) and in GTK's
//! bookmarks (Nautilus, Nemo, Thunar, the GTK file dialogs), both written on every desktop. The
//! user's own entries stay exactly as they are; KDE's file is changed only where it exists, since
//! a file made here would keep KDE from adding its own places to it.

use std::ops::Range;
use std::path::{Path, PathBuf};

use konedrive_text::CloudService;

use crate::account_list::AccountList;
use crate::konedriverc;

/// The tag of an entry of ours in KDE's file: the account's id.
pub const ACCOUNT_KEY: &str = "konedrive-account";
/// The single-account versions' tag: `konedrive` = `1`.
const OLD_KEY: &str = "konedrive";
const KDE_OWNER: &str = "http://www.kde.org";
const FREEDESKTOP_OWNER: &str = "http://freedesktop.org";
/// Whether `name` is the name of an entry of ours: "OneDrive — …", "Google Drive — …".
fn is_ours(name: &str) -> bool {
    CloudService::ALL.iter().any(|service| name.strip_prefix(service.name()).is_some_and(|rest| rest.starts_with(" — ")))
}

/// An entry an account wants.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wanted {
    pub id: String,
    pub text: String,
    pub path: String,
}

/// The entries the accounts want; `None` until the daemon and every account have answered,
/// since an entry that looks unwanted may only be unknown yet.
pub fn wanted(list: &AccountList) -> Option<Vec<Wanted>> {
    let known = list.service_available && list.records().iter().all(|record| record.account_available && record.sync_available);
    known.then(|| {
        list.records()
            .iter()
            .filter(|record| !record.folder.path.is_empty())
            .map(|record| Wanted { id: record.id.clone(), text: record.title(), path: record.folder.path.clone() })
            .collect()
    })
}

fn file_uri(path: &str) -> String {
    url::Url::from_file_path(path).map(String::from).unwrap_or_else(|()| format!("file://{path}"))
}

/// The local path of a `file://` URI.
fn uri_path(uri: &str) -> Option<String> {
    let path = url::Url::parse(uri).ok()?.to_file_path().ok()?;
    Some(path.to_string_lossy().trim_end_matches('/').to_owned())
}

fn same_folder(uri: &str, path: &str) -> bool {
    uri_path(uri).is_some_and(|found| found == path.trim_end_matches('/'))
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// One `<bookmark>` of KDE's file.
struct Bookmark {
    range: Range<usize>,
    href: String,
    title: String,
    account: String,
    old: bool,
    /// KDE's own id of the place, kept when the entry is written anew.
    kde_id: String,
}

fn kde_metadata<'a>(bookmark: roxmltree::Node<'a, 'a>, name: &str) -> String {
    bookmark
        .children()
        .filter(|node| node.has_tag_name("info"))
        .flat_map(|info| info.children())
        .filter(|node| node.has_tag_name("metadata") && node.attribute("owner") == Some(KDE_OWNER))
        .flat_map(|metadata| metadata.children())
        .find(|node| node.tag_name().name() == name && node.tag_name().namespace().is_none())
        .and_then(|node| node.text())
        .unwrap_or_default()
        .to_owned()
}

/// The range of `range` with the blank before it, so that a removed entry leaves no empty line.
fn with_blank_before(text: &str, range: Range<usize>) -> Range<usize> {
    let start = text[..range.start].trim_end_matches([' ', '\t', '\n', '\r']).len();
    start..range.end
}

/// An entry of ours, as KDE's file holds it.
fn bookmark_text(wanted: &Wanted, icon: Option<&str>, kde_id: &str) -> String {
    let mut text = format!("\n <bookmark href=\"{}\">\n  <title>{}</title>\n  <info>\n", escape(&file_uri(&wanted.path)), escape(&wanted.text));
    if let Some(icon) = icon {
        text.push_str(&format!(
            "   <metadata owner=\"{FREEDESKTOP_OWNER}\">\n    <bookmark:icon name=\"{}\"/>\n   </metadata>\n",
            escape(icon)
        ));
    }
    text.push_str(&format!("   <metadata owner=\"{KDE_OWNER}\">\n"));
    if !kde_id.is_empty() {
        text.push_str(&format!("    <ID>{}</ID>\n", escape(kde_id)));
    }
    text.push_str(&format!("    <{ACCOUNT_KEY}>{}</{ACCOUNT_KEY}>\n   </metadata>\n  </info>\n </bookmark>", escape(&wanted.id)));
    text
}

/// KDE's file with our entries as `wanted` says; `None` when nothing changes or the file cannot
/// be read as XBEL.
pub fn xbel(text: &str, enabled: bool, wanted: Option<&[Wanted]>, icon: &str) -> Option<String> {
    let options = roxmltree::ParsingOptions { allow_dtd: true, ..roxmltree::ParsingOptions::default() };
    let document = roxmltree::Document::parse_with_options(text, options).ok()?;
    let root = document.root_element();
    if !root.has_tag_name("xbel") {
        return None;
    }
    let icon = root.lookup_namespace_uri(Some("bookmark")).is_some().then_some(icon);
    let bookmarks: Vec<Bookmark> = root
        .children()
        .filter(|node| node.has_tag_name("bookmark"))
        .map(|node| Bookmark {
            range: node.range(),
            href: node.attribute("href").unwrap_or_default().to_owned(),
            title: node.children().find(|child| child.has_tag_name("title")).and_then(|title| title.text()).unwrap_or_default().to_owned(),
            account: kde_metadata(node, ACCOUNT_KEY),
            old: kde_metadata(node, OLD_KEY) == "1",
            kde_id: kde_metadata(node, "ID"),
        })
        .collect();
    let ours = |bookmark: &Bookmark| !bookmark.account.is_empty() || bookmark.old;
    // Each bookmark's new text: None keeps it, Some("") removes it.
    let mut changes: Vec<Option<String>> = vec![None; bookmarks.len()];
    let mut added = String::new();
    if !enabled {
        // Every entry of ours goes, whatever the accounts say.
        for (index, bookmark) in bookmarks.iter().enumerate() {
            if ours(bookmark) {
                changes[index] = Some(String::new());
            }
        }
    } else {
        let wanted = wanted?;
        let mut taken: Vec<String> = bookmarks.iter().filter(|bookmark| !bookmark.account.is_empty()).map(|bookmark| bookmark.account.clone()).collect();
        // The single-account versions' entry: the account whose folder it shows takes it over,
        // in its place in the panel; otherwise it goes.
        let mut retagged = Vec::new();
        for (index, bookmark) in bookmarks.iter().enumerate().filter(|(_, bookmark)| bookmark.account.is_empty() && bookmark.old) {
            match wanted.iter().find(|wanted| same_folder(&bookmark.href, &wanted.path) && !taken.contains(&wanted.id)) {
                Some(heir) => {
                    taken.push(heir.id.clone());
                    retagged.push((index, heir.id.clone()));
                    changes[index] = Some(bookmark_text(heir, icon, &bookmark.kde_id).trim_start().to_owned());
                }
                None => changes[index] = Some(String::new()),
            }
        }
        // Entries no account wants any more, and any second entry of one account; each wanted
        // one updated in place.
        let mut seen: Vec<String> = Vec::new();
        for (index, bookmark) in bookmarks.iter().enumerate() {
            let account = match retagged.iter().find(|(at, _)| *at == index) {
                Some((_, id)) => id.clone(),
                None if !bookmark.account.is_empty() => bookmark.account.clone(),
                None => continue,
            };
            let Some(wanted) = wanted.iter().find(|wanted| wanted.id == account) else {
                changes[index] = Some(String::new());
                continue;
            };
            if seen.contains(&account) {
                changes[index] = Some(String::new());
                continue;
            }
            seen.push(account);
            if changes[index].is_none() && (!same_folder(&bookmark.href, &wanted.path) || bookmark.title != wanted.text) {
                changes[index] = Some(bookmark_text(wanted, icon, &bookmark.kde_id).trim_start().to_owned());
            }
        }
        for wanted in wanted.iter().filter(|wanted| !seen.contains(&wanted.id)) {
            added.push_str(&bookmark_text(wanted, icon, ""));
        }
    }
    if changes.iter().all(Option::is_none) && added.is_empty() {
        return None;
    }
    let mut out = text.to_owned();
    // The new entries go last, before `</xbel>`.
    if !added.is_empty() {
        let end = out.rfind("</xbel>")?;
        let at = out[..end].trim_end_matches([' ', '\t', '\n', '\r']).len();
        out.insert_str(at, &added);
    }
    for (bookmark, change) in bookmarks.iter().zip(changes).rev() {
        match change {
            Some(new) if new.is_empty() => out.replace_range(with_blank_before(text, bookmark.range.clone()), ""),
            Some(new) => out.replace_range(bookmark.range.clone(), &new),
            None => {}
        }
    }
    Some(out)
}

/// GTK's bookmarks with our lines as `wanted` says; `None` when nothing changes. Ours are the
/// lines named "OneDrive — …" or "Google Drive — …", matched to their account by the folder.
pub fn gtk(text: &str, enabled: bool, wanted: Option<&[Wanted]>) -> Option<String> {
    let wanted: &[Wanted] = if enabled { wanted? } else { &[] };
    let mut used = vec![false; wanted.len()];
    let mut lines: Vec<String> = Vec::new();
    for line in text.lines() {
        let (uri, name) = line.split_once(' ').unwrap_or((line, ""));
        if !is_ours(name) {
            lines.push(line.to_owned());
            continue;
        }
        if let Some(index) = (0..wanted.len()).find(|&index| !used[index] && same_folder(uri, &wanted[index].path)) {
            used[index] = true;
            lines.push(format!("{} {}", file_uri(&wanted[index].path), wanted[index].text));
        }
    }
    for (wanted, _) in wanted.iter().zip(&used).filter(|(_, used)| !**used) {
        lines.push(format!("{} {}", file_uri(&wanted.path), wanted.text));
    }
    let mut out = lines.join("\n");
    if !out.is_empty() {
        out.push('\n');
    }
    (out != text).then_some(out)
}

/// The icon of the entries: `folder-cloud`, or `cloudstatus` where the icon themes lack it.
fn icon_name() -> &'static str {
    let data_dirs = std::env::var("XDG_DATA_DIRS").ok().filter(|dirs| !dirs.is_empty()).unwrap_or_else(|| "/usr/local/share:/usr/share".to_owned());
    let has = data_dirs.split(':').map(|dir| Path::new(dir).join("icons")).any(|icons| {
        let themes = std::fs::read_dir(icons).into_iter().flatten().flatten();
        themes.flat_map(|theme| std::fs::read_dir(theme.path()).into_iter().flatten().flatten()).any(|size| {
            ["places/folder-cloud.svg", "places/folder-cloud.png"].iter().any(|file| size.path().join(file).exists())
        })
    });
    if has {
        "folder-cloud"
    } else {
        "cloudstatus"
    }
}

/// The data folder: `$XDG_DATA_HOME`, else `~/.local/share`.
fn data_dir() -> PathBuf {
    match std::env::var_os("XDG_DATA_HOME").filter(|dir| Path::new(dir).is_absolute()) {
        Some(dir) => PathBuf::from(dir),
        None => PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/share"),
    }
}

/// Writes `text` over `path`, whole or not at all.
fn replace(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let temporary = path.with_extension("konedrive-new");
    std::fs::write(&temporary, text)?;
    std::fs::rename(&temporary, path)
}

/// The two files, kept as the accounts and the setting say.
pub struct PlacesEntries {
    pub xbel: PathBuf,
    pub gtk: PathBuf,
    icon: &'static str,
    /// What was last made true: nothing is read again until it changes.
    last: Option<(bool, Option<Vec<Wanted>>)>,
}

impl PlacesEntries {
    /// The user's.
    pub fn user() -> Self {
        Self::at(data_dir().join("user-places.xbel"), konedriverc::config_dir().join("gtk-3.0/bookmarks"), icon_name())
    }

    pub fn at(xbel: PathBuf, gtk: PathBuf, icon: &'static str) -> Self {
        Self { xbel, gtk, icon, last: None }
    }

    /// Makes both files say what `list` and `enabled` want, when that changed.
    pub fn reconcile(&mut self, list: &AccountList, enabled: bool) {
        let wanted = wanted(list);
        let now = (enabled, wanted);
        if self.last.as_ref() == Some(&now) {
            return;
        }
        let (enabled, wanted) = &now;
        // KDE's: only where it exists.
        if let Ok(Some(text)) = read(&self.xbel) {
            write(&self.xbel, xbel(&text, *enabled, wanted.as_deref(), self.icon));
        }
        if let Ok(text) = read(&self.gtk) {
            write(&self.gtk, gtk(&text.unwrap_or_default(), *enabled, wanted.as_deref()));
        }
        // Not tried again until the accounts or the setting change, or the next start: this
        // runs at every change of the window.
        self.last = Some(now);
    }
}

/// The file's text; `None` when there is no file. A file that is there but cannot be read is
/// left alone: written over, the user's own entries in it would be lost.
fn read(path: &Path) -> Result<Option<String>, ()> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => {
            tracing::warn!("could not read {}: {error}", path.display());
            Err(())
        }
    }
}

/// Writes `new` over `path` when there is something to change.
fn write(path: &Path, new: Option<String>) {
    if let Some(new) = new {
        if let Err(error) = replace(path, &new) {
            tracing::warn!("could not write {}: {error}", path.display());
        }
    }
}

#[cfg(test)]
mod tests;
