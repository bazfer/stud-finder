use super::*;

fn p(s: &str) -> PathBuf {
    PathBuf::from(s)
}

// --- extract_refs ---

#[test]
fn static_import_is_resolved_against_importer() {
    let src = "import { x } from './util';\n";
    let refs = extract_refs(&p("src/app/index.js"), src);
    assert_eq!(
        refs,
        vec![JsRef {
            target: p("src/app/util"),
            folder: false,
        }]
    );
}

#[test]
fn relative_parent_specifier_traverses_up() {
    let src = "import { x } from '../util/x';\n";
    let refs = extract_refs(&p("src/app/index.js"), src);
    assert_eq!(
        refs,
        vec![JsRef {
            target: p("src/util/x"),
            folder: false,
        }]
    );
}

#[test]
fn dynamic_import_is_recognised() {
    let src = "const m = await import('./lazy');\n";
    let refs = extract_refs(&p("src/app/index.ts"), src);
    assert_eq!(
        refs,
        vec![JsRef {
            target: p("src/app/lazy"),
            folder: false,
        }]
    );
}

#[test]
fn require_call_is_recognised() {
    let src = "const m = require('./cjs/mod');\n";
    let refs = extract_refs(&p("lib/entry.js"), src);
    assert_eq!(
        refs,
        vec![JsRef {
            target: p("lib/cjs/mod"),
            folder: false,
        }]
    );
}

#[test]
fn re_export_from_is_recognised() {
    let src = "export { x } from './util';\n";
    let refs = extract_refs(&p("src/app/index.ts"), src);
    assert_eq!(
        refs,
        vec![JsRef {
            target: p("src/app/util"),
            folder: false,
        }]
    );
}

#[test]
fn export_star_from_is_recognised() {
    let src = "export * from './util';\n";
    let refs = extract_refs(&p("src/app/index.ts"), src);
    assert_eq!(
        refs,
        vec![JsRef {
            target: p("src/app/util"),
            folder: false,
        }]
    );
}

#[test]
fn bare_package_specifiers_are_dropped() {
    let src = r#"
        import React from 'react';
        import { Button } from '@mui/material';
        import local from './local';
    "#;
    let refs = extract_refs(&p("src/app/index.jsx"), src);
    assert_eq!(
        refs,
        vec![JsRef {
            target: p("src/app/local"),
            folder: false,
        }],
        "only the relative import should survive"
    );
}

#[test]
fn malformed_source_returns_empty_without_panic() {
    // Deliberately broken TSX. Must not panic.
    let src = "const x = <div><span>; !!!";
    let _ = extract_refs(&p("broken.tsx"), src);
    // No assertion on content — just absence of panic is the contract.
}

#[test]
fn unsupported_extension_returns_empty() {
    let src = "import x from './y';";
    let refs = extract_refs(&p("some.txt"), src);
    assert!(refs.is_empty());
}

// --- max_complexity ---

fn c(source: &str) -> usize {
    max_complexity(source, None).complexity
}

#[test]
fn empty_source_scores_zero() {
    let r = max_complexity("", None);
    assert_eq!(r.complexity, 0);
    assert!(r.parsed_cleanly);
}

#[test]
fn file_without_functions_scores_zero() {
    assert_eq!(c("const x = 1; const y = x + 1;"), 0);
}

#[test]
fn linear_function_has_complexity_one() {
    let src = r#"
        function plain() {
          const x = 1;
          const y = x + 1;
          return y;
        }
    "#;
    assert_eq!(c(src), 1);
}

#[test]
fn if_adds_one() {
    let src = r#"
        function f(x) {
          if (x > 0) return x;
          return 0;
        }
    "#;
    assert_eq!(c(src), 2);
}

#[test]
fn if_else_if_adds_two() {
    let src = r#"
        function f(x) {
          if (x > 0) return 1;
          else if (x < 0) return -1;
          else return 0;
        }
    "#;
    assert_eq!(c(src), 3);
}

#[test]
fn ternary_adds_one() {
    let src = r#"
        function f(x) { return x > 0 ? 1 : -1; }
    "#;
    assert_eq!(c(src), 2);
}

#[test]
fn logical_operators_count_one_each() {
    let src = r#"
        function f(a, b, c) {
          return a && b || c;
        }
    "#;
    // 1 base + 1 (&&) + 1 (||)
    assert_eq!(c(src), 3);
}

#[test]
fn nullish_coalesce_counts_one() {
    let src = r#"
        function f(x) { return x ?? "fallback"; }
    "#;
    assert_eq!(c(src), 2);
}

