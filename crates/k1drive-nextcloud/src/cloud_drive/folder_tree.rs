//! What the drive held when it was last read ([`FolderTree`]): every item by its id, where it is
//! and, for a folder, the tag it had when it was listed. What changed since is found by comparing
//! with it (`super::change_feed`).
//!
//! **State owned:** the tree.
//!
//! **Answers for:** an item missing from its folder is only set aside (`detached`): it may have
//! moved to a folder not read yet, and then takes its place there with everything below it. Only
//! what is still set aside when the whole drive was read is gone.
//!
//! An item the folder was told of otherwise, by a write or a read of it alone, is kept too
//! ([`note`](FolderTree::note)): else nobody would miss it when it goes before its folder is listed.
//!
//! **Tested without the rest:**
// test: an_item_missing_from_its_folder_is_gone_only_when_it_is_found_nowhere
// test: a_folder_moved_keeps_what_is_in_it
// test: a_folder_gone_takes_what_is_in_it_the_deepest_first
// test: a_folder_inside_itself_has_no_path
// test: an_item_noted_is_new_to_the_listing_that_has_it_and_missing_from_one_that_has_not

use std::collections::{BTreeSet, HashMap};

use k1drive_cloud::{CloudItemState, Placement};

/// A folder's item as a listing gives it, with its tag at that moment.
#[derive(Debug, Clone)]
pub(crate) struct ListedItem {
    pub(crate) state: CloudItemState,
    pub(crate) etag: String,
}

impl ListedItem {
    pub(crate) fn id(&self) -> &str {
        self.state.item.item_id.as_str()
    }

    /// Whether what is in it is read: it is a folder the person is shown.
    pub(crate) fn is_open_folder(&self) -> bool {
        self.state.content.is_none() && self.state.placement == Placement::Placed
    }
}

#[derive(Debug, Clone)]
struct Node {
    state: CloudItemState,
    /// `None` for the root, and for an item set aside.
    parent: Option<String>,
    children: BTreeSet<String>,
    /// A folder's tag when it was listed; `None` while it was not.
    listed_at: Option<String>,
    /// Whether a listing had it; not yet for an item only noted.
    is_listed: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct FolderTree {
    root: String,
    nodes: HashMap<String, Node>,
    detached: BTreeSet<String>,
}

impl FolderTree {
    /// A tree of the root alone, not listed yet.
    pub(crate) fn new(root: CloudItemState) -> Self {
        let id = root.item.item_id.as_str().to_owned();
        let node = Node { state: root, parent: None, children: BTreeSet::new(), listed_at: None, is_listed: true };
        Self { root: id.clone(), nodes: HashMap::from([(id, node)]), detached: BTreeSet::new() }
    }

    pub(crate) fn root(&self) -> &str {
        &self.root
    }

    pub(crate) fn state(&self, id: &str) -> Option<&CloudItemState> {
        self.nodes.get(id).map(|node| &node.state)
    }

    pub(crate) fn listed_at(&self, id: &str) -> Option<&str> {
        self.nodes.get(id)?.listed_at.as_deref()
    }

    /// The path of `id` from the root, by the names on the way; `None` for an item set aside, below
    /// one, or not in the tree.
    pub(crate) fn path_of(&self, id: &str) -> Option<String> {
        let mut names = Vec::new();
        let mut at = id;
        while at != self.root {
            // Two folders moved while they were read can seem to be inside each other.
            if names.len() > self.nodes.len() {
                return None;
            }
            let node = self.nodes.get(at)?;
            names.push(node.state.name.as_str());
            at = node.parent.as_deref()?;
        }
        names.reverse();
        Some(names.join("/"))
    }

    /// Whether `id` is `folder` or somewhere below it.
    pub(crate) fn is_at_or_below(&self, id: &str, folder: &str) -> bool {
        let mut at = Some(id);
        for _ in 0..=self.nodes.len() {
            match at {
                Some(id) if id == folder => return true,
                Some(id) => at = self.nodes.get(id).and_then(|node| node.parent.as_deref()),
                None => return false,
            }
        }
        false
    }

