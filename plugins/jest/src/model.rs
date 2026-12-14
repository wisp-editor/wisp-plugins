//! One workspace's Testing tree: its folders, test files, blocks and the
//! tests results add, with the ids and what each id runs.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use wisp_sdk::{
    Position, Range,
    testing::{Item, ItemKind},
};

use crate::{
    cli::{Target, name_pattern, path_pattern},
    discover::{Block, Kind},
};

/// A test that only a run revealed, such as one row of `test.each`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Extra {
    pub id: String,
    pub label: String,
    pub line: Option<u32>,
}

/// A test file: its blocks, and tests results added under them.
#[derive(Clone, Debug, Default)]
pub struct FileModel {
    pub blocks: Vec<Block>,
    /// Tests found under a dynamic block, by the block's id.
    pub dynamic: BTreeMap<String, Vec<Extra>>,
    /// Tests found nowhere in the source, shown under the file.
    pub extras: Vec<Extra>,
}

/// What an item is, for running it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Node {
    Root,
    Folder {
        rel: String,
    },
    File {
        rel: String,
    },
    /// A block: its full name when static, and for a dynamic one the full
    /// name of the nearest static describe around it, which runs it.
    Block {
        file: String,
        full: Option<String>,
        is_test: bool,
        anchor: Option<String>,
    },
    Result {
        file: String,
        full: String,
    },
}

/// Which results a run may set states for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Scope {
    All,
    Folder(String),
    File(String),
    Name {
        file: String,
        full: String,
        exact: bool,
    },
}

impl Scope {
    /// Whether the scope runs all of a file's tests.
    pub fn covers_file(&self, file: &str) -> bool {
        match self {
            Scope::All => true,
            Scope::Folder(folder) => folder == "." || file.starts_with(&format!("{folder}/")),
            Scope::File(rel) => rel == file,
            Scope::Name { .. } => false,
        }
    }

    /// Whether the scope runs any of a file's tests.
    pub fn touches_file(&self, file: &str) -> bool {
        match self {
            Scope::Name { file: rel, .. } => rel == file,
            _ => self.covers_file(file),
        }
    }

    pub fn contains(&self, file: &str, full: &str) -> bool {
        match self {
            Scope::All => true,
            Scope::Folder(folder) => folder == "." || file.starts_with(&format!("{folder}/")),
            Scope::File(rel) => rel == file,
            Scope::Name {
                file: rel,
                full: name,
                exact,
            } => rel == file && (full == name || (!exact && full.starts_with(&format!("{name} ")))),
        }
    }
}

/// A dynamic block's place, for finding where a result belongs.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Placeholder {
    id: String,
    first: u32,
    last: u32,
}

/// The tree of one workspace.
#[derive(Clone, Debug, Default)]
pub struct Tree {
    /// Before every id but the root's: empty for the project, `<name>:`
    /// for a virtual folder.
    pub prefix: String,
    pub root_id: String,
    pub root_label: String,
    /// The Jest root, relative to the project, `.` for its root.
    pub root: String,
    pub project_root: String,
    /// Test files by path relative to the project.
    pub files: BTreeMap<String, FileModel>,
    nodes: HashMap<String, Node>,
    by_full: HashMap<String, HashMap<String, String>>,
    placeholders: HashMap<String, Vec<Placeholder>>,
}

impl Tree {
    pub fn new(name: Option<&str>, root: &str, project_root: &str) -> Tree {
        let (prefix, root_id, root_label) = match name {
            Some(name) => (format!("{name}:"), name.to_owned(), name.to_owned()),
            None => {
                let folder = if root == "." { project_root } else { root };
                let label = folder.rsplit('/').next().unwrap_or(folder).to_owned();
                (String::new(), ".".to_owned(), label)
            }
        };
        Tree {
            prefix,
            root_id,
            root_label,
            root: root.to_owned(),
            project_root: project_root.to_owned(),
            ..Tree::default()
        }
    }

