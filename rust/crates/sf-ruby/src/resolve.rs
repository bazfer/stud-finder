//! Decides which file each reference points to.
//!
//! Ports the resolution half of Ruby `StudFinder::FanIn`: a file owns the
//! constant its path implies, and references resolve through the lexical
//! namespaces they were written in.

use crate::inflect::camelize;
use crate::references::{FileFacts, Reference};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

const PATH_ROOTS: [&str; 3] = ["app", "lib", "test"];

/// The files one source file refers to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedFile {
    pub path: PathBuf,
    /// Files this one depends on. A constant claimed by several files
    /// counts once, as a dependency on the last of them.
    pub dependencies: Vec<PathBuf>,
    /// Every file that claims a referenced constant. Each gains fan-in.
    pub referenced: Vec<PathBuf>,
}

/// Results are ordered by path.
pub fn resolve(files: Vec<(PathBuf, FileFacts)>) -> Vec<ResolvedFile> {
    let mut files = files;
    // Compare whole strings, as Ruby does: `a.rb` sorts before `a/b.rb`.
    files.sort_by(|a, b| a.0.as_os_str().cmp(b.0.as_os_str()));

    let mut owners: HashMap<String, Vec<usize>> = HashMap::new();
    for (index, (path, facts)) in files.iter().enumerate() {
        if let Some(constant) = path_constant(path).or_else(|| facts.primary_constant.clone()) {
            owners.entry(constant).or_default().push(index);
        }
    }
    let prefixes = namespace_prefixes(owners.keys());

    files
        .iter()
        .enumerate()
        .map(|(index, (path, facts))| {
            let constants: HashSet<String> = facts
                .references
                .iter()
                .filter_map(|r| resolve_reference(r, &owners, &prefixes))
                .collect();
            let mut dependencies = Vec::new();
            let mut referenced = Vec::new();
            for constant in &constants {
                let claimed_by = &owners[constant];
                if let Some(&last) = claimed_by.last().filter(|&&last| last != index) {
                    dependencies.push(files[last].0.clone());
                }
                referenced.extend(
                    claimed_by
                        .iter()
                        .filter(|&&owner| owner != index)
                        .map(|&owner| files[owner].0.clone()),
                );
            }
            dependencies.sort();
            referenced.sort();
            ResolvedFile {
                path: path.clone(),
                dependencies,
                referenced,
            }
        })
        .collect()
}

fn resolve_reference(
    reference: &Reference,
    owners: &HashMap<String, Vec<usize>>,
    prefixes: &HashSet<String>,
) -> Option<String> {
    let known = |name: &String| owners.contains_key(name);
    if reference.absolute {
        return Some(reference.name.clone()).filter(known);
    }
    let Some((leading, tail)) = reference.name.split_once("::") else {
        return candidates(&reference.namespace, &reference.name).find(known);
    };
    // Ruby commits to the first namespace that matches the leading part and
    // doesn't fall back to an outer one when the rest is missing.
    let root = candidates(&reference.namespace, leading)
        .find(|root| known(root) || prefixes.contains(root))?;
    Some(format!("{root}::{tail}")).filter(known)
}

/// `name` in each enclosing namespace, innermost first, then on its own.
fn candidates<'a>(namespace: &'a [String], name: &'a str) -> impl Iterator<Item = String> + 'a {
    (1..=namespace.len())
        .rev()
        .map(move |length| format!("{}::{name}", namespace[..length].join("::")))
        .chain(std::iter::once(name.to_string()))
}

fn namespace_prefixes<'a>(constants: impl Iterator<Item = &'a String>) -> HashSet<String> {
    constants
        .flat_map(|constant| {
            constant
                .match_indices("::")
                .map(|(end, _)| constant[..end].to_string())
        })
        .collect()
}

/// The constant Zeitwerk expects a file to define: `Admin::Report` for
/// `app/models/admin/report.rb`. `None` outside the known roots.
fn path_constant(path: &Path) -> Option<String> {
    let path = path.to_str()?;
    let components: Vec<&str> = path.split('/').collect();
    let root = components.iter().position(|c| PATH_ROOTS.contains(c))?;
    // `app/models` and its siblings are roots themselves.
    let skipped = if components[root] == "app" { 2 } else { 1 };
    let mut rest = components.get(root + skipped..)?;
    if let Some(concerns) = rest.iter().position(|&c| c == "concerns") {
        rest = &rest[concerns + 1..];
    }
    let rest: Vec<&str> = rest.iter().copied().filter(|&c| c != "concerns").collect();

    let (file, folders) = rest.split_last()?;
    let basename = file.strip_suffix(".rb").unwrap_or(file);
    let parts: Vec<String> = folders
        .iter()
        .copied()
        .chain([basename])
        .map(camelize)
        .collect();
    parts
        .iter()
        .all(|p| is_constant_name(p))
        .then(|| parts.join("::"))
}