    /// Takes the listing of `folder`, whose tag was `etag`: the ids of the items that are new or
    /// not as they were. What was in the folder and is not in the listing is set aside.
    pub(crate) fn take_listing(&mut self, folder: &str, etag: &str, items: &[ListedItem]) -> Vec<String> {
        let listed: BTreeSet<&str> = items.iter().map(ListedItem::id).collect();
        let Some(node) = self.nodes.get_mut(folder) else { return Vec::new() };
        node.listed_at = Some(etag.to_owned());
        let missing: Vec<String> = node.children.iter().filter(|id| !listed.contains(id.as_str())).cloned().collect();
        for id in missing {
            node.children.remove(&id);
            self.detached.insert(id);
        }
        for id in &self.detached {
            if let Some(node) = self.nodes.get_mut(id) {
                node.parent = None;
            }
        }
        items.iter().filter(|item| self.put(folder, item)).map(|item| item.id().to_owned()).collect()
    }

    /// Puts `item` in `folder`, wherever it was before; whether it is new or not as it was.
    fn put(&mut self, folder: &str, item: &ListedItem) -> bool {
        let id = item.id();
        if id == self.root {
            return false;
        }
        self.detached.remove(id);
        let earlier_parent = self.nodes.get(id).and_then(|node| node.parent.clone());
        if let Some(earlier) = earlier_parent.filter(|earlier| earlier != folder) {
            if let Some(node) = self.nodes.get_mut(&earlier) {
                node.children.remove(id);
            }
        }
        if let Some(node) = self.nodes.get_mut(folder) {
            node.children.insert(id.to_owned());
        }
        match self.nodes.get_mut(id) {
            Some(node) => {
                node.parent = Some(folder.to_owned());
                let changed = node.state != item.state || !node.is_listed;
                node.is_listed = true;
                node.state = item.state.clone();
                changed
            }
            None => {
                self.nodes.insert(id.to_owned(), Node { state: item.state.clone(), parent: Some(folder.to_owned()), children: BTreeSet::new(), listed_at: None, is_listed: true });
                true
            }
        }
    }

    /// Keeps an item that no listing had, in its folder, which is listed again by the next reading:
    /// that one tells the item, or misses it. An item that is known stays as it was listed.
    pub(crate) fn note(&mut self, state: &CloudItemState) {
        let (id, Some(folder)) = (state.item.item_id.as_str(), &state.parent) else { return };
        let folder = folder.item_id.as_str();
        if self.nodes.contains_key(id) {
            return;
        }
        let Some(node) = self.nodes.get_mut(folder) else { return };
        node.children.insert(id.to_owned());
        self.nodes.insert(id.to_owned(), Node { state: state.clone(), parent: Some(folder.to_owned()), children: BTreeSet::new(), listed_at: None, is_listed: false });
        self.list_again(folder);
    }

    /// `folder` and every folder above it count as not listed, so that the next reading lists
    /// them again.
    pub(crate) fn list_again(&mut self, folder: &str) {
        let mut at = Some(folder.to_owned());
        for _ in 0..=self.nodes.len() {
            let Some(node) = at.and_then(|id| self.nodes.get_mut(&id)) else { return };
            node.listed_at = None;
            at = node.parent.clone();
        }
    }

    /// Drops what is set aside with everything below it: its ids, what is in a folder before the
    /// folder. For when the whole drive was read.
    pub(crate) fn drop_detached(&mut self) -> Vec<String> {
        let mut gone = Vec::new();
        let mut open: Vec<String> = std::mem::take(&mut self.detached).into_iter().collect();
        while let Some(id) = open.pop() {
            if let Some(node) = self.nodes.remove(&id) {
                open.extend(node.children);
                gone.push(id);
            }
        }
        gone.reverse();
        gone
    }
}

#[cfg(test)]
mod tests;
