//! Reads what each commit changed, as `git log` prints it.
//!
//! Working out a commit's changes is slow, but the answer stays the same,
//! so it is kept in a cache inside the repo's git folder. Each run asks git
//! which commits to look at, which is quick, and then only for the changes
//! of commits it hasn't seen. Those are split over several git processes.
//!
//! Keeping git history between scans comes from Saugat Khadka's work on
//! the Ruby version (bazfer/stud-finder#72). No code was taken from it.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

const MAX_PROCESSES: usize = 8;
/// Below this, another git process costs more than it saves.
const MIN_COMMITS_PER_PROCESS: usize = 50;

/// With these set, what git prints depends on files or refs the cache key
/// doesn't cover.
const VARIABLES_WITHOUT_CACHE: &[&str] = &[
    "GIT_ATTR_SOURCE",
    "GIT_GRAFT_FILE",
    "GIT_REPLACE_REF_BASE",
    "GIT_SHALLOW_FILE",
];

/// Starts each commit, in git's output and in the cache. Git quotes control
/// characters in paths, so it can't appear anywhere else.
const RECORD: u8 = 0x1e;
const CACHE_HEADER: &str = "stud-finder history 1";

#[derive(Debug)]
pub enum Error {
    GitNotFound,
    /// What git printed on stderr, or why it couldn't be run.
    Failed(String),
}

impl From<std::io::Error> for Error {
    fn from(err: std::io::Error) -> Self {
        if err.kind() == std::io::ErrorKind::NotFound {
            Error::GitNotFound
        } else {
            Error::Failed(err.to_string())
        }
    }
}

pub struct Commit {
    pub hash: String,
    /// Committer time, in seconds since the Unix epoch.
    pub time: u64,
    /// The commit's lines of `git log` output, without the header.
    pub changes: Vec<u8>,
}

pub struct Query<'a> {
    /// Extra options choosing the commits, such as `--since`.
    pub commits: &'a [&'a str],
    /// Options choosing how changes are printed, such as `--numstat`.
    pub changes: &'a [&'a str],
    pub use_cache: bool,
}

/// The commits reachable from HEAD in `git log` order, without merges.
pub fn read(repo: &Path, query: &Query) -> Result<Vec<Commit>, Error> {
    let mut args = vec!["log", "--no-merges", "--format=%H %ct"];
    args.extend(query.commits);
    let listed = git(repo, &args)?;
    let listed = String::from_utf8_lossy(&listed);
    let commits: Vec<(&str, u64)> = listed
        .lines()
        .filter_map(|line| {
            let (hash, time) = line.split_once(' ')?;
            Some((hash, time.parse().ok()?))
        })
        .collect();

    let cache = query
        .use_cache
        .then(|| Cache::locate(repo, query))
        .flatten();
    let mut known = cache.as_ref().map(Cache::load).unwrap_or_default();
    let missing: Vec<&str> = commits
        .iter()
        .map(|(hash, _)| *hash)
        .filter(|hash| !known.contains_key(*hash))
        .collect();
    if !missing.is_empty() {
        let mut found = read_changes(repo, query.changes, &missing)?;
        for hash in missing {
            // Git prints nothing for a commit without matching changes.
            let changes = found.remove(hash).unwrap_or_default();
            known.insert(hash.to_string(), changes);
        }
        if let Some(cache) = &cache {
            // The scan is just as correct without a cache, for example
            // when the repo is read-only.
            let _ = cache.save(&known);
        }
    }

    Ok(commits
        .into_iter()
        .map(|(hash, time)| Commit {
            hash: hash.to_string(),
            time,
            changes: known.remove(hash).unwrap_or_default(),
        })
        .collect())
}

fn git<S: AsRef<OsStr>>(repo: &Path, args: &[S]) -> Result<Vec<u8>, Error> {
    let output = command(repo).args(args).stdin(Stdio::null()).output()?;
    stdout_of(output)
}

fn command(repo: &Path) -> Command {
    let mut command = Command::new("git");
    command
        .arg("-C")
        .arg(repo)
        .args(["-c", "core.quotepath=off"]);
    command
}

