use std::path::{Path, PathBuf};
use std::process::Command;

use sf_gitlog::{Commit, Query, read};

const LINES: &[&str] = &["--numstat", "--find-renames", "--relative"];
const NAMES: &[&str] = &["--name-status", "--find-renames"];

struct Repo(tempfile::TempDir);

impl Repo {
    fn new() -> Self {
        let repo = Self(tempfile::tempdir().unwrap());
        repo.git(&["init", "-q"]);
        repo
    }

    fn path(&self) -> &Path {
        self.0.path()
    }

    fn git(&self, args: &[&str]) -> String {
        let out = Command::new("git")
            .arg("-C")
            .arg(self.path())
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
        String::from_utf8(out.stdout).unwrap()
    }

    fn commit(&self, file: &str, content: &str) {
        let path = self.path().join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
        self.git(&["add", "-A"]);
        self.git(&["commit", "-qm", file]);
    }

    fn cache_files(&self) -> Vec<PathBuf> {
        match std::fs::read_dir(self.path().join(".git/stud-finder")) {
            Ok(entries) => entries.map(|e| e.unwrap().path()).collect(),
            Err(_) => Vec::new(),
        }
    }
}

fn read_text(path: &Path, changes: &[&str], use_cache: bool) -> Vec<String> {
    let query = Query {
        commits: &[],
        changes,
        use_cache,
    };
    let text = |c: Commit| {
        let changes = String::from_utf8(c.changes).unwrap();
        format!("{} {} {changes}", c.hash, c.time)
    };
    read(path, &query).unwrap().into_iter().map(text).collect()
}

/// Reads with the cache and checks the result against a read without it.
fn cached(path: &Path, changes: &[&str]) -> Vec<String> {
    let result = read_text(path, changes, true);
    assert_eq!(result, read_text(path, changes, false));
    result
}

#[test]
fn matches_a_plain_git_log() {
    let repo = Repo::new();
    // Enough commits for several git processes.
    for i in 0..120 {
        repo.commit(&format!("f{}.rb", i % 7), &format!("x = {i}\n"));
    }
    repo.git(&["mv", "f1.rb", "renamed é.rb"]);
    repo.git(&["commit", "-qm", "rename"]);
    repo.git(&["commit", "-qm", "empty", "--allow-empty"]);

    for changes in [LINES, NAMES] {
        let mut args = vec!["-c", "core.quotepath=off", "log", "--format=%x1e%H %ct"];
        args.extend(changes);
        let expected: Vec<String> = repo
            .git(&args)
            .split('\x1e')
            .skip(1)
            .map(|record| {
                let (header, changes) = record.split_once('\n').unwrap();
                format!("{header} {}", changes.trim_matches('\n'))
            })
            .collect();
        assert_eq!(expected.len(), 122);
        assert_eq!(cached(repo.path(), changes), expected);
        // Now from the cache alone.
        assert_eq!(cached(repo.path(), changes), expected);
    }
}

#[test]
fn stored_commits_are_not_read_again() {
    let repo = Repo::new();
    repo.commit("a.rb", "1\n");
    cached(repo.path(), LINES);
    repo.commit("b.rb", "2\n");

    // Without the content of a.rb, git can't work out the first commit.
    let blob = repo.git(&["rev-parse", "HEAD:a.rb"]);
    let (folder, name) = blob.trim().split_at(2);
    std::fs::remove_file(repo.path().join(".git/objects").join(folder).join(name)).unwrap();
    let query = Query {
        commits: &[],
        changes: LINES,
        use_cache: false,
    };
    assert!(read(repo.path(), &query).is_err());

    let result = read_text(repo.path(), LINES, true);
    assert_eq!(result.len(), 2);
    assert!(result[0].ends_with("b.rb"), "{result:?}");
    assert!(result[1].ends_with("a.rb"), "{result:?}");
}

#[test]
fn replaced_commits_are_read_again() {
    let repo = Repo::new();
    repo.commit("a.rb", "1\n");
    repo.commit("b.rb", "1\n");
    let original = cached(repo.path(), LINES);

    // Same commit hash, other changes.
    repo.commit("b.rb", "1\n2\n3\n");
    repo.git(&["replace", "HEAD~1", "HEAD"]);
    repo.git(&["reset", "-q", "--hard", "HEAD~1"]);
    let replaced = cached(repo.path(), LINES);
    assert_ne!(replaced, original);

    repo.git(&["config", "core.useReplaceRefs", "false"]);
    assert_eq!(cached(repo.path(), LINES), original);
}

