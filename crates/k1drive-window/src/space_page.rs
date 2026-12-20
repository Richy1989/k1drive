//! The Space page of one account ([`SpacePage`]): the directory wanted, how it is shown, the
//! tree last read and laid out ([`SpaceLayout`]), the item picked; each change of it, and the
//! call to the service it needs. Every directory opened is read anew: only the directory asked
//! has its first level whole, which its table lists.

use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use k1drive_dbus::rows::{self, Freed, SharedFolder};
use k1drive_text::CloudService;

use crate::account_connection::AccountCall;
use crate::data_size;
use crate::item_menu::{AlwaysKeep, ItemMenu, ItemMenuEntry, MenuOffers};
use crate::quota_parts::{parts_of, QuotaReading};
use crate::ring_chart::{self, find_target, PointTarget, RingChart, SectorItem, SizeBasis};
use crate::space_table::{sorted_children, SortColumn, SortOrder};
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
    /// The arrows in the table: the row under the one picked, or over it.
    PickNextRow,
    PickPreviousRow,
    /// Return in the table: the directory picked opens.
    OpenPicked,
    /// Open in the File Manager, for the item acted on.
    ShowInFileManager,
    FreeUp,
    /// A right click on the point (`x`, `y`) of the chart's box, and on an item of the table.
    AskMenuAt { x: i32, y: i32 },
    AskMenu(usize),
    /// A click on an entry of the context menu.
    Choose(ItemMenuEntry),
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
    /// The items of the first level in the table's order.
    pub rows: Vec<usize>,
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
    /// How many readings were asked: the number of the last one, the only one whose answer is
    /// taken.
    reads: u64,
    /// Something changed while a reading was under way: one more follows it.
    is_behind: bool,
    /// What the last reading could not do; empty when it did.
    pub failure: String,
    pub display: SpaceDisplay,
    pub basis: SizeBasis,
    pub order: SortOrder,
    /// What is shown: the last tree read, laid out; none before the first answer.
    pub layout: Option<Rc<SpaceLayout>>,
    /// The item of the layout's tree the panel shows; the directory when none.
    pub picked: Option<usize>,
    /// The context menu asked for last, until it or anything else of the page is used.
    pub menu: Option<ItemMenu>,
    /// How many context menus were asked for.
    menus: u64,
    /// What the last Free Up Space or Always Keep on This Device here did, or could not do.
    pub note: String,
    /// What the quota bar shows: the last reading of the folder itself, with the quota told
    /// after it when none was then.
    pub folder_reading: Option<FolderReading>,
}

/// The folder's files and the quota, of one moment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FolderReading {
    /// The bytes of the folder's files in the cloud.
    pub files: u64,
    pub quota: QuotaReading,
}

