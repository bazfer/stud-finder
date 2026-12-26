//! Which files depend on which.
//!
//! The language crates decide what a reference points to; the graph only
//! stores file-to-file edges and answers questions about them.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Debug, Default)]
pub struct DependencyGraph {
    files: HashSet<PathBuf>,
    dependencies: HashMap<PathBuf, HashSet<PathBuf>>,
    fan_in_sources: HashMap<PathBuf, HashSet<PathBuf>>,
}

impl DependencyGraph {
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a file to the scored set. Files that were never registered have
    /// no fan-in, fan-out or dependencies.
    pub fn register_file(&mut self, path: impl Into<PathBuf>) {
        self.files.insert(path.into());
    }

    /// Record that `from` depends on `to`. Repeats and references from a
    /// file to itself don't count.
    pub fn add_path_edge(&mut self, from: impl Into<PathBuf>, to: impl Into<PathBuf>) {
        let (from, to) = (from.into(), to.into());
        if from == to {
            return;
        }
        self.add_fan_in_source(to.clone(), from.clone());
        self.dependencies.entry(from).or_default().insert(to);
    }

    /// Count `from` toward `path`'s fan-in without a dependency edge. When
    /// several files claim one constant, each gains fan-in from a reference
    /// to it, but the referring file depends on only one of them.
    pub fn add_fan_in_source(&mut self, path: impl Into<PathBuf>, from: impl Into<PathBuf>) {
        let (path, from) = (path.into(), from.into());
        if path != from {
            self.fan_in_sources.entry(path).or_default().insert(from);
        }
    }

    /// How many other files refer to `path`.
    pub fn fan_in(&self, path: &Path) -> usize {
        self.count(&self.fan_in_sources, path)
    }

    /// How many other files `path` refers to.
    pub fn fan_out(&self, path: &Path) -> usize {
        self.count(&self.dependencies, path)
    }

    fn count(&self, edges: &HashMap<PathBuf, HashSet<PathBuf>>, path: &Path) -> usize {
        if !self.files.contains(path) {
            return 0;
        }
        edges.get(path).map_or(0, HashSet::len)
    }

    pub fn contains(&self, path: &Path) -> bool {
        self.files.contains(path)
    }

    pub fn files(&self) -> impl Iterator<Item = &Path> {
        self.files.iter().map(PathBuf::as_path)
    }

    /// The files `path` refers to.
    pub fn dependencies_of(&self, path: &Path) -> HashSet<PathBuf> {
        if !self.files.contains(path) {
            return HashSet::new();
        }
        self.dependencies.get(path).cloned().unwrap_or_default()
    }

    /// The files that refer to `path`. Usually as many as its fan-in, but
    /// not when another file claims the same constant.
    pub fn dependents_of(&self, path: &Path) -> HashSet<PathBuf> {
        self.dependencies
            .iter()
            .filter(|(from, targets)| self.files.contains(*from) && targets.contains(path))
            .map(|(from, _)| from.clone())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn graph(files: &[&str], edges: &[(&str, &str)]) -> DependencyGraph {
        let mut g = DependencyGraph::new();
        for file in files {
            g.register_file(file);
        }
        for (from, to) in edges {
            g.add_path_edge(from, to);
        }
        g
    }

    #[test]
    fn counts_each_edge_once_and_ignores_self_references() {
        let g = graph(
            &["a", "b", "c"],
            &[("a", "c"), ("a", "c"), ("b", "c"), ("c", "c")],
        );
        assert_eq!(g.fan_in(Path::new("c")), 2);
        assert_eq!(g.fan_out(Path::new("a")), 1);
        assert_eq!(g.fan_out(Path::new("c")), 0);
        assert_eq!(
            g.dependencies_of(Path::new("a")),
            [PathBuf::from("c")].into()
        );
        assert!(g.dependencies_of(Path::new("c")).is_empty());
        assert_eq!(
            g.dependents_of(Path::new("c")),
            ["a", "b"].map(PathBuf::from).into()
        );
    }

    #[test]
    fn files_sharing_a_basename_stay_separate() {
        let g = graph(
            &["a/index.js", "b/index.js", "main.js"],
            &[("main.js", "a/index.js")],
        );
        assert_eq!(g.fan_in(Path::new("a/index.js")), 1);
        assert_eq!(g.fan_in(Path::new("b/index.js")), 0);
    }

    #[test]
    fn extra_fan_in_is_not_a_dependency() {
        let mut g = graph(&["a", "b"], &[]);
        g.add_fan_in_source("b", "a");
        assert_eq!(g.fan_in(Path::new("b")), 1);
        assert_eq!(g.fan_out(Path::new("a")), 0);
        assert!(g.dependencies_of(Path::new("a")).is_empty());
    }

    #[test]
    fn unregistered_files_have_nothing() {
        let g = graph(&["a"], &[("a", "ghost"), ("ghost", "a")]);
        assert_eq!(g.fan_in(Path::new("ghost")), 0);
        assert_eq!(g.fan_out(Path::new("ghost")), 0);
        assert!(g.dependencies_of(Path::new("ghost")).is_empty());
        assert_eq!(g.files().collect::<Vec<_>>(), [Path::new("a")]);
    }
}
