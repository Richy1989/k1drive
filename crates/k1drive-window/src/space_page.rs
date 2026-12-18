//! The Space page of one account ([`SpacePage`]): the directory wanted, how it is shown, the
//! tree last read and laid out ([`SpaceLayout`]), the item picked; each change of it, and the
//! call to the service it needs. Every directory opened is read anew: only the directory asked
//! has its first level whole, which its table lists.

use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use k1drive_dbus::rows::{self, Freed};
use k1drive_text::CloudService;

use crate::account_connection::AccountCall;
use crate::data_size;
use crate::quota_parts::{parts_of, QuotaReading};
use crate::ring_chart::{self, find_target, PointTarget, RingChart, SectorItem, SizeBasis};
use crate::space_table::{SortColumn, SortOrder};
use crate::space_tree::{SpaceItemKind, SpaceTree, SHOWN};

/// How the directory is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SpaceDisplay {
    #[default]
    Chart,
    Table,
}

/// What the person does on the Space page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpaceAction {
    ShowDisplay(SpaceDisplay),
    ShowBasis(SizeBasis),
    SortBy(SortColumn),
    /// A click on the point (`x`, `y`) of the chart's 1000 × 1000 box.
    ClickChart { x: i32, y: i32 },
    GoUp,
    /// A click on the directory of the path above the chart that is this many names below the
    /// folder.
    OpenCrumb(usize),
    /// A click on an item of the table, and a double click.
    Pick(usize),
    OpenItem(usize),
    /// Open in the File Manager, for the item acted on.
    ShowInFileManager,
    FreeUp,
}

/// What [`SpacePage::sector_at`] answers for the centre, and for a point on nothing.
pub const AT_CENTRE: i32 = -2;
pub const AT_NOTHING: i32 = -1;

/// A tree read, laid out by one basis and one order: what the chart and the table draw, made
/// once for each change, never on the clock.
#[derive(Debug, Clone, PartialEq)]
pub struct SpaceLayout {
    /// Counts the layouts the program made, of every account: a new one is drawn anew.
    pub generation: u64,
    pub tree: SpaceTree,
    pub chart: RingChart,
    pub basis: SizeBasis,
    pub order: SortOrder,
}

/// What the account's Space page holds.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SpacePage {
    /// The directory wanted, by its names below the folder; empty for the folder itself.
    pub wanted: Vec<String>,
    /// A reading of `wanted` is under way.
    pub reading: bool,
    /// What the last reading could not do; empty when it did.
    pub failure: String,
    pub display: SpaceDisplay,
    pub basis: SizeBasis,
    pub order: SortOrder,
    /// What is shown: the last tree read, laid out; none before the first answer.
    pub layout: Option<Rc<SpaceLayout>>,
    /// The item of the layout's tree the panel shows; the directory when none.
    pub picked: Option<usize>,
    /// What the last Free Up Space here did, or could not do.
    pub note: String,
    /// The bytes of the folder's files in the cloud, as last read at the folder itself: what the
    /// quota bar tells from the rest of the quota used.
    pub folder_files: Option<u64>,
}

/// `names` below `folder`, as a path.
pub fn path_below(folder: &str, names: &[String]) -> String {
    let mut path = folder.trim_end_matches('/').to_owned();
    for name in names {
        path.push('/');
        path.push_str(name);
    }
    path
}

impl SpacePage {
    /// Does `action` on the page of the account whose folder is `folder`; the call it needs.
    /// Open in the File Manager is the window's, not the page's.
    pub fn act(&mut self, action: SpaceAction, folder: &str) -> Option<AccountCall> {
        match action {
            SpaceAction::ShowDisplay(display) => {
                self.display = display;
                None
            }
            SpaceAction::ShowBasis(basis) => {
                self.show_basis(basis);
                None
            }
            SpaceAction::SortBy(column) => {
                self.sort_by(column);
                None
            }
            SpaceAction::ClickChart { x, y } => self.click_chart(x, y, folder),
            SpaceAction::GoUp => self.go_up(folder),
            SpaceAction::OpenCrumb(depth) => self.open_crumb(depth, folder),
            SpaceAction::Pick(item) => {
                self.pick(item);
                None
            }
            SpaceAction::OpenItem(item) => self.open_item(item, folder),
            SpaceAction::ShowInFileManager => None,
            SpaceAction::FreeUp => self.free_up(folder),
        }
    }

