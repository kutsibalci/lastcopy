use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use lastcopy_core::{display_path, Catalog, FileEntry, Issue, ScanOptions};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Find the files you have only one copy of. Never changes or deletes them.
#[derive(Parser)]
#[command(version)]
struct Cli {
    /// Catalog file (default: your user data folder)
    #[arg(long, global = true)]
    catalog: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Register a folder or drive
    Add {
        name: String,
        folder: PathBuf,
        /// Physical disk it is on; copies on one disk count once
        #[arg(long)]
        disk: Option<String>,
    },
    /// Read a source and update the catalog
    Scan {
        name: String,
        /// Files read in parallel; 0 chooses by the kind of disk
        #[arg(long, default_value_t = 0)]
        jobs: usize,
        /// Re-read files even if size and date are unchanged
        #[arg(long)]
        full: bool,
        /// Continue even if most known files are gone
        #[arg(long)]
        accept_changes: bool,
    },
    /// List registered sources
    Sources,
    /// Show how much of your data has a single copy
    Status,
    /// List files that exist on one disk only, largest first
    Single {
        #[arg(long)]
        disk: Option<String>,
        /// Lines to show; 0 shows all
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    /// Check whether everything scanned on a disk also exists elsewhere
    CanWipe {
        disk: String,
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    /// Remove a source from the catalog; its files are not touched
    Forget { name: String },
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(e) => {
            eprintln!("Error: {e:#}");
            ExitCode::from(2)
        }
    }
}

fn run() -> Result<ExitCode> {
    let cli = Cli::parse();
    let path = match cli.catalog {
        Some(p) => p,
        None => dirs::data_dir()
            .context("no user data folder; pass --catalog")?
            .join("lastcopy")
            .join("catalog.db"),
    };
    let mut cat = Catalog::open(&path)?;

    match cli.command {
        Command::Add { name, folder, disk } => {
            let added = cat.add_source(&name, &folder, disk.as_deref())?;
            println!("Added '{name}' on disk '{}'.", added.disk);
            if added.joined {
                println!("Another source is on that disk too; copies on one disk count once.");
            }
            println!("Next: lastcopy scan {name}");
        }
        Command::Scan {
            name,
            jobs,
            full,
            accept_changes,
        } => {
            let opts = ScanOptions {
                jobs,
                full,
                accept_changes,
            };
            let last = Mutex::new(Instant::now());
            let s = cat.scan(&name, &opts, |p| {
                let mut last = last.lock().unwrap();
                if last.elapsed() > Duration::from_millis(200) {
                    *last = Instant::now();
                    if p.listing {
                        eprint!("\rFound {} files", p.files_total);
                    } else {
                        let (done, all) = (size(p.bytes_done), size(p.bytes_total));
                        eprint!(
                            "\rRead {}/{} files, {done} of {all}    ",
                            p.files_done, p.files_total
                        );
                    }
                }
                true
            })?;
            eprintln!();
            println!(
                "{} files: {} read, {} unchanged, {} no longer there, {} could not be read.",
                s.files, s.hashed, s.reused, s.removed, s.issues
            );
        }
        Command::Sources => {
            for s in cat.sources()? {
                let when = match (s.last_scan, s.complete) {
                    (_, false) => "scan not finished".to_string(),
                    (Some(t), true) => format!("scanned {}", age(t)),
                    (None, true) => "never scanned".to_string(),
                };
                println!(
                    "{}  disk={}  {}  ({when})",
                    s.name,
                    s.disk,
                    display_path(&s.root)
                );
            }
        }
        Command::Status => {
            let o = cat.overview(true)?;
            println!(
                "Single copy : {} files, {}",
                o.single_copy,
                size(o.single_copy_bytes)
            );
            println!("On 2+ disks : {} files, {}", o.safe, size(o.safe_bytes));
            if o.unreadable > 0 {
                println!("Unreadable  : {} (counted as not backed up)", o.unreadable);
            }
        }
        Command::Single { disk, limit } => {
            print_files(&cat.single_copies(disk.as_deref(), true)?, limit);
        }
        Command::CanWipe { disk, limit } => {
            let r = cat.can_wipe(&disk)?;
            println!("Scanned folders on '{}':", r.disk);
            for root in &r.roots {
                println!("  {}", display_path(root));
            }
            if r.all_copied() {
                println!("YES: every file scanned there has a copy on another disk.");
                if let Some(t) = r.oldest_evidence {
                    println!(
                        "The copies were last seen {}. Scan those disks again first.",
                        age(t)
                    );
                }
                println!("Anything outside the folders above was not checked.");
                return Ok(ExitCode::SUCCESS);
            }
            println!("NO, do not wipe it.");
            for name in &r.unfinished {
                println!("'{name}' has no finished scan. Run: lastcopy scan {name}");
            }
            if !r.only_here.is_empty() {
                println!("{} files exist only here:", r.only_here.len());
                print_files(&r.only_here, limit);
            }
            if !r.issues.is_empty() {
                println!("{} items could not be checked:", r.issues.len());
                print_issues(&r.issues, limit);
            }
            return Ok(ExitCode::from(1));
        }
        Command::Forget { name } => {
            cat.remove_source(&name)?;
            println!("Forgot '{name}'. Its files were not touched.");
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn shown(len: usize, limit: usize) -> usize {
    if limit == 0 {
        len
    } else {
        limit.min(len)
    }
}

fn print_files(files: &[FileEntry], limit: usize) {
    let n = shown(files.len(), limit);
    for f in &files[..n] {
        println!("  {:>10}  {}: {}", size(f.size), f.source, f.path);
    }
    if n < files.len() {
        println!("  ... and {} more (--limit 0 shows all)", files.len() - n);
    }
}

fn print_issues(issues: &[Issue], limit: usize) {
    let n = shown(issues.len(), limit);
    for i in &issues[..n] {
        println!("  {}: {} ({})", i.source, i.path, i.message);
    }
    if n < issues.len() {
        println!("  ... and {} more (--limit 0 shows all)", issues.len() - n);
    }
}

fn size(bytes: u64) -> String {
    let mut v = bytes as f64;
    for unit in ["B", "KB", "MB", "GB"] {
        if v < 1000.0 {
            return if unit == "B" {
                format!("{bytes} B")
            } else {
                format!("{v:.1} {unit}")
            };
        }
        v /= 1000.0;
    }
    format!("{v:.1} TB")
}

fn age(t: i64) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(t, |d| d.as_secs() as i64);
    match (now - t).max(0) {
        s if s < 3600 => format!("{} min ago", s / 60),
        s if s < 86400 => format!("{} h ago", s / 3600),
        s => format!("{} days ago", s / 86400),
    }
}
