//! Signals that both language sections share: git history, coverage and
//! the warnings about them.

use std::path::Path;
use std::process::{Command, Output};

use serde_json::Value;

fn git(root: &Path, args: &[&str]) {
    let status = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?}");
}

/// A repo where `a.js` and `b.rb` change together in every commit.
fn repo(commits: usize) -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    git(root, &["init", "-q"]);
    std::fs::write(root.join("quiet.js"), "").unwrap();
    for n in 0..commits {
        std::fs::write(root.join("a.js"), format!("f({n});\n")).unwrap();
        std::fs::write(root.join("b.rb"), format!("puts {n}\n")).unwrap();
        git(root, &["add", "a.js", "b.rb"]);
        git(root, &["commit", "-qm", "change"]);
    }
    tmp
}

fn run(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_stud-finder"))
        .arg(root)
        .args(["--output", "json"])
        .args(args)
        .output()
        .unwrap()
}

fn json(root: &Path, args: &[&str]) -> Value {
    let out = run(root, args);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

fn row<'a>(json: &'a Value, section: &str, path: &str) -> &'a Value {
    let rows = json[section].as_array().unwrap();
    rows.iter().find(|r| r["path"] == path).unwrap()
}

fn warnings(json: &Value) -> Vec<&str> {
    let warnings = json["warnings"].as_array().unwrap();
    warnings
        .iter()
        .map(|w| w["code"].as_str().unwrap())
        .collect()
}

#[test]
fn javascript_has_churn_and_couples_with_ruby() {
    let tmp = repo(5);
    let json = json(tmp.path(), &[]);
    let js = row(&json, "javascript", "a.js");
    assert_eq!(js["churn_commits"], 5);
    assert_eq!(js["max_coupling_partner"], "b.rb");
    assert_eq!(row(&json, "ruby", "b.rb")["max_coupling_partner"], "a.js");
    assert_eq!(row(&json, "javascript", "quiet.js")["churn_commits"], 0);
}

#[test]
fn each_section_has_its_own_coverage() {
    let tmp = repo(1);
    let report = tmp.path().join("lcov.info");
    std::fs::write(&report, "SF:a.js\nLF:4\nLH:3\nend_of_record\n").unwrap();
    let json = json(tmp.path(), &["--js-coverage", report.to_str().unwrap()]);

    assert_eq!(row(&json, "javascript", "a.js")["coverage"], 0.75);
    assert_eq!(row(&json, "ruby", "b.rb")["coverage"], Value::Null);
    let codes = warnings(&json);
    assert!(codes.contains(&"coverage_unavailable"), "{codes:?}");
    assert!(codes.contains(&"coverage_partial"), "{codes:?}");
}

#[test]
fn coverage_that_cannot_be_read_is_an_error() {
    let tmp = repo(1);
    for flag in ["--ruby-coverage", "--js-coverage"] {
        let out = run(tmp.path(), &[flag, "missing.info"]);
        assert!(!out.status.success(), "{flag}");
        assert!(out.stdout.is_empty(), "{flag}");
    }
}

#[test]
fn quiet_repos_are_flagged() {
    let tmp = repo(1);
    std::fs::write(tmp.path().join("quiet2.js"), "").unwrap();
    assert!(warnings(&json(tmp.path(), &[])).contains(&"zero_churn_majority"));
    std::fs::remove_file(tmp.path().join("quiet2.js")).unwrap();
    assert!(!warnings(&json(tmp.path(), &[])).contains(&"zero_churn_majority"));
}

#[test]
fn skipped_files_are_flagged_even_when_a_whole_language_is_skipped() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("fine.rb"), "x = 1").unwrap();
    std::fs::write(tmp.path().join("broken.js"), "function (").unwrap();
    let json = json(tmp.path(), &[]);
    assert_eq!(json["meta"]["files_skipped"], 1);
    assert!(warnings(&json).contains(&"files_skipped"));
}

#[test]
fn verbose_adds_the_details_to_stderr() {
    let tmp = repo(2);
    let root = tmp.path();
    std::fs::write(root.join("broken.rb"), "class (").unwrap();
    std::fs::write(root.join("broken.js"), "function (").unwrap();
    let stderr = |args: &[&str]| {
        let args = [&["--coupling-max-commit-files", "1"], args].concat();
        String::from_utf8(run(root, &args).stderr).unwrap()
    };
    let details = ["broken.rb", "broken.js", "2 bulk commits"];

    let quiet = stderr(&[]);
    assert!(quiet.contains("1 ruby files skipped"), "{quiet}");
    assert!(details.iter().all(|d| !quiet.contains(d)), "{quiet}");
    let verbose = stderr(&["--verbose"]);
    assert!(details.iter().all(|d| verbose.contains(d)), "{verbose}");
}