fn is_constant_name(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_uppercase())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::references::extract;

    fn resolve_sources(files: &[(&str, &str)]) -> HashMap<String, ResolvedFile> {
        let facts = files
            .iter()
            .map(|(path, source)| (PathBuf::from(path), extract(source, true)))
            .collect();
        resolve(facts)
            .into_iter()
            .map(|f| (f.path.to_string_lossy().into_owned(), f))
            .collect()
    }

    fn deps(resolved: &HashMap<String, ResolvedFile>, path: &str) -> Vec<String> {
        resolved[path]
            .dependencies
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn constants_come_from_paths() {
        for (path, constant) in [
            ("app/models/user.rb", Some("User")),
            ("app/models/admin/report.rb", Some("Admin::Report")),
            ("app/models/concerns/taggable.rb", Some("Taggable")),
            ("app/controllers/api/concerns/auth.rb", Some("Auth")),
            ("lib/tools/http_client.rb", Some("Tools::HttpClient")),
            ("engines/shop/app/models/cart.rb", Some("Cart")),
            ("app/boot.rb", None),
            ("config/routes.rb", None),
            ("lib/2fa.rb", None),
        ] {
            assert_eq!(
                path_constant(Path::new(path)).as_deref(),
                constant,
                "{path}"
            );
        }
    }

    #[test]
    fn unknown_constants_are_not_dependencies() {
        let r = resolve_sources(&[
            (
                "app/models/user.rb",
                "class User < ApplicationRecord\n  LIMIT = Integer('3')\nend",
            ),
            ("app/models/post.rb", "class Post\n  belongs_to :user\nend"),
        ]);
        assert!(deps(&r, "app/models/user.rb").is_empty());
        assert_eq!(deps(&r, "app/models/post.rb"), ["app/models/user.rb"]);
    }

    #[test]
    fn the_innermost_namespace_wins() {
        let files = [
            ("app/models/report.rb", "class Report; end"),
            (
                "app/models/admin/report.rb",
                "module Admin; class Report; end; end",
            ),
            (
                "app/services/admin/builder.rb",
                "module Admin\n class Builder\n  def call = Report.new\n end\nend",
            ),
            (
                "app/services/admin/outer.rb",
                "module Admin\n class Outer\n  def call = ::Report.new\n end\nend",
            ),
        ];
        let r = resolve_sources(&files);
        assert_eq!(
            deps(&r, "app/services/admin/builder.rb"),
            ["app/models/admin/report.rb"]
        );
        assert_eq!(
            deps(&r, "app/services/admin/outer.rb"),
            ["app/models/report.rb"]
        );
    }

    #[test]
    fn a_matching_namespace_does_not_fall_back_to_an_outer_one() {
        let r = resolve_sources(&[
            ("lib/api/client.rb", "module Api; class Client; end; end"),
            (
                "lib/shop/api/errors.rb",
                "module Shop; module Api; module Errors; end; end; end",
            ),
            (
                "lib/shop/sync.rb",
                "module Shop\n class Sync\n  def call = Api::Client.new\n end\nend",
            ),
        ]);
        assert!(deps(&r, "lib/shop/sync.rb").is_empty());
    }

    #[test]
    fn a_superclass_is_looked_up_outside_the_class() {
        let r = resolve_sources(&[
            ("app/models/base.rb", "class Base; end"),
            ("app/models/shop/base.rb", "class Shop::Base < Base; end"),
        ]);
        assert_eq!(deps(&r, "app/models/shop/base.rb"), ["app/models/base.rb"]);
    }

    #[test]
    fn every_owner_of_a_shared_constant_gains_fan_in_but_only_one_is_a_dependency() {
        let r = resolve_sources(&[
            ("app/models/tag.rb", "class Tag; end"),
            ("lib/tag.rb", "class Tag; end"),
            ("app/models/post.rb", "class Post; has_many :tags; end"),
        ]);
        assert_eq!(deps(&r, "app/models/post.rb"), ["lib/tag.rb"]);
        assert_eq!(r["app/models/post.rb"].referenced.len(), 2);
    }

    #[test]
    fn files_outside_the_roots_own_their_first_class() {
        let r = resolve_sources(&[
            (
                "config/settings.rb",
                "require 'yaml'\nmodule Settings; class Inner; end; end",
            ),
            ("app/models/user.rb", "class User; X = Settings; end"),
        ]);
        assert_eq!(deps(&r, "app/models/user.rb"), ["config/settings.rb"]);
    }
}
