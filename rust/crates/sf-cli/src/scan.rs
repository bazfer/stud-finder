//! Analyses a repository: one scored section for Ruby and one for
//! JavaScript/TypeScript. The languages are ranked separately but share the
//! git history, so coupling between a Ruby file and a script still counts.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use sf_core::DependencyGraph;
use sf_history::{HistoryReport, HistoryWarning};
use sf_newness::{NewnessReport, NewnessWarning};
use sf_score::{CouplingSignal, EffectiveWeights, RawWeights, ScoredFile, Scorer, Signals};

use crate::output::WarningPayload;
use crate::{Cli, CollectResult};

pub struct Section {
    /// Sorted and ranked.
    pub rows: Vec<ScoredFile>,
    pub skipped: usize,
    pub coverage_available: bool,
    pub weights: EffectiveWeights,
    pub graph: DependencyGraph,
}

pub struct Scan {
    pub ruby: Section,
    pub js: Section,
    /// Files that often change together, strongest partner first.
    pub partners: HashMap<PathBuf, Vec<sf_history::Partner>>,
    pub warnings: Vec<WarningPayload>,
}

impl Scan {
    /// The weights to report: Ruby's, unless there are no Ruby files.
    pub fn weights(&self) -> &EffectiveWeights {
        if self.ruby.rows.is_empty() && !self.js.rows.is_empty() {
            &self.js.weights
        } else {
            &self.ruby.weights
        }
    }
}

/// What the static analysis of one language produced.
struct Source {
    language: &'static str,
    graph: DependencyGraph,
    complexity: HashMap<PathBuf, usize>,
    skipped: usize,
    coverage: Option<sf_coverage::CoverageReport>,
}

impl Source {
    fn new(
        language: &'static str,
        (graph, complexity, skipped): (DependencyGraph, HashMap<PathBuf, usize>, usize),
        coverage_path: Option<&Path>,
        root: &Path,
    ) -> Result<Self, String> {
        let coverage = coverage_path
            .map(|path| {
                let files: Vec<&Path> = graph.files().collect();
                sf_coverage::load(path, root, &files).map_err(|err| {
                    format!("Error: can't load coverage from {}: {err}", path.display())
                })
            })
            .transpose()?;
        Ok(Self {
            language,
            graph,
            complexity,
            skipped,
            coverage,
        })
    }
}

/// Everything the two sections share.
struct Shared<'a> {
    cli: &'a Cli,
    root: &'a Path,
    history: HistoryReport,
    newness: NewnessReport,
    weights: RawWeights,
    custom_weights: bool,
}

pub fn scan(
    cli: &Cli,
    root: &Path,
    collected: &CollectResult,
    ruby_coverage: Option<&Path>,
) -> Result<Scan, String> {
    let ruby = Source::new(
        "ruby",
        crate::build_signals(root, &collected.files, !cli.no_rails_inference, cli.verbose),
        ruby_coverage,
        root,
    )?;
    let js = Source::new(
        "javascript",
        crate::build_js_signals(root, &collected.files, cli.verbose),
        cli.js_coverage.as_deref(),
        root,
    )?;

    let (weights, custom_weights) = crate::apply_weight_overrides_in_argv_order()?;
    if cli.weights.is_some() {
        // Whether the weights that apply add up to something depends on the
        // section, so `score` checks that part.
        weights.validate_full_override(ruby.coverage.is_some() || js.coverage.is_some(), true)?;
    }

    let mut general_warnings = Vec::new();
    let all_files: Vec<&Path> = collected.files.iter().map(|f| f.path.as_path()).collect();
    let shared = Shared {
        cli,
        root,
        history: read_history(cli, root, &all_files, &mut general_warnings),
        newness: read_newness(cli, root, &all_files, &mut general_warnings),
        weights,
        custom_weights,
    };

    let mut warnings = Vec::new();
    let ruby = shared.score(ruby, &mut warnings)?;
    let js = shared.score(js, &mut warnings)?;
    warnings.extend(general_warnings);
    let mut seen = std::collections::HashSet::new();
    warnings.retain(|w| seen.insert(w.code.clone()));
    Ok(Scan {
        ruby,
        js,
        partners: shared.history.partners,
        warnings,
    })
}