/// Where `shared_folders` are, each by its names below `folder`.
fn list_shared_folder_places(folder: &str, shared_folders: &[SharedFolder]) -> Vec<Vec<String>> {
    let names = |path: &str| Some(Path::new(path).strip_prefix(folder).ok()?.iter().map(|name| name.to_string_lossy().into_owned()).collect());
    shared_folders.iter().filter_map(|shared_folder| names(&shared_folder.path)).collect()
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
        // One use of the page ends the menu asked before: an answer still to come shows nothing.
        let menu = self.menu.take();
        match action {
            SpaceAction::ShowDisplay(display) => {
                self.display = display;
                self.leave_shared_folder(folder)
            }
            SpaceAction::ShowBasis(basis) => {
                self.show_basis(basis);
                self.leave_shared_folder(folder)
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
            SpaceAction::PickNextRow => {
                self.pick_next_row();
                None
            }
            SpaceAction::PickPreviousRow => {
                self.pick_previous_row();
                None
            }
            SpaceAction::OpenPicked => self.picked.and_then(|item| self.open_item(item, folder)),
            SpaceAction::ShowInFileManager => None,
            SpaceAction::FreeUp => self.free_up(folder),
            SpaceAction::AskMenuAt { x, y } => self.ask_menu_at(x, y, folder),
            SpaceAction::AskMenu(item) => self.ask_menu(item, folder),
            SpaceAction::Choose(entry) => self.choose(entry, menu?),
        }
    }

    /// The account's folder is another one, or none: what was read of the one before is gone,
    /// and how the page shows stays.
    pub fn forget_folder(&mut self) {
        *self = Self { display: self.display, basis: self.basis, order: self.order, reads: self.reads + 1, menus: self.menus, ..Self::default() };
    }

    /// Reads the directory wanted of `folder` anew.
    pub fn read(&mut self, folder: &str) -> AccountCall {
        self.reading = true;
        self.is_behind = false;
        self.reads += 1;
        AccountCall::SpaceBreakdown { read: self.reads, path: path_below(folder, &self.wanted) }
    }

    /// The folder's files changed while the page is shown: reads the directory again, after the
    /// reading under way when there is one.
    pub fn follow_changes(&mut self, folder: &str) -> Option<AccountCall> {
        if self.reading {
            self.is_behind = true;
            return None;
        }
        Some(self.read(folder))
    }

    /// The quota is told for the first time: reads the directory again for the parts of it. A
    /// reading under way takes the quota as it is when it is answered.
    pub fn take_first_quota(&mut self, folder: &str) -> Option<AccountCall> {
        (!self.reading).then(|| self.read(folder))
    }

    /// Opens the directory `names` below the folder.
    fn open(&mut self, names: Vec<String>, folder: &str) -> AccountCall {
        self.wanted = names;
        self.picked = None;
        self.note.clear();
        self.read(folder)
    }

    /// Takes the answer of the reading `read` of `folder`, which shows `shared_folders`, in an
    /// account of `service` with `quota`: a tree of the directory wanted, whose items at the folder
    /// itself have what else of the quota is used beside them. An answer of another reading than
    /// the last is dropped: it is of another directory, of a folder the account had before, or
    /// older than the one to come. When the directory could not be read, the one shown is wanted
    /// again. The call is the next reading: of another directory when the view shows nothing of
    /// this one ([`Self::leave_shared_folder`]), or of the same one when something changed during
    /// this reading.
    pub fn answered(&mut self, read: u64, answer: Result<rows::SpaceBreakdown, String>, folder: &str, shared_folders: &[SharedFolder], quota: QuotaReading, service: CloudService) -> Option<AccountCall> {
        if read != self.reads {
            return None;
        }
        self.reading = false;
        // The folder was read before the quota was told: the bar has it from here on.
        if let Some(reading) = self.folder_reading.as_mut().filter(|reading| !reading.quota.is_told()) {
            reading.quota = quota;
        }
        match answer {
            Err(error) => {
                self.failure = error;
                if let Some(layout) = &self.layout {
                    self.wanted = layout.tree.directory.clone();
                }
            }
            Ok(breakdown) => {
                self.failure.clear();
                let name = self.wanted.last().cloned().unwrap_or_else(|| folder_name(folder));
                if self.wanted.is_empty() {
                    self.folder_reading = Some(FolderReading { files: breakdown.usage.cloud_bytes, quota });
                }
                let parts = parts_of(quota, breakdown.usage.cloud_bytes);
                let mut tree = SpaceTree::of(self.wanted.clone(), name, breakdown, parts, service);
                tree.mark_shared_folders(&list_shared_folder_places(folder, shared_folders));
                // The item picked stays picked when it is still there.
                let picked = self.picked.and_then(|item| {
                    let before = &self.layout.as_ref()?.tree;
                    tree.find(&before.names_of(item), before.items[item].kind)
                });
                self.picked = picked;
                // Nothing changed: what is drawn stays, with what the pointer is on.
                if self.layout.as_ref().is_none_or(|layout| layout.tree != tree) {
                    self.lay_out(tree);
                }
                if let Some(call) = self.leave_shared_folder(folder) {
                    return Some(call);
                }
            }
        }
        self.is_behind.then(|| self.read(folder))
    }

    fn lay_out(&mut self, tree: SpaceTree) {
        static LAYOUTS: AtomicU64 = AtomicU64::new(0);
        let generation = LAYOUTS.fetch_add(1, Ordering::Relaxed) + 1;
        let chart = ring_chart::lay_out(&tree, self.basis);
        let rows = sorted_children(&tree, self.order);
        self.layout = Some(Rc::new(SpaceLayout { generation, tree, chart, rows, basis: self.basis, order: self.order }));
    }

    fn lay_out_again(&mut self) {
        let Some(layout) = &self.layout else { return };
        let tree = layout.tree.clone();
        self.lay_out(tree);
    }

    /// The rings are drawn by the size in the cloud, what the account's quota is used by: the
    /// folders shared with the account are in their owners' storage, and not in them.
    pub fn shows_quota_alone(&self) -> bool {
        self.display == SpaceDisplay::Chart && self.basis == SizeBasis::Cloud
    }

    /// Leaves a folder shared with the account when the rings have nothing of it
    /// ([`Self::shows_quota_alone`]): the directory its shortcut is in opens, and an item of one is
    /// no longer picked. Another directory asked for meanwhile is waited for.
    fn leave_shared_folder(&mut self, folder: &str) -> Option<AccountCall> {
        let layout = self.layout.clone().filter(|layout| self.shows_quota_alone() && layout.tree.directory == self.wanted)?;
        let tree = &layout.tree;
        if let Some(at) = tree.shared_folder_depth {
            return Some(self.open(tree.directory[..at.saturating_sub(1)].to_vec(), folder));
        }
        self.picked = self.picked.filter(|item| !tree.items[*item].is_in_owners_storage);
        None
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

    /// Picks `item` of the tree shown for the panel; the directory shown is none picked.
    fn pick(&mut self, item: usize) {
        let Some(layout) = &self.layout else { return };
        if item < layout.tree.items.len() {
            self.picked = (item != SHOWN).then_some(item);
            self.note.clear();
        }
    }

    /// The place of the item picked among the table's rows.
    pub fn picked_row(&self) -> Option<usize> {
        let picked = self.picked?;
        self.layout.as_ref()?.rows.iter().position(|item| *item == picked)
    }

    /// Picks the row under the one picked: the first when none is, and the last stays.
    fn pick_next_row(&mut self) {
        let row = self.picked_row().map_or(0, |row| row + 1);
        self.pick_row(row);
    }

    /// Picks the row over the one picked: the last when none is, and the first stays.
    fn pick_previous_row(&mut self) {
        let Some(layout) = &self.layout else { return };
        let row = self.picked_row().unwrap_or(layout.rows.len()).saturating_sub(1);
        self.pick_row(row);
    }

    fn pick_row(&mut self, row: usize) {
        let item = self.layout.as_ref().and_then(|layout| layout.rows.get(row).copied());
        if let Some(item) = item {
            self.pick(item);
        }
    }

    /// Opens `item` of the tree shown when it is a directory.
    fn open_item(&mut self, item: usize, folder: &str) -> Option<AccountCall> {
        let layout = self.layout.clone()?;
        let is_directory = layout.tree.items.get(item).is_some_and(|it| it.kind == SpaceItemKind::Directory);
        if !is_directory || item == SHOWN {
            return None;
        }
        Some(self.open(layout.tree.find_path_names(item)?, folder))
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

    /// The path in `folder` of the item acted on, and whether it is a directory; none for an item
    /// with no path to act on ([`SpaceTree::find_path_names`]).
    pub fn acted_on_path(&self, folder: &str) -> Option<(String, bool)> {
        let (item, tree) = self.acted_on()?;
        Some((path_below(folder, &tree.find_path_names(item)?), tree.items[item].kind == SpaceItemKind::Directory))
    }

    /// Whether the panel acts on the account's folder itself.
    pub fn acts_on_whole_folder(&self) -> bool {
        self.acted_on().is_some_and(|(item, tree)| item == SHOWN && tree.directory.is_empty())
    }

    /// Frees up the space the item acted on takes on this device. Never the whole folder's:
    /// `Files.FreeUp` takes every pin off below it, and `Folder.FreeUpSpace`, asked about first,
    /// leaves them.
    fn free_up(&mut self, folder: &str) -> Option<AccountCall> {
        if self.acts_on_whole_folder() {
            return None;
        }
        let (path, _) = self.acted_on_path(folder)?;
        self.note.clear();
        Some(AccountCall::FreeUp(path))
    }

    /// Asks for the menu of what is under the point (`x`, `y`) of the chart: an item, or the
    /// directory shown in the centre. Smaller items are no one item, and have none.
    fn ask_menu_at(&mut self, x: i32, y: i32, folder: &str) -> Option<AccountCall> {
        let layout = self.layout.as_ref()?;
        let item = match find_target(&layout.chart, f64::from(x), f64::from(y)) {
            PointTarget::Centre => SHOWN,
            PointTarget::Nothing => return None,
            PointTarget::Sector(at) => match layout.chart.sectors[at].item {
                SectorItem::Item(item) => item,
                SectorItem::SmallerItems { .. } => return None,
            },
        };
        self.ask_menu(item, folder)
    }

    /// Picks `item` of the tree shown and asks what its menu offers. An item with no path to act
    /// on has no menu ([`SpaceTree::find_path_names`]).
    fn ask_menu(&mut self, item: usize, folder: &str) -> Option<AccountCall> {
        self.pick(item);
        let tree = &self.layout.as_ref()?.tree;
        let asked = tree.items.get(item)?;
        let path = path_below(folder, &tree.find_path_names(item)?);
        let is_whole_folder = item == SHOWN && tree.directory.is_empty();
        self.menus += 1;
        self.menu = Some(ItemMenu {
            number: self.menus,
            path: path.clone(),
            is_directory: asked.kind == SpaceItemKind::Directory,
            is_whole_folder,
            offers: is_whole_folder.then(|| MenuOffers::of_whole_folder(asked.usage.device_bytes)),
        });
        (!is_whole_folder).then_some(AccountCall::ItemMenu { number: self.menus, path })
    }

    /// Takes what the service offers in the menu `number`, which is shown now. When it could not
    /// say, the menu has only what the window does itself.
    pub fn menu_answered(&mut self, number: u64, answer: Result<MenuOffers, String>) {
        if let Some(menu) = self.menu.as_mut().filter(|menu| menu.number == number) {
            menu.offers = Some(answer.unwrap_or_default());
        }
    }

    /// The page is left: a menu asked for on it is not shown on another one.
    pub fn close_menu(&mut self) {
        self.menu = None;
    }

    /// Does `entry` of `menu`. Free Up Space of the whole folder asks first, which the window
    /// does, as it does Open in the File Manager.
    fn choose(&mut self, entry: ItemMenuEntry, menu: ItemMenu) -> Option<AccountCall> {
        match entry {
            ItemMenuEntry::AlwaysKeep => {
                let keep = match menu.offers?.always_keep {
                    AlwaysKeep::Hidden => return None,
                    AlwaysKeep::Off => true,
                    AlwaysKeep::On => false,
                };
                self.note.clear();
                Some(AccountCall::SetAlwaysKeep { path: menu.path, keep })
            }
            ItemMenuEntry::FreeUp if !menu.is_whole_folder => {
                self.note.clear();
                Some(AccountCall::FreeUp(menu.path))
            }
            ItemMenuEntry::FreeUp | ItemMenuEntry::ShowInFileManager => None,
        }
    }

    /// Takes what pinning the item at `path` did, or taking its pin off. Nothing of a folder that
    /// is no longer the account's is said. What is downloaded for a pin is read as it comes.
    pub fn always_keep_set(&mut self, path: &str, keep: bool, answer: Result<(), String>, folder: &str) {
        if is_in(folder, path) {
            self.note = format!("{}: {}", folder_name(path), always_keep_text(keep, answer));
        }
    }

    /// Takes what Free Up Space did with the item at `path`, and reads the directory again. The
    /// note names the item: another one may be picked by now. Nothing of a folder that is no
    /// longer the account's is said.
    pub fn freed_up(&mut self, path: &str, answer: Result<Freed, String>, folder: &str) -> Option<AccountCall> {
        if !is_in(folder, path) {
            return None;
        }
        self.note = format!("{}: {}", folder_name(path), freed_text(answer));
        Some(self.read(folder))
    }
}

fn folder_name(folder: &str) -> String {
    folder.trim_end_matches('/').rsplit('/').next().unwrap_or_default().to_owned()
}

/// Whether `path` is the account's folder `folder` or below it; not while the account has none.
fn is_in(folder: &str, path: &str) -> bool {
    !folder.is_empty() && std::path::Path::new(path).starts_with(folder)
}

/// What Always Keep on This Device did with an item, after the item's name.
fn always_keep_text(keep: bool, answer: Result<(), String>) -> String {
    match (keep, answer) {
        (true, Ok(())) => "always kept on this device. What is not here yet will be downloaded.".to_owned(),
        (true, Err(error)) => format!("could not be kept on this device: {error}"),
        (false, Ok(())) => "no longer always kept on this device. What is here stays.".to_owned(),
        (false, Err(error)) => format!("is still always kept on this device: {error}"),
    }
}

/// What Free Up Space did with an item, after the item's name.
fn freed_text(answer: Result<Freed, String>) -> String {
    match answer {
        Err(error) => format!("could not free up space: {error}"),
        Ok(freed) => {
            let done = match freed.files {
                0 => "nothing was freed up.".to_owned(),
                1 => format!("freed 1 file ({}).", data_size::text(freed.bytes)),
                files => format!("freed {files} files ({}).", data_size::text(freed.bytes)),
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