fn stdout_of(output: Output) -> Result<Vec<u8>, Error> {
    if output.status.success() {
        Ok(output.stdout)
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        Err(Error::Failed(stderr.trim().to_string()))
    }
}

fn read_changes(
    repo: &Path,
    options: &[&str],
    hashes: &[&str],
) -> Result<HashMap<String, Vec<u8>>, Error> {
    let cores = std::thread::available_parallelism().map_or(1, usize::from);
    let processes = hashes
        .len()
        .div_ceil(MIN_COMMITS_PER_PROCESS)
        .min(cores)
        .min(MAX_PROCESSES);
    // Dealt out in turn, because neighbouring commits are often alike in size.
    let mut shares = vec![String::new(); processes];
    for (i, hash) in hashes.iter().enumerate() {
        let share = &mut shares[i % processes];
        share.push_str(hash);
        share.push('\n');
    }

    let outputs: Vec<Result<Vec<u8>, Error>> = std::thread::scope(|scope| {
        let running: Vec<_> = shares
            .iter()
            .map(|share| scope.spawn(move || show(repo, options, share)))
            .collect();
        running
            .into_iter()
            .map(|thread| thread.join().expect("reading git output panicked"))
            .collect()
    });
    let mut changes = HashMap::with_capacity(hashes.len());
    for output in outputs {
        changes.extend(records(&output?));
    }
    Ok(changes)
}

fn show(repo: &Path, options: &[&str], hashes: &str) -> Result<Vec<u8>, Error> {
    let mut child = command(repo)
        .args(["log", "--no-walk=unsorted", "--stdin", "--format=%x1e%H"])
        .args(options)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    // Git reads the whole list before printing, so this can't deadlock. If
    // git stops early, its own message says more than the broken pipe does.
    let mut stdin = child.stdin.take().expect("stdin is piped");
    let written = stdin.write_all(hashes.as_bytes());
    drop(stdin);
    let output = stdout_of(child.wait_with_output()?)?;
    written?;
    Ok(output)
}

fn records(output: &[u8]) -> impl Iterator<Item = (String, Vec<u8>)> + '_ {
    output.split(|&b| b == RECORD).skip(1).map(|record| {
        let end = record.iter().position(|&b| b == b'\n');
        let (hash, changes) = record.split_at(end.unwrap_or(record.len()));
        (
            String::from_utf8_lossy(hash).into_owned(),
            trim_newlines(changes).to_vec(),
        )
    })
}

/// Only newlines: a path can end in a space.
fn trim_newlines(mut text: &[u8]) -> &[u8] {
    while let [b'\n', rest @ ..] | [rest @ .., b'\n'] = text {
        text = rest;
    }
    text
}

struct Cache {
    path: PathBuf,
    /// Everything besides the commit itself that affects the output. A cache
    /// with another key is ignored and replaced. Only a hash, because
    /// settings and environment variables can hold credentials.
    key: [u8; 8],
}

impl Cache {
    fn locate(repo: &Path, query: &Query) -> Option<Self> {
        let output = git(repo, &["rev-parse", "--git-common-dir", "--show-prefix"]).ok()?;
        let output = String::from_utf8(output).ok()?;
        let mut lines = output.lines();
        let git_dir = repo.join(lines.next()?);
        let prefix = lines.next().unwrap_or("");

        let mut name = DefaultHasher::new();
        (query.changes, prefix).hash(&mut name);
        Some(Self {
            path: git_dir
                .join("stud-finder")
                .join(format!("history-{:016x}", name.finish())),
            key: checksum(&cache_key(repo, &git_dir, query, prefix)?),
        })
    }

    fn load(&self) -> HashMap<String, Vec<u8>> {
        self.try_load().unwrap_or_default()
    }

    fn try_load(&self) -> Option<HashMap<String, Vec<u8>>> {
        let content = std::fs::read(&self.path).ok()?;
        let content = content.strip_prefix(self.start().as_slice())?;
        let (expected, stored) = content.split_first_chunk()?;
        (*expected == checksum(stored)).then(|| records(stored).collect())
    }

