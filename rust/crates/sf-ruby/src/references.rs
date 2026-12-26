//! Constant references, with the lexical context needed to resolve them.
//!
//! Ports the extraction half of Ruby `StudFinder::FanIn` plus
//! `StudFinder::RailsInference`. The resolution half is in `resolve`.
//!
//! The Rails association handling is adapted from Saugat Khadka's
//! ripple-ruby crate (commit 6604d76); see `rust/ATTRIBUTION.md`.
//!
//! Lifted portion copyright notice:
//!
//! Copyright (c) 2026 Saugat Khadka
//!
//! Permission is hereby granted, free of charge, to any person obtaining a
//! copy of this software and associated documentation files (the
//! "Software"), to deal in the Software without restriction, including
//! without limitation the rights to use, copy, modify, merge, publish,
//! distribute, sublicense, and/or sell copies of the Software, and to
//! permit persons to whom the Software is furnished to do so, subject to
//! the following conditions:
//!
//! The above copyright notice and this permission notice shall be included
//! in all copies or substantial portions of the Software.
//!
//! THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS
//! OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
//! MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT.
//! IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY
//! CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT,
//! TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE
//! SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.

use crate::inflect::{camelize, singularize};
use ruby_prism::{
    BlockNode, CallNode, ClassNode, ConstantPathAndWriteNode, ConstantPathNode,
    ConstantPathOperatorWriteNode, ConstantPathOrWriteNode, ConstantPathWriteNode,
    ConstantReadNode, DefNode, ForwardingSuperNode, LambdaNode, ModuleNode, Node, SuperNode, Visit,
};
use std::collections::HashSet;

/// One distinct constant reference and where it was written.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Reference {
    /// Names of the enclosing classes and modules, outermost first, as
    /// written: `class A::B` contributes one entry.
    pub namespace: Vec<String>,
    pub name: String,
    /// Written with a leading `::`, or otherwise known to be top-level.
    pub absolute: bool,
}

/// What one file contributes to the dependency graph.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileFacts {
    pub references: HashSet<Reference>,
    /// The first top-level class or module, used as the file's constant
    /// when its path doesn't imply one.
    pub primary_constant: Option<String>,
}

pub fn extract(source: &str, rails_inference: bool) -> FileFacts {
    let parsed = ruby_prism::parse(source.as_bytes());
    let mut visitor = Visitor {
        facts: FileFacts::default(),
        namespace: Vec::new(),
        scopes: Vec::new(),
        found_primary: false,
        rails_inference,
    };
    visitor.visit(&parsed.node());
    visitor.facts
}

#[derive(Clone, Copy, PartialEq)]
enum Scope {
    ClassOrModule,
    Def,
    /// A block that doesn't run in the class body.
    OpaqueBlock,
    /// `included do`, `with_options do` and similar.
    ClassBodyBlock,
}

struct Visitor {
    facts: FileFacts,
    namespace: Vec<String>,
    scopes: Vec<Scope>,
    found_primary: bool,
    rails_inference: bool,
}

struct ConstantName {
    name: String,
    absolute: bool,
}

/// `None` when `node` isn't a constant. A path on a dynamic base, such as
/// `self.class::LIMIT`, keeps an empty first segment and never resolves.
fn constant_name(node: &Node<'_>) -> Option<ConstantName> {
    if let Some(read) = node.as_constant_read_node() {
        return Some(ConstantName {
            name: text(read.name().as_slice())?,
            absolute: false,
        });
    }
    path_name(&node.as_constant_path_node()?)
}

fn path_name(path: &ConstantPathNode<'_>) -> Option<ConstantName> {
    let name = text(path.name()?.as_slice())?;
    Some(match path.parent() {
        None => ConstantName {
            name,
            absolute: true,
        },
        Some(parent) => match constant_name(&parent) {
            Some(base) => ConstantName {
                name: format!("{}::{name}", base.name),
                absolute: base.absolute,
            },
            None => ConstantName {
                name: format!("::{name}"),
                absolute: false,
            },
        },
    })
}

fn text(bytes: &[u8]) -> Option<String> {
    std::str::from_utf8(bytes).ok().map(str::to_string)
}