    pub fn absolute(&self, rel: &str) -> String {
        if rel == "." {
            self.project_root.clone()
        } else {
            format!("{}/{rel}", self.project_root)
        }
    }

    /// A path relative to the project, or none outside it.
    pub fn relative(&self, absolute: &str) -> Option<String> {
        let rest = absolute.strip_prefix(&self.project_root)?;
        let rest = rest.strip_prefix('/')?;
        Some(rest.to_owned())
    }

    /// Whether a file (relative to the project) is under the Jest root.
    pub fn owns(&self, rel: &str) -> bool {
        self.root == "." || rel.starts_with(&format!("{}/", self.root))
    }

    pub fn file_id(&self, rel: &str) -> String {
        format!("{}{rel}", self.prefix)
    }

    pub fn node(&self, id: &str) -> Option<&Node> {
        self.nodes.get(id)
    }

    /// The root's item.
    pub fn root_item(&self) -> Item {
        Item::folder(self.root_id.clone(), self.root_label.clone())
            .path(self.absolute(&self.root))
            .tag("workspace-root")
    }

    /// Every parent's children, parents first, and rebuilds the index of
    /// ids. The root's list comes first.
    pub fn layout(&mut self) -> Vec<(String, Vec<Item>)> {
        self.nodes.clear();
        self.by_full.clear();
        self.placeholders.clear();
        self.nodes.insert(self.root_id.clone(), Node::Root);
        // Folders and files by their parent folder, relative to the project.
        let mut folders: BTreeMap<String, (BTreeSet<String>, Vec<String>)> = BTreeMap::new();
        folders.entry(self.root.clone()).or_default();
        for rel in self.files.keys() {
            let mut parent = parent_of(rel);
            folders
                .entry(parent.clone())
                .or_default()
                .1
                .push(rel.clone());
            while parent != self.root && parent != "." {
                let up = parent_of(&parent);
                folders
                    .entry(up.clone())
                    .or_default()
                    .0
                    .insert(parent.clone());
                parent = up;
            }
        }
        let mut lists = Vec::new();
        let mut queue = vec![self.root.clone()];
        while let Some(folder) = queue.pop() {
            let Some((subfolders, files)) = folders.get(&folder) else {
                continue;
            };
            let parent_id = if folder == self.root {
                self.root_id.clone()
            } else {
                self.file_id(&folder)
            };
            let mut items = Vec::new();
            for sub in subfolders {
                let id = self.file_id(sub);
                self.nodes
                    .insert(id.clone(), Node::Folder { rel: sub.clone() });
                items.push(Item::folder(id, base_name(sub)).path(self.absolute(sub)));
            }
            for rel in files {
                let id = self.file_id(rel);
                self.nodes
                    .insert(id.clone(), Node::File { rel: rel.clone() });
                items.push(Item::file(id, base_name(rel)).path(self.absolute(rel)));
            }
            lists.push((parent_id, items));
            queue.extend(subfolders.iter().rev().cloned());
        }
        let files: Vec<String> = self.files.keys().cloned().collect();
        for rel in files {
            self.layout_file(&rel, &mut lists);
        }
        lists.retain(|(_, items)| !items.is_empty());
        lists
    }

    fn layout_file(&mut self, rel: &str, lists: &mut Vec<(String, Vec<Item>)>) {
        let file = self.files[rel].clone();
        let file_id = self.file_id(rel);
        let path = self.absolute(rel);
        let mut used = BTreeSet::new();
        let slot = lists.len();
        lists.push((file_id.clone(), Vec::new()));
        let mut items = Vec::new();
        for block in &file.blocks {
            items.push(self.block_item(
                rel,
                &file,
                block,
                &file_id,
                None,
                Some(String::new()),
                &path,
                &mut used,
                lists,
            ));
        }
        for extra in &file.extras {
            items.push(self.extra_item(rel, extra, &path));
        }
        lists[slot].1 = items;
    }