#[test]
fn for_variants_each_count_one() {
    let src = r#"
        function f(xs) {
          for (let i = 0; i < 10; i++) {}
          for (const x of xs) {}
          for (const k in xs) {}
        }
    "#;
    // 1 base + 3 loops
    assert_eq!(c(src), 4);
}

#[test]
fn while_and_do_while_each_count_one() {
    let src = r#"
        function f() {
          while (true) {}
          do {} while (false);
        }
    "#;
    assert_eq!(c(src), 3);
}

#[test]
fn switch_case_counts_per_case() {
    let src = r#"
        function f(x) {
          switch (x) {
            case 1: return 'a';
            case 2: return 'b';
            case 3: return 'c';
            default: return 'd';
          }
        }
    "#;
    // 1 base + 3 case clauses (default doesn't count).
    assert_eq!(c(src), 4);
}

#[test]
fn catch_counts_one() {
    let src = r#"
        function f() {
          try { return 1; } catch (e) { return 0; }
        }
    "#;
    assert_eq!(c(src), 2);
}

#[test]
fn max_across_functions_dominates() {
    let src = r#"
        function tiny() { return 1; }
        function big(x) {
          if (x > 0) {
            if (x > 10) return 'big';
            return 'small';
          }
          return 'zero';
        }
    "#;
    // tiny = 1, big = 1 + 2 ifs = 3.
    assert_eq!(c(src), 3);
}

#[test]
fn arrow_functions_are_counted() {
    let src = r#"
        const f = (x) => (x > 0 ? 1 : -1);
    "#;
    assert_eq!(c(src), 2);
}

#[test]
fn nested_function_does_not_inflate_outer_complexity() {
    // Inner function has 3 (big) but it counts as its own function,
    // not toward outer. outer has complexity 1.
    let src = r#"
        function outer() {
          function inner(x) {
            if (x > 0 && x < 10) return 1;
            return 0;
          }
          return inner;
        }
    "#;
    // inner: 1 + 1 (if) + 1 (&&) = 3
    // outer: 1
    // max = 3
    assert_eq!(c(src), 3);
}

#[test]
fn parse_error_flips_parsed_cleanly_false() {
    let src = "function f( { ??? !!";
    let r = max_complexity(src, None);
    assert!(!r.parsed_cleanly, "syntax error must flip the flag");
}

#[test]
fn ts_syntax_parses_cleanly() {
    let src = r#"
        function f<T>(x: T, y?: number): T { return x; }
    "#;
    let r = max_complexity(src, None);
    assert!(r.parsed_cleanly, "valid TS should parse: {:?}", r);
    assert_eq!(r.complexity, 1);
}

#[test]
fn jsx_syntax_parses_cleanly() {
    let src = r#"
        const App = () => <div>hi</div>;
    "#;
    let r = max_complexity(src, None);
    assert!(r.parsed_cleanly, "valid JSX should parse: {:?}", r);
}

// --- Ohm PR #81 regressions ---

#[test]
fn import_inside_function_body_is_collected() {
    // Ohm P1: walker was ignoring function bodies. `import('./x')`
    // inside an ordinary function must contribute an edge.
    let src = r#"
        function load() { return import('./x'); }
    "#;
    let refs = extract_refs(&p("src/a.js"), src);
    assert!(
        refs.iter().any(|r| r.target == p("src/x")),
        "expected to find src/x in refs: {refs:?}"
    );
}

#[test]
fn require_inside_arrow_is_collected() {
    let src = r#"
        const load = () => require('./x');
    "#;
    let refs = extract_refs(&p("src/a.js"), src);
    assert!(refs.iter().any(|r| r.target == p("src/x")));
}

#[test]
fn require_chained_member_still_contributes_edge() {
    // Ohm P1 example: `require('./x').foo` — the member expression
    // on top of the require call must not hide it.
    let src = r#"
        const foo = require('./x').foo;
    "#;
    let refs = extract_refs(&p("src/a.js"), src);
    assert!(
        refs.iter().any(|r| r.target == p("src/x")),
        "require().member should still be an edge: {refs:?}"
    );
}

#[test]
fn import_inside_class_method_is_collected() {
    let src = r#"
        export class C {
          async load() { return import('./m'); }
        }
    "#;
    let refs = extract_refs(&p("src/a.ts"), src);
    assert!(refs.iter().any(|r| r.target == p("src/m")));
}

#[test]
fn exported_function_body_is_scored_for_complexity() {
    // Ohm P1: `export function f` was invisible to the collector,
    // so its complexity landed as 0 for the file.
    let src = r#"
        export function f(x) {
          if (x) return 1;
          return 0;
        }
    "#;
    assert_eq!(c(src), 2);
}