impl Visitor {
    fn add(&mut self, name: String, absolute: bool) {
        self.facts.references.insert(Reference {
            namespace: self.namespace.clone(),
            name,
            absolute,
        });
    }

    fn within(&mut self, scope: Scope, visit: impl FnOnce(&mut Self)) {
        self.scopes.push(scope);
        visit(self);
        self.scopes.pop();
    }

    /// The declaration's own name and a plain superclass are looked up
    /// outside the class; anything else sees the class as its namespace.
    fn visit_declaration(
        &mut self,
        path: &Node<'_>,
        superclass: Option<Node<'_>>,
        body: Option<Node<'_>>,
    ) {
        let name = constant_name(path).map(|c| c.name);
        if !self.found_primary && !self.scopes.contains(&Scope::ClassOrModule) {
            self.found_primary = true;
            self.facts.primary_constant.clone_from(&name);
        }

        self.visit(path);
        let (plain_superclass, computed_superclass) = match superclass {
            Some(node) if constant_name(&node).is_some() => (Some(node), None),
            other => (None, other),
        };
        if let Some(node) = plain_superclass {
            self.visit(&node);
        }

        let depth = self.namespace.len();
        self.namespace.extend(name);
        self.within(Scope::ClassOrModule, |v| {
            for node in [computed_superclass, body].into_iter().flatten() {
                v.visit(&node);
            }
        });
        self.namespace.truncate(depth);
    }

    /// Writing `Foo::BAR = 1` refers to `Foo`, not to `Foo::BAR`.
    fn visit_write_target(&mut self, target: &ConstantPathNode<'_>) {
        if let Some(parent) = target.parent() {
            self.visit(&parent);
        }
    }

    fn in_class_body(&self) -> bool {
        for scope in self.scopes.iter().rev() {
            match scope {
                Scope::ClassOrModule => return true,
                Scope::Def | Scope::OpaqueBlock => return false,
                Scope::ClassBodyBlock => {}
            }
        }
        false
    }

    fn infer(&mut self, call: &CallNode<'_>) {
        if !self.rails_inference || call.is_safe_navigation() {
            return;
        }
        if let Some((name, absolute)) = self
            .association(call)
            .map(|name| (name, None))
            .or_else(|| constantized_string(call))
        {
            let absolute = absolute.unwrap_or_else(|| name.starts_with("::"));
            let name = name.strip_prefix("::").unwrap_or(&name).to_string();
            self.add(name, absolute);
        }
    }

    fn association(&self, call: &CallNode<'_>) -> Option<String> {
        if !call.receiver().is_none_or(|r| r.as_self_node().is_some()) || !self.in_class_body() {
            return None;
        }
        let method = call.name().as_slice();
        let collection = match method {
            b"has_many" | b"has_and_belongs_to_many" => true,
            b"belongs_to" | b"has_one" => false,
            b"composed_of" => {
                return match class_name_option(call) {
                    ClassName::Literal(name) => Some(name),
                    ClassName::Absent | ClassName::Dynamic => None,
                };
            }
            _ => return None,
        };

        let first = call.arguments()?.arguments().iter().next()?;
        let association = text(first.as_symbol_node()?.unescaped())?;
        if method == b"belongs_to"
            && option(call, "polymorphic").is_some_and(|v| v.as_false_node().is_none())
        {
            return None;
        }
        match class_name_option(call) {
            ClassName::Literal(name) => Some(name),
            ClassName::Dynamic => None,
            ClassName::Absent if collection => Some(camelize(&singularize(&association))),
            ClassName::Absent => Some(camelize(&association)),
        }
    }
}

/// `"Foo".constantize` is always top-level; `const_get` only with `::`.
fn constantized_string(call: &CallNode<'_>) -> Option<(String, Option<bool>)> {
    let literal = text(call.receiver()?.as_string_node()?.unescaped())?;
    match call.name().as_slice() {
        b"constantize" | b"safe_constantize" => Some((literal, Some(true))),
        b"const_get" => Some((literal, None)),
        _ => None,
    }
}

enum ClassName {
    Absent,
    Literal(String),
    Dynamic,
}