    #[allow(clippy::too_many_arguments)]
    fn block_item(
        &mut self,
        rel: &str,
        file: &FileModel,
        block: &Block,
        file_id: &str,
        anchor: Option<String>,
        parent_full: Option<String>,
        path: &str,
        used: &mut BTreeSet<String>,
        lists: &mut Vec<(String, Vec<Item>)>,
    ) -> Item {
        let label_path = |parent: &str, label: &str| {
            if parent.is_empty() {
                label.to_owned()
            } else {
                format!("{parent} {label}")
            }
        };
        let full = match (&parent_full, &block.name) {
            (Some(parent), Some(name)) => Some(label_path(parent, name)),
            _ => None,
        };
        let mut id = format!(
            "{file_id}#{}",
            full.clone().unwrap_or_else(|| {
                label_path(parent_full.as_deref().unwrap_or(""), &block.label)
            })
        );
        if !used.insert(id.clone()) {
            id = format!("{id} (line {})", block.start.0 + 1);
            used.insert(id.clone());
        }
        let is_test = block.kind == Kind::Test;
        self.nodes.insert(
            id.clone(),
            Node::Block {
                file: rel.to_owned(),
                full: full.clone(),
                is_test,
                anchor: anchor.clone(),
            },
        );
        if let Some(full) = &full {
            self.by_full
                .entry(rel.to_owned())
                .or_default()
                .entry(full.clone())
                .or_insert_with(|| id.clone());
        } else {
            self.placeholders
                .entry(rel.to_owned())
                .or_default()
                .push(Placeholder {
                    id: id.clone(),
                    first: block.start.0,
                    last: block.end.0,
                });
        }
        let range = Range::new(
            Position::new(block.start.0, block.start.1),
            Position::new(block.end.0, block.end.1),
        );
        let kind = if is_test {
            ItemKind::Test
        } else {
            ItemKind::Suite
        };
        let mut item = Item::new(id.clone(), block.label.clone(), kind)
            .path(path)
            .range(range);
        if block.snapshot {
            item = item.tag("snapshot");
        }
        let slot = lists.len();
        lists.push((id.clone(), Vec::new()));
        let child_anchor = if !is_test && full.is_some() {
            full.clone()
        } else {
            anchor
        };
        let mut children = Vec::new();
        for child in &block.children {
            children.push(self.block_item(
                rel,
                file,
                child,
                file_id,
                child_anchor.clone(),
                full.clone(),
                path,
                used,
                lists,
            ));
        }
        if let Some(extras) = file.dynamic.get(&id) {
            for extra in extras {
                children.push(self.extra_item(rel, extra, path));
            }
        }
        lists[slot].1 = children;
        item
    }

    fn extra_item(&mut self, rel: &str, extra: &Extra, path: &str) -> Item {
        let full = extra
            .id
            .split_once('#')
            .map(|(_, f)| f.to_owned())
            .unwrap_or_default();
        self.nodes.insert(
            extra.id.clone(),
            Node::Result {
                file: rel.to_owned(),
                full: full.clone(),
            },
        );
        self.by_full
            .entry(rel.to_owned())
            .or_default()
            .entry(full)
            .or_insert_with(|| extra.id.clone());
        let mut item = Item::test(extra.id.clone(), extra.label.clone()).path(path);
        if let Some(line) = extra.line {
            item = item.range(Range::lines(line, line));
        }
        item
    }

