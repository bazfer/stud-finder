//! `stud-finder edges FILE [PATH]`: which files depend on FILE, which it
//! depends on, and which tend to change with it.

use std::collections::HashSet;
use std::path::PathBuf;

use clap::Parser;
use sf_score::ScoredFile;

use crate::Cli;
use crate::output::format_score;

const MAX_ROWS: usize = 50;

#[derive(Parser, Debug)]
#[command(
    name = "stud-finder edges",
    version = crate::VERSION,
    about = "Show what depends on a file, what it depends on, and what changes with it."
)]
struct EdgesCli {
    /// File to look up, relative to PATH.
    file: PathBuf,
    #[command(flatten)]
    scan: Cli,
}

pub fn run(argv: &[String]) -> anyhow::Result<()> {
    let name = "stud-finder edges".to_string();
    let EdgesCli { file, scan: cli } = EdgesCli::parse_from(std::iter::once(&name).chain(argv));
    let root = cli.path.clone().unwrap_or_else(|| PathBuf::from("."));
    let (_, scan) = crate::scan_or_exit(&cli, &root, &mut Vec::new());

    let found = [&scan.ruby, &scan.js].into_iter().find_map(|section| {
        let row = section.rows.iter().find(|row| row.path == file)?;
        Some((section, row))
    });
    let Some((section, row)) = found else {
        eprintln!(
            "Error: '{}' was not found in the scored file set.",
            file.display()
        );
        std::process::exit(1);
    };

    println!("\nstud-finder edges — {}\n", file.display());
    println!(
        "  score: {}  class: {:<6}  fan_in: {}  fan_out: {}  instability: {}",
        format_score(row.composite),
        row.class.as_str(),
        row.fan_in,
        row.fan_out,
        format_score(row.instability)
    );
    if !row.escalation.is_empty() {
        println!("  escalation: {}", row.escalation);
    }
    println!();

    print_files(
        "Dependents",
        "(files that depend on this file — blast radius)",
        &section.graph.dependents_of(&file),
        &section.rows,
    );
    print_files(
        "Dependencies",
        "(files this file depends on — fan-out)",
        &section.graph.dependencies_of(&file),
        &section.rows,
    );

    println!(
        "  ── Temporal Coupling ({}-day window, min {} co-changes, threshold {:.2}) ──\n",
        cli.churn_days, cli.coupling_min_commits, cli.coupling_threshold
    );
    match scan.partners.get(&file) {
        None => println!("    (none above threshold)"),
        Some(partners) => {
            println!("   coupling  co_changes  file");
            for partner in partners {
                println!(
                    "  {:>8}  {:>10}  {}",
                    format_score(partner.ratio),
                    partner.co_changes,
                    partner.path.display()
                );
            }
        }
    }
    println!("\n\nEdges are statically computed — dynamic references not counted.");
    println!(
        "Temporal coupling from git history ({}-day window).",
        cli.churn_days
    );
    Ok(())
}

fn print_files(title: &str, description: &str, paths: &HashSet<PathBuf>, rows: &[ScoredFile]) {
    println!("  ── {title} ({} files) {description} ──\n", paths.len());
    let mut rows: Vec<&ScoredFile> = rows.iter().filter(|r| paths.contains(&r.path)).collect();
    if rows.is_empty() {
        println!("    (none in scored file set)\n");
        return;
    }
    rows.sort_by(|a, b| {
        b.composite
            .total_cmp(&a.composite)
            .then_with(|| a.path.cmp(&b.path))
    });
    println!(
        "  {:>4}  {:<50}  {:>6}  {:<6}  {:>6}  {:>6}  {:>11}",
        "rank", "file", "score", "class", "fan_in", "fan_out", "instability"
    );
    for (index, row) in rows.iter().take(MAX_ROWS).enumerate() {
        println!(
            "  {:>4}  {:<50}  {:>6}  {:<6}  {:>6}  {:>6}  {:>11}",
            index + 1,
            row.path.display().to_string(),
            format_score(row.composite),
            row.class.as_str(),
            row.fan_in,
            row.fan_out,
            format_score(row.instability)
        );
    }
    println!();
}