#[test]
fn follows_rewritten_history_and_other_branches() {
    let repo = Repo::new();
    repo.commit("a.rb", "1\n");
    repo.commit("b.rb", "1\n");
    cached(repo.path(), LINES);

    repo.git(&["reset", "-q", "--hard", "HEAD~1"]);
    assert_eq!(cached(repo.path(), LINES).len(), 1);
    repo.commit("c.rb", "1\n");
    let result = cached(repo.path(), LINES);
    assert!(result[0].ends_with("c.rb"), "{result:?}");
}

#[test]
fn settings_that_change_the_output_replace_the_cache() {
    let repo = Repo::new();
    repo.commit("a.rb", &"line\n".repeat(20));
    repo.git(&["mv", "a.rb", "b.rb"]);
    repo.git(&["commit", "-qm", "rename"]);
    repo.commit("c.dat", "1\n");
    assert!(cached(repo.path(), LINES)[0].ends_with("1\t0\tc.dat"));

    // An attribute that isn't committed yet.
    std::fs::write(repo.path().join(".git/info/attributes"), "*.dat binary\n").unwrap();
    assert!(cached(repo.path(), LINES)[0].ends_with("-\t-\tc.dat"));
    std::fs::remove_file(repo.path().join(".git/info/attributes")).unwrap();

    // A committed one.
    repo.commit("sub/.gitattributes", "*.dat binary\n");
    repo.commit("sub/d.dat", "1\n");
    assert!(cached(repo.path(), LINES)[0].ends_with("-\t-\tsub/d.dat"));
    std::fs::write(repo.path().join("sub/.gitattributes"), "").unwrap();
    assert!(cached(repo.path(), LINES)[0].ends_with("1\t0\tsub/d.dat"));

    repo.git(&["config", "diff.renames", "false"]);
    cached(repo.path(), LINES);
}

#[test]
fn a_shallow_clone_is_read_again_once_complete() {
    let origin = Repo::new();
    origin.commit("a.rb", "1\n");
    origin.commit("b.rb", "1\n");
    let folder = tempfile::tempdir().unwrap();
    let clone = folder.path().join("clone");
    let url = format!("file://{}", origin.path().display());
    origin.git(&["clone", "-q", "--depth=1", &url, clone.to_str().unwrap()]);

    // The oldest commit of a shallow clone seems to add every file.
    let shallow = cached(&clone, NAMES);
    assert_eq!(shallow.len(), 1);
    assert!(shallow[0].contains("a.rb"), "{shallow:?}");

    origin.git(&["-C", clone.to_str().unwrap(), "fetch", "-q", "--unshallow"]);
    let full = cached(&clone, NAMES);
    assert_eq!(full.len(), 2);
    assert!(!full[0].contains("a.rb"), "{full:?}");
}

#[test]
fn folders_of_one_repo_do_not_share_relative_paths() {
    let repo = Repo::new();
    repo.commit("app/a.rb", "1\n");
    repo.commit("lib/b.rb", "1\n");
    for _ in 0..2 {
        assert!(cached(&repo.path().join("app"), LINES)[1].ends_with("\ta.rb"));
        assert!(cached(&repo.path().join("lib"), LINES)[0].ends_with("\tb.rb"));
    }
}

#[test]
fn damaged_or_unwritable_caches_are_harmless() {
    let repo = Repo::new();
    repo.commit("a.rb", "1\n");
    cached(repo.path(), LINES);
    let file = &repo.cache_files()[0];
    let content = std::fs::read(file).unwrap();
    let mut other_path = content.clone();
    let at = content.windows(4).position(|w| w == b"a.rb").unwrap();
    other_path[at] = b'z';
    let cut = &content[..content.len() - 6];
    for damaged in [&b""[..], b"nonsense", cut, &other_path] {
        std::fs::write(file, damaged).unwrap();
        cached(repo.path(), LINES);
        assert_eq!(std::fs::read(file).unwrap(), content, "not rewritten");
    }

    let folder = repo.path().join(".git/stud-finder");
    std::fs::remove_dir_all(&folder).unwrap();
    std::fs::write(&folder, "in the way").unwrap();
    assert_eq!(cached(repo.path(), LINES).len(), 1);
}

#[test]
fn no_cache_writes_nothing() {
    let repo = Repo::new();
    repo.commit("a.rb", "1\n");
    read_text(repo.path(), LINES, false);
    assert!(repo.cache_files().is_empty());
}