    fn save(&self, changes: &HashMap<String, Vec<u8>>) -> std::io::Result<()> {
        let mut stored = Vec::new();
        for (hash, changes) in changes {
            stored.push(RECORD);
            stored.extend(hash.as_bytes());
            stored.push(b'\n');
            stored.extend(changes);
        }
        let mut content = self.start();
        content.extend(checksum(&stored));
        content.extend(stored);

        if let Some(folder) = self.path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        // Renamed into place, so a scan running alongside never reads half
        // a file.
        let partial = self
            .path
            .with_extension(format!("{}.tmp", std::process::id()));
        std::fs::write(&partial, content)
            .and_then(|()| std::fs::rename(&partial, &self.path))
            .inspect_err(|_| {
                let _ = std::fs::remove_file(&partial);
            })
    }

    fn start(&self) -> Vec<u8> {
        let mut start = format!("{CACHE_HEADER}\n").into_bytes();
        start.extend(self.key);
        start
    }
}

/// A Rust release that hashes differently only means reading the history
/// again.
fn checksum(content: &[u8]) -> [u8; 8] {
    let mut hasher = DefaultHasher::new();
    hasher.write(content);
    hasher.finish().to_be_bytes()
}

/// `None` when a cache can't be trusted to match what git would print.
fn cache_key(repo: &Path, git_dir: &Path, query: &Query, prefix: &str) -> Option<Vec<u8>> {
    let is_set = |name: &&str| std::env::var_os(name).is_some();
    if VARIABLES_WITHOUT_CACHE.iter().any(is_set) {
        return None;
    }
    let mut key = Vec::new();
    let mut add = |part: &[u8]| {
        key.extend(format!("{}:", part.len()).bytes());
        key.extend(part);
    };
    add(query.changes.join(" ").as_bytes());
    add(prefix.as_bytes());
    add(&git(repo, &["version"]).ok()?);
    // Fails when nothing matches.
    let settings = r"^(attr|diff|log|core|merge|submodule)\.";
    let settings = git(repo, &["config", "-z", "--get-regexp", settings]).unwrap_or_default();
    if settings
        .split(|&b| b == 0)
        .any(|s| s.starts_with(b"attr.tree\n"))
    {
        // Attributes come from a commit instead of the files read below.
        return None;
    }
    add(&settings);
    // Many of these override settings, and some turn off replaced commits.
    let mut variables: Vec<_> = std::env::vars_os()
        .filter(|(name, _)| name.as_encoded_bytes().starts_with(b"GIT_"))
        .collect();
    variables.sort();
    for (name, value) in variables {
        add(name.as_encoded_bytes());
        add(value.as_encoded_bytes());
    }

    // These change what a commit's parents are.
    add(&git(repo, &["for-each-ref", "refs/replace"]).ok()?);
    for file in ["shallow", "info/grafts"] {
        add(&std::fs::read(git_dir.join(file)).unwrap_or_default());
    }

    // These decide which files count as binary.
    let mut attributes = vec![git_dir.join("info/attributes")];
    let global = ["config", "--type=path", "--get", "core.attributesFile"];
    match git(repo, &global) {
        Ok(path) => attributes.push(String::from_utf8_lossy(&path).trim_end().into()),
        Err(_) => attributes.extend(default_attributes_file()),
    }
    let root = git(repo, &["rev-parse", "--show-toplevel"]).ok()?;
    let root = PathBuf::from(String::from_utf8_lossy(&root).trim_end());
    let pattern = ":(top,glob)**/.gitattributes";
    let tracked = git(repo, &["ls-files", "-z", "--full-name", "--", pattern]).ok()?;
    attributes.extend(
        String::from_utf8_lossy(&tracked)
            .split_terminator('\0')
            .map(|path| root.join(path)),
    );
    for file in attributes {
        add(file.as_os_str().as_encoded_bytes());
        add(&std::fs::read(&file).unwrap_or_default());
    }
    Some(key)
}

fn default_attributes_file() -> Option<PathBuf> {
    let config = match std::env::var_os("XDG_CONFIG_HOME") {
        Some(folder) if !folder.is_empty() => PathBuf::from(folder),
        _ => PathBuf::from(std::env::var_os("HOME")?).join(".config"),
    };
    Some(config.join("git/attributes"))
}
