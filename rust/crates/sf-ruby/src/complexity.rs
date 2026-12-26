//! Cyclomatic complexity for Ruby source via ruby-prism.
//!
//! Follows RuboCop's `Metrics/CyclomaticComplexity`, which the Ruby
//! implementation runs. Each method starts at 1 and gains 1 for every:
//!
//! - `if`, `elsif`, `unless` and ternary
//! - `while`, `until` and `for`, but not `begin ... end while`
//! - `when` and `in` branch
//! - `&&`, `||`, `and`, `or`, `&&=` and `||=`
//! - body with `rescue` clauses, however many, and modifier `rescue`
//! - safe-navigation call, except repeats on the same unchanged variable
//! - block or `&block` given to a known iterating method such as `each`
//!
//! A file's complexity is its most complex `def` or `define_method`. A
//! nested `def` is scored on its own and also counts toward the outer one.

use crate::references::has_implicit_parameters;
use ruby_prism::*;
use std::collections::HashSet;

/// Outcome of a complexity run over one file. `parsed_cleanly == false`
/// means ruby-prism emitted at least one parse error; the walker still
/// scored the recovery AST it produced, but the caller should treat the
/// complexity as unreliable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ComplexityReport {
    pub complexity: usize,
    pub parsed_cleanly: bool,
}

/// Complexity of the most complex method in `source`, or 0 when no method
/// has a body.
pub fn max_complexity(source: &str) -> ComplexityReport {
    let parsed = ruby_prism::parse(source.as_bytes());
    let parsed_cleanly = parsed.errors().count() == 0;
    let mut collector = MethodCollector { max: 0 };
    collector.visit(&parsed.node());
    ComplexityReport {
        complexity: collector.max,
        parsed_cleanly,
    }
}

struct MethodCollector {
    max: usize,
}

impl MethodCollector {
    fn score(&mut self, body: Option<Node<'_>>) {
        let Some(body) = body else {
            return;
        };
        let mut counter = DecisionCounter::default();
        counter.visit(&body);
        self.max = self.max.max(1 + counter.decisions);
    }
}

impl<'pr> Visit<'pr> for MethodCollector {
    fn visit_def_node(&mut self, node: &DefNode<'pr>) {
        self.score(node.body());
        visit_def_node(self, node);
    }

    fn visit_call_node(&mut self, node: &CallNode<'pr>) {
        if node.receiver().is_none() && node.name().as_slice() == b"define_method" {
            let named = node.arguments().is_some_and(|a| {
                let mut arguments = a.arguments().iter();
                let first = arguments.next();
                arguments.next().is_none()
                    && first.is_some_and(|f| {
                        f.as_symbol_node().is_some() || f.as_string_node().is_some()
                    })
            });
            if let Some(block) = node
                .block()
                .and_then(|b| b.as_block_node())
                .filter(|_| named)
            {
                self.score(block.body());
            }
        }
        visit_call_node(self, node);
    }
}

#[derive(Default)]
struct DecisionCounter {
    decisions: usize,
    /// Variables already used with `&.` since they were last assigned.
    safely_called: HashSet<Vec<u8>>,
}

impl DecisionCounter {
    fn count_safe_call(&mut self, receiver: Option<Node<'_>>) {
        let variable = receiver.and_then(|r| {
            r.as_local_variable_read_node()
                .map(|v| v.name().as_slice().to_vec())
        });
        if variable.is_none_or(|v| self.safely_called.insert(v)) {
            self.decisions += 1;
        }
    }

    fn assigned(&mut self, name: &[u8]) {
        self.safely_called.remove(name);
    }
}

/// Visitors that count the node and then carry on into it.
macro_rules! count {
    ($($visit:ident: $node:ident),* $(,)?) => {
        $(fn $visit(&mut self, node: &$node<'pr>) {
            self.decisions += 1;
            $visit(self, node);
        })*
    };
}

