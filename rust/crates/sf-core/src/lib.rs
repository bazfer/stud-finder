//! Shared data model and dependency-graph primitives.
//!
//! Signal crates (`sf-ruby`, `sf-js`, `sf-history`, `sf-coverage`) produce
//! per-file facts; `sf-score` consumes those facts to produce the
//! stud-finder composite score, classification, and evidence. `sf-cli`
//! glues them together.

mod graph;

use std::path::PathBuf;

pub use graph::DependencyGraph;

/// A repo-relative file path tagged with the language stud-finder treats
/// it as. Non-source files are filtered out before this struct is built.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FileRef {
    pub path: PathBuf,
    pub language: Language,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Language {
    Ruby,
    JavaScript,
}