    /// Reads the directory wanted of `folder` anew.
    pub fn read(&mut self, folder: &str) -> AccountCall {
        self.reading = true;
        AccountCall::SpaceBreakdown(path_below(folder, &self.wanted))
    }

    /// Opens the directory `names` below the folder.
    fn open(&mut self, names: Vec<String>, folder: &str) -> AccountCall {
        self.wanted = names;
        self.picked = None;
        self.note.clear();
        self.read(folder)
    }

    /// Takes the answer for `path`: a tree of the directory wanted, whose items at the folder
    /// itself have what else of `quota` is used beside them. An answer for another directory is
    /// dropped.
    pub fn answered(&mut self, path: &str, answer: Result<rows::SpaceBreakdown, String>, folder: &str, quota: QuotaReading, service: CloudService) {
        if path != path_below(folder, &self.wanted) {
            return;
        }
        self.reading = false;
        match answer {
            Err(error) => self.failure = error,
            Ok(breakdown) => {
                self.failure.clear();
                let name = self.wanted.last().cloned().unwrap_or_else(|| folder_name(folder));
                if self.wanted.is_empty() {
                    self.folder_files = Some(breakdown.usage.cloud_bytes);
                }
                let parts = parts_of(quota, breakdown.usage.cloud_bytes);
                let tree = SpaceTree::of(self.wanted.clone(), name, breakdown, parts, service);
                // The item picked stays picked when it is still there.
                let picked = self.picked.and_then(|item| {
                    let before = &self.layout.as_ref()?.tree;
                    tree.find(&before.names_of(item), before.items[item].kind)
                });
                self.picked = picked;
                self.lay_out(tree);
            }
        }
    }

    fn lay_out(&mut self, tree: SpaceTree) {
        static LAYOUTS: AtomicU64 = AtomicU64::new(0);
        let generation = LAYOUTS.fetch_add(1, Ordering::Relaxed) + 1;
        let chart = ring_chart::lay_out(&tree, self.basis);
        self.layout = Some(Rc::new(SpaceLayout { generation, tree, chart, basis: self.basis, order: self.order }));
    }

    fn lay_out_again(&mut self) {
        let Some(layout) = &self.layout else { return };
        let tree = layout.tree.clone();
        self.lay_out(tree);
    }

    fn show_basis(&mut self, basis: SizeBasis) {
        if basis != self.basis {
            self.basis = basis;
            self.lay_out_again();
        }
    }

    fn sort_by(&mut self, column: SortColumn) {
        self.order = self.order.clicked(column);
        self.lay_out_again();
    }

    /// What lies under the point (`x`, `y`) of the chart's 1000 × 1000 box: a sector's place,
    /// [`AT_CENTRE`] or [`AT_NOTHING`].
    pub fn sector_at(&self, x: i32, y: i32) -> i32 {
        let Some(layout) = &self.layout else { return AT_NOTHING };
        match find_target(&layout.chart, f64::from(x), f64::from(y)) {
            PointTarget::Centre => AT_CENTRE,
            PointTarget::Sector(at) => i32::try_from(at).unwrap_or(AT_NOTHING),
            PointTarget::Nothing => AT_NOTHING,
        }
    }