#[test]
fn class_method_body_is_scored_for_complexity() {
    let src = r#"
        class C {
          f(x) {
            if (x) return 1;
            return 0;
          }
        }
    "#;
    assert_eq!(c(src), 2);
}

#[test]
fn export_default_function_body_is_scored() {
    let src = r#"
        export default function (x) {
          if (x) return 1;
          return 0;
        }
    "#;
    assert_eq!(c(src), 2);
}

#[test]
fn object_method_body_is_scored() {
    let src = r#"
        const obj = {
          f(x) {
            if (x) return 1;
            return 0;
          },
        };
    "#;
    assert_eq!(c(src), 2);
}

#[test]
fn decision_survives_binary_plus_wrapper() {
    // Ohm P2 example: `return 1 + (a && b)` must count the `&&`.
    let src = r#"
        function f(a, b) { return 1 + (a && b); }
    "#;
    // 1 base + 1 (&&)
    assert_eq!(c(src), 2);
}

#[test]
fn decision_survives_await_wrapper() {
    let src = r#"
        async function f(a, b) { return await (a || b); }
    "#;
    // 1 base + 1 (||)
    assert_eq!(c(src), 2);
}

#[test]
fn for_initializer_decisions_count() {
    let src = r#"
        function f(a, b) {
          for (let i = a && b; i < 10; i++) {}
        }
    "#;
    // 1 base + 1 for + 1 && = 3
    assert_eq!(c(src), 3);
}

#[test]
fn plain_ts_angle_bracket_cast_parses_cleanly() {
    // Ohm body callout: `<Foo>value` is a TS type assertion. Parsed
    // as TSX it reads as a JSX opening tag and errors. With the file
    // suffix `.ts`, max_complexity must pick SourceType::ts().
    let src = r#"
        function f(x) {
          const y = <string>x;
          if (y) return 1;
          return 0;
        }
    "#;
    let r = max_complexity(src, Some(&p("src/app.ts")));
    assert!(
        r.parsed_cleanly,
        "plain TS angle-bracket cast must parse as .ts source: {r:?}"
    );
    assert_eq!(r.complexity, 2, "if adds 1 → complexity 2");
}

#[test]
fn type_only_imports_are_not_dependencies_in_typescript() {
    let src = r#"
        import type { A } from './erased_a';
        import { B } from './erased_b';
        import { c, type C } from './kept_c';
        import D from './kept_d';
        import './kept_e';
        import { f } from './erased_f';
        export type { G } from './erased_g';
        export { H } from './kept_h';
        export { type I, type J } from './erased_i';
        export { type K, l } from './kept_l';
        const x: B = c(<D />);
        type F = typeof f;
    "#;
    let targets: Vec<PathBuf> = extract_refs(&p("app.tsx"), src)
        .into_iter()
        .map(|r| r.target)
        .collect();
    assert_eq!(
        targets,
        ["kept_c", "kept_d", "kept_e", "kept_h", "kept_l"].map(PathBuf::from)
    );
}

#[test]
fn unused_imports_count_in_javascript() {
    assert_eq!(extract_refs(&p("a.js"), "import x from './b';").len(), 1);
}

#[test]
fn eslint_decisions() {
    for (body, expected) in [
        ("a?.b?.(c)?.[d]", 4),
        ("a ||= b; c ??= d; e += f", 3),
        ("const { a = 1, b } = c; ({ d = 2 } = e); [f = 3] = g", 4),
    ] {
        let src = format!("function m() {{ {body} }}");
        assert_eq!(max_complexity(&src, None).complexity, expected, "{body}");
    }
    assert_eq!(max_complexity("function m(a = 1) {}", None).complexity, 2);
    assert_eq!(
        max_complexity("class A { x = b ? 1 : 2 }", None).complexity,
        2
    );
    assert_eq!(
        max_complexity("class A { static { if (b) c() } }", None).complexity,
        2
    );
}

#[test]
fn folder_specifiers_are_marked() {
    for (specifier, target, folder) in [
        ("./", "a/b", true),
        ("..", "a", true),
        ("../c/", "a/c", true),
        ("../c", "a/c", false),
    ] {
        let refs = extract_refs(&p("a/b/x.js"), &format!("require('{specifier}')"));
        assert_eq!(
            refs,
            [JsRef {
                target: p(target),
                folder
            }],
            "{specifier}"
        );
    }
}

#[test]
fn scripts_may_return_at_the_top_level() {
    assert!(max_complexity("if (a) return; b()", Some(&p("bin/x.js"))).parsed_cleanly);
}
