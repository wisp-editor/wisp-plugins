use serde_json::Value;
use std::{
    collections::BTreeMap,
    path::{Component, Path, PathBuf},
};
use wisp_sdk::{
    Location, Position, Range, Result,
    testing::{self, Item, Message},
    workspace,
};

/// Only accept concrete files below the supplied package.
pub fn local_path(root: &Path, path: &Path) -> Result<PathBuf> {
    let path = if path.is_absolute() {
        path.to_owned()
    } else {
        root.join(path)
    };
    if !path.strip_prefix(root).is_ok_and(|rel| {
        !rel.as_os_str().is_empty()
            && rel
                .components()
                .all(|part| matches!(part, Component::Normal(_)))
    }) {
        return Err(format!(
            "Unexpected file outside {}: {}",
            root.display(),
            path.display()
        )
        .into());
    }
    Ok(path)
}
pub(crate) fn generated(path: &Path) -> bool {
    path.components().any(|part| {
        matches!(
            part.as_os_str().to_str(),
            Some(
                "node_modules"
                    | "coverage"
                    | "dist"
                    | ".next"
                    | ".nuxt"
                    | "build"
                    | ".output"
                    | "test-results"
            )
        )
    })
}

/// A runner searches only manifests that opt into its dependency. No global
/// install or implicit download. Nested packages have their own inventory.
pub fn packages(root: &Path, dependency: &str) -> Result<Vec<PathBuf>> {
    let manifests = workspace::find_files(["**/package.json"], 1025)?;
    if manifests.len() > 1024 {
        return Err("More than 1024 package manifests. Open a smaller workspace.".into());
    }
    let mut dirs = Vec::new();
    for manifest in manifests {
        let path = local_path(root, &manifest)?;
        if generated(path.strip_prefix(root).unwrap()) {
            continue;
        }
        let Ok(data) = std::fs::read_to_string(&path) else {
            continue;
        };
        if data.len() > 1024 * 1024 {
            continue;
        }
        let Ok(value) = serde_json::from_str::<Value>(&data) else {
            continue;
        };
        if ["dependencies", "devDependencies"]
            .iter()
            .any(|key| value[*key][dependency].is_string())
        {
            dirs.push(path.parent().unwrap().to_owned());
        }
    }
    Ok(dirs)
}

pub fn literal_pattern(text: &str) -> String {
    let mut result = String::from("^");
    for c in text.chars() {
        if r"\^$.|?*+()[]{}".contains(c) {
            result.push('\\');
        }
        result.push(c);
    }
    result.push('$');
    result
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Case {
    pub(crate) id: String,
    pub dir: PathBuf,
    pub file: PathBuf,
    pub name: String,
    pub selector: String,
    pub line: u32,
}
impl Case {
    pub fn new(dir: &Path, file: &Path, name: &str, line: u32) -> Result<Self> {
        if name.is_empty() {
            return Err("Missing test name.".into());
        }
        Ok(Self {
            id: String::new(),
            dir: dir.to_owned(),
            file: local_path(dir, file)?,
            name: name.to_owned(),
            selector: name.to_owned(),
            line,
        })
    }
}

/// Prefer a stack frame in the selected file, otherwise the declaration.
pub fn failure(case: &Case, text: &str) -> Message {
    let path = case.file.to_string_lossy();
    let (line, column) = text
        .lines()
        .find_map(|line| {
            let tail = line.split_once(&format!("{path}:"))?.1;
            let (row, col) = tail.split_once(':')?;
            let col = col.trim_end_matches([')', ' ']);
            Some((
                row.parse::<u32>().ok()?.checked_sub(1)?,
                col.parse::<u32>().ok()?.checked_sub(1)?,
            ))
        })
        .unwrap_or((case.line, 0));
    Message::new(text).location(Location::at(
        &case.file,
        Range::point(Position::new(line, column)),
    ))
}

#[derive(Default, PartialEq, Eq)]
pub(crate) struct Tree(BTreeMap<String, Vec<Case>>);
impl Tree {
    pub(crate) fn build(root: &Path, mut cases: Vec<Case>) -> Result<Self> {
        let mut tree = Self::default();
        let mut selectors = std::collections::BTreeSet::new();
        let mut ids = std::collections::BTreeSet::new();
        for mut case in cases.drain(..) {
            let path = local_path(root, &case.file)?;
            let rel = path
                .strip_prefix(root)
                .unwrap()
                .to_str()
                .ok_or("Non UTF-8 test path.")?;
            case.id = format!(
                "test:{}#{}",
                rel.replace('%', "%25").replace('#', "%23"),
                case.name
            );
            if !ids.insert(case.id.clone())
                || !selectors.insert((path.clone(), case.selector.clone()))
            {
                return Err(format!("Duplicate test name in {rel}: {}", case.name).into());
            }
            tree.0.entry(format!("file:{rel}")).or_default().push(case);
        }
        Ok(tree)
    }
    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub(crate) fn get(&self, id: &str) -> Option<&Case> {
        self.0.values().flatten().find(|c| c.id == id)
    }
    pub(crate) fn select(&self, include: &[String], exclude: &[String]) -> Vec<Case> {
        let mut result = Vec::new();
        for (file, cases) in &self.0 {
            let all = include.is_empty() || include.contains(file);
            if exclude.contains(file) {
                continue;
            }
            for case in cases {
                if (all || include.contains(&case.id)) && !exclude.contains(&case.id) {
                    result.push(case.clone());
                }
            }
        }
        result
    }
    pub(crate) fn publish(&self, previous: &Tree) -> Result<()> {
        if self == previous && !self.is_empty() {
            return Ok(());
        }
        let files = self
            .0
            .iter()
            .map(|(id, cases)| Item::file(id, &id[5..]).path(&cases[0].file))
            .collect::<Vec<_>>();
        testing::set_roots(&files)?;
        for (id, cases) in &self.0 {
            let items = cases
                .iter()
                .map(|c| {
                    Item::test(&c.id, &c.name)
                        .tag("case")
                        .path(&c.file)
                        .range(Range::point(Position::new(c.line, 0)))
                })
                .collect::<Vec<_>>();
            testing::set_children(id, &items)?;
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names_and_file_selections_do_not_overlap() {
        let root = Path::new("/p");
        let make = |file: &str, name: &str| Case::new(root, Path::new(file), name, 2).unwrap();
        let cases = vec![
            make("one.ts", "a#test"),
            make("one.ts#a", "test"),
            make("two.ts", "test"),
        ];
        let tree = Tree::build(root, cases.clone()).unwrap();
        let included = vec!["file:one.ts".into(), "test:one.ts#a#test".into()];
        assert_eq!(tree.select(&included, &[]).len(), 1);
        assert!(tree.select(&included, &[included[0].clone()]).is_empty());
        let mut reversed = cases;
        reversed.reverse();
        assert_eq!(
            tree.select(&[], &[]),
            Tree::build(root, reversed).unwrap().select(&[], &[])
        );
        assert!(Case::new(root, Path::new("../two.ts"), "outside", 0).is_err());
        assert_eq!(literal_pattern("a [b].(c)?"), r"^a \[b\]\.\(c\)\?$");
    }
}