    /// A click on the point (`x`, `y`) of the chart: a directory opens, the centre goes up, a
    /// file or a part of the quota is picked, smaller items open the directory they are in.
    fn click_chart(&mut self, x: i32, y: i32, folder: &str) -> Option<AccountCall> {
        let layout = self.layout.clone()?;
        match find_target(&layout.chart, f64::from(x), f64::from(y)) {
            PointTarget::Centre => self.go_up(folder),
            PointTarget::Nothing => None,
            PointTarget::Sector(at) => match layout.chart.sectors[at].item {
                SectorItem::Item(item) => self.open_item(item, folder).or_else(|| {
                    self.pick(item);
                    None
                }),
                SectorItem::SmallerItems { directory, .. } if directory != SHOWN => self.open_item(directory, folder),
                SectorItem::SmallerItems { .. } => None,
            },
        }
    }

    /// Picks `item` of the tree shown for the panel.
    fn pick(&mut self, item: usize) {
        let Some(layout) = &self.layout else { return };
        if item < layout.tree.items.len() {
            self.picked = Some(item);
            self.note.clear();
        }
    }

    /// Opens `item` of the tree shown when it is a directory.
    fn open_item(&mut self, item: usize, folder: &str) -> Option<AccountCall> {
        let layout = self.layout.clone()?;
        let is_directory = layout.tree.items.get(item).is_some_and(|it| it.kind == SpaceItemKind::Directory);
        if !is_directory || item == SHOWN {
            return None;
        }
        Some(self.open(layout.tree.names_of(item), folder))
    }

    /// Goes to the directory the one wanted is in.
    fn go_up(&mut self, folder: &str) -> Option<AccountCall> {
        if self.wanted.is_empty() {
            return None;
        }
        let mut names = self.wanted.clone();
        names.pop();
        Some(self.open(names, folder))
    }

    /// Opens the directory of the path shown above the chart that is `depth` names below the
    /// folder.
    fn open_crumb(&mut self, depth: usize, folder: &str) -> Option<AccountCall> {
        if depth >= self.wanted.len() {
            return None;
        }
        let names = self.wanted[..depth].to_vec();
        Some(self.open(names, folder))
    }

    /// The item the panel shows and its buttons act on: the one picked, or the directory.
    pub fn acted_on(&self) -> Option<(usize, &SpaceTree)> {
        let layout = self.layout.as_deref()?;
        Some((self.picked.unwrap_or(SHOWN), &layout.tree))
    }

    /// The path in `folder` of the item acted on, and whether it is a directory; none for a part
    /// of the quota.
    pub fn acted_on_path(&self, folder: &str) -> Option<(String, bool)> {
        let (item, tree) = self.acted_on()?;
        let kind = tree.items[item].kind;
        if kind.is_quota_part() {
            return None;
        }
        Some((path_below(folder, &tree.names_of(item)), kind == SpaceItemKind::Directory))
    }

    /// Frees up the space the item acted on takes on this device.
    fn free_up(&mut self, folder: &str) -> Option<AccountCall> {
        let (path, _) = self.acted_on_path(folder)?;
        self.note.clear();
        Some(AccountCall::FreeUp(vec![path]))
    }

    /// Takes what Free Up Space did, and reads the directory again.
    pub fn freed_up(&mut self, answer: Result<Freed, String>, folder: &str) -> AccountCall {
        self.note = freed_text(answer);
        self.read(folder)
    }
}

fn folder_name(folder: &str) -> String {
    folder.trim_end_matches('/').rsplit('/').next().unwrap_or_default().to_owned()
}

/// What Free Up Space did, in a line.
fn freed_text(answer: Result<Freed, String>) -> String {
    match answer {
        Err(error) => format!("Could not free up space: {error}"),
        Ok(freed) => {
            let done = match freed.files {
                0 => "Nothing was freed up.".to_owned(),
                1 => format!("Freed 1 file ({}).", data_size::text(freed.bytes)),
                files => format!("Freed {files} files ({}).", data_size::text(freed.bytes)),
            };
            match freed.pinned {
                0 => done,
                1 => format!("{done} 1 file stays: it is being downloaded, open for writing or not uploaded yet."),
                pinned => format!("{done} {pinned} files stay: they are being downloaded, open for writing or not uploaded yet."),
            }
        }
    }
}

#[cfg(test)]
mod tests;