impl<'pr> Visit<'pr> for DecisionCounter {
    count! {
        visit_if_node: IfNode,
        visit_unless_node: UnlessNode,
        visit_for_node: ForNode,
        visit_when_node: WhenNode,
        visit_and_node: AndNode,
        visit_or_node: OrNode,
        visit_rescue_modifier_node: RescueModifierNode,
        visit_instance_variable_or_write_node: InstanceVariableOrWriteNode,
        visit_instance_variable_and_write_node: InstanceVariableAndWriteNode,
        visit_class_variable_or_write_node: ClassVariableOrWriteNode,
        visit_class_variable_and_write_node: ClassVariableAndWriteNode,
        visit_global_variable_or_write_node: GlobalVariableOrWriteNode,
        visit_global_variable_and_write_node: GlobalVariableAndWriteNode,
        visit_constant_or_write_node: ConstantOrWriteNode,
        visit_constant_and_write_node: ConstantAndWriteNode,
        visit_constant_path_or_write_node: ConstantPathOrWriteNode,
        visit_constant_path_and_write_node: ConstantPathAndWriteNode,
        visit_index_or_write_node: IndexOrWriteNode,
        visit_index_and_write_node: IndexAndWriteNode,
    }

    fn visit_while_node(&mut self, node: &WhileNode<'pr>) {
        self.decisions += usize::from(!node.is_begin_modifier());
        visit_while_node(self, node);
    }

    fn visit_until_node(&mut self, node: &UntilNode<'pr>) {
        self.decisions += usize::from(!node.is_begin_modifier());
        visit_until_node(self, node);
    }

    fn visit_begin_node(&mut self, node: &BeginNode<'pr>) {
        self.decisions += usize::from(node.rescue_clause().is_some());
        visit_begin_node(self, node);
    }

    fn visit_in_node(&mut self, node: &InNode<'pr>) {
        self.decisions += 1;
        // Prism wraps the pattern of `in x if y` in an `if`, but RuboCop
        // doesn't count the guard.
        let pattern = node.pattern();
        if let Some(guard) = pattern.as_if_node() {
            visit_if_node(self, &guard);
        } else if let Some(guard) = pattern.as_unless_node() {
            visit_unless_node(self, &guard);
        } else {
            self.visit(&pattern);
        }
        if let Some(statements) = node.statements() {
            self.visit_statements_node(&statements);
        }
    }

    fn visit_call_node(&mut self, node: &CallNode<'pr>) {
        if node.is_safe_navigation() {
            self.count_safe_call(node.receiver());
        }
        if let Some(block) = node.block() {
            // RuboCop doesn't count blocks that use `_1` or `it`.
            let implicit = block
                .as_block_node()
                .is_some_and(|b| has_implicit_parameters(&b));
            if !implicit && is_iterating(node.name().as_slice()) {
                self.decisions += 1;
            }
        }
        visit_call_node(self, node);
    }

    fn visit_call_or_write_node(&mut self, node: &CallOrWriteNode<'pr>) {
        self.decisions += 1;
        if node.is_safe_navigation() {
            self.count_safe_call(node.receiver());
        }
        visit_call_or_write_node(self, node);
    }

    fn visit_call_and_write_node(&mut self, node: &CallAndWriteNode<'pr>) {
        self.decisions += 1;
        if node.is_safe_navigation() {
            self.count_safe_call(node.receiver());
        }
        visit_call_and_write_node(self, node);
    }

    fn visit_call_operator_write_node(&mut self, node: &CallOperatorWriteNode<'pr>) {
        if node.is_safe_navigation() {
            self.count_safe_call(node.receiver());
        }
        visit_call_operator_write_node(self, node);
    }

    fn visit_local_variable_or_write_node(&mut self, node: &LocalVariableOrWriteNode<'pr>) {
        self.decisions += 1;
        self.assigned(node.name().as_slice());
        visit_local_variable_or_write_node(self, node);
    }

