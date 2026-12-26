# Changelog

Changes to the Rust version of stud-finder. The Ruby gem has
[its own changelog](../CHANGELOG.md).

## Unreleased

- Scans of repos with a long git history are faster, and repeat scans much
  faster. What each commit changed is kept in the repo's `.git/stud-finder`
  folder; `--no-cache` turns that off. Keeping git history between scans is
  Saugat Khadka's idea, from
  [#72](https://github.com/bazfer/stud-finder/pull/72).

## 0.8.1

- A path that doesn't exist, or isn't a folder, is now an error with exit
  status 2. Before, the scan came back empty with exit status 0, so an
  automated check with a mistyped path could pass.
- `gate` now reports low evidence for any file whose own score ranks it as
  trunk or branch. Before, it only looked at scores of 0.75 or more, so it
  missed most risky files in many repos.

## 0.8.0

First release of the Rust version, for Linux and macOS.

- One program that needs only `git`: no Ruby, Node, ESLint or
  dependency-cruiser.
- The same commands, options and output formats as the Ruby gem, and scores
  that match it apart from a few
  [deliberate differences](https://github.com/bazfer/stud-finder/blob/main/rust/README.md#differences-from-the-ruby-version).
- The `edges` command shows what depends on a file, what it depends on, and
  what tends to change with it.
