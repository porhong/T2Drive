//! The drive's table of contents: which path maps to which Telegram messages.
//!
//! Every entry records when it last changed and every removal leaves a tombstone, so two copies
//! of the index merge by "latest change wins" without needing a common ancestor.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    path::{Path, PathBuf},
};

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tokio::sync::watch;

use crate::{
    Error, Result,
    crypto::Vault,
    names::{self, join, key, normalize, parent},
    now_ms,
    remote::{ChatKind, ChatRef, MessageRef},
};

/// 2 added folders taken off the drive, which older versions would show and could delete.
const FORMAT: u32 = 2;
const TOMBSTONE_TTL_MS: i64 = 90 * 24 * 3600 * 1000;

/// One Telegram message holding a slice of a file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Part {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat: Option<ChatRef>,
    pub msg: i32,
    /// Size of the original (unencrypted) bytes.
    pub size: u64,
    /// False for files imported from chats: T2Drive never touches those messages. In its own
    /// channels it deletes only what it uploaded.
    pub owned: bool,
    /// Per-file salt when the part is encrypted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub salt: Option<String>,
}

impl Part {
    pub fn message(&self) -> MessageRef {
        MessageRef { chat: self.chat.clone(), id: self.msg }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum NodeKind {
    Dir,
    File { size: u64, parts: Vec<Part> },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Node {
    pub path: String,
    #[serde(flatten)]
    pub kind: NodeKind,
    pub modified: i64,
    pub created: i64,
    /// When this entry last changed in any index. Drives merging.
    pub touched: i64,
}

impl Node {
    fn dir(path: String, at: i64) -> Self {
        Self { path, kind: NodeKind::Dir, modified: at, created: at, touched: at }
    }

    pub fn is_dir(&self) -> bool {
        matches!(self.kind, NodeKind::Dir)
    }

    pub fn size(&self) -> u64 {
        match &self.kind {
            NodeKind::Dir => 0,
            NodeKind::File { size, .. } => *size,
        }
    }

    pub fn parts(&self) -> &[Part] {
        match &self.kind {
            NodeKind::Dir => &[],
            NodeKind::File { parts, .. } => parts,
        }
    }

    pub fn name(&self) -> &str {
        names::file_name(&self.path)
    }
}

/// A chat the user chose to import from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportChat {
    pub chat: ChatRef,
    pub title: String,
    pub kind: ChatKind,
    pub enabled: bool,
    pub last_id: i32,
    pub touched: i64,
}

/// A folder, at any depth, backed by its own private channel.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderChannel {
    pub path: String,
    pub title: String,
    pub chat: ChatRef,
    pub last_id: i32,
    /// The folder is not on the drive. If the user hid it, its files wait in `HIDDEN_ROOT`.
    pub detached: bool,
    pub touched: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Meta {
    pub vault: Option<Vault>,
    pub imports: BTreeMap<String, ImportChat>,
    /// Keyed by channel, so renaming a folder never loses the link.
    pub folders: BTreeMap<String, FolderChannel>,
    pub tombstones: BTreeMap<String, i64>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Snapshot {
    pub app: String,
    pub format: u32,
    pub nodes: Vec<Node>,
    pub meta: Meta,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Stats {
    pub files: u64,
    pub folders: u64,
    pub bytes: u64,
}

/// In-memory tree. All paths are normalized and lookups ignore case.
#[derive(Debug)]
pub struct Tree {
    nodes: HashMap<String, Node>,
    children: HashMap<String, BTreeSet<String>>,
    pub meta: Meta,
}

impl Default for Tree {
    fn default() -> Self {
        Self {
            nodes: HashMap::from([("/".into(), Node::dir("/".into(), 0))]),
            children: HashMap::from([("/".into(), BTreeSet::new())]),
            meta: Meta::default(),
        }
    }
}

impl Tree {
    pub fn get(&self, path: &str) -> Option<&Node> {
        self.nodes.get(&key(path))
    }

    pub fn require(&self, path: &str) -> Result<&Node> {
        self.get(path).ok_or_else(|| Error::NotFound(path.to_owned()))
    }

    pub fn list(&self, path: &str) -> Vec<&Node> {
        self.children
            .get(&key(path))
            .into_iter()
            .flatten()
            .filter_map(|k| self.nodes.get(k))
            .collect()
    }

    /// Everything except the root, in no particular order.
    pub fn iter(&self) -> impl Iterator<Item = &Node> {
        self.nodes.values().filter(|n| n.path != "/")
    }

    /// `path` and everything below it, parents before children.
    pub fn subtree(&self, path: &str) -> Vec<&Node> {
        let mut out = Vec::new();
        let mut stack = vec![key(path)];
        while let Some(k) = stack.pop() {
            if let Some(node) = self.nodes.get(&k) {
                out.push(node);
                stack.extend(self.children.get(&k).into_iter().flatten().cloned());
            }
        }
        out
    }

    pub fn stats(&self) -> Stats {
        let shown = self.iter().filter(|n| !n.path.starts_with(names::HIDDEN_ROOT));
        shown.fold(Stats::default(), |mut s, n| {
            if n.is_dir() {
                s.folders += 1;
            } else {
                s.files += 1;
                s.bytes += n.size();
            }
            s
        })
    }

    pub fn mkdir(&mut self, path: &str) -> Result<()> {
        let path = normalize(path);
        if self.get(&path).is_some() {
            return Err(Error::Exists(path));
        }
        self.require_dir(parent(&path))?;
        self.insert(Node::dir(path, now_ms()));
        Ok(())
    }

    /// Creates a folder and any missing parents.
    pub fn mkdir_all(&mut self, path: &str) -> Result<()> {
        let path = normalize(path);
        match self.get(&path) {
            Some(n) if n.is_dir() => return Ok(()),
            Some(_) => return Err(Error::Exists(path)),
            None => {}
        }
        self.mkdir_all(parent(&path))?;
        self.insert(Node::dir(path, now_ms()));
        Ok(())
    }

    /// Adds or replaces a file and returns the parts it replaced.
    pub fn put_file(
        &mut self,
        path: &str,
        size: u64,
        parts: Vec<Part>,
        modified: Option<i64>,
    ) -> Result<Vec<Part>> {
        let path = normalize(path);
        self.require_dir(parent(&path))?;
        let now = now_ms();
        let (path, created, old) = match self.get(&path) {
            Some(n) if n.is_dir() => return Err(Error::Exists(path)),
            Some(n) => (n.path.clone(), n.created, n.parts().to_vec()),
            None => (path, now, Vec::new()),
        };
        self.insert(Node {
            path,
            kind: NodeKind::File { size, parts },
            modified: modified.unwrap_or(now),
            created,
            touched: now,
        });
        Ok(old)
    }

    pub fn set_modified(&mut self, path: &str, modified: i64) -> Result<()> {
        let node =
            self.nodes.get_mut(&key(path)).ok_or_else(|| Error::NotFound(path.to_owned()))?;
        node.modified = modified;
        node.touched = now_ms();
        Ok(())
    }

    /// Removes a file or a whole folder and returns the parts that were in it.
    pub fn remove(&mut self, path: &str) -> Result<Vec<Part>> {
        if key(path) == "/" {
            return Err(Error::Invalid("The drive root cannot be deleted.".into()));
        }
        self.require(path)?;
        let removed: Vec<Node> = self.subtree(path).into_iter().cloned().collect();
        let now = now_ms();
        for node in &removed {
            self.detach(&key(&node.path), now);
        }
        Ok(removed.iter().flat_map(|n| n.parts().to_vec()).collect())
    }

    /// Moves or renames. Nothing is uploaded again. Returns the parts of a replaced destination.
    pub fn rename(&mut self, from: &str, to: &str, overwrite: bool) -> Result<Vec<Part>> {
        let (from, to) = (normalize(from), normalize(to));
        let replaced = self.prepare_target(&from, &to, overwrite)?;
        let source = self.require(&from)?.path.clone();
        let moved: Vec<Node> = self.subtree(&from).into_iter().cloned().collect();
        let now = now_ms();
        for node in &moved {
            self.detach(&key(&node.path), now);
        }
        for mut node in moved {
            node.path = format!("{to}{}", &node.path[source.len()..]);
            node.touched = now;
            self.insert(node);
        }
        Ok(replaced)
    }

    /// Copies by pointing at the same messages.
    pub fn copy(&mut self, from: &str, to: &str, overwrite: bool) -> Result<Vec<Part>> {
        let (from, to) = (normalize(from), normalize(to));
        if key(&from) == key(&to) {
            return Err(Error::Invalid("The source and destination are the same.".into()));
        }
        let replaced = self.prepare_target(&from, &to, overwrite)?;
        let source = self.require(&from)?.path.clone();
        let copies: Vec<Node> = self.subtree(&from).into_iter().cloned().collect();
        let now = now_ms();
        for mut node in copies {
            node.path = format!("{to}{}", &node.path[source.len()..]);
            node.created = now;
            node.touched = now;
            self.insert(node);
        }
        Ok(replaced)
    }

    /// Moves everything in `from` into `to`, except the folders in `keep`.
    pub fn merge_into(&mut self, from: &str, to: &str, keep: &[String]) -> Result<()> {
        let holds_kept = |dir: &str| keep.iter().any(|k| names::within(k, dir));
        if self.get(to).is_none() && !holds_kept(from) {
            self.mkdir_all(parent(to))?;
            return self.rename(from, to, false).map(drop);
        }
        self.mkdir_all(to)?;
        let children: Vec<Node> = self.list(from).into_iter().cloned().collect();
        for child in children {
            if keep.iter().any(|k| key(k) == key(&child.path)) {
                continue;
            }
            let target = join(to, child.name());
            let both = self.get(&target).is_some_and(Node::is_dir);
            if child.is_dir() && (both || holds_kept(&child.path)) {
                self.merge_into(&child.path, &target, keep)?;
            } else {
                let target = self.free_path(&target);
                self.rename(&child.path, &target, false)?;
            }
        }
        if self.list(from).is_empty() {
            self.remove(from)?;
        }
        Ok(())
    }

    fn prepare_target(&mut self, from: &str, to: &str, overwrite: bool) -> Result<Vec<Part>> {
        self.require(from)?;
        if key(from) == "/" || key(to) == "/" {
            return Err(Error::Invalid("The drive root cannot be moved.".into()));
        }
        if key(to).starts_with(&format!("{}/", key(from))) {
            return Err(Error::Invalid("A folder cannot be moved into itself.".into()));
        }
        self.require_dir(parent(to))?;
        // Changing only the letter case is a rename onto itself.
        if key(from) == key(to) || self.get(to).is_none() {
            return Ok(Vec::new());
        }
        if !overwrite {
            return Err(Error::Exists(to.to_owned()));
        }
        self.remove(to)
    }

    /// First unused variant of `path`: `a.txt`, `a (2).txt`, ...
    pub fn free_path(&self, path: &str) -> String {
        if self.get(path).is_none() {
            return path.to_owned();
        }
        let (stem, ext) = names::split_ext(names::file_name(path));
        (2u32..)
            .map(|i| join(parent(path), &format!("{stem} ({i}){ext}")))
            .find(|p| self.get(p).is_none())
            .expect("an unbounded range always finds a free name")
    }

    /// Keys of every message some file still points at.
    pub fn used_messages(&self) -> HashSet<String> {
        self.iter().flat_map(|n| n.parts()).map(|p| p.message().key()).collect()
    }

    /// Drops every file stored in the main channel, for when that channel was deleted.
    pub fn forget_main_channel(&mut self) -> Result<()> {
        let lost: Vec<String> = self
            .iter()
            .filter(|n| n.parts().iter().any(|p| p.chat.is_none()))
            .map(|n| n.path.clone())
            .collect();
        lost.iter().try_for_each(|path| self.remove(path).map(drop))
    }

    pub fn snapshot(&self) -> Snapshot {
        let mut nodes: Vec<Node> = self.iter().cloned().collect();
        nodes.sort_by(|a, b| a.path.cmp(&b.path));
        Snapshot { app: "t2drive".into(), format: FORMAT, nodes, meta: self.meta.clone() }
    }

    pub fn from_snapshot(snapshot: Snapshot) -> Result<Self> {
        if snapshot.app != "t2drive" || snapshot.format > FORMAT {
            return Err(Error::Invalid(
                "This drive was saved by a newer version of T2Drive. Update the app to open it."
                    .into(),
            ));
        }
        let tombstones = snapshot.meta.tombstones.clone();
        let mut tree = Self { meta: snapshot.meta, ..Self::default() };
        let mut nodes = snapshot.nodes;
        nodes.sort_by_key(|n| n.path.len());
        for mut node in nodes {
            node.path = normalize(&node.path);
            if node.path != "/" {
                tree.insert(node);
            }
        }
        tree.meta.tombstones = tombstones;
        Ok(tree)
    }

    fn require_dir(&self, path: &str) -> Result<()> {
        match self.get(path) {
            Some(n) if n.is_dir() => Ok(()),
            _ => Err(Error::NotFound(path.to_owned())),
        }
    }

    fn insert(&mut self, node: Node) {
        let k = key(&node.path);
        let parent_path = parent(&node.path).to_owned();
        let parent_key = key(&parent_path);
        if !self.nodes.get(&parent_key).is_some_and(Node::is_dir) {
            // Only reachable after a merge: one side removed or replaced the parent folder.
            let conflicting = self.nodes.remove(&parent_key);
            self.insert(Node::dir(parent_path, node.touched));
            if let Some(mut file) = conflicting {
                file.path = self.free_path(&format!("{} (conflict)", file.path));
                self.insert(file);
            }
        }
        self.children.entry(parent_key).or_default().insert(k.clone());
        if node.is_dir() {
            self.children.entry(k.clone()).or_default();
        }
        self.meta.tombstones.remove(&k);
        self.nodes.insert(k, node);
    }

    fn detach(&mut self, k: &str, at: i64) {
        self.nodes.remove(k);
        self.children.remove(k);
        if let Some(siblings) = self.children.get_mut(parent(k)) {
            siblings.remove(k);
        }
        self.meta.tombstones.insert(k.to_owned(), at);
    }
}

/// Combines two copies of the index. The result does not depend on the order of the arguments.
pub fn merge(a: Snapshot, b: Snapshot) -> Result<Tree> {
    let now = now_ms();
    let mut tombstones = a.meta.tombstones;
    for (k, at) in b.meta.tombstones {
        let slot = tombstones.entry(k).or_insert(at);
        *slot = (*slot).max(at);
    }
    tombstones.retain(|_, at| now - *at < TOMBSTONE_TTL_MS);

    let mut nodes: BTreeMap<String, Node> = BTreeMap::new();
    for node in a.nodes.into_iter().chain(b.nodes) {
        let k = key(&node.path);
        if nodes.get(&k).is_none_or(|old| newer(&node, old)) {
            nodes.insert(k, node);
        }
    }
    nodes.retain(|k, node| match tombstones.get(k) {
        Some(at) if *at >= node.touched => false,
        Some(_) => {
            tombstones.remove(k);
            true
        }
        None => true,
    });

    let vault = match (a.meta.vault, b.meta.vault) {
        (Some(x), Some(y)) => Some(if y.newer_than(&x) { y } else { x }),
        (x, y) => x.or(y),
    };
    let mut imports = a.meta.imports;
    for (k, other) in b.meta.imports {
        match imports.get_mut(&k) {
            Some(mine) => {
                let last_id = mine.last_id.max(other.last_id);
                if other.touched > mine.touched {
                    *mine = other;
                }
                mine.last_id = last_id;
            }
            None => {
                imports.insert(k, other);
            }
        }
    }
    let mut folders = a.meta.folders;
    for (k, other) in b.meta.folders {
        match folders.get_mut(&k) {
            Some(mine) if other.touched > mine.touched => *mine = other,
            Some(mine) if other.touched == mine.touched => {
                mine.last_id = mine.last_id.max(other.last_id);
            }
            Some(_) => {}
            None => {
                folders.insert(k, other);
            }
        }
    }

    Tree::from_snapshot(Snapshot {
        app: "t2drive".into(),
        format: FORMAT,
        nodes: nodes.into_values().collect(),
        meta: Meta { vault, imports, folders, tombstones },
    })
}

/// Total order between two versions of an entry, so every computer picks the same winner.
fn newer(a: &Node, b: &Node) -> bool {
    let rank = |n: &Node| {
        (n.touched, n.modified, n.parts().iter().map(|p| p.msg).max().unwrap_or(0), n.size())
    };
    (rank(a), &a.path) > (rank(b), &b.path)
}

/// Shared, persistent index.
pub struct Index {
    tree: Mutex<Tree>,
    file: PathBuf,
    revision: watch::Sender<u64>,
    intact: bool,
}

impl Index {
    /// Opens the index at `file`. A damaged file falls back to the previous copy.
    pub fn open(file: PathBuf) -> Self {
        let read = |path: &Path| match read_tree(path) {
            Ok(tree) => Some(tree),
            Err(Error::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => {
                tracing::warn!("{} could not be read: {e}", path.display());
                None
            }
        };
        let current = read(&file);
        let intact = current.is_some();
        let tree = current.or_else(|| read(&backup_path(&file))).unwrap_or_default();
        Self { tree: Mutex::new(tree), file, revision: watch::channel(0).0, intact }
    }

    /// False when the saved file was missing or damaged. The copy in Telegram must then be read
    /// in full, whatever this computer remembers having seen.
    pub fn intact(&self) -> bool {
        self.intact
    }

    pub fn read<T>(&self, f: impl FnOnce(&Tree) -> T) -> T {
        f(&self.tree.lock())
    }

    /// Changes the index and wakes everything that watches it.
    pub fn update<T>(&self, f: impl FnOnce(&mut Tree) -> Result<T>) -> Result<T> {
        let mut tree = self.tree.lock();
        let out = f(&mut tree)?;
        // Still under the lock, so a revision always describes exactly one state of the tree.
        self.revision.send_modify(|r| *r += 1);
        Ok(out)
    }

    pub fn subscribe(&self) -> watch::Receiver<u64> {
        self.revision.subscribe()
    }

    pub fn revision(&self) -> u64 {
        *self.revision.borrow()
    }

    /// The index as JSON, and the revision it describes.
    pub fn to_json(&self) -> Result<(Vec<u8>, u64)> {
        let (snapshot, revision) = self.read(|t| (t.snapshot(), self.revision()));
        Ok((serde_json::to_vec(&snapshot)?, revision))
    }

    /// Merges a copy saved by another computer. Returns the revision that copy now matches, or
    /// `None` if this computer has changes the copy lacks and a new one should be uploaded.
    pub fn merge_json(&self, json: &[u8]) -> Result<Option<u64>> {
        let theirs: Snapshot = serde_json::from_slice(json)?;
        let their_nodes = theirs.nodes.clone();
        let their_meta = theirs.meta.clone();
        self.update(|tree| {
            *tree = merge(tree.snapshot(), theirs)?;
            let merged = tree.snapshot();
            let same = merged.nodes == their_nodes && merged.meta == their_meta;
            Ok(same.then(|| self.revision() + 1))
        })
    }

    pub fn save(&self) -> Result<()> {
        let (json, _) = self.to_json()?;
        write_atomic(&self.file, &json)
    }

    pub fn clear(&self) -> Result<()> {
        self.update(|t| {
            *t = Tree::default();
            Ok(())
        })?;
        for path in [self.file.clone(), backup_path(&self.file)] {
            match std::fs::remove_file(path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
                _ => {}
            }
        }
        Ok(())
    }
}

fn read_tree(path: &Path) -> Result<Tree> {
    Tree::from_snapshot(serde_json::from_slice(&std::fs::read(path)?)?)
}

fn backup_path(path: &Path) -> PathBuf {
    path.with_extension("bak")
}

/// Writes through a temporary file and keeps the previous version as `.bak`, so a power cut
/// never leaves a half-written file as the only copy.
pub fn write_atomic(path: &Path, data: &[u8]) -> Result<()> {
    use std::io::Write;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    let mut file = std::fs::File::create(&tmp)?;
    file.write_all(data)?;
    file.sync_all()?;
    drop(file);
    if path.exists() {
        std::fs::copy(path, backup_path(path))?;
    }
    std::fs::rename(&tmp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(msg: i32) -> Part {
        Part { chat: None, msg, size: 1, owned: true, salt: None }
    }

    fn tree(files: &[(&str, i32)]) -> Tree {
        let mut t = Tree::default();
        for (path, msg) in files {
            t.mkdir_all(parent(path)).unwrap();
            t.put_file(path, 1, vec![part(*msg)], None).unwrap();
        }
        t
    }

    fn paths(t: &Tree) -> Vec<String> {
        t.snapshot().nodes.into_iter().map(|n| n.path).collect()
    }

    /// Moves an entry's clock so tests do not depend on real time passing.
    fn touch(t: &mut Tree, path: &str, at: i64) {
        t.nodes.get_mut(&key(path)).unwrap().touched = at;
    }

    #[test]
    fn lookups_ignore_case_but_keep_the_original_name() {
        let t = tree(&[("/Docs/Report.PDF", 1)]);
        assert_eq!(t.get("/docs/report.pdf").unwrap().name(), "Report.PDF");
    }

    #[test]
    fn rename_moves_the_whole_folder_and_keeps_messages() {
        let mut t = tree(&[("/a/x.txt", 1), ("/a/b/y.txt", 2)]);
        t.rename("/a", "/c", false).unwrap();
        assert_eq!(paths(&t), ["/c", "/c/b", "/c/b/y.txt", "/c/x.txt"]);
        assert_eq!(t.get("/c/b/y.txt").unwrap().parts()[0].msg, 2);
        assert!(t.list("/").iter().all(|n| n.path != "/a"));
    }

    #[test]
    fn rename_can_change_only_the_case() {
        let mut t = tree(&[("/a/x.txt", 1)]);
        t.rename("/a", "/A", false).unwrap();
        assert_eq!(paths(&t), ["/A", "/A/x.txt"]);
        assert!(t.meta.tombstones.is_empty());
    }

    #[test]
    fn rename_refuses_bad_targets() {
        let mut t = tree(&[("/a/x.txt", 1), ("/y.txt", 2)]);
        assert!(matches!(t.rename("/a", "/a/b", true), Err(Error::Invalid(_))));
        assert!(matches!(t.rename("/a/x.txt", "/y.txt", false), Err(Error::Exists(_))));
        assert!(matches!(t.rename("/a/x.txt", "/nope/x.txt", true), Err(Error::NotFound(_))));
        assert_eq!(t.rename("/a/x.txt", "/y.txt", true).unwrap(), vec![part(2)]);
    }

    #[test]
    fn copies_share_messages() {
        let mut t = tree(&[("/a.txt", 7)]);
        t.copy("/a.txt", "/b.txt", false).unwrap();
        let removed = t.remove("/a.txt").unwrap();
        assert!(t.used_messages().contains(&removed[0].message().key()));
    }

    #[test]
    fn free_path_numbers_duplicates() {
        let t = tree(&[("/a.txt", 1), ("/a (2).txt", 2)]);
        assert_eq!(t.free_path("/a.txt"), "/a (3).txt");
        assert_eq!(t.free_path("/b.txt"), "/b.txt");
    }

    #[test]
    fn merge_keeps_additions_from_both_sides_in_either_order() {
        let (a, b) = (tree(&[("/a.txt", 1)]), tree(&[("/b/c.txt", 2)]));
        let ab = merge(a.snapshot(), b.snapshot()).unwrap();
        let ba = merge(b.snapshot(), a.snapshot()).unwrap();
        assert_eq!(paths(&ab), ["/a.txt", "/b", "/b/c.txt"]);
        assert_eq!(ab.snapshot().nodes, ba.snapshot().nodes);
    }

    #[test]
    fn merge_applies_deletions_but_keeps_later_recreations() {
        let mut mine = tree(&[("/a.txt", 1)]);
        let mut theirs = tree(&[("/a.txt", 1)]);
        touch(&mut mine, "/a.txt", 100);
        touch(&mut theirs, "/a.txt", 100);
        mine.remove("/a.txt").unwrap();
        assert!(paths(&merge(mine.snapshot(), theirs.snapshot()).unwrap()).is_empty());

        touch(&mut theirs, "/a.txt", now_ms() + 10_000);
        let merged = merge(mine.snapshot(), theirs.snapshot()).unwrap();
        assert_eq!(paths(&merged), ["/a.txt"]);
        assert!(merged.meta.tombstones.is_empty());
    }

    #[test]
    fn merge_takes_the_latest_edit() {
        let mut mine = tree(&[("/a.txt", 1)]);
        let mut theirs = tree(&[("/a.txt", 2)]);
        touch(&mut mine, "/a.txt", 200);
        touch(&mut theirs, "/a.txt", 100);
        let merged = merge(theirs.snapshot(), mine.snapshot()).unwrap();
        assert_eq!(merged.get("/a.txt").unwrap().parts()[0].msg, 1);
    }

    #[test]
    fn merge_rebuilds_a_folder_the_other_side_deleted() {
        let mut mine = tree(&[("/p/old.txt", 1)]);
        let mut theirs = tree(&[("/p/old.txt", 1), ("/p/new.txt", 2)]);
        for t in [&mut mine, &mut theirs] {
            touch(t, "/p", 100);
            touch(t, "/p/old.txt", 100);
        }
        touch(&mut theirs, "/p/new.txt", now_ms() + 10_000);
        mine.remove("/p").unwrap();
        let merged = merge(mine.snapshot(), theirs.snapshot()).unwrap();
        assert_eq!(paths(&merged), ["/p", "/p/new.txt"]);
    }

    #[test]
    fn merge_survives_a_file_and_folder_with_the_same_name() {
        let mut mine = tree(&[("/x", 1)]);
        let mut theirs = tree(&[("/x/inside.txt", 2)]);
        touch(&mut mine, "/x", 200);
        touch(&mut theirs, "/x", 100);
        touch(&mut theirs, "/x/inside.txt", 100);
        let merged = merge(mine.snapshot(), theirs.snapshot()).unwrap();
        assert_eq!(paths(&merged), ["/x", "/x (conflict)", "/x/inside.txt"]);
    }

    #[test]
    fn index_survives_a_damaged_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("index.json");
        let index = Index::open(file.clone());
        index.update(|t| t.mkdir("/first")).unwrap();
        index.save().unwrap();
        index.update(|t| t.mkdir("/second")).unwrap();
        index.save().unwrap();
        std::fs::write(&file, b"{ broken").unwrap();
        let reopened = Index::open(file);
        assert!(reopened.read(|t| t.get("/first").is_some()));
    }

    #[test]
    fn drives_from_the_first_version_still_open() {
        let mut old = tree(&[("/a/x.txt", 1)]).snapshot();
        old.format = 1;
        let old: Snapshot = serde_json::from_slice(&serde_json::to_vec(&old).unwrap()).unwrap();
        assert_eq!(paths(&Tree::from_snapshot(old).unwrap()), ["/a", "/a/x.txt"]);
    }

    #[test]
    fn merging_folders_keeps_both_files_and_leaves_kept_folders() {
        let mut t = tree(&[
            ("/from/same/a.txt", 1),
            ("/from/b.txt", 2),
            ("/from/deep/kept/c.txt", 3),
            ("/from/deep/d.txt", 4),
            ("/to/same/a.txt", 5),
        ]);
        t.merge_into("/from", "/to", &["/from/deep/kept".into()]).unwrap();
        let files = |t: &Tree| -> Vec<String> {
            paths(t).into_iter().filter(|p| p.ends_with(".txt")).collect()
        };
        let moved = ["/to/b.txt", "/to/deep/d.txt", "/to/same/a (2).txt", "/to/same/a.txt"];
        assert_eq!(files(&t)[0], "/from/deep/kept/c.txt");
        assert_eq!(files(&t)[1..], moved);
        t.merge_into("/from", "/new/place", &[]).unwrap();
        assert!(t.get("/from").is_none() && t.get("/new/place/deep/kept/c.txt").is_some());
    }

    #[test]
    fn newer_formats_are_refused() {
        let mut snapshot = Tree::default().snapshot();
        snapshot.format = FORMAT + 1;
        assert!(matches!(Tree::from_snapshot(snapshot), Err(Error::Invalid(_))));
    }
}