    /// The id a result names, adding a test under the dynamic block (or the
    /// file) it belongs to when the source doesn't name it. Returns the id
    /// and whether the tree changed. Call `layout` again after changes.
    pub fn result_id(
        &mut self,
        rel: &str,
        full: &str,
        title: &str,
        line: Option<u32>,
    ) -> (String, bool) {
        if let Some(id) = self.by_full.get(rel).and_then(|m| m.get(full)) {
            return (id.clone(), false);
        }
        let id = format!("{}#{full}", self.file_id(rel));
        let extra = Extra {
            id: id.clone(),
            label: title.to_owned(),
            line,
        };
        let holder = line.and_then(|line| {
            self.placeholders
                .get(rel)?
                .iter()
                .filter(|p| p.first <= line && line <= p.last)
                .min_by_key(|p| p.last - p.first)
                .cloned()
        });
        let file = self.files.entry(rel.to_owned()).or_default();
        let list = match holder {
            Some(holder) => file.dynamic.entry(holder.id).or_default(),
            None => &mut file.extras,
        };
        list.push(extra);
        self.by_full
            .entry(rel.to_owned())
            .or_default()
            .insert(full.to_owned(), id.clone());
        (id, true)
    }

    /// What running an item takes, and which results it may set.
    pub fn target(&self, node: &Node) -> (Target, Scope) {
        let file_pattern = |rel: &str| path_pattern(&self.absolute(rel), true);
        match node {
            // Jest runs in the root, so all of its tests are the root's.
            Node::Root if self.root == "." => (Target::All, Scope::All),
            Node::Root => (Target::All, Scope::Folder(self.root.clone())),
            Node::Folder { rel } => (
                Target::Paths(path_pattern(&self.absolute(rel), false)),
                Scope::Folder(rel.clone()),
            ),
            Node::File { rel } => (Target::Paths(file_pattern(rel)), Scope::File(rel.clone())),
            Node::Block {
                file,
                full: Some(full),
                is_test,
                ..
            } => (
                Target::Tests {
                    path: file_pattern(file),
                    name: name_pattern(full, *is_test),
                },
                Scope::Name {
                    file: file.clone(),
                    full: full.clone(),
                    exact: *is_test,
                },
            ),
            Node::Block {
                file,
                full: None,
                anchor: Some(anchor),
                ..
            } => (
                Target::Tests {
                    path: file_pattern(file),
                    name: name_pattern(anchor, false),
                },
                Scope::Name {
                    file: file.clone(),
                    full: anchor.clone(),
                    exact: false,
                },
            ),
            Node::Block {
                file,
                full: None,
                anchor: None,
                ..
            } => (Target::Paths(file_pattern(file)), Scope::File(file.clone())),
            Node::Result { file, full } => (
                Target::Tests {
                    path: file_pattern(file),
                    name: name_pattern(full, true),
                },
                Scope::Name {
                    file: file.clone(),
                    full: full.clone(),
                    exact: true,
                },
            ),
        }
    }

    /// The static test ids a scope covers, to queue when a run starts.
    pub fn tests_in(&self, scope: &Scope) -> Vec<String> {
        let mut out: Vec<String> = self
            .nodes
            .iter()
            .filter_map(|(id, node)| match node {
                Node::Block {
                    file,
                    full: Some(full),
                    is_test: true,
                    ..
                }
                | Node::Result { file, full }
                    if scope.contains(file, full) =>
                {
                    Some(id.clone())
                }
                _ => None,
            })
            .collect();
        out.sort();
        out
    }

    /// The test file of an item, relative to the project.
    pub fn file_of(node: &Node) -> Option<&str> {
        match node {
            Node::File { rel } | Node::Block { file: rel, .. } | Node::Result { file: rel, .. } => {
                Some(rel)
            }
            _ => None,
        }
    }
}

fn parent_of(rel: &str) -> String {
    rel.rsplit_once('/')
        .map(|(p, _)| p.to_owned())
        .unwrap_or_else(|| ".".to_owned())
}