    fn visit_local_variable_and_write_node(&mut self, node: &LocalVariableAndWriteNode<'pr>) {
        self.decisions += 1;
        self.assigned(node.name().as_slice());
        visit_local_variable_and_write_node(self, node);
    }

    fn visit_local_variable_operator_write_node(
        &mut self,
        node: &LocalVariableOperatorWriteNode<'pr>,
    ) {
        self.assigned(node.name().as_slice());
        visit_local_variable_operator_write_node(self, node);
    }

    fn visit_local_variable_write_node(&mut self, node: &LocalVariableWriteNode<'pr>) {
        self.assigned(node.name().as_slice());
        visit_local_variable_write_node(self, node);
    }

    fn visit_local_variable_target_node(&mut self, node: &LocalVariableTargetNode<'pr>) {
        self.assigned(node.name().as_slice());
    }
}

/// RuboCop's `KNOWN_ITERATING_METHODS`.
fn is_iterating(method: &[u8]) -> bool {
    const METHODS: &str = " all? any? chain chunk chunk_while collect collect_concat count cycle \
        detect drop drop_while each each_cons each_entry each_slice each_with_index \
        each_with_object entries filter filter_map find find_all find_index flat_map grep grep_v \
        group_by inject lazy map max max_by min min_by minmax minmax_by none? one? partition \
        reduce reject reverse_each select slice_after slice_before slice_when sort sort_by sum \
        take take_while tally to_h uniq zip with_index with_object bsearch bsearch_index collect! \
        combination d_permutation delete_if each_index keep_if map! permutation product reject! \
        repeat repeated_combination select! sort! each_key each_pair each_value fetch \
        fetch_values has_key? merge merge! transform_keys transform_keys! transform_values \
        transform_values! ";
    std::str::from_utf8(method)
        .is_ok_and(|name| METHODS.split_ascii_whitespace().any(|m| m == name))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(source: &str) -> usize {
        max_complexity(source).complexity
    }

    #[test]
    fn empty_file_has_zero_complexity() {
        let r = max_complexity("");
        assert_eq!(r.complexity, 0);
        assert!(r.parsed_cleanly);
    }

    #[test]
    fn file_without_methods_has_zero_complexity() {
        let src = r#"
            x = 1
            y = x + 2
            puts y
        "#;
        assert_eq!(c(src), 0);
    }

    #[test]
    fn empty_def_contributes_zero() {
        // Ohm P1: `def foo; end` with no body is 0, not 1 — matches
        // the stud-finder Ruby adapter.
        assert_eq!(c("def foo\nend\n"), 0);
        // A file of only empty defs is still 0.
        assert_eq!(c("def a; end\ndef b; end\ndef c; end\n"), 0);
    }

    #[test]
    fn linear_method_has_complexity_one() {
        let src = r#"
            def plain
              x = 1
              y = x + 1
              y
            end
        "#;
        assert_eq!(c(src), 1);
    }

    #[test]
    fn if_adds_one() {
        let src = r#"
            def with_if(x)
              if x > 0
                :positive
              end
            end
        "#;
        assert_eq!(c(src), 2);
    }

    #[test]
    fn if_elsif_adds_two() {
        let src = r#"
            def tri(x)
              if x > 0
                :pos
              elsif x < 0
                :neg
              else
                :zero
              end
            end
        "#;
        assert_eq!(c(src), 3);
    }

    #[test]
    fn ternary_adds_one() {
        let src = r#"
            def t(x)
              x > 0 ? :pos : :neg
            end
        "#;
        assert_eq!(c(src), 2);
    }

    #[test]
    fn unless_and_modifier_forms_add_one() {
        let src = r#"
            def guarded(x)
              return :nope unless x
              x
            end
        "#;
        assert_eq!(c(src), 2);
    }

    #[test]
    fn while_until_for_each_add_one() {
        let src = r#"
            def loops(xs)
              while xs.any?
                xs.shift
              end
              until xs.empty?
                xs.pop
              end
              for x in xs
                puts x
              end
            end
        "#;
        assert_eq!(c(src), 1 + 3);
    }

    #[test]
    fn case_when_each_when_adds_one() {
        let src = r#"
            def label(x)
              case x
              when 1 then :one
              when 2 then :two
              when 3 then :three
              else :other
              end
            end
        "#;
        // 1 base + 3 when clauses (else and case header don't count).
        assert_eq!(c(src), 4);
    }

    #[test]
    fn logical_operators_add_one_each() {
        let src = r#"
            def guard(a, b, c)
              return :bad unless a && b
              return :also_bad if b || c
              a and b or c
            end
        "#;
        // 1 base
        //  + 1 for `unless`
        //  + 1 for `&&`
        //  + 1 for `if` (modifier form)
        //  + 1 for `||`
        //  + 1 for `and`
        //  + 1 for `or`
        assert_eq!(c(src), 7);
    }

    #[test]
    fn rescue_clauses_count_once_per_body() {
        let src = r#"
            def try_it
              begin
                dangerous
              rescue ArgumentError
                :arg
              rescue TypeError
                :typ
              rescue => e
                :fallback
              end
            end
        "#;
        // 1 base + 1 for the begin-with-rescue (regardless of clause count).
        assert_eq!(c(src), 2);
    }

    #[test]
    fn max_across_methods_is_returned() {
        let src = r#"
            def tiny
              1
            end

            def medium(x)
              if x then :a else :b end
            end

            def big(xs)
              xs.each do |x|
                if x > 0
                  puts :pos
                elsif x < 0
                  puts :neg
                end
              end
              return :empty if xs.empty?
            end
        "#;
        // tiny = 1, medium = 2, big = 1 + each + if + elsif + modifier if.
        let got = c(src);
        assert_eq!(got, 5, "expected big method to dominate; got {got}");
    }

    #[test]
    fn parse_error_reported_as_not_clean() {
        // Ohm P2: prism parse errors must be reachable. Syntax
        // nonsense produces a recovery AST but `parsed_cleanly` is
        // false so the caller can warn + exclude the file.
        let src = r#"
            class Foo
              this is: not; valid! ruby !!
            end
        "#;
        let r = max_complexity(src);
        assert!(
            !r.parsed_cleanly,
            "syntax errors must flip parsed_cleanly to false"
        );
    }

    #[test]
    fn parse_error_still_returns_a_complexity_number() {
        // We don't promise correctness on broken source, but we do
        // return a number so the caller can decide (sf-cli warns +
        // excludes; a different consumer might want the fallback).
        let src = "def foo\n  if a then b end\n  broken: !!!\nend\n";
        let r = max_complexity(src);
        // Not asserting the value — just that it's defined and the
        // flag is set.
        let _ = r.complexity;
        assert!(!r.parsed_cleanly);
    }

    #[test]
    fn clean_source_reports_parsed_cleanly_true() {
        let r = max_complexity("def foo; 1; end\n");
        assert!(r.parsed_cleanly);
    }

    #[test]
    fn rubocop_scores() {
        for (body, expected) in [
            ("@a ||= 1; b &&= 2; c[1] ||= 3; d.e ||= 4", 5),
            ("a rescue b", 2),
            ("begin; a; end while b", 1),
            ("a&.b&.c", 3),
            ("x = y; x&.a; x&.b; x = z; x&.c", 3),
            ("xs.map { |x| x }; xs.map(&:to_s); foo { 1 }; foo(&blk)", 3),
            ("xs.map { _1 }", 1),
            ("xs.map { it }", 1),
            ("case a; in Integer if b then 1; in String then 2; end", 3),
        ] {
            assert_eq!(c(&format!("def m\n{body}\nend")), expected, "{body}");
        }
    }

    #[test]
    fn define_method_and_nested_defs_are_scored() {
        assert_eq!(c("define_method(:a) { |x| x ? 1 : 2 }"), 2);
        assert_eq!(c("def self.a\n  def b = (x ? 1 : 2)\nend"), 2);
    }
}