#[test]
fn identical_values_are_flagged() {
    let tmp = tempfile::tempdir().unwrap();
    for name in ["a.rb", "b.rb"] {
        std::fs::write(tmp.path().join(name), "def m = 1\n").unwrap();
    }
    let json = json(tmp.path(), &[]);
    let codes = warnings(&json);
    assert!(
        codes.contains(&"insufficient_dispersion_complexity"),
        "{codes:?}"
    );
    assert!(
        !codes.contains(&"insufficient_dispersion_fan_in"),
        "{codes:?}"
    );
}

#[test]
fn a_diff_without_scored_files_is_flagged() {
    let tmp = repo(1);
    let root = tmp.path();
    assert!(warnings(&json(root, &["--diff-base", "HEAD"])).contains(&"diff_filter_empty"));
    std::fs::write(root.join("notes.md"), "x").unwrap();
    git(root, &["add", "notes.md"]);
    git(root, &["commit", "-qm", "notes"]);
    let json = json(root, &["--diff-base", "HEAD~1"]);
    assert!(warnings(&json).contains(&"diff_no_scored_files"));
}

#[test]
fn the_reported_repo_is_an_absolute_path() {
    let tmp = repo(1);
    let with_dots = tmp.path().join("x/..");
    std::fs::create_dir(tmp.path().join("x")).unwrap();
    let json = json(&with_dots, &[]);
    assert_eq!(json["meta"]["repo"], tmp.path().to_str().unwrap());
}

#[test]
fn git_variables_and_the_history_cache() {
    let tmp = repo(1);
    let root = tmp.path();
    // One hash with two contents: HEAD is replaced by a commit that adds
    // more lines.
    std::fs::write(root.join("b.rb"), "puts 1\nputs 2\nputs 3\n").unwrap();
    git(root, &["add", "b.rb"]);
    git(root, &["commit", "-q", "--amend", "-m", "longer"]);
    git(root, &["replace", "HEAD@{1}", "HEAD"]);
    git(root, &["reset", "-q", "--soft", "HEAD@{1}"]);

    let churn = |variable: Option<&str>, args: &[&str]| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_stud-finder"));
        command.arg(root).args(["--output", "json"]).args(args);
        if let Some(name) = variable {
            command.env(name, "1");
        }
        let out = command.output().unwrap();
        let json: Value = serde_json::from_slice(&out.stdout).unwrap();
        row(&json, "ruby", "b.rb")["churn_lines"].as_u64().unwrap()
    };
    for variable in [None, Some("GIT_NO_REPLACE_OBJECTS"), None] {
        let expected = if variable.is_some() { 1 } else { 3 };
        assert_eq!(churn(variable, &["--no-cache"]), expected);
        assert_eq!(churn(variable, &[]), expected, "empty or stale cache");
        assert_eq!(churn(variable, &[]), expected, "warm cache");
    }

    // The cache doesn't cover these, so it isn't used.
    let cache = root.join(".git/stud-finder");
    std::fs::remove_dir_all(&cache).unwrap();
    churn(Some("GIT_GRAFT_FILE"), &[]);
    churn(Some("GIT_REPLACE_REF_BASE"), &[]);
    assert!(!cache.exists());
}

#[test]
fn history_cache_holds_no_settings_or_variables() {
    let tmp = repo(1);
    let root = tmp.path();
    git(root, &["config", "core.example", "secret-setting"]);
    let out = Command::new(env!("CARGO_BIN_EXE_stud-finder"))
        .arg(root)
        .env("GIT_EXAMPLE_TOKEN", "secret-variable")
        .output()
        .unwrap();
    assert!(out.status.success());

    let files: Vec<_> = std::fs::read_dir(root.join(".git/stud-finder"))
        .unwrap()
        .map(|entry| std::fs::read(entry.unwrap().path()).unwrap())
        .collect();
    assert_eq!(files.len(), 2);
    for file in files {
        let text = String::from_utf8_lossy(&file);
        assert!(text.contains("a.js"));
        assert!(!text.contains("secret") && !text.contains("GIT_"), "{text}");
    }
}