fn base_name(rel: &str) -> String {
    rel.rsplit('/').next().unwrap_or(rel).to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        cli::Target,
        discover::{Call, build},
    };

    fn tree() -> Tree {
        let mut tree = Tree::new(None, ".", "/p");
        let blocks = build(
            vec![
                Call {
                    callee: "describe".into(),
                    name: "'sum'".into(),
                    start: (2, 0),
                    end: (20, 2),
                },
                Call {
                    callee: "it".into(),
                    name: "'adds'".into(),
                    start: (3, 2),
                    end: (5, 4),
                },
                Call {
                    callee: "test.each([])".into(),
                    name: "'adds %i'".into(),
                    start: (7, 2),
                    end: (12, 4),
                },
            ],
            &[],
        );
        tree.files.insert(
            "src/sum.test.js".into(),
            FileModel {
                blocks,
                ..FileModel::default()
            },
        );
        tree.files
            .insert("src/deep/mul.test.js".into(), FileModel::default());
        tree
    }

    #[test]
    fn lays_out_folders_files_and_blocks() {
        let mut tree = tree();
        let lists = tree.layout();
        let parents: Vec<&str> = lists.iter().map(|(p, _)| p.as_str()).collect();
        assert_eq!(
            parents,
            vec![
                ".",
                "src",
                "src/deep",
                "src/sum.test.js",
                "src/sum.test.js#sum"
            ]
        );
        let ids: Vec<&str> = lists[4].1.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(
            ids,
            vec!["src/sum.test.js#sum adds", "src/sum.test.js#sum adds %i"]
        );
        assert_eq!(tree.root_label, "p");
    }

    #[test]
    fn results_find_their_place() {
        let mut tree = tree();
        tree.layout();
        assert_eq!(
            tree.result_id("src/sum.test.js", "sum adds", "adds", Some(3)),
            ("src/sum.test.js#sum adds".into(), false)
        );
        let (id, changed) = tree.result_id("src/sum.test.js", "sum adds 1", "adds 1", Some(10));
        assert!(changed);
        assert_eq!(
            tree.files["src/sum.test.js"].dynamic["src/sum.test.js#sum adds %i"][0].id,
            id
        );
        let (_, changed) = tree.result_id("src/sum.test.js", "loose", "loose", None);
        assert!(changed);
        assert_eq!(tree.files["src/sum.test.js"].extras.len(), 1);
        let lists = tree.layout();
        assert!(
            lists
                .iter()
                .any(|(p, items)| p == "src/sum.test.js#sum adds %i" && items[0].label == "adds 1")
        );
        assert_eq!(
            tree.node(&id),
            Some(&Node::Result {
                file: "src/sum.test.js".into(),
                full: "sum adds 1".into()
            })
        );
    }

    #[test]
    fn dynamic_blocks_run_through_their_parent() {
        let mut tree = tree();
        tree.layout();
        let node = tree.node("src/sum.test.js#sum adds %i").unwrap().clone();
        let (target, scope) = tree.target(&node);
        assert_eq!(
            target,
            Target::Tests {
                path: "\\/p\\/src\\/sum\\.test\\.js$".into(),
                name: "^sum( |$)".into()
            }
        );
        assert!(scope.contains("src/sum.test.js", "sum adds 2"));
        assert!(!scope.contains("src/sum.test.js", "summary"));
        assert_eq!(tree.tests_in(&scope), vec!["src/sum.test.js#sum adds"]);
        assert_eq!(tree.target(&Node::Root).0, Target::All);
    }

    #[test]
    fn virtual_folders_prefix_ids() {
        let mut tree = Tree::new(Some("unit"), "packages/app", "/p");
        tree.files
            .insert("packages/app/a.test.js".into(), FileModel::default());
        let lists = tree.layout();
        assert_eq!(lists[0].0, "unit");
        assert_eq!(lists[0].1[0].id, "unit:packages/app/a.test.js");
        assert!(tree.owns("packages/app/a.test.js") && !tree.owns("packages/other/a.test.js"));
        assert_eq!(
            tree.target(&Node::Root).1,
            Scope::Folder("packages/app".into())
        );
    }
}
