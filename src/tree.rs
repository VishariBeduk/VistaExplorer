//! Folder tree model (port of `FolderItem` + `ExpandTreeView`).
//!
//! Nodes are stored in a flat arena and children are read lazily from disk the
//! first time a node is expanded. `flatten` produces the visible rows for the
//! Slint list (Slint has no built-in tree view).

use std::cmp::Ordering;
use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf};

pub struct Node {
    pub path: PathBuf,
    pub name: String,
    pub depth: usize,
    pub parent: Option<usize>,
    pub expanded: bool,
    /// `None` = not read from disk yet.
    pub children: Option<Vec<usize>>,
    pub hidden: bool,
}

impl Node {
    /// Unknown children (not loaded yet) count as expandable.
    pub fn expandable(&self) -> bool {
        self.children.as_ref().is_none_or(|c| !c.is_empty())
    }
}

pub struct FlatRow {
    pub node: usize,
    pub name: String,
    pub depth: usize,
    pub expanded: bool,
    pub expandable: bool,
    pub hidden: bool,
}

pub struct FolderTree {
    pub nodes: Vec<Node>,
}

pub const ROOT: usize = 0;

impl FolderTree {
    pub fn new(root: &Path) -> Self {
        FolderTree {
            nodes: vec![Node {
                path: root.to_path_buf(),
                name: root.display().to_string(),
                depth: 0,
                parent: None,
                expanded: false,
                children: None,
                hidden: false,
            }],
        }
    }

    pub fn load_children(&mut self, idx: usize) {
        if self.nodes[idx].children.is_some() {
            return;
        }
        let depth = self.nodes[idx].depth + 1;
        let mut ids = Vec::new();
        for (name, path) in read_subdirs(&self.nodes[idx].path) {
            ids.push(self.nodes.len());
            self.nodes.push(Node {
                hidden: name.starts_with('.'),
                path,
                name,
                depth,
                parent: Some(idx),
                expanded: false,
                children: None,
            });
        }
        self.nodes[idx].children = Some(ids);
    }

    /// Re-read a node's children from disk. Old child nodes stay in the arena
    /// but become unreachable.
    pub fn reload_children(&mut self, idx: usize) {
        self.nodes[idx].children = None;
        self.load_children(idx);
    }

    pub fn expand(&mut self, idx: usize) {
        self.load_children(idx);
        self.nodes[idx].expanded = true;
    }

    pub fn collapse(&mut self, idx: usize) {
        self.nodes[idx].expanded = false;
    }

    pub fn child_named(&mut self, idx: usize, name: &OsStr) -> Option<usize> {
        self.load_children(idx);
        self.nodes[idx]
            .children
            .as_ref()?
            .iter()
            .copied()
            .find(|&c| self.nodes[c].path.file_name() == Some(name))
    }

    /// Expand every node along `target` and return the deepest existing node
    /// (mirrors `ExpandTreeView`, which expands and selects each path part).
    pub fn expand_to(&mut self, target: &Path) -> usize {
        let mut cur = ROOT;
        self.expand(cur);
        let Ok(rel) = target.strip_prefix(&self.nodes[ROOT].path) else {
            return cur;
        };
        for comp in rel.components() {
            if let Component::Normal(name) = comp {
                match self.child_named(cur, name) {
                    Some(child) => {
                        cur = child;
                        self.expand(cur);
                    }
                    None => break,
                }
            }
        }
        cur
    }

    pub fn is_ancestor(&self, ancestor: usize, mut node: usize) -> bool {
        while let Some(p) = self.nodes[node].parent {
            if p == ancestor {
                return true;
            }
            node = p;
        }
        false
    }

    pub fn flatten(&self) -> Vec<FlatRow> {
        let mut out = Vec::new();
        self.flatten_into(ROOT, &mut out);
        out
    }

    fn flatten_into(&self, idx: usize, out: &mut Vec<FlatRow>) {
        let n = &self.nodes[idx];
        out.push(FlatRow {
            node: idx,
            name: n.name.clone(),
            depth: n.depth,
            expanded: n.expanded,
            expandable: n.expandable(),
            hidden: n.hidden,
        });
        if n.expanded {
            if let Some(children) = &n.children {
                for &c in children {
                    self.flatten_into(c, out);
                }
            }
        }
    }
}

/// Sub-directories of `path`, visible ones first, each group sorted
/// case-insensitively. Unreadable directories yield no children.
fn read_subdirs(path: &Path) -> Vec<(String, PathBuf)> {
    let Ok(rd) = std::fs::read_dir(path) else {
        return Vec::new();
    };
    let mut dirs: Vec<(String, PathBuf)> = rd
        .flatten()
        .filter(|e| match e.file_type() {
            Ok(ft) if ft.is_dir() => true,
            Ok(ft) if ft.is_symlink() => e.path().is_dir(),
            _ => false,
        })
        .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path()))
        .collect();
    dirs.sort_by(|a, b| compare_names(&a.0, &b.0));
    dirs
}

pub fn compare_names(a: &str, b: &str) -> Ordering {
    let ha = a.starts_with('.');
    let hb = b.starts_with('.');
    ha.cmp(&hb)
        .then_with(|| a.to_lowercase().cmp(&b.to_lowercase()))
        .then_with(|| a.cmp(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_tree(tag: &str) -> PathBuf {
        let base = std::env::temp_dir().join(format!("vista-tree-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        for d in ["a/x/deep", "a/y", "B", ".hidden", "c"] {
            std::fs::create_dir_all(base.join(d)).unwrap();
        }
        std::fs::write(base.join("file.txt"), "hi").unwrap();
        base
    }

    #[test]
    fn expand_to_and_flatten() {
        let base = temp_tree("flatten");
        let mut t = FolderTree::new(&base);
        let sel = t.expand_to(&base.join("a/x"));
        assert_eq!(t.nodes[sel].path, base.join("a/x"));
        let names: Vec<_> = t.flatten().iter().map(|r| (r.name.clone(), r.depth)).collect();
        let expected: Vec<(String, usize)> = vec![
            (base.display().to_string(), 0),
            ("a".into(), 1),
            ("x".into(), 2),
            ("deep".into(), 3),
            ("y".into(), 2),
            ("B".into(), 1),
            ("c".into(), 1),
            (".hidden".into(), 1),
        ];
        assert_eq!(names, expected);
        // "deep" has not been read yet, so it still counts as expandable;
        // after expanding it turns out to be empty.
        let deep = t.child_named(sel, OsStr::new("deep")).unwrap();
        assert!(t.nodes[deep].expandable());
        t.expand(deep);
        assert!(!t.nodes[deep].expandable());
        assert!(t.is_ancestor(ROOT, deep));
        assert!(!t.is_ancestor(deep, sel));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn expand_to_missing_path_stops_at_deepest_existing() {
        let base = temp_tree("missing");
        let mut t = FolderTree::new(&base);
        let sel = t.expand_to(&base.join("a/nope/more"));
        assert_eq!(t.nodes[sel].path, base.join("a"));
        let _ = std::fs::remove_dir_all(&base);
    }
}