fn class_name_option(call: &CallNode<'_>) -> ClassName {
    match option(call, "class_name") {
        None => ClassName::Absent,
        Some(value) => value
            .as_string_node()
            .and_then(|s| text(s.unescaped()))
            .map_or(ClassName::Dynamic, ClassName::Literal),
    }
}

/// The value of `name:` in the call's first hash argument.
fn option<'pr>(call: &CallNode<'pr>, name: &str) -> Option<Node<'pr>> {
    let elements = call.arguments()?.arguments().iter().find_map(|arg| {
        arg.as_keyword_hash_node()
            .map(|h| h.elements())
            .or_else(|| arg.as_hash_node().map(|h| h.elements()))
    })?;
    elements.iter().find_map(|element| {
        let pair = element.as_assoc_node()?;
        let key = pair.key();
        let matches = key
            .as_symbol_node()
            .is_some_and(|k| k.unescaped() == name.as_bytes())
            || key
                .as_string_node()
                .is_some_and(|k| k.unescaped() == name.as_bytes());
        matches.then(|| pair.value())
    })
}

/// The parser gem gives blocks using `_1` or `it` their own node types,
/// which the Ruby implementation doesn't treat as blocks.
fn plain_block<'pr>(block: Option<Node<'pr>>) -> Option<BlockNode<'pr>> {
    let block = block?.as_block_node()?;
    (!has_implicit_parameters(&block)).then_some(block)
}

pub fn has_implicit_parameters(block: &BlockNode<'_>) -> bool {
    block.parameters().is_some_and(|p| {
        p.as_numbered_parameters_node().is_some() || p.as_it_parameters_node().is_some()
    })
}

impl<'pr> Visit<'pr> for Visitor {
    fn visit_constant_read_node(&mut self, node: &ConstantReadNode<'pr>) {
        if let Some(name) = text(node.name().as_slice()) {
            self.add(name, false);
        }
    }

    fn visit_constant_path_node(&mut self, node: &ConstantPathNode<'pr>) {
        // Only the full path counts, so don't descend into its parts.
        if let Some(constant) = path_name(node) {
            self.add(constant.name, constant.absolute);
        }
    }

    fn visit_constant_path_write_node(&mut self, node: &ConstantPathWriteNode<'pr>) {
        self.visit_write_target(&node.target());
        self.visit(&node.value());
    }

    fn visit_constant_path_or_write_node(&mut self, node: &ConstantPathOrWriteNode<'pr>) {
        self.visit_write_target(&node.target());
        self.visit(&node.value());
    }

    fn visit_constant_path_and_write_node(&mut self, node: &ConstantPathAndWriteNode<'pr>) {
        self.visit_write_target(&node.target());
        self.visit(&node.value());
    }

    fn visit_constant_path_operator_write_node(
        &mut self,
        node: &ConstantPathOperatorWriteNode<'pr>,
    ) {
        self.visit_write_target(&node.target());
        self.visit(&node.value());
    }

    fn visit_class_node(&mut self, node: &ClassNode<'pr>) {
        self.visit_declaration(&node.constant_path(), node.superclass(), node.body());
    }

    fn visit_module_node(&mut self, node: &ModuleNode<'pr>) {
        self.visit_declaration(&node.constant_path(), None, node.body());
    }

    fn visit_def_node(&mut self, node: &DefNode<'pr>) {
        self.within(Scope::Def, |v| ruby_prism::visit_def_node(v, node));
    }

    fn visit_call_node(&mut self, node: &CallNode<'pr>) {
        let visit = |v: &mut Self| {
            v.infer(node);
            ruby_prism::visit_call_node(v, node);
        };
        if plain_block(node.block()).is_none() {
            return visit(self);
        }
        // The call itself sits inside its block's node in the parser gem's
        // tree, so `has_many :x do ... end` isn't inferred either.
        let scope = match node.name().as_slice() {
            b"with_options" | b"included" | b"class_eval" | b"class_exec" => Scope::ClassBodyBlock,
            _ => Scope::OpaqueBlock,
        };
        self.within(scope, visit);
    }