impl Shared<'_> {
    fn score(&self, source: Source, warnings: &mut Vec<WarningPayload>) -> Result<Section, String> {
        // Before anything else: every file of the language may be skipped.
        if source.skipped > 0 {
            if !self.cli.verbose {
                eprintln!(
                    "stud-finder: {} {} files skipped; run with --verbose to list them",
                    source.skipped, source.language
                );
            }
            warnings.push(WarningPayload {
                code: "files_skipped".into(),
                message: "one or more files were skipped during analysis".into(),
            });
        }
        let files: Vec<PathBuf> = source.graph.files().map(Path::to_path_buf).collect();
        let file_refs: Vec<&Path> = files.iter().map(PathBuf::as_path).collect();

        let coupling: HashMap<PathBuf, CouplingSignal> = files
            .iter()
            .filter_map(|file| {
                let strongest = self.history.coupling.get(file)?;
                let signal = CouplingSignal {
                    partner: strongest.partner.clone(),
                    ratio: strongest.ratio,
                    co_changes: strongest.co_changes,
                    partners: strongest.partners,
                };
                Some((file.clone(), signal))
            })
            .collect();
        let has_coupling = !coupling.is_empty();
        let has_coverage = source.coverage.is_some();
        let weights = sf_score::effective_weights_from(&self.weights, has_coupling, has_coverage);
        if files.is_empty() {
            return Ok(Section {
                rows: Vec::new(),
                skipped: source.skipped,
                coverage_available: has_coverage,
                weights,
                graph: source.graph,
            });
        }

        let mut scorer = Scorer::with_floors(
            self.cli.trunk_threshold as f64 / 100.0,
            self.cli.branch_threshold as f64 / 100.0,
            sf_score::FAN_IN_FLOOR,
            sf_score::COMPLEXITY_FLOOR,
        );
        if self.custom_weights {
            self.weights
                .validate_active_total(has_coverage, has_coupling)?;
            scorer = scorer.with_weights(self.weights);
        }

        let churn_commits = select(&self.history.churn_commits, &files);
        let quiet_files = churn_commits.values().filter(|&&n| n == 0).count();
        let covered = source.coverage.as_ref().map(|c| c.coverage_pct.clone());
        let mut rows = scorer.score_with_signals(Signals {
            graph: &source.graph,
            complexity: source.complexity,
            churn_commits,
            churn_lines: select(&self.history.churn_lines, &files),
            coupling,
            coverage: covered.clone(),
            loc: crate::count_loc(self.root, &file_refs),
        });

        let mut warn = |code: &str, message: &str| {
            warnings.push(WarningPayload {
                code: code.into(),
                message: message.into(),
            });
        };
        match &source.coverage {
            None => warn(
                "coverage_unavailable",
                "coverage data was not provided; coverage and interaction signals are unavailable",
            ),
            Some(report) if !report.missing_files.is_empty() => {
                eprintln!(
                    "stud-finder: {} {} files had no coverage entry",
                    report.missing_files.len(),
                    source.language
                );
                warn(
                    "coverage_partial",
                    "coverage data did not include every scored file; missing files use uncovered risk",
                );
            }
            Some(_) => {}
        }
        if quiet_files * 2 > files.len() {
            eprintln!(
                "Warning: {:.0}% of {} files have zero churn in the last {} days. Churn signal is \
                 weak. Consider --churn-days to widen the window.",
                quiet_files as f64 * 100.0 / files.len() as f64,
                source.language,
                self.cli.churn_days
            );
            warn(
                "zero_churn_majority",
                "most files have zero churn in the selected window; churn may be less informative",
            );
        }
        // Each section is ranked on its own, so each needs enough files.
        if files.len() < self.cli.min_files {
            eprintln!(
                "Warning: only {} {} files found. Percentile ranks are unreliable at this scale. \
                 Results are advisory only.",
                files.len(),
                source.language
            );
            warn(
                "small_repo",
                "repo has fewer files than --min-files; results may be noisy",
            );
        }
        for signal in sf_score::insufficient_dispersion(&rows, has_coverage, has_coupling) {
            warn(
                &format!("insufficient_dispersion_{signal}"),
                &format!(
                    "every file has the same non-zero raw {signal} value, so its \
                     percentile-ranked contribution collapsed to 0.0"
                ),
            );
        }

        sf_score::apply_newness(&mut rows, &self.newness.metadata, &source.graph, |path| {
            covered.as_ref().is_some_and(|c| c.contains_key(path))
        });
        crate::sort_rows(&mut rows);
        // Ranks are set before any filter, so filtered output keeps them.
        for (index, row) in rows.iter_mut().enumerate() {
            row.rank = index + 1;
        }
        Ok(Section {
            rows,
            skipped: source.skipped,
            coverage_available: has_coverage,
            weights,
            graph: source.graph,
        })
    }
}

