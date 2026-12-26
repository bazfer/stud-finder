# stud-finder in Rust

A port of stud-finder that scores files like the Ruby version, apart from
the differences below, and runs much faster. Running it takes only `git`:
no Ruby, Node, ESLint or dependency-cruiser.

## Install

The [main README](../README.md#install) has the download for Linux and macOS.
To build it yourself, with Rust 1.85 or later:

```
cargo install --locked --git https://github.com/bazfer/stud-finder sf-cli
```

## Use

```
stud-finder path/to/repo
stud-finder edges app/models/user.rb path/to/repo
stud-finder path/to/repo --output json | stud-finder gate
```

The commands, options and output formats are those in the
[main README](../README.md).

## Differences from the Ruby version

These are deliberate:

- **`rubocop:disable` comments** don't hide a method's complexity. RuboCop
  skips such methods, so the Ruby version scores the file without them.
- **Modern Ruby syntax** is always read. Without a `.ruby-version`, the Ruby
  version assumes Ruby 2.7 and drops files that use newer syntax.
- **JavaScript** is analysed directly, so nothing has to be installed in the
  target project. Path aliases from `tsconfig.json`, bundlers and
  `package.json` `imports` aren't followed. `--js-timeout` is accepted but
  does nothing.
- **JavaScript that doesn't parse** is skipped with a `files_skipped`
  warning. The Ruby version scores it with a complexity of 0.
- **`.mjs` and `.cjs` files** are scanned.
- **`edges`** shows the same scores as the main scan. The Ruby version leaves
  out temporal coupling there.
- **`gate`** treats a file as high-scoring when its own score ranks it as
  trunk or branch in that repo. The Ruby version looks for a score of 0.75 or
  more, which many repos rarely reach. When evidence is missing for the whole
  scan (`--no-newness`, or a shallow clone that can't be completed), every
  trunk and branch file that wasn't escalated is reported, which fails a run with `--enforce`.
- **Folders with fewer than five files, or outside git,** can be scanned, with
  a warning. The Ruby version refuses them.
- **`--coverage` with `--ruby-coverage`** is an error. The Ruby version uses
  whichever comes last.
- **Equal values** are ordered by path in `edges`. The Ruby version leaves
  their order undefined.
- **Errors in options** exit with status 2, not 1.
- **JSON** output is indented.
- **Git history** is kept in the repo's `.git/stud-finder` folder, so later
  scans only read new commits. The folder is safe to delete, and `--no-cache`
  neither reads nor writes it.

## Layout

| Crate | Job |
|---|---|
| `sf-core` | File list and dependency graph |
| `sf-ruby` | Ruby references and complexity, using Prism |
| `sf-js` | JavaScript and TypeScript imports and complexity, using oxc |
| `sf-gitlog` | Reads and caches what each commit changed |
| `sf-history` | Churn and temporal coupling from `git log` |
| `sf-newness` | File age, for the new-file rules and evidence |
| `sf-coverage` | SimpleCov, LCOV and Cobertura reports |
| `sf-score` | Percentiles, score and class |
| `sf-gate` | The `gate` command |
| `sf-cli` | The `stud-finder` binary |

[ATTRIBUTION.md](ATTRIBUTION.md) records what was adapted from
[ripple](https://github.com/saugatkhadka/stud-finder/tree/ripple).

## Test

```
cargo test
cargo clippy --all-targets -- -D warnings
```

## Release

1. Set the version in `Cargo.toml`, run `cargo check` to update `Cargo.lock`,
   and describe the changes in [CHANGELOG.md](CHANGELOG.md).
2. Once that is on `main`, push a tag such as `rust-v0.8.0`.

The tag starts [rust-release.yml](../.github/workflows/rust-release.yml), which
tests and builds each platform and publishes a GitHub release. Tags starting
with `v` publish the Ruby gem instead.
