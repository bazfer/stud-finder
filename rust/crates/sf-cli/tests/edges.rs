//! `stud-finder edges FILE [PATH]`.

use std::path::Path;
use std::process::{Command, Output};

fn edges(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_stud-finder"))
        .arg("edges")
        .args(args)
        .current_dir(root)
        .output()
        .unwrap()
}

fn repo() -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let models = tmp.path().join("app/models");
    std::fs::create_dir_all(&models).unwrap();
    for (name, source) in [
        ("user", "class User; has_many :posts; end"),
        ("post", "class Post; belongs_to :user; has_many :tags; end"),
        ("tag", "class Tag; end"),
    ] {
        std::fs::write(models.join(format!("{name}.rb")), source).unwrap();
    }
    tmp
}

#[test]
fn lists_both_directions() {
    let tmp = repo();
    let out = edges(tmp.path(), &["app/models/post.rb"]);
    assert!(out.status.success());
    let stdout = String::from_utf8(out.stdout).unwrap();
    let (before, after) = stdout.split_once("── Dependencies (2 files)").unwrap();
    let dependents = before.split_once("── Dependents (1 files)").unwrap().1;
    assert!(dependents.contains("user.rb") && !dependents.contains("tag.rb"));
    let dependencies = after.split_once("── Temporal Coupling").unwrap().0;
    assert!(dependencies.contains("user.rb") && dependencies.contains("tag.rb"));
    assert!(stdout.contains("(none above threshold)"));
}

#[test]
fn takes_a_path_and_scan_options() {
    let tmp = repo();
    let root = tmp.path().to_str().unwrap();
    let out = edges(
        Path::new("/"),
        &["--no-rails-inference", "app/models/tag.rb", root],
    );
    assert!(out.status.success());
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(stdout.contains("Dependents (0 files)"), "{stdout}");
}

#[test]
fn an_unknown_file_is_an_error() {
    let out = edges(repo().path(), &["app/models/nope.rb"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("'app/models/nope.rb' was not found"));
    assert!(!edges(repo().path(), &[]).status.success());
}

#[test]
fn invalid_option_combinations_are_errors_here_too() {
    let tmp = repo();
    for options in [
        ["--only=a.rb", "--diff-base=HEAD"],
        ["--coverage=a.xml", "--ruby-coverage=b.xml"],
        ["--branch-threshold=90", "--trunk-threshold=80"],
    ] {
        let args = [&["app/models/tag.rb"], &options[..]].concat();
        assert_eq!(
            edges(tmp.path(), &args).status.code(),
            Some(2),
            "{options:?}"
        );
    }
}