/// The entries of `counts` for `files`. Empty when git history couldn't be
/// read, which the scorer treats as churn being unavailable.
fn select(counts: &HashMap<PathBuf, usize>, files: &[PathBuf]) -> HashMap<PathBuf, usize> {
    files
        .iter()
        .filter_map(|file| Some((file.clone(), *counts.get(file)?)))
        .collect()
}

fn read_history(
    cli: &Cli,
    root: &Path,
    files: &[&Path],
    warnings: &mut Vec<WarningPayload>,
) -> HistoryReport {
    let report = sf_history::analyze_with_config(
        root,
        files,
        sf_history::HistoryConfig {
            window_days: cli.churn_days,
            max_commit_files: cli.coupling_max_commit_files,
            min_co_changes: cli.coupling_min_commits,
            coupling_threshold: cli.coupling_threshold,
            use_cache: !cli.no_cache,
        },
    );
    const GIT_ERROR: &str =
        "git command failed while computing temporal coupling; coupling is unavailable";
    for warning in &report.warnings {
        let (code, message) = match warning {
            HistoryWarning::BulkCommitsSkipped {
                count,
                max_commit_files,
            } => {
                if cli.verbose {
                    eprintln!(
                        "stud-finder: {count} bulk commits (> {max_commit_files} files) skipped from coupling"
                    );
                }
                (
                    "temporal_coupling_bulk_commits_skipped",
                    format!(
                        "one or more bulk commits were skipped while computing temporal coupling \
                         ({count} skipped; max_commit_files={max_commit_files})"
                    ),
                )
            }
            HistoryWarning::NotAGitRepo => {
                eprintln!(
                    "stud-finder: {} is not a git repository; churn + coupling signals are skipped",
                    root.display()
                );
                ("git_error", GIT_ERROR.into())
            }
            HistoryWarning::GitNotFound => {
                eprintln!(
                    "stud-finder: `git` not found in PATH; churn + coupling signals are skipped"
                );
                (
                    "git_not_found",
                    "git was not found in PATH while computing temporal coupling; \
                     coupling is unavailable"
                        .into(),
                )
            }
            HistoryWarning::GitFailed(err) => {
                eprintln!("stud-finder: git log failed: {err}");
                ("git_error", GIT_ERROR.into())
            }
        };
        warnings.push(WarningPayload {
            code: code.into(),
            message,
        });
    }
    report
}

/// Reads how old each file is. On a shallow clone this first fetches the
/// full history, unless told not to; without it no file counts as new.
fn read_newness(
    cli: &Cli,
    root: &Path,
    files: &[&Path],
    warnings: &mut Vec<WarningPayload>,
) -> NewnessReport {
    if cli.no_newness {
        return NewnessReport::default();
    }
    if sf_newness::is_shallow_repository(root) {
        let fetched = if cli.no_auto_unshallow {
            None
        } else {
            eprintln!(
                "stud-finder: auto-unshallow: fetching full history to compute evidence (use --no-auto-unshallow to skip)"
            );
            Some(sf_newness::attempt_unshallow(root))
        };
        if !matches!(fetched, Some(Ok(()))) {
            eprintln!(
                "stud-finder: shallow git clone detected; newness rules disabled (use fetch-depth: 0 in CI for full newness behavior)"
            );
            warnings.push(WarningPayload {
                code: "shallow_clone_newness_disabled".into(),
                message: "shallow git clone detected; newness rules disabled \
                          (use fetch-depth: 0 in CI for full newness behavior)"
                    .into(),
            });
            if let Some(Err(err)) = fetched {
                eprintln!("stud-finder: auto-unshallow failed: {err}");
                warnings.push(WarningPayload {
                    code: "shallow_clone_unshallow_failed".into(),
                    message: "auto-unshallow failed; evidence unavailable \
                              (use fetch-depth: 0 in CI or pass --no-auto-unshallow)"
                        .into(),
                });
            }
            return NewnessReport::default();
        }
    }

    let report = sf_newness::analyze(
        root,
        files,
        sf_newness::NewnessConfig {
            days: cli.new_file_days,
            min_commits: cli.new_file_min_commits,
            use_cache: !cli.no_cache,
            ..Default::default()
        },
    );
    for warning in &report.warnings {
        match warning {
            NewnessWarning::ShallowClone => {
                eprintln!("stud-finder: shallow git clone; newness rules disabled");
            }
            NewnessWarning::NotAGitRepo => {
                eprintln!("stud-finder: not a git repository; newness signals skipped");
            }
            NewnessWarning::GitNotFound => {
                eprintln!("stud-finder: `git` not found in PATH; newness signals skipped");
            }
            NewnessWarning::GitFailed(err) => {
                eprintln!("stud-finder: git log failed during newness: {err}");
            }
        }
    }
    report
}