    fn visit_super_node(&mut self, node: &SuperNode<'pr>) {
        if plain_block(node.block()).is_some() {
            self.within(Scope::OpaqueBlock, |v| {
                ruby_prism::visit_super_node(v, node)
            });
        } else {
            ruby_prism::visit_super_node(self, node);
        }
    }

    fn visit_forwarding_super_node(&mut self, node: &ForwardingSuperNode<'pr>) {
        self.within(Scope::OpaqueBlock, |v| {
            ruby_prism::visit_forwarding_super_node(v, node);
        });
    }

    fn visit_lambda_node(&mut self, node: &LambdaNode<'pr>) {
        self.within(Scope::OpaqueBlock, |v| {
            ruby_prism::visit_lambda_node(v, node)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// References as `Namespace > Name`, with `::` in front if absolute.
    fn refs(source: &str) -> Vec<String> {
        let mut out: Vec<String> = extract(source, true)
            .references
            .into_iter()
            .map(|r| {
                let name = if r.absolute {
                    format!("::{}", r.name)
                } else {
                    r.name
                };
                match r.namespace.as_slice() {
                    [] => name,
                    namespace => format!("{} > {name}", namespace.join(">")),
                }
            })
            .collect();
        out.sort();
        out
    }

    /// What a line adds inside `class A`, besides `A` itself.
    fn in_class(line: &str) -> Vec<String> {
        let mut out = refs(&format!("class A\n{line}\nend"));
        out.retain(|r| r != "A");
        out.iter_mut()
            .for_each(|r| *r = r.trim_start_matches("A > ").to_string());
        out
    }

    #[test]
    fn constants_keep_their_namespace() {
        assert_eq!(
            refs("module M\n class A::B < Base\n  X::Y.new(::Z)\n end\nend"),
            ["M", "M > A::B", "M > Base", "M>A::B > ::Z", "M>A::B > X::Y"]
        );
    }

    #[test]
    fn dynamic_bases_and_write_targets_do_not_name_the_constant() {
        assert_eq!(in_class("self.class::LIMIT"), ["::LIMIT"]);
        assert_eq!(in_class("Config::LIMIT = 1"), ["Config"]);
    }

    #[test]
    fn associations_name_their_class() {
        for (line, expected) in [
            ("belongs_to :user", vec!["User"]),
            ("has_many :blog_posts", vec!["BlogPost"]),
            (
                "has_many :authors, class_name: 'Admin::User'",
                vec!["Admin::User"],
            ),
            ("has_one :owner, 'class_name' => '::User'", vec!["::User"]),
            ("belongs_to :owner, class_name: name_for(:x)", vec![]),
            ("belongs_to :thing, polymorphic: true", vec![]),
            ("belongs_to :thing, polymorphic: false", vec!["Thing"]),
            ("composed_of :price, class_name: 'Money'", vec!["Money"]),
            ("composed_of :price", vec![]),
            ("other.has_many :posts", vec![]),
            ("validates :x, class_name: 'Money'", vec![]),
        ] {
            assert_eq!(in_class(line), expected, "{line}");
        }
    }

    #[test]
    fn associations_only_count_in_a_class_body() {
        assert!(refs("belongs_to :user").is_empty());
        assert!(in_class("def x = belongs_to(:user)").is_empty());
        assert!(in_class("each { belongs_to :user }").is_empty());
        assert_eq!(in_class("included do\n belongs_to :user\nend"), ["User"]);
    }

    #[test]
    fn string_constants_count_anywhere() {
        assert_eq!(refs("'Foo'.constantize"), ["::Foo"]);
        assert_eq!(refs("'Foo'.const_get(:X)"), ["Foo"]);
        assert!(refs("name.constantize").is_empty());
    }

    #[test]
    fn rails_inference_can_be_turned_off() {
        let facts = extract("class A\n belongs_to :user\nend", false);
        assert_eq!(facts.references.len(), 1);
    }

    #[test]
    fn the_primary_constant_is_the_first_outer_declaration() {
        let primary = |source| extract(source, true).primary_constant;
        assert_eq!(
            primary("x = 1\nmodule A::B\n class C; end\nend").as_deref(),
            Some("A::B")
        );
        assert_eq!(primary("puts 1"), None);
    }
}
